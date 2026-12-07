//! Platform-neutral state shared between the host and the window thread.

use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

use tiny_skia::Pixmap;

/// Pointer events sent to the runtime.
pub const EVENT_DOWN: u32 = 1;
pub const EVENT_UP: u32 = 2;
pub const EVENT_MOVE: u32 = 3;
/// A mouse wheel or touchpad scroll. `x` and `y` of the callback are how far
/// the content should move, in points: positive `y` shows later content
/// (scroll down), positive `x` content further right. The window sends an
/// `EVENT_MOVE` with the pointer position just before it, so the receiver
/// knows where the wheel was turned.
pub const EVENT_SCROLL: u32 = 4;
/// Like `EVENT_SCROLL`, from a touchpad: the distance is in points (not
/// notches) and the content follows the fingers 1:1, without easing.
pub const EVENT_SCROLL_PIXELS: u32 = 5;
/// Points scrolled by one notch of a line-based wheel (used by the window only).
#[cfg(windows)]
pub const SCROLL_LINE_POINTS: f32 = 60.0;
pub const EVENT_CLOSE: u32 = 9;
/// Only from an `openios live` window process: write the state snapshot and exit.
pub const EVENT_SAVE_STATE: u32 = 20;
/// Only from an `openios live` window process: typed text is waiting
/// (`oi_host_take_text`).
pub const EVENT_TEXT: u32 = 21;
/// Only from an `openios live` window process: the window took the gesture
/// back (for example it became a scroll), so a press in progress is no tap.
pub const EVENT_CANCEL: u32 = 22;
/// A key typed in the window: `x` is the character (a Unicode scalar), or a
/// control character for a named key (backspace 8, return 13, delete 127,
/// left U+F702, right U+F703). `y` is 0.
pub const EVENT_KEY: u32 = 23;

pub type EventFn = extern "C" fn(kind: u32, x: f32, y: f32, ctx: *mut std::ffi::c_void);

#[derive(Default)]
pub struct Stats {
    pub raster_us: AtomicU64,
    pub present_us: AtomicU64,
}

pub struct Shared {
    pub frame: Mutex<Option<Pixmap>>,
    pub stats: Stats,
}

/// Optional files that tie a window to a controlling process (`openios live
/// --run`): the last window position is kept in `pos_file`, so a relaunched
/// app opens where the old one was, and `ready_file` is created when the
/// first frame is on screen.
#[derive(Debug, Default, Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct WindowOptions {
    pub pos_file: Option<std::path::PathBuf>,
    pub ready_file: Option<std::path::PathBuf>,
}

impl WindowOptions {
    /// Reads `OPENIOS_SIM_WINDOW_POS_FILE` and `OPENIOS_SIM_READY_FILE`.
    pub fn from_env() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(std::path::PathBuf::from)
        };
        Self {
            pos_file: var("OPENIOS_SIM_WINDOW_POS_FILE"),
            ready_file: var("OPENIOS_SIM_READY_FILE"),
        }
    }
}

/// `"120,80"` -> (120, 80). Positions far off screen (a minimized window)
/// are refused.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_pos(text: &str) -> Option<(i32, i32)> {
    let (x, y) = text.trim().split_once(',')?;
    let (x, y): (i32, i32) = (x.trim().parse().ok()?, y.trim().parse().ok()?);
    (x > -10_000 && y > -10_000).then_some((x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_parse_and_reject_minimized() {
        assert_eq!(parse_pos("120,80"), Some((120, 80)));
        assert_eq!(parse_pos(" -5 , 7\n"), Some((-5, 7)));
        assert_eq!(parse_pos("-32000,-32000"), None);
        assert_eq!(parse_pos("x,1"), None);
        assert_eq!(parse_pos("12"), None);
    }
}
