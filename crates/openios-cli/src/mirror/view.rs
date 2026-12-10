//! The window that shows the phone's screen and turns mouse and keyboard
//! into commands for the phone. Only Windows has a window host so far.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use openios_sim_host::{
    Banner, BannerKind, LiveWindow, WindowOptions, EVENT_DOWN, EVENT_KEY, EVENT_MOVE, EVENT_SCROLL,
    EVENT_SCROLL_PIXELS, EVENT_UP,
};
use tiny_skia::{Color, FilterQuality, Paint, Pixmap, PixmapPaint, Rect, Transform};

use super::session::Commands;
use super::wire::{self, Phase};

/// The window is at most this many pixels tall (a 1080p screen minus its
/// taskbar and title bar); nothing here can ask the screen for its size.
const MAX_WINDOW_HEIGHT: f32 = 880.0;

pub const TITLE_SUFFIX: &str = "iPhone (preview mirror)";

/// A view onto the phone: the window and the last frame it was given.
pub struct View {
    window: LiveWindow,
    /// Pixels per point of the window.
    zoom: f32,
    size_pt: (u16, u16),
    last: Option<Pixmap>,
}

fn zoom_for(height_pt: u16) -> f32 {
    (MAX_WINDOW_HEIGHT / f32::from(height_pt.max(1))).clamp(0.5, 2.0)
}

/// `pixmap` drawn at `zoom` pixels per `from_scale` pixel.
fn fitted(pixmap: &Pixmap, size_pt: (u16, u16), zoom: f32) -> Option<Pixmap> {
    let (w, h) = window_pixels(size_pt, zoom);
    let mut out = Pixmap::new(w, h)?;
    let sx = w as f32 / pixmap.width() as f32;
    let sy = h as f32 / pixmap.height() as f32;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        pixmap.as_ref(),
        &paint,
        Transform::from_scale(sx, sy),
        None,
    );
    Some(out)
}

pub fn window_pixels(size_pt: (u16, u16), zoom: f32) -> (u32, u32) {
    (
        ((f32::from(size_pt.0) * zoom).round() as u32).max(1),
        ((f32::from(size_pt.1) * zoom).round() as u32).max(1),
    )
}

/// A dimmed copy, for "not connected".
fn greyed(pixmap: &Pixmap) -> Pixmap {
    let mut out = pixmap.clone();
    if let Some(rect) = Rect::from_xywh(0.0, 0.0, out.width() as f32, out.height() as f32) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(90, 90, 90, 170));
        out.fill_rect(rect, &paint, Transform::identity(), None);
    }
    out
}

/// Mouse and keyboard state shared with the window thread.
struct Input {
    commands: Commands,
    pressed: bool,
    cursor: (f32, f32),
}

impl View {
    /// Opens a window for frames of `size_pt` points.
    pub fn open(
        app: &str,
        size_pt: (u16, u16),
        commands: Commands,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let zoom = zoom_for(size_pt.1);
        let (w, h) = window_pixels(size_pt, zoom);
        let title = format!("{app} \u{2014} {TITLE_SUFFIX}");
        let window = LiveWindow::open_scaled(&title, w, h, zoom, WindowOptions::default())?;
        let input = Mutex::new(Input {
            commands: commands.clone(),
            pressed: false,
            cursor: (0.0, 0.0),
        });
        window.set_input(Box::new(move |kind, x, y| {
            if let Ok(mut input) = input.lock() {
                on_input(&mut input, kind, x, y, &stop);
            }
        }));
        Ok(Self {
            window,
            zoom,
            size_pt,
            last: None,
        })
    }

    pub fn is_closed(&self) -> bool {
        self.window.is_closed()
    }

    pub fn size_pt(&self) -> (u16, u16) {
        self.size_pt
    }

    /// Shows a frame of the phone (`pixmap` has the phone's pixel size).
    pub fn show(&mut self, pixmap: Pixmap) {
        if let Some(fit) = fitted(&pixmap, self.size_pt, self.zoom) {
            self.window.show(&fit, self.zoom, None);
        }
        self.last = Some(pixmap);
    }

    /// Keeps the last frame, dimmed, with a note.
    pub fn show_lost(&mut self, lines: Vec<String>) {
        let Some(last) = &self.last else {
            return;
        };
        if let Some(fit) = fitted(&greyed(last), self.size_pt, self.zoom) {
            let banner = Banner {
                kind: BannerKind::Error,
                lines,
            };
            self.window.show(&fit, self.zoom, Some(&banner));
        }
    }
}

fn on_input(input: &mut Input, kind: u32, x: f32, y: f32, stop: &AtomicBool) {
    match kind {
        EVENT_DOWN => {
            input.pressed = true;
            input.cursor = (x, y);
            input.commands.send(&wire::touch(Phase::Down, x, y));
        }
        EVENT_MOVE => {
            input.cursor = (x, y);
            if input.pressed {
                input.commands.send(&wire::touch(Phase::Move, x, y));
            }
        }
        EVENT_UP => {
            input.cursor = (x, y);
            if input.pressed {
                input.pressed = false;
                input.commands.send(&wire::touch(Phase::Up, x, y));
            }
        }
        // The window reports how far the content should move; the finger
        // moves the other way for a list to follow.
        EVENT_SCROLL | EVENT_SCROLL_PIXELS => {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let (px, py) = input.cursor;
            drag(&input.commands, px, py, -x, -y);
        }
        EVENT_KEY => {
            if let Some(line) = key_line(x as u32) {
                input.commands.send(&line);
            }
        }
        _ => {}
    }
}

/// A short drag on a helper thread, paced so the phone sees real speed.
fn drag(commands: &Commands, x: f32, y: f32, dx: f32, dy: f32) {
    let commands = commands.clone();
    let lines = wire::wheel_drag(x, y, dx, dy);
    std::thread::spawn(move || {
        for line in lines {
            commands.send(&line);
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

/// The command for a typed character (see `EVENT_KEY`), if the phone can use it.
pub fn key_line(code: u32) -> Option<String> {
    match code {
        8 | 127 => Some("key backspace\n".to_string()),
        13 => Some("key return\n".to_string()),
        // Arrow keys and other named keys have no counterpart yet.
        0xF700..=0xF8FF => None,
        c => char::from_u32(c)
            .filter(|ch| !ch.is_control())
            .map(|ch| wire::text(&ch.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_commands() {
        assert_eq!(key_line(8).as_deref(), Some("key backspace\n"));
        assert_eq!(key_line(13).as_deref(), Some("key return\n"));
        assert_eq!(key_line('a' as u32).as_deref(), Some("text a\n"));
        assert_eq!(key_line(' ' as u32).as_deref(), Some("text %20\n"));
        assert_eq!(key_line(0xF702), None);
        assert_eq!(key_line(0x1B), None);
    }

    #[test]
    fn the_window_fits_a_1080p_screen() {
        let (w, h) = window_pixels((390, 844), zoom_for(844));
        assert!(h <= 880 && w < h);
        assert_eq!(zoom_for(100), 2.0);
    }

    #[test]
    fn frames_are_fitted_to_the_window_and_greyed_when_lost() {
        let mut phone = Pixmap::new(780, 1688).unwrap();
        phone.fill(Color::WHITE);
        let fit = fitted(&phone, (390, 844), 1.0).unwrap();
        assert_eq!((fit.width(), fit.height()), (390, 844));
        let dim = greyed(&fit);
        assert!(dim.pixel(5, 5).unwrap().red() < 255);
        assert_eq!(fit.pixel(5, 5).unwrap().red(), 255);
    }
}
