//! `ScrollView` (memo R16): sizing and placing the content.
//!
//! Layout never sees a scroll offset. The content is placed at the leading
//! edge of the viewport (in content coordinates, the frames of everything
//! inside are where the content sits at offset 0); the offset is state of the
//! compositor (`compose`), which moves the content when it paints and when it
//! answers hit tests and frame queries.

use super::{Content, Layout, LayoutNode, Proposal, Rect, Size};
use crate::scene::{NodeId, SceneNode};
use crate::style::Env;
use crate::EngineError;

/// What layout knows about one scroll view. Lengths in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollInfo {
    pub horizontal: bool,
    pub vertical: bool,
    /// The visible rectangle: the frame of the node.
    pub viewport: Rect,
    /// The size of the content.
    pub content: (f32, f32),
    /// The largest offset on each axis; 0 where nothing can scroll.
    pub max_offset: (f32, f32),
    /// An indicator is drawn while there is something to scroll to.
    pub indicators: bool,
    /// `.scrollDisabled(true)`: the offset stays where it is.
    pub disabled: bool,
    /// Hash of the view's identity path, from the front-end.
    pub key_hash: u64,
}

/// The arguments of a `Kind::Scroll` node.
#[derive(Debug, Clone, Copy)]
pub(super) struct ScrollArgs {
    pub axes: (bool, bool),
    pub indicators: bool,
    pub key_hash: u64,
}

impl LayoutNode {
    /// The scroll information, if this is a scroll view.
    pub fn scroll_info(&self) -> Option<&ScrollInfo> {
        match &self.content {
            Content::Scroll(info) => Some(info),
            _ => None,
        }
    }

    /// The scroll information of the scroll view with scene id `id`.
    pub fn find_scroll(&self, id: NodeId) -> Option<&ScrollInfo> {
        self.find(id)?.scroll_info()
    }
}

impl Layout<'_> {
    /// The proposal for the content: ideal on the scroll axes, the parent's
    /// on the others.
    fn scroll_content_proposal(horizontal: bool, vertical: bool, proposal: Proposal) -> Proposal {
        Proposal {
            w: if horizontal { None } else { proposal.w },
            h: if vertical { None } else { proposal.h },
        }
    }

    /// A scroll view takes the proposal on both axes, and the size of its
    /// content where there is none.
    pub(super) fn measure_scroll(
        &mut self,
        node: &SceneNode,
        axes: (bool, bool),
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, EngineError> {
        let child = self.child(node, 0)?;
        let inner = Self::scroll_content_proposal(axes.0, axes.1, proposal);
        let content = self.size_that_fits(child, inner, &env.within(None))?;
        Ok(Size {
            w: proposal.w.unwrap_or(content.w),
            h: proposal.h.unwrap_or(content.h),
        })
    }

    /// Places the content at the leading edge. A content smaller than the
    /// viewport sits there on a scroll axis and is centered across it.
    pub(super) fn place_scroll(
        &mut self,
        node: &SceneNode,
        args: ScrollArgs,
        bounds: Rect,
        frame: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<(Vec<LayoutNode>, Content), EngineError> {
        let ScrollArgs {
            axes,
            indicators,
            key_hash,
        } = args;
        let child = self.child(node, 0)?;
        let inner = Self::scroll_content_proposal(axes.0, axes.1, proposal);
        let env_in = env.within(None);
        let content = self.size_that_fits(child, inner, &env_in)?;
        let max = (
            if axes.0 {
                (content.w - bounds.w).max(0.0)
            } else {
                0.0
            },
            if axes.1 {
                (content.h - bounds.h).max(0.0)
            } else {
                0.0
            },
        );
        let across = |room: f32| (room.max(0.0)) / 2.0;
        let origin = (
            if axes.0 {
                bounds.x
            } else {
                bounds.x + across(bounds.w - content.w)
            },
            if axes.1 {
                bounds.y
            } else {
                bounds.y + across(bounds.h - content.h)
            },
        );
        let placed = self.place(child, origin, inner, &env_in)?;
        let info = ScrollInfo {
            horizontal: axes.0,
            vertical: axes.1,
            viewport: frame,
            content: (content.w, content.h),
            max_offset: max,
            indicators: indicators && env.scroll_indicators,
            disabled: env.scroll_disabled,
            key_hash,
        };
        Ok((vec![placed], Content::Scroll(info)))
    }
}
