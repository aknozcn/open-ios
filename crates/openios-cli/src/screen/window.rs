//! The window of `openios screen`: shows decoded frames (scaled to fit,
//! aspect kept) and turns mouse and keyboard into phone input. Windows only.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use openios_deploy::screen::{Button, Input, TouchPhase};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::platform::windows::EventLoopBuilderExtWindows;
use winit::window::{Window, WindowId};

use super::geometry::{fit_rect, window_to_device};
use super::keys::Keyboard;
use super::nv12::Nv12;

/// The window is at most this tall (a 1080p screen minus taskbar and title).
const MAX_HEIGHT: f64 = 880.0;

/// The window size that shows a `picture` at `scale` (1.0 = one window pixel
/// per phone pixel), or as tall as fits when `scale` is `None`.
pub fn window_size(picture: (u32, u32), scale: Option<f32>) -> (u32, u32) {
    let (w, h) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let k = match scale {
        Some(s) => f64::from(s.clamp(0.05, 2.0)),
        None => MAX_HEIGHT / h,
    };
    (
        ((w * k).round() as u32).max(1),
        ((h * k).round() as u32).max(1),
    )
}

struct App {
    title: String,
    size: (u32, u32),
    frames: Receiver<Nv12>,
    input: Sender<Input>,
    stop: Arc<AtomicBool>,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    last: Option<Nv12>,
    cursor: (f64, f64),
    touching: bool,
    keyboard: Keyboard,
}

impl App {
    fn send(&self, input: Input) {
        let _ = self.input.send(input);
    }

    fn rect(&self) -> (u32, u32, u32, u32) {
        let (Some(window), Some(last)) = (&self.window, &self.last) else {
            return (0, 0, 0, 0);
        };
        let s = window.inner_size();
        fit_rect((last.width, last.height), (s.width, s.height))
    }

    fn touch(&mut self, phase: TouchPhase) {
        if let Some((x, y)) = window_to_device(self.cursor, self.rect()) {
            self.send(Input::Touch { phase, x, y });
        }
    }

    fn draw(&mut self) {
        let (Some(surface), Some(window), Some(frame)) = (
            self.surface.as_mut(),
            self.window.as_ref(),
            self.last.as_ref(),
        ) else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        let rect = fit_rect((frame.width, frame.height), (size.width, size.height));
        frame.draw_fit(&mut buffer, size.width as usize, rect);
        window.pre_present_notify();
        let _ = buffer.present();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(PhysicalSize::new(self.size.0, self.size.1));
        // The decoder runs Media Foundation in a multithreaded COM apartment on
        // this thread; winit's drag and drop needs OLE (single-threaded) and
        // would panic, and the window has no use for it.
        #[cfg(windows)]
        let attrs = {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs.with_drag_and_drop(false)
        };
        let Ok(window) = event_loop.create_window(attrs) else {
            self.stop.store(true, Ordering::SeqCst);
            event_loop.exit();
            return;
        };
        let window = Rc::new(window);
        if let Ok(context) = softbuffer::Context::new(window.clone()) {
            self.surface = softbuffer::Surface::new(&context, window.clone()).ok();
        }
        self.window = Some(window);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.stop.load(Ordering::SeqCst) {
            event_loop.exit();
            return;
        }
        // Only the newest frame is worth drawing.
        let mut newest = None;
        loop {
            match self.frames.try_recv() {
                Ok(frame) => newest = Some(frame),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.stop.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
        if let Some(frame) = newest {
            self.last = Some(frame);
            self.draw();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(4),
        ));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.stop.store(true, Ordering::SeqCst);
                event_loop.exit();
            }
            WindowEvent::RedrawRequested | WindowEvent::Resized(_) => self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x, position.y);
                if self.touching {
                    self.touch(TouchPhase::Move);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match (button, state) {
                (MouseButton::Left, ElementState::Pressed) => {
                    self.touching = true;
                    self.touch(TouchPhase::Down);
                }
                (MouseButton::Left, ElementState::Released) => {
                    if self.touching {
                        self.touching = false;
                        self.touch(TouchPhase::Up);
                    }
                }
                (MouseButton::Right, ElementState::Pressed) => {
                    self.send(Input::Button(Button::Home));
                }
                _ => {}
            },
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if event.repeat && super::keys::button_for(code).is_some() {
                        return;
                    }
                    let pressed = event.state == ElementState::Pressed;
                    if let Some(input) = self.keyboard.event(code, pressed) {
                        self.send(input);
                    }
                }
            }
            WindowEvent::Focused(false) => {
                if let Some(input) = self.keyboard.release_all() {
                    self.send(input);
                }
                if self.touching {
                    self.touching = false;
                    self.touch(TouchPhase::Up);
                }
            }
            _ => {}
        }
    }
}

/// Opens the window and runs until it is closed or `stop` is set. The window
/// opens at `size` pixels; `frames` brings pictures, `input` takes the
/// user's touches and keys.
pub fn run(
    title: &str,
    size: (u32, u32),
    frames: Receiver<Nv12>,
    input: Sender<Input>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let event_loop = EventLoop::builder()
        .with_any_thread(true)
        .build()
        .map_err(|e| e.to_string())?;
    let mut app = App {
        title: title.to_owned(),
        size,
        frames,
        input,
        stop,
        window: None,
        surface: None,
        last: None,
        cursor: (0.0, 0.0),
        touching: false,
        keyboard: Keyboard::default(),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_fits_a_1080p_screen() {
        let (w, h) = window_size((1206, 2622), None);
        assert!(h <= 880 && w < h);
        assert_eq!(window_size((1000, 2000), Some(0.5)), (500, 1000));
    }
}
