//! The compositor: scroll offsets and everything that depends on them
//! (docs/design/animation-and-scroll.md, R2, R4, R5).
//!
//! A frame is what paint produced: a display list whose scrolled content is
//! drawn in content coordinates between `PushScroll{region}` and `PopScroll`,
//! and one [`ScrollRegion`] per region. The scroll offset of a region is NOT
//! part of the scene and NOT part of the layout: it is state of a
//! [`Compositor`], which
//!
//! - clamps it to `[0, max(0, content - viewport)]` on every axis,
//! - [`flatten`](Compositor::flatten)s a frame into a plain display list (a
//!   clip to the viewport and a translation by the offset replace each
//!   region's push and pop, and indicators are drawn on top),
//! - turns the layout into a screen layout ([`Compositor::screen_layout`]) in
//!   which every frame has the offsets applied, for hit tests, frame queries
//!   and the dump,
//! - routes wheel input ([`Compositor::wheel`], immediate, and
//!   [`Compositor::wheel_at`], eased over 120 ms),
//! - routes the pointer ([`Compositor::pointer`]): a drag that passes 10 pt
//!   along a scrollable axis becomes a scroll, tracked 1:1 with a rubber band
//!   past the ends; letting go flings with deceleration and springs back from
//!   an overscroll,
//! - moves with time ([`Compositor::advance`]).
//!
//! The module is pure: it knows nothing about the scene, the host or a
//! window, so the same code runs in the window process of `openios live` (the
//! app sends the frame with its regions, see [`wire`]) and in-process in a
//! headless host. Time is an explicit `t_us` the caller supplies (R1); the
//! motion itself is closed-form (see [`motion`]), so the offset at a time does
//! not depend on how often the compositor was ticked.

use std::collections::{HashMap, VecDeque};

use crate::display::{DisplayList, Op, Shape};
use crate::layout::{Content, LayoutNode, Rect, ScrollInfo};
use crate::scene::NodeId;

pub mod motion;
pub mod wire;

use motion::{AxisMotion, AxisSpec, DRAG_SLOP, FLING_WINDOW_US};

#[cfg(test)]
mod inertia_tests;
#[cfg(test)]
mod tests;

/// Points scrolled by one notch of a line-based mouse wheel.
pub const WHEEL_NOTCH_POINTS: f32 = 60.0;

/// One scroll view of a layout. Lengths in points; `viewport` is in the
/// coordinates of the region's parent (the screen for an outermost region, the
/// content of the enclosing region for a nested one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollRegion {
    /// The scene node id of the scroll view.
    pub id: NodeId,
    /// Hash of the view's identity path, supplied by the front-end.
    pub key_hash: u64,
    /// The enclosing region, if any.
    pub parent: Option<NodeId>,
    pub viewport: Rect,
    /// The size of the content.
    pub content: (f32, f32),
    /// The largest offset on each axis; 0 where nothing can scroll.
    pub max_offset: (f32, f32),
    pub horizontal: bool,
    pub vertical: bool,
    /// Draw an indicator while there is something to scroll to.
    pub indicators: bool,
    /// `.scrollDisabled(true)`: input does not move the region.
    pub disabled: bool,
}

impl ScrollRegion {
    fn from_info(id: NodeId, parent: Option<NodeId>, info: &ScrollInfo) -> Self {
        Self {
            id,
            key_hash: info.key_hash,
            parent,
            viewport: info.viewport,
            content: info.content,
            max_offset: info.max_offset,
            horizontal: info.horizontal,
            vertical: info.vertical,
            indicators: info.indicators,
            disabled: info.disabled,
        }
    }

    /// `from` moved by `(dx, dy)`, clamped; an axis the region does not scroll
    /// on stays at 0.
    fn moved(&self, from: (f32, f32), dx: f32, dy: f32) -> (f32, f32) {
        let step = |on: bool, value: f32, by: f32, max: f32| {
            if !on {
                0.0
            } else if by.is_finite() {
                (value + by).clamp(0.0, max)
            } else {
                value.clamp(0.0, max)
            }
        };
        (
            step(self.horizontal, from.0, dx, self.max_offset.0),
            step(self.vertical, from.1, dy, self.max_offset.1),
        )
    }
}

/// Every scroll region of `layout`, outermost first (pre-order).
pub fn regions(layout: &LayoutNode) -> Vec<ScrollRegion> {
    fn walk(node: &LayoutNode, parent: Option<NodeId>, out: &mut Vec<ScrollRegion>) {
        let mut parent = parent;
        if let Content::Scroll(info) = &node.content {
            out.push(ScrollRegion::from_info(node.node, parent, info));
            parent = Some(node.node);
        }
        for child in &node.children {
            walk(child, parent, out);
        }
    }
    let mut out = Vec::new();
    walk(layout, None, &mut out);
    out
}

/// What paint produces: a display list that may contain scroll regions, and
/// the regions it refers to.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub list: DisplayList,
    pub regions: Vec<ScrollRegion>,
}

/// Why a scroll request was not applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ScrollError {
    #[error("the node is not a scroll region of the last frame")]
    UnknownRegion,
    #[error("scrolling is disabled for the region")]
    Disabled,
}

/// Input the compositor handles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    /// A wheel or touchpad scroll at a point (screen points): how far the
    /// content should move, positive `dy` shows later content (scrolls down).
    Wheel { x: f32, y: f32, dx: f32, dy: f32 },
}

/// The phase of a pointer event the compositor looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    /// The pointer was taken away (the window lost it).
    Cancel,
}

/// What to do with a pointer event after the compositor saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Routed {
    /// Not a scroll: give it to the app.
    Pass,
    /// This move turned the gesture into a scroll: the app that got the `Down`
    /// must be told the gesture is cancelled; the event itself is not passed.
    Claim,
    /// The compositor keeps it (a scroll in progress, or the touch that
    /// stopped a moving region).
    Swallow,
}

/// What a region reports to the app: its offset, clamped to its content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollReport {
    pub region: NodeId,
    pub key_hash: u64,
    pub offset: (f32, f32),
}

/// The gesture in progress.
#[derive(Debug, Clone, Default, PartialEq)]
enum Gesture {
    #[default]
    None,
    /// A press the app got; it may still become a scroll.
    Pending {
        x: f32,
        y: f32,
    },
    /// A press the app keeps (it moved past the slop without a scroll to
    /// claim it).
    App,
    /// A press that stopped a moving region: no tap, no scroll.
    Stopped,
    Drag(Drag),
}

#[derive(Debug, Clone, PartialEq)]
struct Drag {
    region: NodeId,
    /// The pointer and the (clamped) offset when the scroll was claimed.
    from: (f32, f32),
    base: (f32, f32),
    /// Pointer positions with their time, newest last.
    samples: VecDeque<(u64, f32, f32)>,
}

/// The scroll offsets of a set of regions, by scene node id, and the motion
/// that changes them with time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Compositor {
    /// What is shown now. Inside the content unless the region is moving
    /// (an overscroll shows past the end).
    offsets: HashMap<NodeId, (f32, f32)>,
    /// Regions that move, with what each axis does.
    motion: HashMap<NodeId, [AxisMotion; 2]>,
    gesture: Gesture,
    /// The newest time seen (R1): motion starts and is evaluated against it.
    clock_us: u64,
    /// Device pixels per point; 0 counts as 1.
    scale: f32,
    /// The offsets the app was told about.
    reported: HashMap<NodeId, (f32, f32)>,
    /// `key_hash` of the regions of the last frame.
    keys: HashMap<NodeId, u64>,
}

/// Width of a scroll indicator and its distance from the viewport edge.
const INDICATOR_WIDTH: f32 = 3.0;
const INDICATOR_INSET: f32 = 2.0;
/// The indicator never gets shorter than this.
const INDICATOR_MIN_LENGTH: f32 = 20.0;
/// Translucent dark gray, readable on light and dark content.
const INDICATOR_RGBA: [u8; 4] = [60, 60, 67, 170];

impl Compositor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Device pixels per point: an offset that comes to rest is snapped to one.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
    }

    /// The newest time the compositor was given (microseconds).
    pub fn clock(&self) -> u64 {
        self.clock_us
    }

    /// The offset of region `id` as shown: `(0, 0)` until it was scrolled.
    pub fn offset(&self, id: NodeId) -> (f32, f32) {
        self.offsets.get(&id).copied().unwrap_or((0.0, 0.0))
    }

    /// True while anything moves with time: a drag, a fling, a spring, a wheel
    /// step. The window keeps calling [`advance`](Self::advance) until it is
    /// false.
    pub fn is_active(&self) -> bool {
        !self.motion.is_empty()
    }

    fn set(&mut self, id: NodeId, offset: (f32, f32)) {
        if offset == (0.0, 0.0) {
            self.offsets.remove(&id);
        } else {
            self.offsets.insert(id, offset);
        }
    }

    /// The offset of `region`, clamped to its content.
    fn clamped(&self, region: &ScrollRegion) -> (f32, f32) {
        let (x, y) = self.offset(region.id);
        (
            x.clamp(0.0, region.max_offset.0),
            y.clamp(0.0, region.max_offset.1),
        )
    }

    /// The offset of `region` on screen: outside the content only while the
    /// region moves (a rubber band).
    fn shown(&self, region: &ScrollRegion) -> (f32, f32) {
        if self.motion.contains_key(&region.id) {
            self.offset(region.id)
        } else {
            self.clamped(region)
        }
    }

    fn spec(&self, region: &ScrollRegion, axis: usize) -> AxisSpec {
        let (max, dim) = if axis == 0 {
            (region.max_offset.0, region.viewport.w)
        } else {
            (region.max_offset.1, region.viewport.h)
        };
        AxisSpec {
            max,
            dim,
            scale: if self.scale > 0.0 { self.scale } else { 1.0 },
        }
    }

    /// Adopts the regions of a new frame: forgets the offsets of regions that
    /// are gone and clamps the others to their (possibly smaller) content. A
    /// region that is new but has the `key_hash` of one that is gone (the app
    /// restarted: its node ids changed) inherits that offset.
    pub fn sync(&mut self, regions: &[ScrollRegion]) {
        let known: HashMap<NodeId, &ScrollRegion> = regions.iter().map(|r| (r.id, r)).collect();
        let mut gone: Vec<(NodeId, u64, (f32, f32))> = self
            .keys
            .iter()
            .filter(|(id, _)| !known.contains_key(id))
            .map(|(id, key)| (*id, *key, self.offset(*id)))
            .collect();
        gone.sort_by_key(|g| g.0);
        self.offsets.retain(|id, _| known.contains_key(id));
        self.motion.retain(|id, _| known.contains_key(id));
        self.reported.retain(|id, _| known.contains_key(id));
        for region in regions {
            if !self.keys.contains_key(&region.id) && region.key_hash != 0 {
                if let Some(at) = gone.iter().position(|g| g.1 == region.key_hash) {
                    let (_, _, offset) = gone.remove(at);
                    self.set(region.id, offset);
                }
            }
        }
        self.keys = regions.iter().map(|r| (r.id, r.key_hash)).collect();
        let clamped: Vec<(NodeId, (f32, f32))> = regions
            .iter()
            .filter(|region| !self.motion.contains_key(&region.id))
            .map(|region| (region.id, self.clamped(region)))
            .collect();
        for (id, offset) in clamped {
            self.set(id, offset);
        }
        if let Gesture::Drag(drag) = &self.gesture {
            if !known.contains_key(&drag.region) {
                self.gesture = Gesture::None;
            }
        }
    }

    /// Sets the offset of region `id` to `(x, y)`, clamped; an axis the region
    /// does not scroll on stays 0. Programmatic, so `.scrollDisabled` does not
    /// stop it. Any motion of the region ends. Returns the offset that was set.
    pub fn scroll_to(
        &mut self,
        regions: &[ScrollRegion],
        id: NodeId,
        x: f32,
        y: f32,
    ) -> Result<(f32, f32), ScrollError> {
        let region = regions
            .iter()
            .find(|r| r.id == id)
            .ok_or(ScrollError::UnknownRegion)?;
        let (x, y) = (
            if x.is_finite() { x } else { 0.0 },
            if y.is_finite() { y } else { 0.0 },
        );
        let offset = region.moved((0.0, 0.0), x, y);
        self.motion.remove(&id);
        self.set(id, offset);
        Ok(offset)
    }

    /// Applies input; returns the region that moved, or `None` if nothing did
    /// (then nothing needs to be flattened again).
    pub fn input(&mut self, regions: &[ScrollRegion], input: Input) -> Option<NodeId> {
        match input {
            Input::Wheel { x, y, dx, dy } => self.wheel(regions, x, y, dx, dy),
        }
    }

    /// The regions under the point (screen points) that the point is inside
    /// of, innermost first, as indexes into `regions`. A region counts only if
    /// every region around it is hit too.
    fn hit_chain(&self, regions: &[ScrollRegion], x: f32, y: f32) -> Vec<usize> {
        // Where each region sits on screen now, and whether the point is
        // inside it and all regions around it.
        let mut shift: HashMap<NodeId, (f32, f32)> = HashMap::new();
        let mut hit: Vec<bool> = Vec::with_capacity(regions.len());
        let mut index: HashMap<NodeId, usize> = HashMap::new();
        for (i, region) in regions.iter().enumerate() {
            let base = region
                .parent
                .and_then(|p| shift.get(&p).copied())
                .unwrap_or((0.0, 0.0));
            let v = region.viewport;
            let inside = x >= v.x + base.0
                && x < v.x + v.w + base.0
                && y >= v.y + base.1
                && y < v.y + v.h + base.1;
            let parent_hit = region
                .parent
                .and_then(|p| index.get(&p))
                .is_none_or(|&p| hit[p]);
            hit.push(inside && parent_hit);
            let (ox, oy) = self.shown(region);
            shift.insert(region.id, (base.0 - ox, base.1 - oy));
            index.insert(region.id, i);
        }
        // The innermost (last in pre-order) region under the point, then
        // outwards.
        let mut chain = Vec::new();
        let mut current = (0..regions.len()).rev().find(|&i| hit[i]);
        while let Some(i) = current {
            chain.push(i);
            current = regions[i].parent.and_then(|p| index.get(&p).copied());
        }
        chain
    }

    /// Scrolls the innermost region under the point (screen points) that can
    /// move by `(dx, dy)`: a region at its limit passes the request to the one
    /// around it (R2). Disabled regions do not move. The offset changes at
    /// once (see [`wheel_at`](Self::wheel_at) for the eased wheel). Returns the
    /// region that moved.
    pub fn wheel(
        &mut self,
        regions: &[ScrollRegion],
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    ) -> Option<NodeId> {
        for i in self.hit_chain(regions, x, y) {
            let region = &regions[i];
            let from = self.clamped(region);
            let to = region.moved(from, dx, dy);
            if !region.disabled && to != from {
                self.motion.remove(&region.id);
                self.set(region.id, to);
                return Some(region.id);
            }
        }
        None
    }

    /// Like [`wheel`](Self::wheel), but the offset eases to its target over
    /// 120 ms from time `t_us`, and steps that come while it is still moving
    /// add up (R2). Returns the region that will move.
    pub fn wheel_at(
        &mut self,
        regions: &[ScrollRegion],
        x: f32,
        y: f32,
        (dx, dy): (f32, f32),
        t_us: u64,
    ) -> Option<NodeId> {
        self.advance(regions, t_us);
        let t = self.clock_us;
        for i in self.hit_chain(regions, x, y) {
            let region = &regions[i];
            if region.disabled {
                continue;
            }
            let shown = self.shown(region);
            let motion = self.motion.get(&region.id).copied();
            let mut next = motion.unwrap_or([AxisMotion::Rest; 2]);
            let mut changed = false;
            for (axis, (on, by, max, now)) in [
                (region.horizontal, dx, region.max_offset.0, shown.0),
                (region.vertical, dy, region.max_offset.1, shown.1),
            ]
            .into_iter()
            .enumerate()
            {
                if !on || !by.is_finite() || by == 0.0 {
                    continue;
                }
                // Steps add up on where the last one is going.
                let base = match next[axis] {
                    AxisMotion::Ease { to, .. } => to.clamp(0.0, max),
                    _ => now.clamp(0.0, max),
                };
                let to = (base + by).clamp(0.0, max);
                if to != base {
                    next[axis] = AxisMotion::Ease {
                        t0: t,
                        from: now,
                        to,
                    };
                    changed = true;
                }
            }
            if changed {
                self.motion.insert(region.id, next);
                self.advance(regions, t);
                return Some(region.id);
            }
        }
        None
    }

    /// Moves every moving region to time `t_us`. Returns whether anything
    /// still moves (then the caller ticks again). A time before the newest one
    /// seen counts as the newest.
    pub fn advance(&mut self, regions: &[ScrollRegion], t_us: u64) -> bool {
        self.clock_us = self.clock_us.max(t_us);
        let t = self.clock_us;
        let ids: Vec<NodeId> = self.motion.keys().copied().collect();
        for id in ids {
            let Some(region) = regions.iter().find(|r| r.id == id) else {
                self.motion.remove(&id);
                continue;
            };
            let mut axes = self
                .motion
                .get(&id)
                .copied()
                .unwrap_or([AxisMotion::Rest; 2]);
            let mut offset = self.offset(id);
            for (axis, slot) in axes.iter_mut().enumerate() {
                if slot.is_rest() {
                    continue;
                }
                let (value, next) = motion::axis_at(*slot, t, self.spec(region, axis));
                *slot = next;
                if axis == 0 {
                    offset.0 = value;
                } else {
                    offset.1 = value;
                }
            }
            self.set(id, offset);
            if axes.iter().all(AxisMotion::is_rest) {
                self.motion.remove(&id);
            } else {
                self.motion.insert(id, axes);
            }
        }
        self.is_active()
    }

    /// Feeds one pointer event (screen points, time on the caller's clock).
    /// The answer says whether the app sees it (R2): a press that stops a
    /// moving region is swallowed together with its release; a drag past the
    /// slop along an axis a region under the press scrolls on is claimed and
    /// tracked; everything else passes.
    pub fn pointer(
        &mut self,
        regions: &[ScrollRegion],
        phase: Phase,
        x: f32,
        y: f32,
        t_us: u64,
    ) -> Routed {
        self.advance(regions, t_us);
        let t = self.clock_us;
        let (x, y) = (
            if x.is_finite() { x } else { 0.0 },
            if y.is_finite() { y } else { 0.0 },
        );
        match phase {
            Phase::Down => self.press(regions, x, y, t),
            Phase::Move => match std::mem::take(&mut self.gesture) {
                Gesture::Pending { x: x0, y: y0 } => self.slop(regions, (x0, y0), (x, y), t),
                Gesture::Drag(mut drag) => {
                    self.track(regions, &mut drag, x, y, t);
                    self.gesture = Gesture::Drag(drag);
                    Routed::Swallow
                }
                Gesture::Stopped => {
                    self.gesture = Gesture::Stopped;
                    Routed::Swallow
                }
                other => {
                    self.gesture = other;
                    Routed::Pass
                }
            },
            Phase::Up | Phase::Cancel => match std::mem::take(&mut self.gesture) {
                Gesture::Drag(mut drag) => {
                    if phase == Phase::Up {
                        drag.samples.push_back((t, x, y));
                    } else {
                        drag.samples.clear();
                    }
                    self.let_go(regions, drag, t);
                    Routed::Swallow
                }
                Gesture::Stopped => Routed::Swallow,
                _ => Routed::Pass,
            },
        }
    }

    /// A press: a region under it that moves is stopped (and the press eaten),
    /// else it goes to the app and may become a scroll.
    fn press(&mut self, regions: &[ScrollRegion], x: f32, y: f32, t: u64) -> Routed {
        let mut stopped = false;
        for i in self.hit_chain(regions, x, y) {
            let region = &regions[i];
            let Some(mut axes) = self.motion.get(&region.id).copied() else {
                continue;
            };
            stopped = true;
            let shown = self.shown(region);
            for (axis, slot) in axes.iter_mut().enumerate() {
                let (now, max) = if axis == 0 {
                    (shown.0, region.max_offset.0)
                } else {
                    (shown.1, region.max_offset.1)
                };
                *slot = if now < 0.0 || now > max {
                    // Held past an end: it keeps springing back from here.
                    let bound = if now < 0.0 {
                        motion::Bound::Start
                    } else {
                        motion::Bound::End
                    };
                    AxisMotion::Spring {
                        t0: t,
                        bound,
                        u0: now - if now < 0.0 { 0.0 } else { max },
                        v0: 0.0,
                    }
                } else {
                    AxisMotion::Rest
                };
            }
            if axes.iter().all(AxisMotion::is_rest) {
                self.motion.remove(&region.id);
            } else {
                self.motion.insert(region.id, axes);
            }
        }
        if stopped {
            self.gesture = Gesture::Stopped;
            Routed::Swallow
        } else {
            self.gesture = Gesture::Pending { x, y };
            Routed::Pass
        }
    }

    /// A move of a press the app has: once it is past the slop, the innermost
    /// region under the press that scrolls along the dominant axis takes it.
    fn slop(
        &mut self,
        regions: &[ScrollRegion],
        down: (f32, f32),
        now: (f32, f32),
        t: u64,
    ) -> Routed {
        let (dx, dy) = (now.0 - down.0, now.1 - down.1);
        if dx.hypot(dy) < DRAG_SLOP {
            self.gesture = Gesture::Pending {
                x: down.0,
                y: down.1,
            };
            return Routed::Pass;
        }
        let horizontal = dx.abs() > dy.abs();
        let claimer = self
            .hit_chain(regions, down.0, down.1)
            .into_iter()
            .find(|&i| {
                let r = &regions[i];
                !r.disabled
                    && if horizontal {
                        r.horizontal && r.max_offset.0 > 0.0
                    } else {
                        r.vertical && r.max_offset.1 > 0.0
                    }
            });
        let Some(i) = claimer else {
            self.gesture = Gesture::App;
            return Routed::Pass;
        };
        let region = &regions[i];
        let base = self.clamped(region);
        self.motion.remove(&region.id);
        let mut axes = [AxisMotion::Rest; 2];
        if region.horizontal && region.max_offset.0 > 0.0 {
            axes[0] = AxisMotion::Drag { raw: base.0 };
        }
        if region.vertical && region.max_offset.1 > 0.0 {
            axes[1] = AxisMotion::Drag { raw: base.1 };
        }
        self.motion.insert(region.id, axes);
        let mut drag = Drag {
            region: region.id,
            from: now,
            base,
            samples: VecDeque::from([(t, now.0, now.1)]),
        };
        self.track(regions, &mut drag, now.0, now.1, t);
        self.gesture = Gesture::Drag(drag);
        Routed::Claim
    }

    /// The content follows the pointer 1:1; past an end it follows with a
    /// rubber band.
    fn track(&mut self, regions: &[ScrollRegion], drag: &mut Drag, x: f32, y: f32, t: u64) {
        drag.samples.push_back((t, x, y));
        // Older samples than twice the fling window are of no use.
        while drag
            .samples
            .front()
            .is_some_and(|s| t.saturating_sub(s.0) > 2 * FLING_WINDOW_US)
        {
            drag.samples.pop_front();
        }
        let Some(region) = regions.iter().find(|r| r.id == drag.region) else {
            return;
        };
        let mut axes = self
            .motion
            .get(&region.id)
            .copied()
            .unwrap_or([AxisMotion::Rest; 2]);
        let mut offset = self.offset(region.id);
        let wanted = (
            drag.base.0 - (x - drag.from.0),
            drag.base.1 - (y - drag.from.1),
        );
        for (axis, slot) in axes.iter_mut().enumerate() {
            if let AxisMotion::Drag { .. } = slot {
                let raw = if axis == 0 { wanted.0 } else { wanted.1 };
                *slot = AxisMotion::Drag { raw };
                let value = self.spec(region, axis).dragged(raw);
                if axis == 0 {
                    offset.0 = value;
                } else {
                    offset.1 = value;
                }
            }
        }
        self.motion.insert(region.id, axes);
        self.set(region.id, offset);
    }

    /// The pointer let go: fling with the speed of the last 100 ms, or spring
    /// back from an overscroll.
    fn let_go(&mut self, regions: &[ScrollRegion], drag: Drag, t: u64) {
        let Some(region) = regions.iter().find(|r| r.id == drag.region) else {
            return;
        };
        let newest = drag.samples.back().copied();
        let oldest = drag
            .samples
            .iter()
            .find(|s| s.0 + FLING_WINDOW_US >= t)
            .copied();
        // Pointer speed in pt/ms; the content moves the other way.
        let speed = match (oldest, newest) {
            (Some(a), Some(b)) if b.0 > a.0 && t.saturating_sub(b.0) <= FLING_WINDOW_US => {
                let ms = (b.0 - a.0) as f64 / 1000.0;
                (-f64::from(b.1 - a.1) / ms, -f64::from(b.2 - a.2) / ms)
            }
            _ => (0.0, 0.0),
        };
        let mut axes = self
            .motion
            .get(&region.id)
            .copied()
            .unwrap_or([AxisMotion::Rest; 2]);
        let shown = self.offset(region.id);
        for (axis, slot) in axes.iter_mut().enumerate() {
            if let AxisMotion::Drag { raw } = *slot {
                let (now, v) = if axis == 0 {
                    (shown.0, speed.0)
                } else {
                    (shown.1, speed.1)
                };
                *slot = motion::release(raw, now, v, t, self.spec(region, axis));
            }
        }
        // Slow or still: the offset comes to rest where it is (a pixel).
        let mut offset = shown;
        for (axis, slot) in axes.iter().enumerate() {
            if slot.is_rest() {
                let spec = self.spec(region, axis);
                let v = if axis == 0 { offset.0 } else { offset.1 };
                let snapped = (v * spec.scale).round() / spec.scale;
                let snapped = snapped.clamp(0.0, spec.max.max(0.0));
                if axis == 0 {
                    offset.0 = snapped;
                } else {
                    offset.1 = snapped;
                }
            }
        }
        self.set(region.id, offset);
        if axes.iter().all(AxisMotion::is_rest) {
            self.motion.remove(&region.id);
        } else {
            self.motion.insert(region.id, axes);
        }
    }

    /// The offsets the app has not been told about, clamped to the content.
    /// A region that still moves is left out unless `force` (the app is about
    /// to get a pointer event and must hit-test what is on screen); settled
    /// regions are always reported (R2).
    pub fn take_reports(&mut self, regions: &[ScrollRegion], force: bool) -> Vec<ScrollReport> {
        let mut out = Vec::new();
        for region in regions {
            if !force && self.motion.contains_key(&region.id) {
                continue;
            }
            let offset = self.clamped_shown(region);
            let last = self.reported.get(&region.id).copied().unwrap_or((0.0, 0.0));
            if offset != last {
                self.reported.insert(region.id, offset);
                out.push(ScrollReport {
                    region: region.id,
                    key_hash: region.key_hash,
                    offset,
                });
            }
        }
        out
    }

    fn clamped_shown(&self, region: &ScrollRegion) -> (f32, f32) {
        let (x, y) = self.shown(region);
        (
            x.clamp(0.0, region.max_offset.0),
            y.clamp(0.0, region.max_offset.1),
        )
    }

    /// Forgets what the app was told: a new app starts with every region at
    /// offset 0, so the next [`take_reports`](Self::take_reports) lists all
    /// that are not.
    pub fn forget_reports(&mut self) {
        self.reported.clear();
    }

    /// Replaces every region of `frame` by a clip to its viewport and a
    /// translation by its offset, draws the indicators, and drops what a
    /// region's viewport cannot show. `t_us` is the time (R1); nothing moves
    /// with time yet.
    pub fn flatten(&self, frame: &Frame, t_us: u64) -> DisplayList {
        let _ = t_us;
        let by_id: HashMap<NodeId, &ScrollRegion> =
            frame.regions.iter().map(|r| (r.id, r)).collect();
        let mut ops = Vec::with_capacity(frame.list.ops.len() + 4);
        // Open groups: the region (if it is known) and what is visible of its
        // content, while content coordinates are still the ones of its start.
        struct Open<'a> {
            region: Option<&'a ScrollRegion>,
            visible: Option<[f32; 4]>,
            /// Pushes of translations or nested regions since it started: the
            /// coordinates are no longer the region's.
            shifted: u32,
        }
        let mut open: Vec<Open> = Vec::new();
        for op in &frame.list.ops {
            match op {
                Op::PushScroll { region } => {
                    let known = by_id.get(region).copied();
                    if let Some(top) = open.last_mut() {
                        top.shifted += 1;
                    }
                    let mut visible = None;
                    if let Some(region) = known {
                        let (ox, oy) = self.shown(region);
                        let v = region.viewport;
                        ops.push(Op::PushClip {
                            rect: [v.x, v.y, v.w, v.h],
                            shape: Shape::Rectangle,
                        });
                        ops.push(Op::PushTranslate { dx: -ox, dy: -oy });
                        visible = Some([v.x + ox, v.y + oy, v.w, v.h]);
                    }
                    open.push(Open {
                        region: known,
                        visible,
                        shifted: 0,
                    });
                }
                Op::PopScroll => {
                    let Some(group) = open.pop() else {
                        continue;
                    };
                    if let Some(top) = open.last_mut() {
                        top.shifted = top.shifted.saturating_sub(1);
                    }
                    if let Some(region) = group.region {
                        ops.push(Op::PopTranslate);
                        ops.push(Op::PopClip);
                        indicators(region, self.shown(region), &mut ops);
                    }
                }
                _ => {
                    if let Op::PushTranslate { .. } | Op::PushTransform { .. } = op {
                        if let Some(top) = open.last_mut() {
                            top.shifted += 1;
                        }
                    }
                    if let Op::PopTranslate | Op::PopTransform = op {
                        if let Some(top) = open.last_mut() {
                            top.shifted = top.shifted.saturating_sub(1);
                        }
                    }
                    let culled = open
                        .last()
                        .filter(|top| top.shifted == 0)
                        .and_then(|top| top.visible)
                        .is_some_and(|visible| misses(op, visible));
                    if !culled {
                        ops.push(op.clone());
                    }
                }
            }
        }
        DisplayList {
            width: frame.list.width,
            height: frame.list.height,
            background: frame.list.background,
            ops,
        }
    }

    /// The layout with the offsets applied: every frame is where it appears on
    /// screen (and the viewport of every scroll view moves with the regions
    /// around it). Hit tests, frame queries and the dump use this.
    pub fn screen_layout(&self, layout: &LayoutNode) -> LayoutNode {
        self.shifted(layout, (0.0, 0.0))
    }

    fn shifted(&self, node: &LayoutNode, by: (f32, f32)) -> LayoutNode {
        let mut out = node.clone();
        out.frame.x += by.0;
        out.frame.y += by.1;
        let mut inner = by;
        match &mut out.content {
            Content::Fill { paint, .. } => {
                paint.x += by.0;
                paint.y += by.1;
            }
            Content::Scroll(info) => {
                info.viewport.x += by.0;
                info.viewport.y += by.1;
                let region = ScrollRegion::from_info(node.node, None, info);
                let (ox, oy) = self.shown(&region);
                inner = (by.0 - ox, by.1 - oy);
            }
            _ => {}
        }
        out.children = node
            .children
            .iter()
            .map(|child| self.shifted(child, inner))
            .collect();
        out
    }
}

/// Whether `op` draws nothing inside `visible` ([x, y, w, h]). Only ops whose
/// extent is known are tested; text is dropped only when it starts below or
/// right of the visible area.
fn misses(op: &Op, visible: [f32; 4]) -> bool {
    let outside = |r: &[f32; 4]| {
        r[0] >= visible[0] + visible[2]
            || r[0] + r[2] <= visible[0]
            || r[1] >= visible[1] + visible[3]
            || r[1] + r[3] <= visible[1]
    };
    match op {
        Op::FillRRect { rect, .. }
        | Op::FillShape { rect, .. }
        | Op::DashedBorder { rect, .. }
        | Op::StrokeRRect { rect, .. } => outside(rect),
        Op::FillPath { path, .. } => {
            let b = path.bounds();
            outside(&[b.left(), b.top(), b.width(), b.height()])
        }
        Op::Text { origin, .. } => {
            origin.0 >= visible[0] + visible[2] || origin.1 >= visible[1] + visible[3]
        }
        _ => false,
    }
}

/// The thin bar at the trailing and bottom edge of a region, in the
/// coordinates of its viewport. It marks where the viewport sits in the
/// content, and only exists while there is something to scroll to (never on a
/// `.scrollDisabled` region).
fn indicators(region: &ScrollRegion, offset: (f32, f32), ops: &mut Vec<Op>) {
    if !region.indicators || region.disabled {
        return;
    }
    let v = region.viewport;
    let bar = |ops: &mut Vec<Op>, vertical: bool| {
        let (view, content, at, max) = if vertical {
            (v.h, region.content.1, offset.1, region.max_offset.1)
        } else {
            (v.w, region.content.0, offset.0, region.max_offset.0)
        };
        if max <= 0.0 || content <= 0.0 {
            return;
        }
        let track = (view - 2.0 * INDICATOR_INSET).max(0.0);
        let length = (track * view / content).clamp(INDICATOR_MIN_LENGTH.min(track), track);
        let along = INDICATOR_INSET + (track - length) * (at / max).clamp(0.0, 1.0);
        let rect = if vertical {
            [
                v.x + v.w - INDICATOR_WIDTH - INDICATOR_INSET,
                v.y + along,
                INDICATOR_WIDTH,
                length,
            ]
        } else {
            [
                v.x + along,
                v.y + v.h - INDICATOR_WIDTH - INDICATOR_INSET,
                length,
                INDICATOR_WIDTH,
            ]
        };
        ops.push(Op::FillRRect {
            rect,
            radius: INDICATOR_WIDTH / 2.0,
            rgba: INDICATOR_RGBA,
        });
    };
    if region.vertical {
        bar(ops, true);
    }
    if region.horizontal {
        bar(ops, false);
    }
}
