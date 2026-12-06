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
//! - routes wheel input ([`Compositor::wheel`]).
//!
//! The module is pure: it knows nothing about the scene, the host or a
//! window, so the same code can run in the app process now and in a window
//! process later. There is no inertia, rubber band or drag-scroll yet.

use std::collections::HashMap;

use crate::display::{DisplayList, Op, Shape};
use crate::layout::{Content, LayoutNode, Rect, ScrollInfo};
use crate::scene::NodeId;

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

/// The scroll offsets of a set of regions, by scene node id.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Compositor {
    offsets: HashMap<NodeId, (f32, f32)>,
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

    /// The offset of region `id`: `(0, 0)` until it was scrolled.
    pub fn offset(&self, id: NodeId) -> (f32, f32) {
        self.offsets.get(&id).copied().unwrap_or((0.0, 0.0))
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

    /// Adopts the regions of a new frame: forgets the offsets of regions that
    /// are gone and clamps the others to their (possibly smaller) content.
    pub fn sync(&mut self, regions: &[ScrollRegion]) {
        let known: HashMap<NodeId, &ScrollRegion> = regions.iter().map(|r| (r.id, r)).collect();
        self.offsets.retain(|id, _| known.contains_key(id));
        let clamped: Vec<(NodeId, (f32, f32))> = regions
            .iter()
            .map(|region| (region.id, self.clamped(region)))
            .collect();
        for (id, offset) in clamped {
            self.set(id, offset);
        }
    }

    /// Sets the offset of region `id` to `(x, y)`, clamped; an axis the region
    /// does not scroll on stays 0. Programmatic, so `.scrollDisabled` does not
    /// stop it. Returns the offset that was set.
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

    /// Scrolls the innermost region under the point (screen points) that can
    /// move by `(dx, dy)`: a region at its limit passes the request to the one
    /// around it (R2). Disabled regions do not move. Returns the region that
    /// moved.
    pub fn wheel(
        &mut self,
        regions: &[ScrollRegion],
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
    ) -> Option<NodeId> {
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
            let (ox, oy) = self.clamped(region);
            shift.insert(region.id, (base.0 - ox, base.1 - oy));
            index.insert(region.id, i);
        }
        // The innermost (last in pre-order) region under the point, then
        // outwards.
        let mut current = (0..regions.len()).rev().find(|&i| hit[i]);
        while let Some(i) = current {
            let region = &regions[i];
            let from = self.clamped(region);
            let to = region.moved(from, dx, dy);
            if !region.disabled && to != from {
                self.set(region.id, to);
                return Some(region.id);
            }
            current = region.parent.and_then(|p| index.get(&p).copied());
        }
        None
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
                        let (ox, oy) = self.clamped(region);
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
                        indicators(region, self.clamped(region), &mut ops);
                    }
                }
                _ => {
                    if let Op::PushTranslate { .. } = op {
                        if let Some(top) = open.last_mut() {
                            top.shifted += 1;
                        }
                    }
                    if let Op::PopTranslate = op {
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
                let (ox, oy) = self.clamped(&region);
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
        let along = INDICATOR_INSET + (track - length) * (at / max);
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
