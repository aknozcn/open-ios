//! Modifier chains → wrapper nodes (spec §4).

use tree_sitter::Node as Syntax;

use super::literal::{member_of, Edges, MAX_DIMENSION};
use super::{named_children, Arguments, Evaluator};
use crate::diag;
use crate::ir::{Alignment, Decoration, FrameDim, Insets, Modifier, Node, NodeKind, Span};

/// Default `.padding()` amount.
const DEFAULT_PADDING: f32 = 16.0;

/// Per axis: fixed, minimum, ideal and maximum argument labels of `.frame`.
const FRAME_LABELS: [[&str; 4]; 2] = [
    ["width", "minWidth", "idealWidth", "maxWidth"],
    ["height", "minHeight", "idealHeight", "maxHeight"],
];

/// What a modifier does to the view it is applied to.
enum Effect {
    Wrap(Modifier),
    /// `.fill` changes the shape itself.
    Replace(NodeKind),
}

impl Evaluator<'_> {
    /// Applies `.member(...)` to `base`. Anything unsupported is reported and
    /// leaves `base` as it was.
    pub(super) fn modify(&mut self, base: Node, member: Syntax, suffix: Option<Syntax>) -> Node {
        let span = self.span(member);
        let name = self.member_name(member);
        let is_shape = matches!(base.kind, NodeKind::Shape { fill: None, .. });
        let known = matches!(
            name,
            "padding" | "frame" | "background" | "overlay" | "foregroundColor" | "foregroundStyle"
        ) || (name == "fill" && is_shape);
        let Some(suffix) = suffix.filter(|_| known) else {
            let message = if name == "fill" && !is_shape {
                "unsupported modifier '.fill' on a view that is not a shape (ignored)".to_string()
            } else {
                format!("unsupported modifier '.{name}' (ignored)")
            };
            self.diags
                .warning(diag::UNSUPPORTED_MODIFIER, span, message);
            return base;
        };
        let effect = self.arguments(suffix).and_then(|arguments| match name {
            "padding" => self.padding(&arguments, span),
            "frame" => self.frame(&arguments, span),
            "background" => self
                .decoration(&arguments, span)
                .map(|d| Effect::Wrap(Modifier::Background(d))),
            "overlay" => self
                .decoration(&arguments, span)
                .map(|d| Effect::Wrap(Modifier::Overlay(d))),
            "fill" => self.fill(&base, &arguments),
            _ => match arguments.values[..] {
                [(None, value)] if arguments.closure.is_none() => self
                    .color(value)
                    .map(|color| Effect::Wrap(Modifier::Foreground(color))),
                _ => None,
            },
        });
        match effect {
            Some(Effect::Wrap(modifier)) => Node {
                kind: NodeKind::Modified {
                    modifier,
                    child: Box::new(base),
                },
                span,
            },
            Some(Effect::Replace(kind)) => Node {
                kind,
                span: base.span,
            },
            None => {
                self.diags.warning(
                    diag::UNSUPPORTED_ARGUMENT,
                    span,
                    format!("unsupported arguments to '.{name}' (ignored)"),
                );
                base
            }
        }
    }

    fn fill(&mut self, base: &Node, arguments: &Arguments) -> Option<Effect> {
        let NodeKind::Shape { shape, .. } = base.kind else {
            return None;
        };
        if arguments.closure.is_some() {
            return None;
        }
        let fill = match arguments.values[..] {
            [] => None,
            [(None, value)] => Some(self.color(value)?),
            _ => return None,
        };
        Some(Effect::Replace(NodeKind::Shape { shape, fill }))
    }

    /// A finite amount, or 0 with a warning.
    fn amount(&mut self, value: f32, span: Span) -> f32 {
        if value.is_finite() && value.abs() <= MAX_DIMENSION {
            return value;
        }
        self.diags.warning(
            diag::INVALID_DIMENSION,
            span,
            format!("invalid length {value} (using 0)"),
        );
        0.0
    }

    fn padding(&mut self, arguments: &Arguments, span: Span) -> Option<Effect> {
        if arguments.closure.is_some() {
            return None;
        }
        let (edges, amount) = match arguments.values[..] {
            [] => (Edges::ALL, None),
            [(None, value)] => {
                if let Some(amount) = self.optional_number(value) {
                    (Edges::ALL, amount)
                } else if let Some(edges) = self.edges(value) {
                    (edges, None)
                } else {
                    let insets = self.edge_insets(value, span)?;
                    return Some(Effect::Wrap(Modifier::Padding(insets)));
                }
            }
            [(None, edges), (None, amount)] => (self.edges(edges)?, self.optional_number(amount)?),
            _ => return None,
        };
        let amount = self.amount(amount.unwrap_or(DEFAULT_PADDING), span);
        let on = |edge| if edge { amount } else { 0.0 };
        Some(Effect::Wrap(Modifier::Padding(Insets {
            top: on(edges.top),
            leading: on(edges.leading),
            bottom: on(edges.bottom),
            trailing: on(edges.trailing),
        })))
    }

    /// `EdgeInsets(top:leading:bottom:trailing:)`.
    fn edge_insets(&mut self, node: Syntax, span: Span) -> Option<Insets> {
        let [callee, suffix] = named_children(node)[..] else {
            return None;
        };
        if !matches!(self.text(callee), "EdgeInsets" | "SwiftUI.EdgeInsets") {
            return None;
        }
        let arguments = self.arguments(suffix)?;
        let [(Some("top"), t), (Some("leading"), l), (Some("bottom"), b), (Some("trailing"), r)] =
            arguments.values[..]
        else {
            return None;
        };
        let (t, l) = (self.number(t)?, self.number(l)?);
        let (b, r) = (self.number(b)?, self.number(r)?);
        Some(Insets {
            top: self.amount(t, span),
            leading: self.amount(l, span),
            bottom: self.amount(b, span),
            trailing: self.amount(r, span),
        })
    }

    fn frame(&mut self, arguments: &Arguments, span: Span) -> Option<Effect> {
        if arguments.closure.is_some() || arguments.values.is_empty() {
            return None;
        }
        let mut alignment = Alignment::CENTER;
        let mut values = [[None::<f32>; 4]; 2];
        let (mut fixed, mut flexible) = (false, false);
        for &(label, value) in &arguments.values {
            let label = label?;
            if label == "alignment" {
                alignment = self.alignment_value(value)?;
                continue;
            }
            let (axis, slot) = FRAME_LABELS.iter().enumerate().find_map(|(axis, labels)| {
                Some((axis, labels.iter().position(|&l| l == label)?))
            })?;
            fixed |= slot == 0;
            flexible |= slot != 0;
            values[axis][slot] = self.optional_number(value)?;
        }
        // SwiftUI has separate fixed and flexible overloads.
        if fixed && flexible {
            return None;
        }
        let width = self.frame_dim(values[0], FRAME_LABELS[0], span);
        let height = self.frame_dim(values[1], FRAME_LABELS[1], span);
        Some(Effect::Wrap(Modifier::Frame {
            width,
            height,
            alignment,
        }))
    }

    /// Sanitizes one axis of a frame (memo R0).
    fn frame_dim(
        &mut self,
        [fixed, min, ideal, max]: [Option<f32>; 4],
        labels: [&str; 4],
        span: Span,
    ) -> FrameDim {
        if fixed == Some(f32::INFINITY) {
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!(
                    "'{}: .infinity' is treated as '{}: .infinity'",
                    labels[0], labels[3]
                ),
            );
            return FrameDim::Flexible {
                min: None,
                ideal: None,
                max: fixed,
            };
        }
        let mut check = |value: Option<f32>, slot: usize| {
            let value = value?;
            let unbounded = slot == 3 && value == f32::INFINITY;
            if unbounded || (0.0..=MAX_DIMENSION).contains(&value) {
                return Some(value);
            }
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!(
                    "invalid frame dimension '{}: {value}' (ignored)",
                    labels[slot]
                ),
            );
            None
        };
        if let Some(fixed) = check(fixed, 0) {
            return FrameDim::Fixed(fixed);
        }
        let (min, ideal, mut max) = (check(min, 1), check(ideal, 2), check(max, 3));
        if let (Some(low), Some(high)) = (min, max) {
            if low > high {
                self.diags.warning(
                    diag::INVALID_DIMENSION,
                    span,
                    format!(
                        "'{}' exceeds '{}' (using the minimum)",
                        labels[1], labels[3]
                    ),
                );
                max = min;
            }
        }
        FrameDim::Flexible { min, ideal, max }
    }

    /// `(view)`, `(view, alignment:)`, `{ views }` or `(alignment:) { views }`.
    fn decoration(&mut self, arguments: &Arguments, span: Span) -> Option<Decoration> {
        let mut alignment = None;
        let mut value = None;
        for &(label, node) in &arguments.values {
            match label {
                Some("alignment") => alignment = Some(self.alignment_value(node)?),
                None if value.is_none() => value = Some(node),
                _ => return None,
            }
        }
        let aligned = alignment.is_some();
        let alignment = alignment.unwrap_or(Alignment::CENTER);
        let (view, bleeds) = match (value, arguments.closure) {
            (Some(node), None) => {
                let view = match self.color(node) {
                    Some(color) => Node {
                        kind: NodeKind::Color(color),
                        span: self.span(node),
                    },
                    // A shape style such as `.thinMaterial`, not a view.
                    None if self.text(node).starts_with('.') => return None,
                    None => self.view(node),
                };
                let color = matches!(view.kind, NodeKind::Color(_));
                (view, color && !aligned)
            }
            (None, Some(closure)) => {
                let mut views = self.closure(closure)?;
                let view = if views.len() == 1 {
                    views.remove(0)
                } else {
                    // Several views form an implicit ZStack (Apple docs).
                    Node {
                        kind: NodeKind::ZStack {
                            alignment,
                            children: views,
                        },
                        span,
                    }
                };
                (view, false)
            }
            _ => return None,
        };
        Some(Decoration {
            view: Box::new(view),
            alignment,
            bleeds,
        })
    }

    /// `style:` of a rounded shape; only circular arcs are drawn.
    pub(super) fn corner_style(&mut self, value: Syntax, span: Span) -> Option<()> {
        match member_of(self.text(value), &["RoundedCornerStyle"])? {
            "circular" => Some(()),
            "continuous" => {
                self.diags.warning(
                    diag::UNSUPPORTED_ARGUMENT,
                    span,
                    "continuous corners are unsupported (drawn as circular arcs)",
                );
                Some(())
            }
            _ => None,
        }
    }
}
