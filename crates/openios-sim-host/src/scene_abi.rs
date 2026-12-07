//! The scene protocol: a front-end sends scene transactions as bytes and the
//! host lays out, paints and presents the scene (see `openios_engine::wire`).
//!
//! Return codes: 0 is success; -1 a null or invalid argument; -2 a lock was
//! poisoned; -3 the bytes are not a valid transaction, or there is nothing to
//! render (for the scroll calls: the node is not a scroll view of the last
//! render); -4 the scene rejected the transaction, or layout or rasterizing
//! failed; -9 an internal panic was caught. `oi_scene_last_error` says why.
//!
//! Scrolling: the scroll offsets are state of a `Compositor` owned by the
//! scene state, not of the scene or the layout. `oi_scene_input` and
//! `oi_scene_scroll_to` change them; `oi_scene_render` then paints with them
//! without laying out again. Hit tests, `oi_scene_frame` and the dump use
//! screen-space frames with the offsets applied.
//!
//! Time and gestures (the scroll inertia of `openios_engine::compose`): the
//! host has no clock of its own. `oi_scene_advance` moves the motion to a time
//! in microseconds that the caller chooses, `oi_scene_pointer` and
//! `oi_scene_wheel` start motion at a time, and the next `oi_scene_render`
//! shows where it is. In an app of `openios live` the window process does all
//! this by itself and only tells the app the offsets (`apply_scroll_report`).
//!
//! Functions that copy text return its full length in bytes and copy at most
//! `cap` bytes (cut at a character boundary); call with `cap` 0 to get the
//! size first. Nothing allocated here is handed to the caller.

use std::panic::AssertUnwindSafe;
use std::time::Instant;

use openios_engine::anim::Animator;
use openios_engine::compose::wire::encode_regions;
use openios_engine::compose::{Compositor, Frame, Input, Phase, Routed};
use openios_engine::diag::Diagnostics;
use openios_engine::display::{paint_frame, rasterize};
use openios_engine::geometry::{Report, Tracker};
use openios_engine::layout::{layout_root_with, LayoutCallbacks};
use openios_engine::scene::{AnimSpec, NodeId, Scene};
use openios_engine::{dump, wire, Device, DeviceInfo, LayoutNode};

use crate::layout_abi::{Callbacks, MeasureFn, PlaceFn};
use crate::{present, OiHost};

/// `oi_scene_input` kind: a wheel or touchpad scroll.
pub const INPUT_WHEEL: u32 = 1;

/// The scene and what the last render produced.
pub struct SceneState {
    scene: Scene,
    device: DeviceInfo,
    /// The layout of the last render in screen space: the offsets of the
    /// compositor are applied. Hit tests, frame queries and the dump read it.
    layout: Option<LayoutNode>,
    /// The offset-free layout of the last layout pass.
    base: Option<LayoutNode>,
    /// What the last layout pass painted: content in content coordinates.
    frame: Option<Frame>,
    /// The scroll offsets (not part of the scene, not part of the layout).
    compositor: Compositor,
    /// The scene changed since the last layout pass.
    dirty: bool,
    diagnostics: Vec<String>,
    last_error: String,
    /// The front-end's custom layouts (see `layout_abi`).
    callbacks: Option<Callbacks>,
    /// Which `GeometryReader` proxy the front-end built its content for.
    geometry: Tracker,
    /// Readers whose proxy changed, not yet taken by the front-end.
    pending_geometry: Vec<Report>,
    /// Animation between committed states (see `openios_engine::anim`): it
    /// paints the end state of the layout with the animated values mixed in.
    animator: Animator,
    /// The `Animate` operations committed since the last layout pass.
    pending_animations: Vec<(NodeId, AnimSpec)>,
    /// The picture is behind the animator: paint again without laying out.
    repaint: bool,
}

impl SceneState {
    pub fn new(scale: f32) -> Self {
        let mut device = Device::default().info();
        device.scale = (scale.round() as u32).clamp(1, 3);
        let mut compositor = Compositor::new();
        compositor.set_scale(scale);
        Self {
            scene: Scene::new(),
            device,
            layout: None,
            base: None,
            frame: None,
            compositor,
            dirty: false,
            diagnostics: Vec::new(),
            last_error: String::new(),
            callbacks: None,
            geometry: Tracker::new(),
            pending_geometry: Vec::new(),
            animator: Animator::new(),
            pending_animations: Vec::new(),
            repaint: false,
        }
    }
}

/// Runs `f`, turning a panic into `fallback`.
fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// Copies `text` into `buf` as far as it fits; returns the full length.
///
/// # Safety
/// `buf` is null or points to `cap` writable bytes.
unsafe fn copy_out(text: &str, buf: *mut u8, cap: usize) -> usize {
    let mut n = text.len().min(cap);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    if !buf.is_null() && n > 0 {
        // SAFETY: `n <= cap` and the caller guarantees `cap` writable bytes.
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buf, n) };
    }
    text.len()
}

fn commit(host: &OiHost, data: &[u8]) -> i32 {
    let Ok(mut state) = host.scene.lock() else {
        return -2;
    };
    let tx = match wire::decode(data) {
        Ok(tx) => tx,
        Err(error) => {
            state.last_error = error.to_string();
            return -3;
        }
    };
    match state.scene.commit(tx) {
        Ok(()) => {
            state.dirty = true;
            let animations = state.scene.animations().to_vec();
            state.pending_animations.extend(animations);
            state.last_error.clear();
            0
        }
        Err(error) => {
            state.last_error = error.to_string();
            -4
        }
    }
}

fn render(host: &OiHost) -> i32 {
    let started = Instant::now();
    let Ok(mut state) = host.scene.lock() else {
        return -2;
    };
    let Ok(mut text) = host.text.lock() else {
        return -2;
    };
    let state = &mut *state;
    if state.scene.root().is_none() {
        state.last_error = "the scene has no root".into();
        return -3;
    }

    // A layout pass only when the scene changed; scrolling and animation only
    // repaint.
    if state.dirty || state.frame.is_none() {
        let mut diags = Diagnostics::new("scene");
        let callbacks = state.callbacks;
        let hooks = callbacks.as_ref().map(|c| c as &dyn LayoutCallbacks);
        let fresh = layout_root_with(
            &state.scene,
            &state.device,
            text.system(),
            &mut diags,
            hooks,
        );
        match fresh {
            Ok(layout) => {
                // GeometryReaders whose content must be rebuilt for a new
                // proxy: the front-end takes them with `oi_scene_geometry_next`.
                for report in state.geometry.changed(&layout, &state.device, &mut diags) {
                    state.pending_geometry.retain(|p| p.id != report.id);
                    state.pending_geometry.push(report);
                }
                state.diagnostics = diags
                    .into_vec()
                    .iter()
                    .map(|d| {
                        format!(
                            "{}[{}]: {} ({}:{})",
                            d.severity, d.code, d.message, d.line, d.col
                        )
                    })
                    .collect();
                // What the commits asked to animate starts from the layout
                // that was shown until now.
                let animations = std::mem::take(&mut state.pending_animations);
                state.animator.begin(&layout, &state.scene, &animations);
                state.base = Some(layout);
                state.dirty = false;
                state.repaint = true;
            }
            Err(error) => {
                state.last_error = error.to_string();
                return -4;
            }
        }
    }
    if state.repaint || state.frame.is_none() {
        let Some(base) = state.base.as_ref() else {
            return -3;
        };
        let shown = state.animator.present(base);
        match paint_frame(&shown, &state.device, text.system()) {
            Ok(frame) => {
                // Regions that are gone lose their offset; the others are
                // clamped to their new content.
                state.compositor.sync(&frame.regions);
                state.frame = Some(frame);
                state.repaint = false;
            }
            Err(error) => {
                state.last_error = error.to_string();
                return -4;
            }
        }
    }
    let Some(frame) = state.frame.as_ref() else {
        return -3;
    };
    // In an `openios live` app the window process rasterizes and scrolls: send
    // it the frame as painted (scrolled content in content coordinates) with
    // its regions. Otherwise this process draws and presents the frame.
    if let Some(link) = host.pipe() {
        drop(text);
        let (list, regions) = (frame.list.encode(), encode_regions(&frame.regions));
        refresh_screen_layout(state);
        state.last_error.clear();
        link.send_scroll_frame(list, regions, state.animator.has_work());
        return 0;
    }
    let list = state.compositor.flatten(frame, state.compositor.clock());
    let pixmap = match rasterize(&list, host.scale, text.system()) {
        Ok(pixmap) => pixmap,
        Err(error) => {
            state.last_error = error.to_string();
            return -4;
        }
    };
    drop(text);
    refresh_screen_layout(state);
    state.last_error.clear();
    present(host, pixmap, started);
    0
}

/// Recomputes the screen-space layout after the offsets changed.
fn refresh_screen_layout(state: &mut SceneState) {
    state.layout = state
        .base
        .as_ref()
        .map(|base| state.compositor.screen_layout(base));
}

/// The layout JSON of the last render (`openios preview --dump-layout`), if
/// anything was rendered.
pub(crate) fn dump_json(host: &OiHost) -> Option<String> {
    let state = host.scene.lock().ok()?;
    let layout = state.layout.as_ref()?;
    Some(dump::layout_json(&state.device, layout))
}

/// Applies one scene transaction (bytes in the `OISC` format). The scene
/// changes only if the whole transaction is valid. Returns 0 on success.
///
/// # Safety
/// `host` from `oi_host_create`; `bytes` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_commit(host: *mut OiHost, bytes: *const u8, len: usize) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    if bytes.is_null() {
        return -1;
    }
    // SAFETY: caller guarantees `bytes` points to `len` readable bytes.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    guarded(-9, || commit(host, data))
}

/// Copies the text of the last error. Returns its full length in bytes.
///
/// # Safety
/// `buf` is null or points to `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_last_error(host: *mut OiHost, buf: *mut u8, cap: usize) -> usize {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || match host.scene.lock() {
        // SAFETY: forwarded from the caller.
        Ok(state) => unsafe { copy_out(&state.last_error, buf, cap) },
        Err(_) => 0,
    })
}

/// Lays out the committed scene, paints, rasterizes and presents it like
/// `oi_host_submit`, and keeps the layout for hit tests and dumps. Returns 0.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_render(host: *mut OiHost) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    guarded(-9, || render(host))
}

/// The number of layout diagnostics of the last render.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_diag_count(host: *mut OiHost) -> usize {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || {
        host.scene.lock().map_or(0, |state| state.diagnostics.len())
    })
}

/// Copies diagnostic `index` (one line, `severity[code]: message (line:col)`).
/// Returns its full length in bytes, 0 if there is no such diagnostic.
///
/// # Safety
/// `buf` is null or points to `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_diag(
    host: *mut OiHost,
    index: usize,
    buf: *mut u8,
    cap: usize,
) -> usize {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || match host.scene.lock() {
        Ok(state) => match state.diagnostics.get(index) {
            // SAFETY: forwarded from the caller.
            Some(text) => unsafe { copy_out(text, buf, cap) },
            None => 0,
        },
        Err(_) => 0,
    })
}

/// The id of the innermost button whose frame contains the point (device
/// points, screen space; later views are on top), or 0 if there is none. Uses
/// the layout of the last render, so node id 0 cannot be hit.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_hit_test(host: *mut OiHost, x: f32, y: f32) -> u64 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || match host.scene.lock() {
        Ok(state) => state
            .layout
            .as_ref()
            .and_then(|layout| layout.hit_button(x, y))
            .unwrap_or(0),
        Err(_) => 0,
    })
}

/// Writes the frame of scene node `id` from the last render (x, y, w, h in
/// device points, screen space) to `out`, which points to four floats.
/// Returns 0, or -3 if the node was not placed (it does not exist, or it is an
/// environment modifier, which adds no layout node).
///
/// # Safety
/// `host` from `oi_host_create`; `out` is null or points to four writable floats.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_frame(host: *mut OiHost, id: u64, out: *mut f32) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    if out.is_null() {
        return -1;
    }
    guarded(-9, || match host.scene.lock() {
        Ok(state) => match state.layout.as_ref().and_then(|layout| layout.find(id)) {
            Some(node) => {
                let f = node.frame;
                // SAFETY: `out` is non-null and the caller guarantees four floats.
                unsafe { std::ptr::copy_nonoverlapping([f.x, f.y, f.w, f.h].as_ptr(), out, 4) };
                0
            }
            None => -3,
        },
        Err(_) => -2,
    })
}

/// Delivers input to the compositor. `kind` 1 is a wheel or touchpad scroll
/// at the point `(x, y)` (device points, screen space): `(dx, dy)` is how far
/// the content moves, in points, positive `dy` shows later content. The
/// innermost scroll region under the point that can move takes it; one at its
/// limit passes it on to the one around it; disabled regions do not move.
/// Returns the scene node id of the region that moved, or 0 if none did (then
/// nothing needs to be rendered again). Unknown kinds return 0. The view shows
/// the new offset after the next `oi_scene_render`, which does not lay out
/// again.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_input(
    host: *mut OiHost,
    kind: u32,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
) -> u64 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || {
        let Ok(mut state) = host.scene.lock() else {
            return 0;
        };
        let state = &mut *state;
        let Some(frame) = state.frame.as_ref() else {
            return 0;
        };
        let input = match kind {
            INPUT_WHEEL => Input::Wheel { x, y, dx, dy },
            _ => return 0,
        };
        let moved = state.compositor.input(&frame.regions, input);
        if moved.is_some() {
            refresh_screen_layout(state);
        }
        moved.unwrap_or(0)
    })
}

/// `oi_scene_pointer` result: the app gets the event.
pub const POINTER_PASS: i32 = 0;
/// The gesture became a scroll with this event: cancel it in the app, which
/// does not get the event.
pub const POINTER_CLAIMED: i32 = 1;
/// The compositor keeps the event (a scroll, or a touch that stopped one).
pub const POINTER_SWALLOWED: i32 = 2;

/// Feeds a pointer event to the compositor at time `t_us` (microseconds, on
/// the caller's clock; see `compose`). `phase` is 1 down, 2 up, 3 move, 4
/// cancel (the numbers of `EVENT_*`). Returns 0 if the app should get the
/// event, 1 if this event turned the gesture into a scroll (cancel the press
/// in the app, do not pass the event), 2 if the event is consumed; the view
/// shows the new offset after the next `oi_scene_render`. Negative on error.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_pointer(
    host: *mut OiHost,
    phase: u32,
    x: f32,
    y: f32,
    t_us: u64,
) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    let phase = match phase {
        1 => Phase::Down,
        2 => Phase::Up,
        3 => Phase::Move,
        4 => Phase::Cancel,
        _ => return -1,
    };
    guarded(-9, || {
        let Ok(mut state) = host.scene.lock() else {
            return -2;
        };
        let state = &mut *state;
        state.animator.sync_clock(t_us);
        let Some(frame) = state.frame.as_ref() else {
            return POINTER_PASS;
        };
        let routed = state.compositor.pointer(&frame.regions, phase, x, y, t_us);
        refresh_screen_layout(state);
        match routed {
            Routed::Pass => POINTER_PASS,
            Routed::Claim => POINTER_CLAIMED,
            Routed::Swallow => POINTER_SWALLOWED,
        }
    })
}

/// A wheel turn at `(x, y)` that eases over 120 ms from time `t_us` (see
/// `oi_scene_input` for the immediate one). `pixels` is 1 for a touchpad
/// (`dx`, `dy` in points, applied at once), 0 for wheel notches (eased).
/// Returns the id of the region that will move, or 0.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_wheel(
    host: *mut OiHost,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    pixels: u32,
    t_us: u64,
) -> u64 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || {
        let Ok(mut state) = host.scene.lock() else {
            return 0;
        };
        let state = &mut *state;
        state.animator.sync_clock(t_us);
        let Some(frame) = state.frame.as_ref() else {
            return 0;
        };
        state.compositor.advance(&frame.regions, t_us);
        let moved = if pixels != 0 {
            state.compositor.wheel(&frame.regions, x, y, dx, dy)
        } else {
            state
                .compositor
                .wheel_at(&frame.regions, x, y, (dx, dy), t_us)
        };
        refresh_screen_layout(state);
        moved.unwrap_or(0)
    })
}

/// Moves the scroll motion (a fling, a spring back, an eased wheel step) to
/// time `t_us` (microseconds; the clock never goes back). The result is a
/// pure function of the time, not of how often this is called. Returns 1 while
/// something still moves, 0 when everything rests, negative on error. Render
/// afterwards to see it.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_advance(host: *mut OiHost, t_us: u64) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    guarded(-9, || {
        let Ok(mut state) = host.scene.lock() else {
            return -2;
        };
        let state = &mut *state;
        let Some(frame) = state.frame.as_ref() else {
            return 0;
        };
        let active = state.compositor.advance(&frame.regions, t_us);
        let animating = state.animator.advance(t_us);
        if state.animator.take_dirty() {
            state.repaint = true;
        }
        refresh_screen_layout(state);
        i32::from(active || animating)
    })
}

/// The window process's clock reached `time_us` and the last frame asked for
/// ticks: moves the animations there and sends the picture. Runs on the pipe's
/// reader thread, never calls into Swift: when a commit waits to be rendered
/// (the main thread does that, with its layout callbacks) it only moves time.
pub(crate) fn apply_tick(host: &OiHost, time_us: u64) {
    {
        let Ok(mut state) = host.scene.lock() else {
            return;
        };
        state.animator.advance(time_us);
        if state.animator.take_dirty() {
            state.repaint = true;
        }
        if state.dirty || !state.repaint || state.frame.is_none() {
            return;
        }
    }
    guarded(-9, || render(host));
}

/// Tells the animator whether a window drives time (an `openios live` app) or
/// the caller does (headless).
pub(crate) fn set_live(host: &OiHost, live: bool) {
    if let Ok(mut state) = host.scene.lock() {
        state.animator.set_live(live);
    }
}

/// The window process told the app where a scroll region is. The app only
/// mirrors it, so hit tests, frame queries and the dump see what is on screen;
/// nothing is laid out or sent. A region is found by id, else by `key_hash`
/// (an app that restarted has new ids). Unknown regions are ignored.
pub(crate) fn apply_scroll_report(host: &OiHost, region: u64, key_hash: u64, x: f32, y: f32) {
    let Ok(mut state) = host.scene.lock() else {
        return;
    };
    let state = &mut *state;
    let Some(frame) = state.frame.as_ref() else {
        return;
    };
    let id = frame
        .regions
        .iter()
        .find(|r| r.id == region)
        .or_else(|| {
            frame
                .regions
                .iter()
                .find(|r| key_hash != 0 && r.key_hash == key_hash)
        })
        .map(|r| r.id);
    if let Some(id) = id {
        if state.compositor.scroll_to(&frame.regions, id, x, y).is_ok() {
            refresh_screen_layout(state);
        }
    }
}

/// Sets the scroll offset of scroll view `id` to `(x, y)` points from the top
/// left of its content, clamped to the content of the last render. Meant for
/// code (`scrollTo`), so `.scrollDisabled` does not stop it. Returns 0, or -3
/// if `id` is not a scroll region of the last render.
///
/// # Safety
/// `host` from `oi_host_create`.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_scroll_to(host: *mut OiHost, id: u64, x: f32, y: f32) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    guarded(-9, || {
        let Ok(mut state) = host.scene.lock() else {
            return -2;
        };
        let state = &mut *state;
        let Some(frame) = state.frame.as_ref() else {
            return -3;
        };
        match state.compositor.scroll_to(&frame.regions, id, x, y) {
            Ok(_) => {
                refresh_screen_layout(state);
                0
            }
            Err(_) => -3,
        }
    })
}

/// Writes the scroll offset (x, y in points) of scroll view `id` to `out`,
/// which points to two floats. Returns 0, or -3 if `id` is not a scroll region
/// of the last render.
///
/// # Safety
/// `host` from `oi_host_create`; `out` is null or points to two writable floats.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_scroll_offset(host: *mut OiHost, id: u64, out: *mut f32) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    if out.is_null() {
        return -1;
    }
    guarded(-9, || match host.scene.lock() {
        Ok(state) => {
            let known = state
                .frame
                .as_ref()
                .is_some_and(|frame| frame.regions.iter().any(|r| r.id == id));
            if !known {
                return -3;
            }
            let (x, y) = state.compositor.offset(id);
            // SAFETY: `out` is non-null and the caller guarantees two floats.
            unsafe { std::ptr::copy_nonoverlapping([x, y].as_ptr(), out, 2) };
            0
        }
        Err(_) => -2,
    })
}

/// Copies the layout of the last render as JSON, the same text as
/// `openios preview --dump-layout`. Returns its full length in bytes, 0 if
/// nothing was rendered.
///
/// # Safety
/// `buf` is null or points to `cap` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_dump(host: *mut OiHost, buf: *mut u8, cap: usize) -> usize {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    guarded(0, || match host.scene.lock() {
        Ok(state) => match &state.layout {
            // SAFETY: forwarded from the caller.
            Some(layout) => unsafe {
                copy_out(&dump::layout_json(&state.device, layout), buf, cap)
            },
            None => 0,
        },
        Err(_) => 0,
    })
}

/// Registers the functions that run custom `Layout` containers (see the
/// `layout_abi` module for the contract); null `measure` or `place` removes
/// them. The scene is laid out again at the next `oi_scene_render`. Returns 0.
///
/// # Safety
/// `host` from `oi_host_create`; the functions and `ctx` stay valid until they
/// are replaced or the host is stopped.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_set_layout_callbacks(
    host: *mut OiHost,
    measure: Option<MeasureFn>,
    place: Option<PlaceFn>,
    ctx: *mut std::ffi::c_void,
) -> i32 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return -1;
    };
    guarded(-9, || {
        let Ok(mut state) = host.scene.lock() else {
            return -2;
        };
        state.callbacks = match (measure, place) {
            (Some(measure), Some(place)) => Some(Callbacks {
                measure,
                place,
                ctx,
            }),
            _ => None,
        };
        state.dirty = true;
        0
    })
}

/// Takes the next `GeometryReader` whose proxy changed in the last layout
/// pass (and was not taken yet): returns its scene node id and writes eight
/// floats to `out`: width, height, x and y of the frame in screen space, then
/// the safe area insets top, leading, bottom, trailing. Returns 0 when there
/// is none (the readers are settled). The front-end rebuilds the content of
/// each reader it takes from these values, commits, and renders again; the
/// engine stops reporting after 8 such rounds and says so in the diagnostics.
///
/// # Safety
/// `host` from `oi_host_create`; `out` is null or points to eight writable floats.
#[no_mangle]
pub unsafe extern "C" fn oi_scene_geometry_next(host: *mut OiHost, out: *mut f32) -> u64 {
    // SAFETY: caller guarantees `host` is live.
    let Some(host) = (unsafe { host.as_ref() }) else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    guarded(0, || {
        let Ok(mut state) = host.scene.lock() else {
            return 0;
        };
        if state.pending_geometry.is_empty() {
            return 0;
        }
        let report = state.pending_geometry.remove(0);
        let p = report.proxy;
        let values = [
            p.size.0,
            p.size.1,
            p.origin.0,
            p.origin.1,
            p.safe.top,
            p.safe.leading,
            p.safe.bottom,
            p.safe.trailing,
        ];
        // SAFETY: `out` is non-null and the caller guarantees eight floats.
        unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), out, 8) };
        report.id
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{oi_host_create, oi_host_stop};
    use openios_engine::scene::nested::{Node, NodeKind};
    use openios_engine::scene::{Alignment, Axis, Kind, Op, Span, Transaction};

    fn node(kind: NodeKind) -> Node {
        Node {
            kind,
            span: Span { line: 1, col: 1 },
        }
    }

    fn text(content: &str) -> Node {
        node(NodeKind::Text {
            content: content.into(),
        })
    }

    /// A button above a plain text, in a vertical stack.
    fn screen(label: &str) -> Vec<u8> {
        let button = node(NodeKind::Button {
            label: Box::new(text(label)),
        });
        let stack = node(NodeKind::Stack {
            axis: Axis::Vertical,
            spacing: Some(8.0),
            alignment: Alignment::CENTER,
            children: vec![button, text("below")],
        });
        wire::encode(&stack.to_transaction()).unwrap()
    }

    fn commit_bytes(host: *mut OiHost, bytes: &[u8]) -> i32 {
        // SAFETY: `host` is live and `bytes` is a valid slice.
        unsafe { oi_scene_commit(host, bytes.as_ptr(), bytes.len()) }
    }

    fn read(f: impl Fn(*mut u8, usize) -> usize) -> String {
        let size = f(std::ptr::null_mut(), 0);
        let mut buf = vec![0u8; size];
        assert_eq!(f(buf.as_mut_ptr(), buf.len()), size);
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn commit_render_hit_test_and_dump() {
        let host = oi_host_create(1.0);
        assert_eq!(commit_bytes(host, &screen("Tap me")), 0);
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, 0);
        // SAFETY: `host` is live until `oi_host_stop` below.
        let state = unsafe { &*host };
        let frame = state.shared.frame.lock().unwrap();
        let pixmap = frame.as_ref().unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (393, 852));
        drop(frame);
        let layout = state.scene.lock().unwrap().layout.clone().unwrap();
        let button = layout.children[0].frame;
        let (cx, cy) = (button.x + button.w / 2.0, button.y + button.h / 2.0);
        // SAFETY: `host` is live.
        let hit = unsafe { oi_scene_hit_test(host, cx, cy) };
        assert_eq!(hit, 2, "the button is node 2 in pre-order");
        // The text below the button is not a button, nor is empty space.
        let below = layout.children[1].frame;
        // SAFETY: `host` is live.
        unsafe {
            assert_eq!(oi_scene_hit_test(host, below.x + 1.0, below.y + 1.0), 0);
            assert_eq!(oi_scene_hit_test(host, 1.0, 1.0), 0);
        }
        // SAFETY: `host` is live; the closure passes its own buffer.
        let json = read(|buf, cap| unsafe { oi_scene_dump(host, buf, cap) });
        let info = DeviceInfo {
            scale: 1,
            ..Device::default().info()
        };
        assert_eq!(json, dump::layout_json(&info, &layout));
        assert!(json.contains("\"kind\": \"Button\""));
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_diag_count(host) }, 0);
        // A buffer that is too small gets a cut copy and the full length.
        let mut small = [0u8; 5];
        // SAFETY: `small` is 5 writable bytes.
        let full = unsafe { oi_scene_dump(host, small.as_mut_ptr(), small.len()) };
        assert_eq!(full, json.len());
        assert_eq!(&small, &json.as_bytes()[..5]);
        // SAFETY: `host` came from `oi_host_create`.
        unsafe { oi_host_stop(host) };
    }

    #[test]
    fn invalid_buffers_fail_and_keep_the_previous_scene() {
        let host = oi_host_create(1.0);
        // Nothing committed yet.
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, -3);
        assert_eq!(commit_bytes(host, &screen("One")), 0);
        let good = screen("Two");
        let before = {
            // SAFETY: `host` is live.
            assert_eq!(unsafe { oi_scene_render(host) }, 0);
            // SAFETY: `host` is live.
            read(|buf, cap| unsafe { oi_scene_dump(host, buf, cap) })
        };
        let error = || {
            // SAFETY: `host` is live.
            read(|buf, cap| unsafe { oi_scene_last_error(host, buf, cap) })
        };
        // Garbage, truncated and unknown-version bytes are decode errors.
        assert_eq!(commit_bytes(host, b"junk"), -3);
        assert!(!error().is_empty());
        assert_eq!(commit_bytes(host, &good[..good.len() - 1]), -3);
        let mut bad_version = good.clone();
        bad_version[4] = 9;
        assert_eq!(commit_bytes(host, &bad_version), -3);
        // A valid buffer the scene rejects: creating an id that exists.
        let duplicate = Transaction {
            ops: vec![Op::Create(openios_engine::scene::SceneNode {
                id: 1,
                kind: Kind::Divider,
                children: vec![],
                span: Span { line: 1, col: 1 },
                view_name: None,
            })],
        };
        let bytes = wire::encode(&duplicate).unwrap();
        assert_eq!(commit_bytes(host, &bytes), -4);
        assert!(error().contains("already exists"), "{}", error());
        // Null arguments.
        // SAFETY: null pointers are rejected before use.
        unsafe {
            assert_eq!(oi_scene_commit(host, std::ptr::null(), 0), -1);
            assert_eq!(oi_scene_commit(std::ptr::null_mut(), good.as_ptr(), 1), -1);
            assert_eq!(oi_scene_render(std::ptr::null_mut()), -1);
        }
        // The first scene is still the one that renders.
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, 0);
        // SAFETY: `host` is live.
        let after = read(|buf, cap| unsafe { oi_scene_dump(host, buf, cap) });
        assert_eq!(before, after);
        // SAFETY: `host` came from `oi_host_create`.
        unsafe { oi_host_stop(host) };
    }

    /// A vertical scroll view whose content is a 2000 pt tall button.
    fn scrolling_screen() -> Vec<u8> {
        use openios_engine::scene::nested::Modifier;
        use openios_engine::scene::FrameDim;
        let button = node(NodeKind::Button {
            label: Box::new(text("Row")),
        });
        let tall = node(NodeKind::Modified {
            modifier: Modifier::Frame {
                width: FrameDim::Flexible {
                    min: None,
                    ideal: None,
                    max: Some(f32::INFINITY),
                },
                height: FrameDim::Fixed(2000.0),
                alignment: Alignment::CENTER,
            },
            child: Box::new(button),
        });
        let scroll = node(NodeKind::ScrollView {
            horizontal: false,
            vertical: true,
            indicators: true,
            key_hash: 42,
            content: Box::new(tall),
        });
        wire::encode(&scroll.to_transaction()).unwrap()
    }

    fn offset(host: *mut OiHost, id: u64) -> (i32, [f32; 2]) {
        let mut out = [f32::NAN; 2];
        // SAFETY: `host` is live and `out` is two writable floats.
        let code = unsafe { oi_scene_scroll_offset(host, id, out.as_mut_ptr()) };
        (code, out)
    }

    fn screen_layout(host: *mut OiHost) -> LayoutNode {
        // SAFETY: `host` is live for the duration of the test.
        let state = unsafe { &*host };
        let layout = state.scene.lock().unwrap().layout.clone().unwrap();
        layout
    }

    fn wheel(host: *mut OiHost, x: f32, y: f32, dy: f32) -> u64 {
        // SAFETY: `host` is live.
        unsafe { oi_scene_input(host, INPUT_WHEEL, x, y, 0.0, dy) }
    }

    #[test]
    fn scroll_offsets_move_clamp_and_survive_renders() {
        let host = oi_host_create(1.0);
        assert_eq!(commit_bytes(host, &scrolling_screen()), 0);
        // Nothing is rendered yet, so there is no scroll region to move.
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_scroll_to(host, 1, 0.0, 10.0) }, -3);
        assert_eq!(wheel(host, 100.0, 100.0, 10.0), 0);
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, 0);
        assert_eq!(offset(host, 1), (0, [0.0, 0.0]));
        let viewport = screen_layout(host).frame.h;
        // A node that is not a scroll region is refused, and so is a null host.
        assert_eq!(offset(host, 2).0, -3);
        // SAFETY: `host` is live; null arguments are rejected before use.
        unsafe {
            assert_eq!(oi_scene_scroll_to(host, 2, 0.0, 10.0), -3);
            assert_eq!(oi_scene_scroll_to(std::ptr::null_mut(), 1, 0.0, 10.0), -1);
            assert_eq!(oi_scene_scroll_offset(host, 1, std::ptr::null_mut()), -1);
            assert_eq!(
                oi_scene_input(std::ptr::null_mut(), 1, 0.0, 0.0, 0.0, 1.0),
                0
            );
            // An unknown input kind does nothing.
            assert_eq!(oi_scene_input(host, 99, 100.0, 100.0, 0.0, 10.0), 0);
        }
        // `scroll_to` is absolute and clamped to the content (2000 pt).
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_scroll_to(host, 1, 0.0, 300.0) }, 0);
        assert_eq!(offset(host, 1), (0, [0.0, 300.0]));
        // The content is where the offset puts it, at once ...
        let content = screen_layout(host).children[0].frame;
        assert_eq!(content.y, screen_layout(host).frame.y - 300.0);
        // ... and the offset survives a render, which does not lay out again.
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, 0);
        assert_eq!(offset(host, 1), (0, [0.0, 300.0]));
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_scroll_to(host, 1, 0.0, 100_000.0) }, 0);
        assert_eq!(offset(host, 1), (0, [0.0, 2000.0 - viewport]));
        assert_eq!(wheel(host, 100.0, 100.0, -100_000.0), 1);
        assert_eq!(offset(host, 1), (0, [0.0, 0.0]));
        // The wheel scrolls the view under the point and reports which moved.
        assert_eq!(wheel(host, 100.0, 100.0, 60.0), 1);
        assert_eq!(offset(host, 1), (0, [0.0, 60.0]));
        // Nothing moves sideways; a point outside the view hits nothing.
        // SAFETY: `host` is live.
        unsafe {
            assert_eq!(
                oi_scene_input(host, INPUT_WHEEL, 100.0, 100.0, 60.0, 0.0),
                0
            );
        }
        assert_eq!(wheel(host, -5.0, -5.0, 60.0), 0);
        // A commit keeps the offset of a region that stays.
        assert_eq!(commit_bytes(host, &scrolling_screen_ops()), 0);
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, 0);
        assert_eq!(offset(host, 1), (0, [0.0, 60.0]));
        // SAFETY: `host` came from `oi_host_create`.
        unsafe { oi_host_stop(host) };
    }

    /// A transaction that changes something inside the scroll view (the label
    /// of the button), so the scene is laid out again.
    fn scrolling_screen_ops() -> Vec<u8> {
        let tx = Transaction {
            ops: vec![Op::SetProps {
                id: 4,
                kind: Kind::Text {
                    content: "Changed".into(),
                },
                span: Span { line: 1, col: 1 },
                view_name: None,
            }],
        };
        wire::encode(&tx).unwrap()
    }

    #[test]
    fn layout_diagnostics_are_kept() {
        let host = oi_host_create(1.0);
        // A CJK character has no glyph in the bundled fonts.
        let bytes = wire::encode(&text("\u{6f22}").to_transaction()).unwrap();
        assert_eq!(commit_bytes(host, &bytes), 0);
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_render(host) }, 0);
        // SAFETY: `host` is live.
        assert_eq!(unsafe { oi_scene_diag_count(host) }, 1);
        // SAFETY: `host` is live.
        let line = read(|buf, cap| unsafe { oi_scene_diag(host, 0, buf, cap) });
        assert!(line.starts_with("warning[OI3001]"), "{line}");
        // SAFETY: `host` is live.
        assert_eq!(
            unsafe { oi_scene_diag(host, 5, std::ptr::null_mut(), 0) },
            0
        );
        // SAFETY: `host` came from `oi_host_create`.
        unsafe { oi_host_stop(host) };
    }
}
