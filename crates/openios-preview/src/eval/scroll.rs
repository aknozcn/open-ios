//! `ScrollView`, the lazy stacks and grids, and the scroll modifiers (P6c).

use tree_sitter::Node as Syntax;

use super::literal::{member_of, MAX_DIMENSION};
use super::{named_children, Arguments, Evaluator};
use crate::diag;
use crate::style::EnvValue;
use openios_engine::scene::nested::{Node, NodeKind};
use openios_engine::scene::{Alignment, Axis, GridSize, GridTrack, Span};

/// Most tracks an `Array(repeating:count:)` of grid items may make.
const MAX_TRACKS: usize = 64;

impl Evaluator<'_> {
    /// `ScrollView`, `ScrollView(.horizontal)`, `ScrollView([.horizontal,
    /// .vertical], showsIndicators: false)` and so on. `None` for any other
    /// form.
    pub(super) fn scroll_view(&mut self, span: Span, suffix: Syntax) -> Option<Node> {
        let arguments = self.arguments(suffix)?;
        let lambda = arguments.closure?;
        let (mut horizontal, mut vertical) = (false, true);
        let mut indicators = true;
        for (index, &(label, value)) in arguments.values.iter().enumerate() {
            match (label, index) {
                (None, 0) => {
                    let items = if value.kind() == "array_literal" {
                        named_children(value)
                    } else {
                        vec![value]
                    };
                    (horizontal, vertical) = (false, false);
                    for item in items {
                        match member_of(self.text(item), &["Axis.Set", "Axis"])? {
                            "horizontal" => horizontal = true,
                            "vertical" => vertical = true,
                            _ => return None,
                        }
                    }
                }
                (Some("showsIndicators"), _) => indicators = self.flag(value)?,
                _ => return None,
            }
        }
        let content = self.closure(lambda)?;
        let content = self.scroll_content(span, horizontal && !vertical, content);
        Some(Node {
            kind: NodeKind::ScrollView {
                horizontal,
                vertical,
                indicators,
                // The interpreter has no identity path: the source position
                // stands in for it.
                key_hash: (u64::from(span.line) << 32) | u64::from(span.col),
                content: Box::new(content),
            },
            span,
        })
    }

    /// The one view a scroll view holds: several are stacked without spacing
    /// along the scroll axis.
    fn scroll_content(&mut self, span: Span, sideways: bool, mut views: Vec<Node>) -> Node {
        if views.len() == 1 {
            return views.remove(0);
        }
        Node {
            kind: NodeKind::Stack {
                axis: if sideways {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                },
                spacing: Some(0.0),
                alignment: Alignment::CENTER,
                children: views,
            },
            span,
        }
    }

    /// `LazyVStack` and `LazyHStack`: `(alignment:spacing:pinnedViews:)`.
    pub(super) fn lazy_stack(
        &mut self,
        name: &str,
        span: Span,
        suffix: Syntax,
    ) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        let lambda = arguments.closure?;
        let axis = if name == "LazyVStack" {
            Axis::Vertical
        } else {
            Axis::Horizontal
        };
        let mut alignment = Alignment::CENTER;
        let mut spacing = None;
        for &(label, value) in &arguments.values {
            match label? {
                "alignment" => self.cross_alignment(axis, value, &mut alignment)?,
                "spacing" => spacing = self.spacing(value)?,
                "pinnedViews" => self.pinned_views(span),
                _ => return None,
            }
        }
        let children = self.closure(lambda)?;
        Some(NodeKind::LazyStack {
            axis,
            spacing,
            alignment,
            children,
        })
    }

    /// `LazyVGrid(columns:alignment:spacing:pinnedViews:)` and
    /// `LazyHGrid(rows:...)`.
    pub(super) fn grid(&mut self, name: &str, span: Span, suffix: Syntax) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        let lambda = arguments.closure?;
        let (axis, tracks_label) = if name == "LazyVGrid" {
            (Axis::Vertical, "columns")
        } else {
            (Axis::Horizontal, "rows")
        };
        let mut tracks = None;
        let mut alignment = Alignment::CENTER;
        let mut spacing = None;
        for &(label, value) in &arguments.values {
            let label = label?;
            if label == tracks_label {
                tracks = Some(self.grid_items(value, span)?);
                continue;
            }
            match label {
                "alignment" => self.cross_alignment(axis, value, &mut alignment)?,
                "spacing" => spacing = self.spacing(value)?,
                "pinnedViews" => self.pinned_views(span),
                _ => return None,
            }
        }
        let tracks = tracks?;
        let children = self.closure(lambda)?;
        Some(NodeKind::Grid {
            axis,
            tracks,
            spacing,
            alignment,
            children,
        })
    }

    /// `true` or `false`.
    pub(super) fn flag(&self, value: Syntax) -> Option<bool> {
        match self.text(value) {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    /// A spacing argument: a non-negative number or `nil`.
    fn spacing(&self, value: Syntax) -> Option<Option<f32>> {
        let spacing = self.optional_number(value)?;
        spacing
            .is_none_or(|s| (0.0..=MAX_DIMENSION).contains(&s))
            .then_some(spacing)
    }

    /// The alignment across a stack of `axis`: the horizontal one of a
    /// vertical container, the vertical one of a horizontal container.
    fn cross_alignment(&self, axis: Axis, value: Syntax, alignment: &mut Alignment) -> Option<()> {
        match axis {
            Axis::Vertical => {
                alignment.x = match member_of(self.text(value), &["HorizontalAlignment"])? {
                    "leading" => 0.0,
                    "center" => 0.5,
                    "trailing" => 1.0,
                    _ => return None,
                };
            }
            Axis::Horizontal => {
                alignment.y = match member_of(self.text(value), &["VerticalAlignment"])? {
                    "top" => 0.0,
                    "center" => 0.5,
                    "bottom" => 1.0,
                    _ => return None,
                };
            }
        }
        Some(())
    }

    fn pinned_views(&mut self, span: Span) {
        self.diags.warning(
            diag::UNSUPPORTED_ARGUMENT,
            span,
            "'pinnedViews' is not supported (ignored)",
        );
    }

    /// `[GridItem(...), ...]` or `Array(repeating: GridItem(...), count: n)`.
    fn grid_items(&mut self, value: Syntax, span: Span) -> Option<Vec<GridTrack>> {
        match value.kind() {
            "array_literal" => {
                let mut tracks = Vec::new();
                for item in named_children(value) {
                    tracks.push(self.grid_item(item, span)?);
                }
                (tracks.len() <= MAX_TRACKS).then_some(tracks)
            }
            "call_expression" => {
                let [callee, suffix] = named_children(value)[..] else {
                    return None;
                };
                if self.text(callee) != "Array" {
                    return None;
                }
                let arguments = self.arguments(suffix)?;
                let [(Some("repeating"), item), (Some("count"), count)] = arguments.values[..]
                else {
                    return None;
                };
                let count = self.number(count)?;
                if arguments.closure.is_some() || !(0.0..=MAX_TRACKS as f32).contains(&count) {
                    return None;
                }
                let track = self.grid_item(item, span)?;
                Some(vec![track; count as usize])
            }
            _ => None,
        }
    }

    /// `GridItem()`, `GridItem(.fixed(80), spacing: 4, alignment: .leading)`.
    fn grid_item(&mut self, node: Syntax, span: Span) -> Option<GridTrack> {
        if node.kind() != "call_expression" {
            return None;
        }
        let [callee, suffix] = named_children(node)[..] else {
            return None;
        };
        if self.text(callee) != "GridItem" {
            return None;
        }
        let arguments: Arguments = self.arguments(suffix)?;
        if arguments.closure.is_some() {
            return None;
        }
        let mut track = GridTrack::DEFAULT;
        for (index, &(label, value)) in arguments.values.iter().enumerate() {
            match (label, index) {
                (None, 0) => track.size = self.grid_size(value, span)?,
                (Some("spacing"), _) => {
                    track.spacing = self.spacing(value)?;
                }
                (Some("alignment"), _) => track.alignment = Some(self.alignment_value(value)?),
                _ => return None,
            }
        }
        Some(track)
    }

    /// `.fixed(n)`, `.flexible(minimum:maximum:)`, `.adaptive(minimum:maximum:)`.
    fn grid_size(&mut self, value: Syntax, span: Span) -> Option<GridSize> {
        let (name, arguments) = if value.kind() == "call_expression" {
            let [callee, suffix] = named_children(value)[..] else {
                return None;
            };
            let name = member_of(self.text(callee), &["GridItem.Size", "Size"])?;
            (name, self.arguments(suffix)?)
        } else {
            let name = member_of(self.text(value), &["GridItem.Size", "Size"])?;
            let arguments = Arguments {
                values: Vec::new(),
                closure: None,
                labeled: Vec::new(),
            };
            (name, arguments)
        };
        if arguments.closure.is_some() {
            return None;
        }
        let mut minimum = None;
        let mut maximum = None;
        let mut fixed = None;
        for (index, &(label, value)) in arguments.values.iter().enumerate() {
            let length = self.number(value)?;
            match (name, label, index) {
                ("fixed", None, 0) => fixed = Some(length),
                ("flexible" | "adaptive", Some("minimum"), _) => minimum = Some(length),
                ("flexible" | "adaptive", Some("maximum"), _) => maximum = Some(length),
                _ => return None,
            }
        }
        let sane = |v: f32| (0.0..=MAX_DIMENSION).contains(&v);
        let size = match name {
            "fixed" => GridSize::Fixed(fixed.filter(|v| sane(*v))?),
            "flexible" | "adaptive" => {
                let min = match (minimum, name) {
                    (Some(min), _) => min,
                    (None, "flexible") => 10.0,
                    // `.adaptive` has no default minimum.
                    (None, _) => return None,
                };
                let max = maximum.unwrap_or(f32::INFINITY);
                if !sane(min) || max.is_nan() || max < 0.0 {
                    return None;
                }
                if max < min {
                    self.diags.warning(
                        diag::INVALID_DIMENSION,
                        span,
                        "grid item maximum is below its minimum (using the minimum)",
                    );
                }
                let max = max.max(min);
                if name == "flexible" {
                    GridSize::Flexible { min, max }
                } else {
                    GridSize::Adaptive { min, max }
                }
            }
            _ => return None,
        };
        Some(size)
    }

    /// `.scrollDisabled(_:)` and `.scrollIndicators(_:)`.
    pub(super) fn scroll_environment(&self, name: &str, value: Syntax) -> Option<EnvValue> {
        match name {
            "scrollDisabled" => Some(EnvValue::ScrollDisabled(self.flag(value)?)),
            "scrollIndicators" => {
                let shown = match member_of(
                    self.text(value),
                    &["ScrollIndicatorVisibility", "Visibility"],
                )? {
                    "automatic" | "visible" => true,
                    "hidden" | "never" => false,
                    _ => return None,
                };
                Some(EnvValue::ScrollIndicators(shown))
            }
            _ => None,
        }
    }
}
