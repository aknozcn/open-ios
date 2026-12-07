//! The window thread: winit event loop plus softbuffer presentation.

use std::num::NonZeroU32;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use crate::shared::{
    parse_pos, EventFn, Shared, WindowOptions, EVENT_CLOSE, EVENT_DOWN, EVENT_KEY, EVENT_MOVE,
    EVENT_SCROLL, EVENT_SCROLL_PIXELS, EVENT_UP, SCROLL_LINE_POINTS,
};
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::platform::windows::EventLoopBuilderExtWindows;
use winit::window::{Window, WindowId};

/// Pointer to caller data; the caller promises it stays valid and is usable
/// from the window thread.
#[derive(Clone, Copy)]
struct Ctx(*mut std::ffi::c_void);
// SAFETY: the C ABI contract of `oi_host_start_window` makes the caller
// responsible for the pointer being usable from any thread.
unsafe impl Send for Ctx {}

#[derive(Debug, Clone, Copy)]
pub enum UserEvent {
    Redraw,
    Close,
    /// Shows (at the saved position, in front) or hides the window.
    Visible(bool),
}

pub struct WindowHandle {
    pub proxy: EventLoopProxy<UserEvent>,
    pub thread: Option<std::thread::JoinHandle<()>>,
}

struct App {
    shared: Arc<Shared>,
    title: String,
    size: PhysicalSize<u32>,
    scale: f32,
    callback: EventFn,
    ctx: Ctx,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    cursor: (f32, f32),
    /// The left button is down: pointer moves are reported (a slider drag).
    pressed: bool,
    opts: WindowOptions,
    ready_written: bool,
}

impl App {
    fn saved_position(&self) -> Option<PhysicalPosition<i32>> {
        let text = std::fs::read_to_string(self.opts.pos_file.as_ref()?).ok()?;
        parse_pos(&text).map(|(x, y)| PhysicalPosition::new(x, y))
    }

    fn emit(&self, kind: u32) {
        (self.callback)(kind, self.cursor.0, self.cursor.1, self.ctx.0);
    }

    fn present(&mut self) {
        let (Some(surface), Some(window)) = (self.surface.as_mut(), self.window.as_ref()) else {
            return;
        };
        let started = Instant::now();
        let frame = match self.shared.frame.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let Some(pixmap) = frame.as_ref() else {
            return;
        };
        let (Some(w), Some(h)) = (
            NonZeroU32::new(pixmap.width()),
            NonZeroU32::new(pixmap.height()),
        ) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        for (dst, src) in buffer.iter_mut().zip(pixmap.pixels()) {
            *dst = u32::from(src.red()) << 16 | u32::from(src.green()) << 8 | u32::from(src.blue());
        }
        window.pre_present_notify();
        let _ = buffer.present();
        if !self.ready_written {
            self.ready_written = true;
            if let Some(file) = &self.opts.ready_file {
                let _ = std::fs::write(file, "1");
            }
        }
        self.shared
            .stats
            .present_us
            .store(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let mut attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(self.size)
            .with_resizable(false);
        if let Some(position) = self.saved_position() {
            attrs = attrs.with_position(position);
        }
        let Ok(window) = event_loop.create_window(attrs) else {
            event_loop.exit();
            return;
        };
        // The first window of a session decides where later ones open.
        if let (Some(file), Ok(position)) = (&self.opts.pos_file, window.outer_position()) {
            if !file.exists() && parse_pos(&format!("{},{}", position.x, position.y)).is_some() {
                let _ = std::fs::write(file, format!("{},{}", position.x, position.y));
            }
        }
        let window = Arc::new(window);
        if let Ok(context) = softbuffer::Context::new(window.clone()) {
            self.surface = softbuffer::Surface::new(&context, window.clone()).ok();
        }
        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Redraw => self.present(),
            UserEvent::Close => event_loop.exit(),
            UserEvent::Visible(show) => {
                let position = self.saved_position();
                let Some(window) = self.window.as_ref() else {
                    return;
                };
                if show {
                    if let Some(position) = position {
                        window.set_outer_position(position);
                    }
                    window.set_visible(true);
                    window.focus_window();
                    window.request_redraw();
                } else {
                    window.set_visible(false);
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.emit(EVENT_CLOSE);
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => self.present(),
            WindowEvent::Moved(position) => {
                let visible = self
                    .window
                    .as_ref()
                    .is_none_or(|w| w.is_visible() != Some(false));
                if let (Some(file), true) = (&self.opts.pos_file, visible) {
                    if parse_pos(&format!("{},{}", position.x, position.y)).is_some() {
                        let _ = std::fs::write(file, format!("{},{}", position.x, position.y));
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (
                    position.x as f32 / self.scale,
                    position.y as f32 / self.scale,
                );
                if self.pressed {
                    self.emit(EVENT_MOVE);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                // The content moves with the fingers: a wheel turned towards
                // the user (negative `y`) shows later content.
                let (kind, dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (
                        EVENT_SCROLL,
                        -x * SCROLL_LINE_POINTS,
                        -y * SCROLL_LINE_POINTS,
                    ),
                    MouseScrollDelta::PixelDelta(p) => (
                        EVENT_SCROLL_PIXELS,
                        -(p.x as f32) / self.scale,
                        -(p.y as f32) / self.scale,
                    ),
                };
                self.emit(EVENT_MOVE);
                (self.callback)(kind, dx, dy, self.ctx.0);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                // Named keys the editor knows become a control character; everything else is
                // the text the key produced (control characters of other keys are dropped).
                let named = match &event.logical_key {
                    Key::Named(NamedKey::Backspace) => Some('\u{8}'),
                    Key::Named(NamedKey::Delete) => Some('\u{7f}'),
                    Key::Named(NamedKey::Enter) => Some('\r'),
                    Key::Named(NamedKey::ArrowLeft) => Some('\u{F702}'),
                    Key::Named(NamedKey::ArrowRight) => Some('\u{F703}'),
                    _ => None,
                };
                let chars: Vec<char> = match named {
                    Some(c) => vec![c],
                    None => event
                        .text
                        .as_deref()
                        .unwrap_or("")
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect(),
                };
                for c in chars {
                    (self.callback)(EVENT_KEY, c as u32 as f32, 0.0, self.ctx.0);
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.pressed = state == ElementState::Pressed;
                self.emit(match state {
                    ElementState::Pressed => EVENT_DOWN,
                    ElementState::Released => EVENT_UP,
                });
            }
            _ => {}
        }
    }
}

/// Spawns the window thread and returns once the event loop exists.
pub fn spawn(
    shared: Arc<Shared>,
    title: String,
    size: PhysicalSize<u32>,
    scale: f32,
    callback: EventFn,
    ctx: *mut std::ffi::c_void,
    opts: WindowOptions,
) -> Result<WindowHandle, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = Ctx(ctx);
    let thread = std::thread::spawn(move || {
        let built = EventLoop::<UserEvent>::with_user_event()
            .with_any_thread(true)
            .build();
        let event_loop = match built {
            Ok(el) => el,
            Err(e) => {
                let _ = tx.send(Err(e.to_string()));
                return;
            }
        };
        let _ = tx.send(Ok(event_loop.create_proxy()));
        let mut app = App {
            shared,
            title,
            size,
            scale,
            callback,
            ctx,
            window: None,
            surface: None,
            cursor: (0.0, 0.0),
            pressed: false,
            opts,
            ready_written: false,
        };
        let _ = event_loop.run_app(&mut app);
    });
    match rx.recv() {
        Ok(Ok(proxy)) => Ok(WindowHandle {
            proxy,
            thread: Some(thread),
        }),
        Ok(Err(e)) => Err(e),
        Err(e) => Err(e.to_string()),
    }
}
