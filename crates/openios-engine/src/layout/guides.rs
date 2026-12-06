//! Alignment guides and baselines (docs/design/layout-algorithm.md R16 to R20).
//!
//! An alignment is a pair of keys, one per axis: the factors 0, 0.5 and 1
//! (leading/top, center, trailing/bottom) or the baseline keys
//! [`FIRST_BASELINE`] and [`LAST_BASELINE`] on the vertical axis. A view has a
//! value for every key (its guide, from its top-left corner). A container
//! lines its children up by their guide values; it only takes this route when
//! a baseline or an `.alignmentGuide` is involved, so plain alignments keep
//! the exact arithmetic of `Rect::aligned`.

use super::stack::Stack;
use super::{deflate, fixed_proposal, frame_proposal, Layout, Proposal, Rect, Size};
use crate::scene::{Alignment, Axis, Kind, Modifier, NodeId, SceneNode, FIRST_BASELINE};
use crate::style::Env;
use crate::EngineError;

/// The guide of a view without explicit guides: the factor of its size; the
/// bottom edge for a baseline key (views other than text have no baseline).
fn default_guide(size: Size, axis: Axis, key: f32) -> f32 {
    match axis {
        Axis::Horizontal => key.max(0.0) * size.w,
        Axis::Vertical if key < 0.0 => size.h,
        Axis::Vertical => key * size.h,
    }
}

/// The alignment factor to use where baselines are not supported.
pub(super) fn plain(key: f32) -> f32 {
    if key < 0.0 {
        0.5
    } else {
        key
    }
}

/// Children placed along one axis of a `ZStack`.
pub(super) struct Arranged {
    pub size: Size,
    /// Per child, its offset from the top-left corner of the stack.
    pub offsets: Vec<(f32, f32)>,
    /// The guide values the children are lined up on, per axis.
    pub lines: (f32, f32),
}

impl Layout<'_> {
    /// Whether any view at or below `id` overrides the guide (`axis`, `key`).
    fn overrides(&self, id: NodeId, axis: Axis, key: f32) -> bool {
        let Some(node) = self.scene.node(id) else {
            return false;
        };
        let own = matches!(
            &node.kind,
            Kind::Modified(Modifier::AlignmentGuide { axis: a, key: k, .. }) if *a == axis && *k == key
        );
        own || node.children.iter().any(|&c| self.overrides(c, axis, key))
    }

    /// True when aligning `children` on (`axis`, `key`) needs guide values.
    pub(super) fn needs_guides(&self, children: &[NodeId], axis: Axis, key: f32) -> bool {
        key < 0.0 || children.iter().any(|&c| self.overrides(c, axis, key))
    }

    /// The value of guide (`axis`, `key`) of view `id`, measured with `proposal`.
    pub(super) fn guide(
        &mut self,
        id: NodeId,
        proposal: Proposal,
        env: &Env,
        axis: Axis,
        key: f32,
    ) -> Result<f32, EngineError> {
        let node = self.node(id)?;
        let size = self.size_that_fits(id, proposal, env)?;
        Ok(match &node.kind {
            Kind::Text { content } if axis == Axis::Vertical && key < 0.0 => {
                let block = self.text_block(content, proposal, env)?;
                if key == FIRST_BASELINE {
                    block.first_baseline()
                } else {
                    block.last_baseline()
                }
            }
            Kind::Button => {
                let label = self.child(node, 0)?;
                self.guide(label, proposal, &env.button_label(), axis, key)?
            }
            Kind::Stack { .. } => self.stack_guide(node, proposal, env, axis, key)?,
            Kind::ZStack { alignment } => {
                let arranged = self.arrange_zstack(node, *alignment, proposal, env)?;
                self.zstack_guide(node, &arranged, *alignment, proposal, env, axis, key)?
            }
            Kind::ViewThatFits {
                horizontal,
                vertical,
            } => match self.pick_fitting(node, (*horizontal, *vertical), proposal, env)? {
                Some(chosen) => self.guide(chosen, proposal, env, axis, key)?,
                None => default_guide(size, axis, key),
            },
            Kind::Modified(modifier) => {
                let child = self.child(node, 0)?;
                match modifier {
                    Modifier::AlignmentGuide {
                        axis: a,
                        key: k,
                        offset,
                        width,
                        height,
                    } if *a == axis && *k == key => offset + width * size.w + height * size.h,
                    Modifier::Padding(insets) => {
                        let inset = match axis {
                            Axis::Horizontal => insets.leading,
                            Axis::Vertical => insets.top,
                        };
                        let inner = deflate(proposal, *insets);
                        self.guide(child, inner, env, axis, key)? + inset
                    }
                    Modifier::Frame {
                        width,
                        height,
                        alignment,
                    } => {
                        let inner = frame_proposal(*width, *height, proposal);
                        let child_size = self.size_that_fits(child, inner, env)?;
                        let bounds = Rect {
                            x: 0.0,
                            y: 0.0,
                            w: size.w,
                            h: size.h,
                        };
                        let at = self.frame_child_origin(
                            child, bounds, child_size, inner, env, *alignment,
                        )?;
                        let shift = if axis == Axis::Horizontal { at.0 } else { at.1 };
                        self.guide(child, inner, env, axis, key)? + shift
                    }
                    Modifier::FixedSize {
                        horizontal,
                        vertical,
                    } => {
                        let inner = fixed_proposal(proposal, *horizontal, *vertical);
                        self.guide(child, inner, env, axis, key)?
                    }
                    Modifier::Environment(value) => {
                        self.guide(child, proposal, &env.with(*value), axis, key)?
                    }
                    _ => self.guide(child, proposal, env, axis, key)?,
                }
            }
            _ => default_guide(size, axis, key),
        })
    }

    /// Where a frame puts its child: aligned by guides when the child
    /// overrides one, else by the plain factors (baselines count as center).
    pub(super) fn frame_child_origin(
        &mut self,
        child: NodeId,
        bounds: Rect,
        size: Size,
        proposal: Proposal,
        env: &Env,
        alignment: Alignment,
    ) -> Result<(f32, f32), EngineError> {
        let (kx, ky) = (plain(alignment.x), plain(alignment.y));
        let mut origin = bounds.aligned(size, Alignment { x: kx, y: ky });
        if self.overrides(child, Axis::Horizontal, kx) {
            let guide = self.guide(child, proposal, env, Axis::Horizontal, kx)?;
            origin.0 = bounds.x + kx * bounds.w - guide;
        }
        if self.overrides(child, Axis::Vertical, ky) {
            let guide = self.guide(child, proposal, env, Axis::Vertical, ky)?;
            origin.1 = bounds.y + ky * bounds.h - guide;
        }
        Ok(origin)
    }

    /// Where a background or overlay goes: its guide on a line with the
    /// primary view's. `None` when plain factors give the same answer.
    pub(super) fn decoration_origin(
        &mut self,
        view: NodeId,
        primary: (NodeId, Proposal),
        alignment: Alignment,
        bounds: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Option<(f32, f32)>, EngineError> {
        let inner = env.within(None);
        let both = [view, primary.0];
        let axes = [
            (Axis::Horizontal, alignment.x),
            (Axis::Vertical, alignment.y),
        ];
        if !axes.iter().any(|&(a, k)| self.needs_guides(&both, a, k)) {
            return Ok(None);
        }
        let size = self.size_that_fits(view, proposal, &inner)?;
        let mut origin = bounds.aligned(
            size,
            Alignment {
                x: plain(alignment.x),
                y: plain(alignment.y),
            },
        );
        for (axis, key) in axes {
            if !self.needs_guides(&both, axis, key) {
                continue;
            }
            let on_primary = self.guide(primary.0, primary.1, env, axis, key)?;
            let on_view = self.guide(view, proposal, &inner, axis, key)?;
            let start = if axis == Axis::Horizontal {
                &mut origin.0
            } else {
                &mut origin.1
            };
            *start = if axis == Axis::Horizontal {
                bounds.x
            } else {
                bounds.y
            } + on_primary
                - on_view;
        }
        Ok(Some(origin))
    }

    /// Lines the children of a `ZStack` up on its alignment.
    pub(super) fn arrange_zstack(
        &mut self,
        node: &SceneNode,
        alignment: Alignment,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Arranged, EngineError> {
        let env = env.within(None);
        let mut sizes = Vec::with_capacity(node.children.len());
        for &child in &node.children {
            sizes.push(self.size_that_fits(child, proposal, &env)?);
        }
        let mut lines = (0.0, 0.0);
        let mut guides = Vec::with_capacity(sizes.len());
        for (axis, key) in [
            (Axis::Horizontal, alignment.x),
            (Axis::Vertical, alignment.y),
        ] {
            let mut values = Vec::with_capacity(sizes.len());
            for (&child, &size) in node.children.iter().zip(&sizes) {
                let value = if self.needs_guides(&[child], axis, key) {
                    self.guide(child, proposal, &env, axis, key)?
                } else {
                    default_guide(size, axis, key)
                };
                values.push(value);
            }
            let line = values.iter().copied().fold(0.0, f32::max);
            if axis == Axis::Horizontal {
                lines.0 = line;
            } else {
                lines.1 = line;
            }
            guides.push(values);
        }
        let mut size = Size { w: 0.0, h: 0.0 };
        let mut offsets = Vec::with_capacity(sizes.len());
        for (i, s) in sizes.iter().enumerate() {
            let offset = (lines.0 - guides[0][i], lines.1 - guides[1][i]);
            size.w = size.w.max(offset.0 + s.w);
            size.h = size.h.max(offset.1 + s.h);
            offsets.push(offset);
        }
        Ok(Arranged {
            size,
            offsets,
            lines,
        })
    }

    /// Whether a `ZStack` needs the guide route on either axis.
    pub(super) fn zstack_needs_guides(&self, node: &SceneNode, alignment: Alignment) -> bool {
        self.needs_guides(&node.children, Axis::Horizontal, alignment.x)
            || self.needs_guides(&node.children, Axis::Vertical, alignment.y)
    }

    #[allow(clippy::too_many_arguments)]
    fn zstack_guide(
        &mut self,
        node: &SceneNode,
        arranged: &Arranged,
        alignment: Alignment,
        proposal: Proposal,
        env: &Env,
        axis: Axis,
        key: f32,
    ) -> Result<f32, EngineError> {
        let own = if axis == Axis::Horizontal {
            alignment.x
        } else {
            alignment.y
        };
        if key == own && self.zstack_needs_guides(node, alignment) {
            return Ok(if axis == Axis::Horizontal {
                arranged.lines.0
            } else {
                arranged.lines.1
            });
        }
        if key >= 0.0 {
            return Ok(default_guide(arranged.size, axis, key));
        }
        // A baseline the stack is not aligned on: the first child's (first) or
        // the last child's (last), shifted to the stack's coordinates.
        let env = env.within(None);
        let pick = if key == FIRST_BASELINE {
            node.children.first().zip(arranged.offsets.first())
        } else {
            node.children.last().zip(arranged.offsets.last())
        };
        match pick {
            Some((&child, offset)) => Ok(self.guide(child, proposal, &env, axis, key)? + offset.1),
            None => Ok(arranged.size.h),
        }
    }

    /// The guide of a `VStack` or `HStack` for its parent.
    fn stack_guide(
        &mut self,
        node: &SceneNode,
        proposal: Proposal,
        env: &Env,
        axis: Axis,
        key: f32,
    ) -> Result<f32, EngineError> {
        let Kind::Stack {
            axis: along,
            spacing,
            alignment,
        } = &node.kind
        else {
            return Ok(0.0);
        };
        let stack = Stack {
            axis: *along,
            spacing: *spacing,
            alignment: *alignment,
            children: &node.children,
        };
        let allocation = self.allocate(stack, proposal, env)?;
        let size = allocation.size;
        let cross = if *along == Axis::Horizontal {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let own = if cross == Axis::Vertical {
            alignment.y
        } else {
            alignment.x
        };
        if axis == cross && key == own {
            if let Some(line) = allocation.line() {
                return Ok(line);
            }
            return Ok(default_guide(size, axis, key));
        }
        if key >= 0.0 {
            return Ok(default_guide(size, axis, key));
        }
        // A baseline: that of the first or last child, in the stack's coordinates.
        let env = env.within(Some(*along));
        let (index, child) = if key == FIRST_BASELINE {
            (0, node.children.first())
        } else {
            (node.children.len().saturating_sub(1), node.children.last())
        };
        let Some(&child) = child else {
            return Ok(size.h);
        };
        let (child_proposal, child_size) = allocation.item(index);
        let guide = self.guide(child, child_proposal, &env, Axis::Vertical, key)?;
        let shift = if *along == Axis::Vertical {
            allocation.along_offset(index)
        } else {
            allocation.cross_offset(index, size, child_size, own)
        };
        Ok(guide + shift)
    }

    /// Whether a stack with these children has to align by guide values.
    pub(super) fn stack_needs_guides(&self, stack: &Stack) -> bool {
        let (cross, key) = if stack.axis == Axis::Horizontal {
            (Axis::Vertical, stack.alignment.y)
        } else {
            (Axis::Horizontal, stack.alignment.x)
        };
        self.needs_guides(stack.children, cross, key)
    }
}
