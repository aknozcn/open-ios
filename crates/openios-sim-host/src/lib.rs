//! Window and rasterizer host for the OpenIOS simulator.
//!
//! The Swift runtime owns the view graph and layout; this crate owns the
//! window, input, text measurement and rasterization. The C ABI below is the
//! whole boundary (see `runtime/COpenIOSHost/include/openios_sim_host.h`).
//! Output is a preview approximation, not iOS.

// The C ABI needs raw pointers; every unsafe block states its contract.
#![allow(unsafe_code)]

mod layout_abi;
pub mod link;
pub mod live;
mod scene_abi;
mod shared;
pub mod surface;
mod text;
#[cfg(windows)]
mod window;

use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use openios_engine::pipe::{AppMsg, HostMsg, PointerPhase, Request, StatePhase};

use openios_engine::Device;

pub use link::{AppLink, HostLink, LinkEvent, Listener, StateCounts, ENV_PIPE, ENV_TOKEN};
pub use live::{Banner, BannerKind, LiveWindow};
pub use openios_engine::compose::{Phase as ScrollInput, Routed, ScrollReport};
pub use openios_engine::display::{rasterize, DisplayList, DisplayListError, Op};
/// The messages of the pipe (they live in the engine, so a headless host can
/// loop them back in-process).
pub use openios_engine::pipe;
pub use shared::{
    EventFn, WindowOptions, EVENT_CANCEL, EVENT_CLOSE, EVENT_DOWN, EVENT_KEY, EVENT_MOVE,
    EVENT_SAVE_STATE, EVENT_SCROLL, EVENT_SCROLL_PIXELS, EVENT_TEXT, EVENT_UP,
};
pub use surface::Surface;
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
    /// The pipe to the `openios live` window process, when this app was started
    /// by it (`OPENIOS_SIM_PIPE`). Frames then go there instead of to a window.
    link: Mutex<Option<Arc<AppLink>>>,
    /// Text the window process sent, until the runtime takes it.
    typed: Mutex<Vec<String>>,
    #[cfg(windows)]
    window: Mutex<Option<WindowHandle>>,
}

impl OiHost {
    /// The pipe to the window process, if this host is on one.
    fn pipe(&self) -> Option<Arc<AppLink>> {
        self.link.lock().ok().and_then(|slot| slot.clone())
    }
}

/// A pointer the reader thread may use because `oi_host_stop` joins that
/// thread before the host is freed.
#[derive(Clone, Copy)]
struct HostPtr(*const OiHost);
// SAFETY: see above; `OiHost` is only used through its `Sync` interior.
unsafe impl Send for HostPtr {}

/// The runtime's context pointer for the event callback (the C ABI makes the
/// caller responsible for it being usable from any thread).
#[derive(Clone, Copy)]
struct CallbackCtx(*mut c_void);
// SAFETY: forwarded from the contract of `oi_host_start_window`.
unsafe impl Send for CallbackCtx {}

/// Connects to the window process named in the environment, if any. `None`
/// when the app was not started by one; `Some(status)` otherwise.
fn start_piped(host: &OiHost, callback: EventFn, ctx: *mut c_void) -> Option<i32> {
    let addr = std::env::var(link::ENV_PIPE)
        .ok()
        .filter(|v| !v.is_empty())?;
    let token = std::env::var(link::ENV_TOKEN).unwrap_or_default();
    let (ptr, ctx) = (HostPtr(host), CallbackCtx(ctx));
    // This runs on the pipe's reader thread. Anything that only reads or writes
    // host state (a layout dump, which locks the scene) is done right here; only
    // an event that may run the user's closures goes through `callback`, which
    // hops to the Swift main thread.
    let handler = move |msg: HostMsg| {
        let (ptr, ctx) = (ptr, ctx);
        // SAFETY: the host outlives the reader thread (see `HostPtr`).
        let host = unsafe { &*ptr.0 };
        match msg {
            // The handshake is done in `AppLink::connect`; a second hello says
            // nothing new.
            HostMsg::Hello(_) => {}
            HostMsg::Pointer { phase, x, y, .. } => {
                let kind = match phase {
                    PointerPhase::Down => EVENT_DOWN,
                    PointerPhase::Move => EVENT_MOVE,
                    PointerPhase::Up => EVENT_UP,
                    PointerPhase::Cancel => EVENT_CANCEL,
                };
                callback(kind, x, y, ctx.0);
            }
            // The animation step the window asked for: paint and send it. No
            // Swift code runs (see `scene_abi::apply_tick`).
            HostMsg::Tick { time_us } => scene_abi::apply_tick(host, time_us),
            // The window process scrolls by itself; this only mirrors the
            // offset so hit tests see what is on screen. No Swift code runs.
            HostMsg::ScrollChanged {
                region,
                key_hash,
                x,
                y,
                ..
            } => scene_abi::apply_scroll_report(host, region, key_hash, x, y),
            HostMsg::Text(text) => {
                if let Ok(mut queue) = host.typed.lock() {
                    queue.push(text);
                }
                callback(EVENT_TEXT, 0.0, 0.0, ctx.0);
            }
            HostMsg::SaveState => callback(EVENT_SAVE_STATE, 0.0, 0.0, ctx.0),
            HostMsg::Close => callback(EVENT_CLOSE, 0.0, 0.0, ctx.0),
            HostMsg::Request {
                id,
                what: Request::Dump,
            } => {
                let (ok, text) = match scene_abi::dump_json(host) {
                    Some(json) => (true, json),
                    None => (false, "nothing has been rendered yet".to_string()),
                };
                if let Some(link) = host.pipe() {
                    link.send(&AppMsg::Reply { id, ok, text });
                }
            }
        }
    };
    match AppLink::connect(&addr, &token, handler) {
        Ok(link) => {
            if let Ok(mut slot) = host.link.lock() {
                *slot = Some(Arc::new(link));
            }
            // A window drives time from now on.
            scene_abi::set_live(host, true);
            Some(0)
        }
        Err(_) => Some(-6),
    }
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
        link: Mutex::new(None),
        typed: Mutex::new(Vec::new()),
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
    // Started by `openios live`: the window belongs to that process.
    if let Some(status) = start_piped(host, callback, ctx) {
        return status;
    }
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

/// Without a window process to connect to, the simulator window is
/// Windows-only for now: returns -5.
///
/// # Safety
/// `host` from `oi_host_create`; `ctx` as for the Windows version.
#[cfg(not(windows))]
#[no_mangle]
pub unsafe extern "C" fn oi_host_start_window(
    host: *mut OiHost,
    _width_pt: f32,
    _height_pt: f32,
    _title: *const u8,
    _title_len: usize,
    callback: EventFn,
    ctx: *mut c_void,
) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    start_piped(host, callback, ctx).unwrap_or(-5)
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
    if let Some(link) = host.pipe() {
        link.send_frame(data.to_vec());
        return 0;
    }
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

/// 1 when this host sends its frames to an `openios live` window process (the
/// app was started by it), else 0.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_host_piped(host: *mut OiHost) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    i32::from(host.pipe().is_some())
}

/// Tells the window process that one more input event was fully handled (and
/// the frame it caused was sent). Returns 0, or -5 without a window process.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_host_ack_input(host: *mut OiHost) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    match host.pipe() {
        Some(link) => {
            link.ack_input();
            0
        }
        None => -5,
    }
}

/// Reports how many state values were kept (`phase` 0, at launch) or saved
/// (`phase` 1, before exit), how many were lost, and how many could not be
/// stored. Returns 0, or -5 without a window process.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_host_report_state(
    host: *mut OiHost,
    phase: u32,
    kept: u32,
    lost: u32,
    skipped: u32,
) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    let phase = if phase == 0 {
        StatePhase::Restore
    } else {
        StatePhase::Save
    };
    match host.pipe() {
        Some(link) => {
            link.send(&AppMsg::State {
                phase,
                kept,
                lost,
                skipped,
            });
            0
        }
        None => -5,
    }
}

/// Sends one runtime note (a line of text) to the window process. Returns 0,
/// or -5 without a window process.
///
/// # Safety
/// `host` from `oi_host_create`; `text` points to `len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_host_note(host: *mut OiHost, text: *const u8, len: usize) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let (Some(host), Some(text)) = (unsafe { host.as_ref() }, utf8(text, len)) else {
        return -1;
    };
    match host.pipe() {
        Some(link) => {
            link.send(&AppMsg::Notes {
                lines: vec![text.to_string()],
            });
            0
        }
        None => -5,
    }
}

/// Takes the oldest text the window process typed. Returns its full length in
/// bytes (0 if there is none) and copies at most `cap` bytes; the text is
/// removed only when it fit.
///
/// # Safety
/// `host` from `oi_host_create`; `buf` is null or points to `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_host_take_text(host: *mut OiHost, buf: *mut u8, cap: usize) -> usize {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    let Ok(mut queue) = host.typed.lock() else {
        return 0;
    };
    let Some(first) = queue.first() else {
        return 0;
    };
    let len = first.len();
    if !buf.is_null() && len <= cap {
        // SAFETY: `len <= cap` and the caller guarantees `cap` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(first.as_ptr(), buf, len) };
        queue.remove(0);
    }
    len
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
    // End the pipe first: its reader thread uses the host.
    let link = host.link.lock().ok().and_then(|mut slot| slot.take());
    if let Some(link) = link {
        link.close();
    }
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
