//! Custom `Layout` containers (P6d, rule R20): the engine owns the pass, the
//! front-end owns the body of the layout.
//!
//! For a `Kind::CustomLayout` node the engine calls back into the front-end
//! twice: `size_that_fits` (the `sizeThatFits` of a SwiftUI `Layout`) and
//! `place_subviews` (`placeSubviews`). While a callback runs, the front-end
//! reaches the pass only through [`LayoutAccess`]: it can measure a subview
//! (any number of times, with any proposal) and record where a subview goes.
//! That is all. The scene is borrowed immutably for the whole pass, so a
//! callback cannot change the tree, and nothing is placed until the callback
//! has returned: the engine places the children afterwards from the
//! recorded positions. Callbacks nest: measuring a subview that is itself a
//! custom layout calls back again.

use super::{Layout, LayoutNode, Proposal, Rect, Size};
use crate::diag;
use crate::scene::{NodeId, SceneNode};
use crate::style::Env;
use crate::EngineError;

/// What a front-end callback may do to the running pass. Valid only while the
/// callback runs.
pub trait LayoutAccess {
    /// The number of subviews of the layout.
    fn child_count(&self) -> usize;

    /// `LayoutSubview.sizeThatFits(proposal)`: the size subview `index` takes
    /// for the proposal. `None` if there is no such subview or measuring
    /// failed.
    fn measure(&mut self, index: usize, proposal: Proposal) -> Option<Size>;

    /// `LayoutSubview.place(at:anchor:proposal:)`: the point `at` (absolute,
    /// the same space as the `bounds` the callback got) is where the unit
    /// point `anchor` (0, 0 = top leading) of subview `index` goes; the
    /// subview is measured with `proposal`. Returns `false` for a bad index.
    /// A subview placed twice keeps the last placement (with a diagnostic).
    fn place(
        &mut self,
        index: usize,
        at: (f32, f32),
        anchor: (f32, f32),
        proposal: Proposal,
    ) -> bool;
}

/// The front-end side of custom layouts. One value serves every custom
/// layout of a scene; `node` says which one is meant. Methods take `&self`
/// because callbacks nest (an implementation keeps its state in cells).
pub trait LayoutCallbacks {
    /// `Layout.sizeThatFits(proposal:subviews:cache:)`. `None` if the
    /// front-end cannot run the layout.
    fn size_that_fits(
        &self,
        node: NodeId,
        proposal: Proposal,
        pass: &mut dyn LayoutAccess,
    ) -> Option<Size>;

    /// `Layout.placeSubviews(in:proposal:subviews:cache:)`; `bounds` is the
    /// frame the layout was given, in absolute coordinates. `false` if the
    /// front-end cannot run the layout.
    fn place_subviews(
        &self,
        node: NodeId,
        bounds: Rect,
        proposal: Proposal,
        pass: &mut dyn LayoutAccess,
    ) -> bool;
}

/// Where a subview was put by `place_subviews`.
#[derive(Clone, Copy)]
struct Placement {
    origin: (f32, f32),
    proposal: Proposal,
}

/// The pass as a callback sees it.
struct Pass<'p, 'a> {
    layout: &'p mut Layout<'a>,
    node: &'a SceneNode,
    env: Env,
    placements: Vec<Option<Placement>>,
    /// A real failure (not a bad index): reported after the callback.
    error: Option<EngineError>,
    placed_twice: bool,
}

impl LayoutAccess for Pass<'_, '_> {
    fn child_count(&self) -> usize {
        self.node.children.len()
    }

    fn measure(&mut self, index: usize, proposal: Proposal) -> Option<Size> {
        let child = *self.node.children.get(index)?;
        match self
            .layout
            .size_that_fits(child, sanitize(proposal), &self.env)
        {
            Ok(size) => Some(size),
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }

    fn place(
        &mut self,
        index: usize,
        at: (f32, f32),
        anchor: (f32, f32),
        proposal: Proposal,
    ) -> bool {
        let Some(&child) = self.node.children.get(index) else {
            return false;
        };
        let proposal = sanitize(proposal);
        let size = match self.layout.size_that_fits(child, proposal, &self.env) {
            Ok(size) => size,
            Err(error) => {
                self.error.get_or_insert(error);
                return false;
            }
        };
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let origin = (
            finite(at.0) - finite(anchor.0) * size.w,
            finite(at.1) - finite(anchor.1) * size.h,
        );
        self.placed_twice |= self.placements[index].is_some();
        self.placements[index] = Some(Placement { origin, proposal });
        true
    }
}

/// A NaN or negative proposal is a bug in the callback: treat it as 0.
fn sanitize(proposal: Proposal) -> Proposal {
    let one = |p: Option<f32>| p.map(|v| if v.is_nan() || v < 0.0 { 0.0 } else { v });
    Proposal {
        w: one(proposal.w),
        h: one(proposal.h),
    }
}

impl<'a> Layout<'a> {
    /// The size of a custom layout, from the front-end's `sizeThatFits`.
    pub(super) fn measure_custom(
        &mut self,
        node: &'a SceneNode,
        name: &str,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, EngineError> {
        let env = env.within(None);
        let answer = match self.callbacks {
            Some(callbacks) => {
                let mut pass = Pass {
                    layout: self,
                    node,
                    env,
                    placements: Vec::new(),
                    error: None,
                    placed_twice: false,
                };
                let answer = callbacks.size_that_fits(node.id, proposal, &mut pass);
                if let Some(error) = pass.error.take() {
                    return Err(error);
                }
                answer
            }
            None => None,
        };
        match answer {
            Some(size)
                if size.w.is_finite() && size.h.is_finite() && size.w >= 0.0 && size.h >= 0.0 =>
            {
                Ok(size)
            }
            Some(size) => {
                self.diags.warning(
                    diag::CUSTOM_LAYOUT,
                    node.span,
                    format!(
                        "custom layout '{name}' returned the size {} x {} (using 0 x 0)",
                        size.w, size.h
                    ),
                );
                Ok(Size { w: 0.0, h: 0.0 })
            }
            None => self.fallback_size(node, proposal, &env),
        }
    }

    /// Without callbacks (or when they fail) the subviews overlap at the top
    /// leading corner, like a `GeometryReader`: the layout is visible, not
    /// dropped, and a diagnostic says it is not the real one.
    fn fallback_size(
        &mut self,
        node: &'a SceneNode,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, EngineError> {
        let mut size = Size { w: 0.0, h: 0.0 };
        for &child in &node.children {
            let child = self.size_that_fits(child, proposal, env)?;
            size.w = size.w.max(child.w);
            size.h = size.h.max(child.h);
        }
        Ok(size)
    }

    /// Runs `placeSubviews` and places the children where it put them.
    pub(super) fn place_custom(
        &mut self,
        node: &'a SceneNode,
        name: &str,
        bounds: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Vec<LayoutNode>, EngineError> {
        let env = env.within(None);
        let count = node.children.len();
        let mut ran = false;
        let mut placements = vec![None; count];
        if let Some(callbacks) = self.callbacks {
            let mut pass = Pass {
                layout: self,
                node,
                env,
                placements: vec![None; count],
                error: None,
                placed_twice: false,
            };
            ran = callbacks.place_subviews(node.id, bounds, proposal, &mut pass);
            let (error, twice) = (pass.error.take(), pass.placed_twice);
            placements = pass.placements;
            if let Some(error) = error {
                return Err(error);
            }
            if twice {
                self.diags.warning(
                    diag::CUSTOM_LAYOUT,
                    node.span,
                    format!("custom layout '{name}' placed a subview more than once (the last placement counts)"),
                );
            }
        }
        if !ran {
            self.diags.warning(
                diag::CUSTOM_LAYOUT,
                node.span,
                format!(
                    "custom layout '{name}' did not run (no layout callbacks); \
                     its subviews are drawn on top of each other at the top leading corner"
                ),
            );
            placements = vec![None; count];
        }
        let mut placed = Vec::with_capacity(count);
        let mut missing = 0;
        for (&child, slot) in node.children.iter().zip(&placements) {
            let (origin, child_proposal) = match slot {
                Some(p) => (p.origin, p.proposal),
                None if ran => {
                    // SwiftUI centers a subview the layout did not place.
                    missing += 1;
                    let ideal = Proposal { w: None, h: None };
                    let size = self.size_that_fits(child, ideal, &env)?;
                    let at = bounds.aligned(size, crate::scene::Alignment::CENTER);
                    (at, ideal)
                }
                None => ((bounds.x, bounds.y), proposal),
            };
            placed.push(self.place(child, origin, child_proposal, &env)?);
        }
        if missing > 0 {
            self.diags.warning(
                diag::CUSTOM_LAYOUT,
                node.span,
                format!(
                    "custom layout '{name}' did not place {missing} subview(s) (they are centered)"
                ),
            );
        }
        Ok(placed)
    }
}
