//! Callbacks into the front-end during layout (P6d): custom `Layout`
//! containers, and the `GeometryReader` round queue.
//!
//! A front-end registers one pair of functions with
//! `oi_scene_set_layout_callbacks`. When the engine lays out a custom layout
//! node it calls them with the node id, inside `oi_scene_render` (so inside
//! the host's scene lock, on the calling thread). While a callback runs the
//! front-end may call exactly three functions, `oi_layout_child_count`,
//! `oi_layout_measure` and `oi_layout_place`; they do not take the host or
//! any lock, they act on the pass that is running on this thread. Any other
//! `oi_*` call from inside a callback would wait for the lock the pass holds
//! and must not be made. The scene cannot change during the pass: nothing
//! the callbacks can reach writes to it.
//!
//! The pass is found through a thread-local pointer that is set for the
//! duration of one callback and restored afterwards, so callbacks nest
//! (a callback measures a subview that is itself a custom layout).

use std::cell::Cell;
use std::ffi::c_void;

use openios_engine::layout::{LayoutAccess, LayoutCallbacks, Proposal, Rect, Size};
use openios_engine::scene::NodeId;

/// Flag bit in a proposal: the width is unspecified (`nil`).
pub const FLAG_WIDTH_UNSPECIFIED: u32 = 1;
/// Flag bit in a proposal: the height is unspecified (`nil`).
pub const FLAG_HEIGHT_UNSPECIFIED: u32 = 2;

/// `Layout.sizeThatFits`: writes width and height to `out` (two floats) and
/// returns 0, or returns non-zero if the node has no layout.
pub type MeasureFn = unsafe extern "C" fn(
    ctx: *mut c_void,
    node: u64,
    flags: u32,
    width: f32,
    height: f32,
    out: *mut f32,
) -> i32;

/// `Layout.placeSubviews`: the bounds are absolute; the proposal is the one
/// the layout was given. Returns 0, or non-zero if the node has no layout.
pub type PlaceFn = unsafe extern "C" fn(
    ctx: *mut c_void,
    node: u64,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    flags: u32,
    proposal_width: f32,
    proposal_height: f32,
) -> i32;

/// The registered pair.
#[derive(Clone, Copy)]
pub struct Callbacks {
    pub measure: MeasureFn,
    pub place: PlaceFn,
    pub ctx: *mut c_void,
}

// SAFETY: the pointer is the front-end's own context; it is only passed back
// to the front-end's functions, on the thread that renders.
unsafe impl Send for Callbacks {}

thread_local! {
    /// The pass of the callback that is running on this thread: a pointer to a
    /// `&mut dyn LayoutAccess`, or null.
    static PASS: Cell<*mut ()> = const { Cell::new(std::ptr::null_mut()) };
}

/// Makes `pass` the current pass while `f` runs.
fn with_pass<R>(pass: &mut dyn LayoutAccess, f: impl FnOnce() -> R) -> R {
    struct Restore(*mut ());
    impl Drop for Restore {
        fn drop(&mut self) {
            PASS.with(|cell| cell.set(self.0));
        }
    }
    let mut slot: &mut dyn LayoutAccess = pass;
    let pointer = (&mut slot as *mut &mut dyn LayoutAccess).cast::<()>();
    let _restore = Restore(PASS.with(|cell| cell.replace(pointer)));
    f()
}

/// Runs `f` on the current pass; `None` outside a callback.
fn access<R>(f: impl FnOnce(&mut dyn LayoutAccess) -> R) -> Option<R> {
    let pointer = PASS.with(Cell::get);
    if pointer.is_null() {
        return None;
    }
    // SAFETY: `with_pass` set the pointer to a live `&mut dyn LayoutAccess`
    // and keeps it set only while the callback it wraps runs. The engine does
    // not use that reference while the callback runs, and a nested callback
    // restores this pointer before it returns.
    let pass = unsafe { &mut *pointer.cast::<&mut dyn LayoutAccess>() };
    Some(f(&mut **pass))
}

fn encode(proposal: Proposal) -> (u32, f32, f32) {
    let mut flags = 0;
    if proposal.w.is_none() {
        flags |= FLAG_WIDTH_UNSPECIFIED;
    }
    if proposal.h.is_none() {
        flags |= FLAG_HEIGHT_UNSPECIFIED;
    }
    (flags, proposal.w.unwrap_or(0.0), proposal.h.unwrap_or(0.0))
}

fn decode(flags: u32, w: f32, h: f32) -> Proposal {
    Proposal {
        w: (flags & FLAG_WIDTH_UNSPECIFIED == 0).then_some(w),
        h: (flags & FLAG_HEIGHT_UNSPECIFIED == 0).then_some(h),
    }
}

impl LayoutCallbacks for Callbacks {
    fn size_that_fits(
        &self,
        node: NodeId,
        proposal: Proposal,
        pass: &mut dyn LayoutAccess,
    ) -> Option<Size> {
        let (flags, w, h) = encode(proposal);
        let mut out = [0.0_f32; 2];
        // SAFETY: the front-end registered `measure` for this context; `out`
        // has room for two floats.
        let status = with_pass(pass, || unsafe {
            (self.measure)(self.ctx, node, flags, w, h, out.as_mut_ptr())
        });
        (status == 0).then_some(Size {
            w: out[0],
            h: out[1],
        })
    }

    fn place_subviews(
        &self,
        node: NodeId,
        bounds: Rect,
        proposal: Proposal,
        pass: &mut dyn LayoutAccess,
    ) -> bool {
        let (flags, pw, ph) = encode(proposal);
        // SAFETY: as in `size_that_fits`.
        let status = with_pass(pass, || unsafe {
            (self.place)(
                self.ctx, node, bounds.x, bounds.y, bounds.w, bounds.h, flags, pw, ph,
            )
        });
        status == 0
    }
}

/// The number of subviews of the layout whose callback is running; 0 outside
/// a callback.
#[no_mangle]
pub extern "C" fn oi_layout_child_count() -> usize {
    std::panic::catch_unwind(|| access(|pass| pass.child_count()).unwrap_or(0)).unwrap_or(0)
}

/// `LayoutSubview.sizeThatFits`: the size subview `index` takes for the
/// proposal (`flags` bit 0: width unspecified, bit 1: height unspecified;
/// widths may be infinite), written to `out` (two floats). Returns 0, -1 for a
/// bad index or argument, -3 outside a callback.
///
/// # Safety
/// `out` is null or points to two writable floats.
#[no_mangle]
pub unsafe extern "C" fn oi_layout_measure(
    index: usize,
    flags: u32,
    width: f32,
    height: f32,
    out: *mut f32,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    std::panic::catch_unwind(|| {
        let proposal = decode(flags, width, height);
        match access(|pass| pass.measure(index, proposal)) {
            None => -3,
            Some(None) => -1,
            Some(Some(size)) => {
                // SAFETY: `out` is non-null and the caller guarantees two floats.
                unsafe { std::ptr::copy_nonoverlapping([size.w, size.h].as_ptr(), out, 2) };
                0
            }
        }
    })
    .unwrap_or(-9)
}

/// `LayoutSubview.place(at:anchor:proposal:)`: puts the unit point `(ax, ay)`
/// of subview `index` at `(x, y)` (absolute points, the space of the bounds the
/// callback got), measured with the proposal. Returns 0, -1 for a bad index,
/// -3 outside a callback.
#[allow(clippy::too_many_arguments)]
#[no_mangle]
pub extern "C" fn oi_layout_place(
    index: usize,
    x: f32,
    y: f32,
    ax: f32,
    ay: f32,
    flags: u32,
    width: f32,
    height: f32,
) -> i32 {
    std::panic::catch_unwind(|| {
        let proposal = decode(flags, width, height);
        match access(|pass| pass.place(index, (x, y), (ax, ay), proposal)) {
            None => -3,
            Some(false) => -1,
            Some(true) => 0,
        }
    })
    .unwrap_or(-9)
}
