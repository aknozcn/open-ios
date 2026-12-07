//! `VStack` and `HStack` allocation (memo R3 and R4).

use super::{Layout, LayoutNode, Proposal, Rect, Size};
use crate::scene::{Alignment, Axis, Kind, Modifier, NodeId};
use crate::style::Env;
use crate::EngineError;

const DEFAULT_SPACING: f32 = 8.0;

impl Axis {
    /// Orders a (width, height) pair as (along the axis, across it), and back.
    fn order<T>(self, a: T, b: T) -> (T, T) {
        match self {
            Axis::Horizontal => (a, b),
            Axis::Vertical => (b, a),
        }
    }

    fn proposal(self, along: Option<f32>, across: Option<f32>) -> Proposal {
        let (w, h) = self.order(along, across);
        Proposal { w, h }
    }
}

/// The arguments of one stack.
#[derive(Clone, Copy)]
pub struct Stack<'a> {
    pub axis: Axis,
    pub spacing: Option<f32>,
    pub alignment: Alignment,
    pub children: &'a [NodeId],
}

/// The result of dividing a stack's proposal among its children.
pub struct Allocation {
    pub size: Size,
    axis: Axis,
    /// Per child, the proposal it was last measured with and the result.
    items: Vec<(Proposal, Size)>,
    /// Space before each child; zero for the first.
    gaps: Vec<f32>,
    /// With guide alignment: each child's offset across the stack, and the
    /// guide value the children are lined up on.
    aligned: Option<(Vec<f32>, f32)>,
}

impl Allocation {
    /// The proposal and size of child `index`.
    pub(super) fn item(&self, index: usize) -> (Proposal, Size) {
        self.items[index]
    }

    /// The guide value the children were lined up on, with guide alignment.
    pub(super) fn line(&self) -> Option<f32> {
        self.aligned.as_ref().map(|(_, line)| *line)
    }

    /// Where child `index` starts along the stack.
    pub(super) fn along_offset(&self, index: usize) -> f32 {
        let mut offset = 0.0;
        for i in 0..=index {
            offset += self.gaps[i];
            if i < index {
                offset += self.axis.order(self.items[i].1.w, self.items[i].1.h).0;
            }
        }
        offset
    }

    /// Where child `index` starts across the stack, for the alignment `key`.
    pub(super) fn cross_offset(&self, index: usize, stack: Size, child: Size, key: f32) -> f32 {
        if let Some((offsets, _)) = &self.aligned {
            return offsets[index];
        }
        let (_, room) = self.axis.order(stack.w, stack.h);
        let (_, used) = self.axis.order(child.w, child.h);
        (room - used) * super::guides::plain(key)
    }
}

impl Layout<'_> {
    /// A `Spacer`, possibly wrapped in modifiers that do not add to its size.
    fn spacer_like(&self, id: NodeId) -> bool {
        self.wraps(id, |kind| matches!(kind, Kind::Spacer { .. }))
    }

    /// A `Text`, possibly wrapped in modifiers that do not add to its size.
    fn text_like(&self, id: NodeId) -> bool {
        self.wraps(id, |kind| matches!(kind, Kind::Text { .. }))
    }

    /// True if `id` is a view of the kind `leaf` accepts, possibly wrapped in
    /// modifiers that do not add to its size.
    fn wraps(&self, id: NodeId, leaf: fn(&Kind) -> bool) -> bool {
        let Some(node) = self.scene.node(id) else {
            return false;
        };
        match &node.kind {
            kind if leaf(kind) => true,
            Kind::Modified(
                Modifier::Frame { .. }
                | Modifier::Clip(_)
                | Modifier::Opacity(_)
                | Modifier::Offset { .. }
                | Modifier::ScaleEffect { .. }
                | Modifier::RotationEffect { .. }
                | Modifier::Transition { .. }
                | Modifier::Environment(_)
                | Modifier::LayoutPriority(_)
                | Modifier::AlignmentGuide { .. },
            ) => node.children.first().is_some_and(|&c| self.wraps(c, leaf)),
            _ => false,
        }
    }

    /// The layout priority of a child: the outermost `.layoutPriority` among
    /// the modifiers that wrap it (SwiftUI passes it up through modifiers).
    fn priority(&self, id: NodeId) -> f32 {
        let mut current = id;
        while let Some(node) = self.scene.node(current) {
            match &node.kind {
                Kind::Modified(Modifier::LayoutPriority(value)) => return *value,
                Kind::Modified(_) => match node.children.first() {
                    Some(&child) => current = child,
                    None => break,
                },
                _ => break,
            }
        }
        0.0
    }

    fn gaps(&self, axis: Axis, spacing: Option<f32>, children: &[NodeId]) -> Vec<f32> {
        let mut gaps = vec![0.0; children.len()];
        for (gap, pair) in gaps.iter_mut().skip(1).zip(children.windows(2)) {
            *gap = spacing.unwrap_or_else(|| {
                // Lines of text stack without a gap (iPhone16,1, iOS 27.2.1).
                let lines = axis == Axis::Vertical && pair.iter().all(|&c| self.text_like(c));
                if lines || pair.iter().any(|&c| self.spacer_like(c)) {
                    0.0
                } else {
                    DEFAULT_SPACING
                }
            });
        }
        gaps
    }

    pub fn allocate(
        &mut self,
        stack: Stack,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Allocation, EngineError> {
        let Stack { axis, children, .. } = stack;
        let env = env.within(Some(axis));
        let (along, across) = axis.order(proposal.w, proposal.h);
        let gaps = self.gaps(axis, stack.spacing, children);
        let spacing: f32 = gaps.iter().sum();
        let items = match along {
            Some(total) if total != f32::INFINITY => {
                self.share(axis, total - spacing, across, children, &env)?
            }
            _ => {
                let proposal = axis.proposal(along, across);
                let mut items = Vec::with_capacity(children.len());
                for &child in children {
                    items.push((proposal, self.size_that_fits(child, proposal, &env)?));
                }
                items
            }
        };
        let mut length = spacing;
        let mut breadth: f32 = 0.0;
        for (_, size) in &items {
            let (a, c) = axis.order(size.w, size.h);
            length += a;
            breadth = breadth.max(c);
        }
        // Baselines and `.alignmentGuide` line the children up by guide values.
        let mut aligned = None;
        if self.stack_needs_guides(&stack) {
            let (cross, key) = match axis {
                Axis::Horizontal => (Axis::Vertical, stack.alignment.y),
                Axis::Vertical => (Axis::Horizontal, stack.alignment.x),
            };
            let mut guides = Vec::with_capacity(children.len());
            for (&child, (proposal, _)) in children.iter().zip(&items) {
                guides.push(self.guide(child, *proposal, &env, cross, key)?);
            }
            let line = guides.iter().copied().fold(0.0, f32::max);
            let offsets: Vec<f32> = guides.iter().map(|g| line - g).collect();
            breadth = 0.0;
            for (offset, (_, size)) in offsets.iter().zip(&items) {
                breadth = breadth.max(offset + axis.order(size.w, size.h).1);
            }
            aligned = Some((offsets, line));
        }
        let (w, h) = axis.order(length.max(0.0), breadth);
        Ok(Allocation {
            size: Size { w, h },
            axis,
            items,
            gaps,
            aligned,
        })
    }

    /// Divides a finite length: ordinary children first, then spacers, each
    /// group from the least to the most flexible child.
    fn share(
        &mut self,
        axis: Axis,
        total: f32,
        across: Option<f32>,
        children: &[NodeId],
        env: &Env,
    ) -> Result<Vec<(Proposal, Size)>, EngineError> {
        let mut lowest = Vec::with_capacity(children.len());
        let mut flexibility = Vec::with_capacity(children.len());
        for &child in children {
            let min = self.size_that_fits(child, axis.proposal(Some(0.0), across), env)?;
            let max =
                self.size_that_fits(child, axis.proposal(Some(f32::INFINITY), across), env)?;
            let (min, max) = (axis.order(min.w, min.h).0, axis.order(max.w, max.h).0);
            let flex = max - min;
            lowest.push(min);
            flexibility.push(if flex.is_nan() { f32::INFINITY } else { flex });
        }
        // Groups from the highest priority to the lowest; spacers are always last.
        let (spacers, ordinary): (Vec<usize>, Vec<usize>) =
            (0..children.len()).partition(|&i| self.spacer_like(children[i]));
        let mut levels: Vec<f32> = ordinary
            .iter()
            .map(|&i| self.priority(children[i]))
            .collect();
        levels.sort_by(|a, b| b.total_cmp(a));
        levels.dedup();
        let mut groups: Vec<Vec<usize>> = levels
            .iter()
            .map(|&level| {
                ordinary
                    .iter()
                    .copied()
                    .filter(|&i| self.priority(children[i]) == level)
                    .collect()
            })
            .collect();
        if !spacers.is_empty() {
            groups.push(spacers);
        }
        // Every group but the first keeps its minimum reserved until its turn.
        let reserved: f32 = groups.iter().skip(1).flatten().map(|&i| lowest[i]).sum();
        let unset = (axis.proposal(None, None), Size { w: 0.0, h: 0.0 });
        let mut items = vec![unset; children.len()];
        let mut remaining = total - reserved;
        for (index, mut group) in groups.into_iter().enumerate() {
            if index > 0 {
                remaining += group.iter().map(|&i| lowest[i]).sum::<f32>();
            }
            // A stable sort, so remaining ties keep source order.
            group.sort_by(|&a, &b| {
                flexibility[a]
                    .total_cmp(&flexibility[b])
                    .then(lowest[b].total_cmp(&lowest[a]))
            });
            for (taken, &i) in group.iter().enumerate() {
                let offer = remaining.max(0.0) / (group.len() - taken) as f32;
                let proposal = axis.proposal(Some(offer), across);
                let size = self.size_that_fits(children[i], proposal, env)?;
                remaining -= axis.order(size.w, size.h).0;
                items[i] = (proposal, size);
            }
        }
        Ok(items)
    }

    pub fn place_stack(
        &mut self,
        stack: Stack,
        bounds: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Vec<LayoutNode>, EngineError> {
        let allocation = self.allocate(stack, proposal, env)?;
        let offsets = allocation.aligned.as_ref().map(|(o, _)| o.clone());
        let env = env.within(Some(stack.axis));
        let mut offset = 0.0;
        let mut placed = Vec::with_capacity(stack.children.len());
        let items = allocation.items.into_iter().zip(allocation.gaps);
        for (index, (&child, ((proposal, size), gap))) in
            stack.children.iter().zip(items).enumerate()
        {
            offset += gap;
            let (x, y) = bounds.aligned(size, stack.alignment);
            let origin = match (stack.axis, &offsets) {
                (Axis::Horizontal, Some(o)) => (bounds.x + offset, bounds.y + o[index]),
                (Axis::Vertical, Some(o)) => (bounds.x + o[index], bounds.y + offset),
                (Axis::Horizontal, None) => (bounds.x + offset, y),
                (Axis::Vertical, None) => (x, bounds.y + offset),
            };
            placed.push(self.place(child, origin, proposal, &env)?);
            offset += stack.axis.order(size.w, size.h).0;
        }
        Ok(placed)
    }
}
