//! The window thread: winit event loop plus softbuffer presentation.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tiny_skia::Pixmap;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
#[cfg(windows)]
use winit::platform::windows::EventLoopBuilderExtWindows;
#[cfg(all(unix, not(target_vendor = "apple")))]
use winit::platform::x11::EventLoopBuilderExtX11;
use winit::window::{Window, WindowId};

/// Pointer events sent to the runtime.
pub const EVENT_DOWN: u32 = 1;
pub const EVENT_UP: u32 = 2;
pub const EVENT_MOVE: u32 = 3;
pub const EVENT_CLOSE: u32 = 9;

pub type EventFn = extern "C" fn(kind: u32, x: f32, y: f32, ctx: *mut std::ffi::c_void);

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
}

#[derive(Default)]
pub struct Stats {
    pub raster_us: AtomicU64,
    pub present_us: AtomicU64,
}

pub struct Shared {
    pub frame: Mutex<Option<Pixmap>>,
    pub stats: Stats,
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
}

impl App {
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
        let attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(self.size)
            .with_resizable(false);
        let Ok(window) = event_loop.create_window(attrs) else {
            event_loop.exit();
            return;
        };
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
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.emit(EVENT_CLOSE);
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => self.present(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (
                    position.x as f32 / self.scale,
                    position.y as f32 / self.scale,
                );
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.emit(match state {
                ElementState::Pressed => EVENT_DOWN,
                ElementState::Released => EVENT_UP,
            }),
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
) -> Result<WindowHandle, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctx = Ctx(ctx);
    let thread = std::thread::spawn(move || {
        let mut builder = EventLoop::<UserEvent>::with_user_event();
        // The window lives on its own thread, not the process main thread.
        #[cfg(any(windows, all(unix, not(target_vendor = "apple"))))]
        builder.with_any_thread(true);
        let built = builder.build();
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
