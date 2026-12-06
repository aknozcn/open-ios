//! A window that shows whatever frame it was last given, plus a diagnostic
//! banner drawn over it. This is the display half of the live preview; it
//! knows nothing about SwiftUI. Output is a preview approximation.

#[cfg(windows)]
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tiny_skia::{Color, Paint, Pixmap, Rect, Transform};
#[cfg(windows)]
use winit::dpi::PhysicalSize;

#[cfg(windows)]
use crate::shared::Stats;
#[cfg(windows)]
use crate::shared::EVENT_CLOSE;
use crate::shared::{Shared, WindowOptions};
use crate::text::TextEngine;
#[cfg(windows)]
use crate::window::{self, UserEvent, WindowHandle};

/// How a banner looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    /// The source cannot be rendered right now (red).
    Error,
    /// The frame is shown but parts were approximated (amber).
    Warning,
    /// Nothing to show yet (slate).
    Info,
}

/// Text drawn over the bottom of a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub kind: BannerKind,
    /// First line is the title (bold); the others are details.
    pub lines: Vec<String>,
}

const TITLE_SIZE: f32 = 12.0;
const BODY_SIZE: f32 = 11.0;
const PAD: f32 = 8.0;

fn banner_color(kind: BannerKind) -> [u8; 4] {
    match kind {
        BannerKind::Error => [0xB0, 0x24, 0x1C, 0xF0],
        BannerKind::Warning => [0x8A, 0x5A, 0x00, 0xE6],
        BannerKind::Info => [0x37, 0x41, 0x51, 0xF0],
    }
}

/// Returns a copy of `frame` with `banner` over its bottom edge. `scale` is
/// pixels per point of `frame`.
pub fn with_banner(frame: &Pixmap, scale: f32, banner: &Banner, text: &mut TextEngine) -> Pixmap {
    let mut out = frame.clone();
    let width_pt = frame.width() as f32 / scale;
    let max_w = (width_pt - 2.0 * PAD).max(10.0);
    let shaped: Vec<_> = banner
        .lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let (size, weight) = if i == 0 {
                (TITLE_SIZE, 700)
            } else {
                (BODY_SIZE, 400)
            };
            text.shape(line, size, weight, Some(max_w))
        })
        .collect();
    let content: f32 = shaped.iter().map(|s| s.height).sum();
    let height_pt = (content + 2.0 * PAD).min(frame.height() as f32 / scale);
    let top_pt = frame.height() as f32 / scale - height_pt;
    if let Some(rect) =
        Rect::from_xywh(0.0, top_pt * scale, frame.width() as f32, height_pt * scale)
    {
        let bg = banner_color(banner.kind);
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(bg[0], bg[1], bg[2], bg[3]));
        out.fill_rect(rect, &paint, Transform::identity(), None);
    }
    let mut y = top_pt + PAD;
    for line in &shaped {
        text.draw(&mut out, line, (PAD, y), scale, [255, 255, 255, 255]);
        y += line.height;
    }
    out
}

/// Receives pointer events (kind as in `EVENT_DOWN`/`EVENT_UP`/`EVENT_MOVE`,
/// then x and y in device points). Runs on the window thread.
pub type InputFn = Box<dyn Fn(u32, f32, f32) + Send + Sync>;

/// What the window thread reaches through its context pointer.
struct Inner {
    closed: AtomicBool,
    input: Mutex<Option<InputFn>>,
}

/// A fixed-size window that shows frames. Closing it by hand is reported by
/// [`LiveWindow::is_closed`].
pub struct LiveWindow {
    shared: Arc<Shared>,
    #[cfg(windows)]
    handle: Option<WindowHandle>,
    inner: Arc<Inner>,
    width: u32,
    height: u32,
    text: Mutex<TextEngine>,
    /// Owned count behind the pointer given to the window thread.
    ctx: *const Inner,
}

// SAFETY: `ctx` is only read as a shared `Inner` and freed in `Drop` after the
// window thread has been joined.
unsafe impl Send for LiveWindow {}
unsafe impl Sync for LiveWindow {}

#[cfg(windows)]
extern "C" fn on_event(kind: u32, x: f32, y: f32, ctx: *mut c_void) {
    // SAFETY: `ctx` is the pointer from `Arc::into_raw` in `open`, alive until
    // the window thread is joined.
    let inner = unsafe { &*(ctx as *const Inner) };
    if kind == EVENT_CLOSE {
        inner.closed.store(true, Ordering::SeqCst);
    } else if let Ok(slot) = inner.input.lock() {
        if let Some(handler) = slot.as_ref() {
            handler(kind, x, y);
        }
    }
}

impl LiveWindow {
    /// Opens a window of `width` x `height` pixels. Only Windows has a window
    /// host so far; elsewhere this fails.
    #[cfg(not(windows))]
    pub fn open_scaled(
        _title: &str,
        _width: u32,
        _height: u32,
        _scale: f32,
        _opts: WindowOptions,
    ) -> Result<Self, String> {
        Err("the live window is only available on Windows for now".to_string())
    }

    /// Opens a window of `width` x `height` pixels.
    pub fn open(title: &str, width: u32, height: u32, opts: WindowOptions) -> Result<Self, String> {
        Self::open_scaled(title, width, height, 1.0, opts)
    }

    /// Sends the pointer events of the window (in device points) to `handler`.
    pub fn set_input(&self, handler: InputFn) {
        if let Ok(mut slot) = self.inner.input.lock() {
            *slot = Some(handler);
        }
    }

    /// Shows or hides the window. Showing puts it in front, at the position
    /// saved in the position file (if any).
    pub fn set_visible(&self, _visible: bool) {
        #[cfg(windows)]
        if let Some(handle) = &self.handle {
            let _ = handle.proxy.send_event(UserEvent::Visible(_visible));
        }
    }

    /// Opens a window of `width` x `height` pixels that shows frames of
    /// `scale` pixels per point (pointer events come out in points). Fails
    /// when there is no display.
    #[cfg(windows)]
    pub fn open_scaled(
        title: &str,
        width: u32,
        height: u32,
        scale: f32,
        opts: WindowOptions,
    ) -> Result<Self, String> {
        let inner = Arc::new(Inner {
            closed: AtomicBool::new(false),
            input: Mutex::new(None),
        });
        let ctx = Arc::into_raw(inner.clone());
        let shared = Arc::new(Shared {
            frame: Mutex::new(None),
            stats: Stats::default(),
        });
        let spawned = window::spawn(
            shared.clone(),
            title.to_string(),
            PhysicalSize::new(width, height),
            if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
            on_event,
            ctx as *mut c_void,
            opts,
        );
        match spawned {
            Ok(handle) => Ok(Self {
                shared,
                handle: Some(handle),
                inner,
                width,
                height,
                text: Mutex::new(TextEngine::new()),
                ctx,
            }),
            Err(e) => {
                // SAFETY: the window thread never started, so nothing else
                // holds `ctx`.
                drop(unsafe { Arc::from_raw(ctx) });
                Err(e)
            }
        }
    }

    /// Shows `frame`; `banner` is drawn over it. A frame of another size than
    /// the window is ignored (the window cannot be resized).
    pub fn show(&self, frame: &Pixmap, scale: f32, banner: Option<&Banner>) {
        self.present(self.compose(frame, scale, banner));
    }

    /// The pixels the window shows, for state files and tests.
    pub fn compose(&self, frame: &Pixmap, scale: f32, banner: Option<&Banner>) -> Pixmap {
        match (banner, self.text.lock()) {
            (Some(banner), Ok(mut text)) => with_banner(frame, scale, banner, &mut text),
            _ => frame.clone(),
        }
    }

    /// Shows an already composed pixmap.
    pub fn present(&self, shown: Pixmap) {
        if (shown.width(), shown.height()) != (self.width, self.height) {
            return;
        }
        if let Ok(mut slot) = self.shared.frame.lock() {
            *slot = Some(shown);
        }
        #[cfg(windows)]
        if let Some(handle) = &self.handle {
            let _ = handle.proxy.send_event(UserEvent::Redraw);
        }
    }

    /// True once the user closed the window.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }
}

impl Drop for LiveWindow {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(mut handle) = self.handle.take() {
            let _ = handle.proxy.send_event(UserEvent::Close);
            if let Some(thread) = handle.thread.take() {
                let _ = thread.join();
            }
        }
        // SAFETY: the window thread is gone; this releases the count taken by
        // `Arc::into_raw` in `open`.
        if !self.ctx.is_null() {
            drop(unsafe { Arc::from_raw(self.ctx) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_covers_the_bottom_and_leaves_the_top() {
        let mut frame = Pixmap::new(200, 400).unwrap();
        frame.fill(Color::WHITE);
        let banner = Banner {
            kind: BannerKind::Error,
            lines: vec![
                "Showing the last good frame".into(),
                "a.swift:3:1 oops".into(),
            ],
        };
        let mut engine = TextEngine::new();
        let out = with_banner(&frame, 1.0, &banner, &mut engine);
        assert_eq!((out.width(), out.height()), (200, 400));
        let top = out.pixel(5, 5).unwrap();
        assert_eq!((top.red(), top.green(), top.blue()), (255, 255, 255));
        let bottom = out.pixel(2, 398).unwrap();
        assert!(bottom.red() > 150 && bottom.green() < 80, "red banner");
        // The input is untouched.
        assert_eq!(frame.pixel(2, 398).unwrap().green(), 255);
    }

    #[test]
    fn long_banner_never_exceeds_the_frame() {
        let frame = Pixmap::new(100, 60).unwrap();
        let banner = Banner {
            kind: BannerKind::Warning,
            lines: (0..30)
                .map(|i| format!("line number {i} is here"))
                .collect(),
        };
        let mut engine = TextEngine::new();
        let out = with_banner(&frame, 1.0, &banner, &mut engine);
        assert_eq!((out.width(), out.height()), (100, 60));
    }
}
