//! Platform-neutral state shared between the host and the window thread.

use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

use tiny_skia::Pixmap;

/// Pointer events sent to the runtime.
pub const EVENT_DOWN: u32 = 1;
pub const EVENT_UP: u32 = 2;
pub const EVENT_MOVE: u32 = 3;
pub const EVENT_CLOSE: u32 = 9;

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
