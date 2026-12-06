//! Window and rasterizer host for the OpenIOS simulator.
//!
//! The Swift runtime owns the view graph and layout; this crate owns the
//! window, input, text measurement and rasterization. The C ABI below is the
//! whole boundary (see `runtime/COpenIOSHost/include/openios_sim_host.h`).
//! Output is a preview approximation, not iOS.

// The C ABI needs raw pointers; every unsafe block states its contract.
#![allow(unsafe_code)]

mod layout_abi;
pub mod live;
mod scene_abi;
mod shared;
mod text;
#[cfg(windows)]
mod window;

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use openios_engine::Device;

pub use live::{Banner, BannerKind, LiveWindow};
pub use openios_engine::display::{rasterize, DisplayList, DisplayListError, Op};
pub use shared::{
    EventFn, WindowOptions, EVENT_CLOSE, EVENT_DOWN, EVENT_MOVE, EVENT_SCROLL, EVENT_UP,
};
pub use text::{Shaped, TextEngine};

use shared::Shared;
#[cfg(windows)]
use window::{UserEvent, WindowHandle};

/// Device geometry handed to the runtime (points).
#[repr(C)]
pub struct OiDevice {
    pub width_pt: f32,
    pub height_pt: f32,
    pub scale: f32,
    pub safe_top: f32,
    pub safe_bottom: f32,
}

pub struct OiHost {
    scale: f32,
    text: Mutex<TextEngine>,
    /// The scene protocol state (see `scene_abi`).
    scene: Mutex<scene_abi::SceneState>,
    shared: Arc<Shared>,
    #[cfg(windows)]
    window: Mutex<Option<WindowHandle>>,
}

fn utf8<'a>(ptr: *const u8, len: usize) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller guarantees `ptr` points to `len` readable bytes.
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr, len) }).ok()
}

/// Fills `out` with the default device (iPhone 16). Returns 0 on success.
///
/// # Safety
/// `out` must be null or point to a writable `OiDevice`.
#[no_mangle]
pub unsafe extern "C" fn oi_device_default(out: *mut OiDevice) -> i32 {
    if out.is_null() {
        return -1;
    }
    let info = Device::default().info();
    // SAFETY: checked non-null; caller guarantees it is writable.
    unsafe {
        *out = OiDevice {
            width_pt: info.width_pt as f32,
            height_pt: info.height_pt as f32,
            scale: info.scale as f32,
            safe_top: info.safe_top as f32,
            safe_bottom: info.safe_bottom as f32,
        };
    }
    0
}

/// Creates a host that rasterizes at `scale` pixels per point. No window yet.
#[no_mangle]
pub extern "C" fn oi_host_create(scale: f32) -> *mut OiHost {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    Box::into_raw(Box::new(OiHost {
        scale,
        text: Mutex::new(TextEngine::new()),
        scene: Mutex::new(scene_abi::SceneState::new(scale)),
        shared: Arc::new(Shared {
            frame: Mutex::new(None),
            stats: shared::Stats::default(),
        }),
        #[cfg(windows)]
        window: Mutex::new(None),
    }))
}

/// Opens the window on its own thread. `callback(kind, x, y, ctx)` runs ON
/// THAT THREAD with pointer positions in points. Returns 0 on success.
///
/// # Safety
/// `host` from `oi_host_create`; `title` points to `title_len` UTF-8 bytes;
/// `ctx` must stay valid and be usable from any thread.
#[cfg(windows)]
#[no_mangle]
pub unsafe extern "C" fn oi_host_start_window(
    host: *mut OiHost,
    width_pt: f32,
    height_pt: f32,
    title: *const u8,
    title_len: usize,
    callback: EventFn,
    ctx: *mut c_void,
) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    let title = utf8(title, title_len)
        .unwrap_or("OpenIOS simulator")
        .to_string();
    let size = winit::dpi::PhysicalSize::new(
        (width_pt * host.scale).round() as u32,
        (height_pt * host.scale).round() as u32,
    );
    let opts = WindowOptions::from_env();
    match window::spawn(
        host.shared.clone(),
        title,
        size,
        host.scale,
        callback,
        ctx,
        opts,
    ) {
        Ok(handle) => {
            if let Ok(mut slot) = host.window.lock() {
                *slot = Some(handle);
            }
            0
        }
        Err(_) => -2,
    }
}

/// The simulator window is Windows-only for now: always returns -5.
///
/// # Safety
/// Never dereferences its arguments.
#[cfg(not(windows))]
#[no_mangle]
pub unsafe extern "C" fn oi_host_start_window(
    _host: *mut OiHost,
    _width_pt: f32,
    _height_pt: f32,
    _title: *const u8,
    _title_len: usize,
    _callback: EventFn,
    _ctx: *mut c_void,
) -> i32 {
    -5
}

/// Measures text (points). Thread-safe. Returns 0 on success.
///
/// # Safety
/// `text` points to `len` UTF-8 bytes; `out_w`/`out_h` are writable floats.
#[no_mangle]
pub unsafe extern "C" fn oi_text_measure(
    host: *mut OiHost,
    text: *const u8,
    len: usize,
    size: f32,
    weight: u32,
    max_w: f32,
    out_w: *mut f32,
    out_h: *mut f32,
) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let (Some(host), Some(text)) = (unsafe { host.as_ref() }, utf8(text, len)) else {
        return -1;
    };
    if out_w.is_null() || out_h.is_null() {
        return -1;
    }
    let Ok(mut engine) = host.text.lock() else {
        return -2;
    };
    let max = (max_w > 0.0).then_some(max_w);
    let shaped = engine.shape(text, size, weight.min(u32::from(u16::MAX)) as u16, max);
    // SAFETY: both pointers checked non-null; caller guarantees writable.
    unsafe {
        *out_w = shaped.width;
        *out_h = shaped.height;
    }
    0
}

/// Rasterizes one display list and presents it if a window is open.
/// Returns 0 on success.
///
/// # Safety
/// `bytes` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_host_submit(host: *mut OiHost, bytes: *const u8, len: usize) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    if bytes.is_null() {
        return -1;
    }
    // SAFETY: caller guarantees `bytes` points to `len` readable bytes.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    let Ok(list) = DisplayList::parse(data) else {
        return -3;
    };
    let started = Instant::now();
    let Ok(mut engine) = host.text.lock() else {
        return -2;
    };
    let Ok(pixmap) = rasterize(&list, host.scale, engine.system()) else {
        return -4;
    };
    drop(engine);
    present(host, pixmap, started);
    0
}

/// Stores `pixmap` as the latest frame and asks the window to redraw.
fn present(host: &OiHost, pixmap: tiny_skia::Pixmap, started: Instant) {
    host.shared
        .stats
        .raster_us
        .store(started.elapsed().as_micros() as u64, Ordering::Relaxed);
    if let Ok(mut frame) = host.shared.frame.lock() {
        *frame = Some(pixmap);
    }
    #[cfg(windows)]
    if let Ok(window) = host.window.lock() {
        if let Some(handle) = window.as_ref() {
            let _ = handle.proxy.send_event(UserEvent::Redraw);
        }
    }
}

/// Writes the latest frame as PNG. Returns 0 on success.
///
/// # Safety
/// `path` points to `len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_host_screenshot(host: *mut OiHost, path: *const u8, len: usize) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let (Some(host), Some(path)) = (unsafe { host.as_ref() }, utf8(path, len)) else {
        return -1;
    };
    let Ok(frame) = host.shared.frame.lock() else {
        return -2;
    };
    match frame.as_ref().map(|p| p.save_png(path)) {
        Some(Ok(())) => 0,
        _ => -3,
    }
}

/// Last rasterize and present times in microseconds (0 if never).
///
/// # Safety
/// Both out pointers are null or writable.
#[no_mangle]
pub unsafe extern "C" fn oi_host_stats(
    host: *mut OiHost,
    raster_us: *mut u64,
    present_us: *mut u64,
) {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return;
    };
    let stats = &host.shared.stats;
    // SAFETY: checked non-null before each write.
    unsafe {
        if !raster_us.is_null() {
            *raster_us = stats.raster_us.load(Ordering::Relaxed);
        }
        if !present_us.is_null() {
            *present_us = stats.present_us.load(Ordering::Relaxed);
        }
    }
}

/// Closes the window (if any) and frees the host.
///
/// # Safety
/// `host` from `oi_host_create`, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn oi_host_stop(host: *mut OiHost) {
    if host.is_null() {
        return;
    }
    // SAFETY: caller hands back ownership of the box.
    #[cfg_attr(not(windows), allow(unused_variables))]
    let host = unsafe { Box::from_raw(host) };
    #[cfg(windows)]
    let handle = host.window.lock().ok().and_then(|mut slot| slot.take());
    #[cfg(windows)]
    if let Some(mut handle) = handle {
        let _ = handle.proxy.send_event(UserEvent::Close);
        if let Some(thread) = handle.thread.take() {
            let _ = thread.join();
        }
    }
}
