//! The scene protocol: a front-end sends scene transactions as bytes and the
//! host lays out, paints and presents the scene (see `openios_engine::wire`).
//!
//! Return codes: 0 is success; -1 a null or invalid argument; -2 a lock was
//! poisoned; -3 the bytes are not a valid transaction, or there is nothing to
//! render; -4 the scene rejected the transaction, or layout or rasterizing
//! failed; -9 an internal panic was caught. `oi_scene_last_error` says why.
//!
//! Functions that copy text return its full length in bytes and copy at most
//! `cap` bytes (cut at a character boundary); call with `cap` 0 to get the
//! size first. Nothing allocated here is handed to the caller.

use std::panic::AssertUnwindSafe;
use std::time::Instant;

use openios_engine::diag::Diagnostics;
use openios_engine::display::{paint, rasterize};
use openios_engine::layout::layout_root;
use openios_engine::scene::Scene;
use openios_engine::{dump, wire, Device, DeviceInfo, LayoutNode};

use crate::{present, OiHost};

/// The scene and what the last render produced.
pub struct SceneState {
    scene: Scene,
    device: DeviceInfo,
    /// The layout of the last render; the scene was frozen while it ran.
    layout: Option<LayoutNode>,
    diagnostics: Vec<String>,
    last_error: String,
}

impl SceneState {
    pub fn new(scale: f32) -> Self {
        let mut device = Device::default().info();
        device.scale = (scale.round() as u32).clamp(1, 3);
        Self {
            scene: Scene::new(),
            device,
            layout: None,
            diagnostics: Vec::new(),
            last_error: String::new(),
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
    let mut diags = Diagnostics::new("scene");
    // In an `openios live` app the window process rasterizes: send it the
    // display list. Otherwise this process draws and presents the frame.
    let link = host.pipe();
    let result =
        layout_root(&state.scene, &state.device, text.system(), &mut diags).and_then(|layout| {
            let list = paint(&layout, &state.device, text.system())?;
            let frame = if link.is_some() {
                Frame::List(list.encode())
            } else {
                Frame::Pixels(rasterize(&list, host.scale, text.system())?)
            };
            Ok((layout, frame))
        });
    drop(text);
    match result {
        Ok((layout, frame)) => {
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
            state.layout = Some(layout);
            state.last_error.clear();
            match (frame, link) {
                (Frame::List(bytes), Some(link)) => {
                    link.send_frame(bytes);
                }
                (Frame::Pixels(pixmap), _) => present(host, pixmap, started),
                (Frame::List(_), None) => {}
            }
            0
        }
        Err(error) => {
            state.last_error = error.to_string();
            -4
        }
    }
}

/// What a render produced.
enum Frame {
    Pixels(tiny_skia::Pixmap),
    List(Vec<u8>),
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
