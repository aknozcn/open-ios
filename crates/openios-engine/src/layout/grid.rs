//! Lazy containers (memo R17): `LazyVStack` and `LazyHStack` are stacks that
//! lay out at most [`MAX_LAZY_CHILDREN`] children; `LazyVGrid` and
//! `LazyHGrid` place their children in tracks described by `GridItem`s.
//!
//! v1 is eager: every child up to the cap exists in the layout. Above the cap
//! a warning says so and the last row is the engine's "more items" node.

use super::{diag, Layout, LayoutNode, Proposal, Rect, Size};
use crate::scene::truncated_row_id;
use crate::scene::{Alignment, Axis, GridSize, GridTrack, NodeId, SceneNode, MAX_LAZY_CHILDREN};
use crate::style::Env;
use crate::EngineError;

/// Space between tracks and between rows when none is given.
const DEFAULT_GRID_SPACING: f32 = 8.0;

/// One resolved track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Track {
    /// Length along the track axis.
    pub length: f32,
    /// Space before the track; 0 for the first.
    pub gap: f32,
    pub alignment: Option<Alignment>,
}

/// A track before its length is known.
#[derive(Clone, Copy)]
enum Pending {
    Fixed(f32),
    Flexible { min: f32, max: f32 },
}

/// Tracks of a grid for `available` points along the track axis (memo R17).
///
/// 1. Fixed tracks take their size. The other tracks share what is left after
///    the spacing equally; an adaptive track holds as many tracks of at least
///    `min` points as fit into its share, `floor((share + g) / (min + g))`
///    with `g` its spacing, and at least one.
/// 2. The space left after fixed tracks and spacing goes to the flexible
///    tracks, from the one with the smallest maximum up, each taking an equal
///    share of what remains, limited to `[min, max]`.
///
/// Without a finite `available` every track takes its minimum.
pub(super) fn plan_tracks(tracks: &[GridTrack], available: Option<f32>) -> Vec<Track> {
    let gap_after = |t: &GridTrack| t.spacing.unwrap_or(DEFAULT_GRID_SPACING).max(0.0);
    let available = available.filter(|a| a.is_finite());
    let (fixed, spacing, shared) =
        tracks
            .iter()
            .enumerate()
            .fold((0.0, 0.0, 0usize), |(fixed, spacing, shared), (i, t)| {
                let spacing = if i + 1 < tracks.len() {
                    spacing + gap_after(t)
                } else {
                    spacing
                };
                match t.size {
                    GridSize::Fixed(length) => (fixed + length, spacing, shared),
                    _ => (fixed, spacing, shared + 1),
                }
            });
    let share = match available {
        Some(w) if shared > 0 => (w - fixed - spacing).max(0.0) / shared as f32,
        _ => 0.0,
    };
    // Step 1: expand adaptive tracks.
    let mut pending: Vec<(Pending, f32, Option<Alignment>)> = Vec::new();
    for track in tracks {
        let gap = gap_after(track);
        match track.size {
            GridSize::Fixed(length) => pending.push((Pending::Fixed(length), gap, track.alignment)),
            GridSize::Flexible { min, max } => {
                pending.push((Pending::Flexible { min, max }, gap, track.alignment));
            }
            GridSize::Adaptive { min, max } => {
                let count = match available {
                    Some(_) => (((share + gap) / (min.max(0.001) + gap)).floor() as usize).max(1),
                    None => 1,
                };
                for _ in 0..count {
                    pending.push((Pending::Flexible { min, max }, gap, track.alignment));
                }
            }
        }
    }
    // Space before each track: the spacing of the one before it.
    let gaps: Vec<f32> = (0..pending.len())
        .map(|i| if i == 0 { 0.0 } else { pending[i - 1].1 })
        .collect();
    let mut lengths: Vec<f32> = pending
        .iter()
        .map(|(p, ..)| match *p {
            Pending::Fixed(length) => length,
            Pending::Flexible { min, .. } => min,
        })
        .collect();
    // Step 2: flexible tracks share the rest.
    if let Some(w) = available {
        let used: f32 = pending
            .iter()
            .filter_map(|(p, ..)| match p {
                Pending::Fixed(length) => Some(*length),
                Pending::Flexible { .. } => None,
            })
            .sum::<f32>()
            + gaps.iter().sum::<f32>();
        let mut remaining = w - used;
        let mut order: Vec<usize> = (0..pending.len())
            .filter(|&i| matches!(pending[i].0, Pending::Flexible { .. }))
            .collect();
        order.sort_by(|&a, &b| {
            let max = |i: usize| match pending[i].0 {
                Pending::Flexible { max, .. } => max,
                Pending::Fixed(_) => 0.0,
            };
            max(a).total_cmp(&max(b))
        });
        let count = order.len();
        for (taken, &i) in order.iter().enumerate() {
            if let Pending::Flexible { min, max } = pending[i].0 {
                let offer = remaining.max(0.0) / (count - taken) as f32;
                lengths[i] = offer.clamp(min, max.max(min));
                remaining -= lengths[i];
            }
        }
    }
    pending
        .iter()
        .zip(lengths)
        .zip(gaps)
        .map(|(((_, _, alignment), length), gap)| Track {
            length,
            gap,
            alignment: *alignment,
        })
        .collect()
}

/// The grid after sizing: where each child goes.
struct GridPlan {
    tracks: Vec<Track>,
    /// Per child, the proposal it is measured and placed with and its size.
    items: Vec<(Proposal, Size)>,
    /// Length of each row (a column for a horizontal grid), from the cross-axis
    /// size of its tallest child.
    rows: Vec<f32>,
    row_spacing: f32,
    size: Size,
}

impl Layout<'_> {
    /// The children a lazy container lays out: the first
    /// [`MAX_LAZY_CHILDREN`], then the engine's "more items" node if there
    /// are more.
    pub(super) fn lazy_children(&self, node: &SceneNode) -> Vec<NodeId> {
        let mut kept: Vec<NodeId> = node
            .children
            .iter()
            .copied()
            .take(MAX_LAZY_CHILDREN)
            .collect();
        if node.children.len() > MAX_LAZY_CHILDREN {
            kept.push(truncated_row_id(node.id));
        }
        kept
    }

    /// Says once per placement that a lazy container was cut.
    pub(super) fn report_lazy(&mut self, node: &SceneNode) {
        if node.children.len() > MAX_LAZY_CHILDREN {
            self.diags.warning(
                diag::LAZY_APPROXIMATED,
                node.span,
                format!(
                    "lazy loading is approximated: {} items, only the first {} are laid out",
                    node.children.len(),
                    MAX_LAZY_CHILDREN
                ),
            );
        }
    }

    fn plan_grid(
        &mut self,
        node: &SceneNode,
        axis: Axis,
        tracks: &[GridTrack],
        spacing: Option<f32>,
        proposal: Proposal,
        env: &Env,
    ) -> Result<GridPlan, EngineError> {
        let children = self.lazy_children(node);
        let env = env.within(None);
        let along = match axis {
            Axis::Vertical => proposal.w,
            Axis::Horizontal => proposal.h,
        };
        let planned = plan_tracks(tracks, along);
        let row_spacing = spacing.unwrap_or(DEFAULT_GRID_SPACING).max(0.0);
        let mut items = Vec::with_capacity(children.len());
        let mut rows: Vec<f32> = Vec::new();
        if !planned.is_empty() {
            for (index, &child) in children.iter().enumerate() {
                let column = index % planned.len();
                let length = Some(planned[column].length);
                let inner = match axis {
                    Axis::Vertical => Proposal { w: length, h: None },
                    Axis::Horizontal => Proposal { w: None, h: length },
                };
                let size = self.size_that_fits(child, inner, &env)?;
                let across = match axis {
                    Axis::Vertical => size.h,
                    Axis::Horizontal => size.w,
                };
                if column == 0 {
                    rows.push(0.0);
                }
                if let Some(row) = rows.last_mut() {
                    *row = row.max(across);
                }
                items.push((inner, size));
            }
        }
        let tracks_length: f32 = planned.iter().map(|t| t.length + t.gap).sum();
        let rows_length: f32 =
            rows.iter().sum::<f32>() + row_spacing * rows.len().saturating_sub(1) as f32;
        let (w, h) = match axis {
            Axis::Vertical => (tracks_length, rows_length),
            Axis::Horizontal => (rows_length, tracks_length),
        };
        Ok(GridPlan {
            tracks: planned,
            items,
            rows,
            row_spacing,
            size: Size { w, h },
        })
    }

    pub(super) fn measure_grid(
        &mut self,
        node: &SceneNode,
        axis: Axis,
        tracks: &[GridTrack],
        spacing: Option<f32>,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, EngineError> {
        Ok(self
            .plan_grid(node, axis, tracks, spacing, proposal, env)?
            .size)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_grid(
        &mut self,
        node: &SceneNode,
        axis: Axis,
        tracks: &[GridTrack],
        spacing: Option<f32>,
        alignment: Alignment,
        bounds: Rect,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Vec<LayoutNode>, EngineError> {
        let plan = self.plan_grid(node, axis, tracks, spacing, proposal, env)?;
        if plan.tracks.is_empty() && !node.children.is_empty() {
            self.diags.warning(
                diag::INVALID_DIMENSION,
                node.span,
                "a grid without columns or rows shows nothing",
            );
        }
        let children = self.lazy_children(node);
        let env = env.within(None);
        let default_alignment = match axis {
            Axis::Vertical => Alignment {
                x: alignment.x,
                y: 0.5,
            },
            Axis::Horizontal => Alignment {
                x: 0.5,
                y: alignment.y,
            },
        };
        // Start of each track along its axis, and of each row across it.
        let mut starts = Vec::with_capacity(plan.tracks.len());
        let mut at = 0.0;
        for track in &plan.tracks {
            at += track.gap;
            starts.push(at);
            at += track.length;
        }
        let mut placed = Vec::with_capacity(children.len());
        let columns = plan.tracks.len();
        let mut row_start = 0.0;
        for (index, (&child, &(inner, size))) in children.iter().zip(&plan.items).enumerate() {
            let (row, column) = (index / columns, index % columns);
            if column == 0 && row > 0 {
                row_start += plan.rows[row - 1] + plan.row_spacing;
            }
            let track = plan.tracks[column];
            let cell = match axis {
                Axis::Vertical => Rect {
                    x: bounds.x + starts[column],
                    y: bounds.y + row_start,
                    w: track.length,
                    h: plan.rows[row],
                },
                Axis::Horizontal => Rect {
                    x: bounds.x + row_start,
                    y: bounds.y + starts[column],
                    w: plan.rows[row],
                    h: track.length,
                },
            };
            let origin = cell.aligned(size, track.alignment.unwrap_or(default_alignment));
            placed.push(self.place(child, origin, inner, &env)?);
        }
        Ok(placed)
    }
}
