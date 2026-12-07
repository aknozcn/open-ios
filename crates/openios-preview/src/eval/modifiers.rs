//! Modifier chains → wrapper nodes (spec §4).

use tree_sitter::Node as Syntax;

use super::guide_expr;
use super::literal::{member_of, Edges, MAX_DIMENSION};
use super::{named_children, Arguments, Evaluator};
use crate::diag;
use crate::style::{EnvValue, BOLD};
use openios_engine::scene::nested::{Decoration, Modifier, Node, NodeKind};
use openios_engine::scene::{
    self, Alignment, Axis, FrameDim, Insets, ShapeKind, Span, FIRST_BASELINE, LAST_BASELINE,
};

/// Default `.padding()` amount.
const DEFAULT_PADDING: f32 = 16.0;

/// Per axis: fixed, minimum, ideal and maximum argument labels of `.frame`.
const FRAME_LABELS: [[&str; 4]; 2] = [
    ["width", "minWidth", "idealWidth", "maxWidth"],
    ["height", "minHeight", "idealHeight", "maxHeight"],
];

/// Modifiers that are evaluated; `.fill` also needs a shape.
const SUPPORTED: &[&str] = &[
    "padding",
    "frame",
    "background",
    "overlay",
    "foregroundColor",
    "foregroundStyle",
    "tint",
    "font",
    "fontWeight",
    "bold",
    "multilineTextAlignment",
    "lineLimit",
    "cornerRadius",
    "clipShape",
    "opacity",
    "offset",
    "layoutPriority",
    "fixedSize",
    "ignoresSafeArea",
    "edgesIgnoringSafeArea",
    "truncationMode",
    "alignmentGuide",
    "scrollDisabled",
    "scrollIndicators",
    "symbolRenderingMode",
    "resizable",
];

/// What a modifier does to the view it is applied to.
enum Effect {
    Wrap(Modifier),
    /// `.fill` and `Color.opacity` change the view itself.
    Replace(NodeKind),
    /// A modifier that is already the default (`.truncationMode(.tail)`).
    Keep,
}

impl Evaluator<'_> {
    /// Applies `.member(...)` to `base`. Anything unsupported is reported and
    /// leaves `base` as it was.
    pub(super) fn modify(&mut self, base: Node, member: Syntax, suffix: Option<Syntax>) -> Node {
        let span = self.span(member);
        let name = self.member_name(member);
        let base = match self.chrome_modifier(base, name, span, suffix) {
            Ok(node) => return node,
            Err(base) => base,
        };
        let is_shape = matches!(base.kind, NodeKind::Shape { fill: None, .. });
        if matches!(name, "animation" | "transition" | "matchedGeometryEffect") {
            self.diags.warning(
                diag::ANIMATION_NOT_PLAYED,
                span,
                format!("'.{name}' is not played in the preview: it shows the end state (ignored)"),
            );
            return base;
        }
        let known = SUPPORTED.contains(&name) || (name == "fill" && is_shape);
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
            "offset" => self.offset(&arguments, span),
            "fixedSize" => self.fixed_size(&arguments),
            "resizable" => self.resizable(&base, &arguments).map(Effect::Replace),
            "alignmentGuide" => self.alignment_guide(&arguments, span),
            "ignoresSafeArea" | "edgesIgnoringSafeArea" => {
                self.ignores_safe_area(&arguments, name == "edgesIgnoringSafeArea")
            }
            _ if arguments.closure.is_some() => None,
            "bold" => self.bold(&arguments),
            _ => match arguments.values[..] {
                [(None, value)] => self.single(&base, name, value, span),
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
            Some(Effect::Keep) => base,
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

    /// Modifiers taking exactly one unlabeled argument.
    fn single(&mut self, base: &Node, name: &str, value: Syntax, span: Span) -> Option<Effect> {
        let environment = match name {
            "foregroundColor" | "foregroundStyle" => EnvValue::Foreground(self.color(value)?),
            "tint" => EnvValue::Tint(self.color(value)?),
            "font" => EnvValue::Font(self.font(value, span)?),
            "fontWeight" => EnvValue::FontWeight(self.font_weight(value, span)?),
            "multilineTextAlignment" => {
                EnvValue::TextAlignment(match member_of(self.text(value), &["TextAlignment"])? {
                    "leading" => 0.0,
                    "center" => 0.5,
                    "trailing" => 1.0,
                    _ => return None,
                })
            }
            "lineLimit" => EnvValue::LineLimit(self.line_limit(value, span)?),
            "scrollDisabled" | "scrollIndicators" => self.scroll_environment(name, value)?,
            "cornerRadius" => {
                let shape = self.rounded_rectangle(value, span)?;
                return Some(Effect::Wrap(Modifier::Clip(shape)));
            }
            "clipShape" => {
                let shape = self.clip_shape(value, span)?;
                return Some(Effect::Wrap(Modifier::Clip(shape)));
            }
            "opacity" => return self.opacity(base, value, span),
            "symbolRenderingMode" => {
                return self.symbol_mode(base, value).map(Effect::Replace);
            }
            "layoutPriority" => {
                let priority = self.number(value)?;
                if !priority.is_finite() {
                    return None;
                }
                return Some(Effect::Wrap(Modifier::LayoutPriority(priority)));
            }
            // Tail truncation is what the engine always does.
            "truncationMode" => {
                return (member_of(self.text(value), &["Text.TruncationMode", "TruncationMode"])
                    == Some("tail"))
                .then_some(Effect::Keep);
            }
            _ => return None,
        };
        Some(Effect::Wrap(Modifier::Environment(environment)))
    }

    /// `.bold()` or `.bold(false)`.
    fn bold(&mut self, arguments: &Arguments) -> Option<Effect> {
        let active = match arguments.values[..] {
            [] => true,
            [(None, value)] => match self.text(value) {
                "true" => true,
                "false" => false,
                _ => return None,
            },
            _ => return None,
        };
        let weight = active.then_some(BOLD);
        Some(Effect::Wrap(Modifier::Environment(EnvValue::FontWeight(
            weight,
        ))))
    }

    /// A positive whole number or `nil`.
    fn line_limit(&mut self, value: Syntax, span: Span) -> Option<Option<usize>> {
        let Some(limit) = self.optional_number(value)? else {
            return Some(None);
        };
        if !limit.is_finite() || limit.fract() != 0.0 {
            return None;
        }
        if limit < 1.0 {
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!("invalid line limit {limit} (using 1)"),
            );
        }
        Some(Some(limit.max(1.0) as usize))
    }

    /// `Circle()`, `RoundedRectangle(cornerRadius:)`, `.capsule`,
    /// `.rect(cornerRadius:)` and so on.
    fn clip_shape(&mut self, value: Syntax, span: Span) -> Option<ShapeKind> {
        if value.kind() != "call_expression" {
            return Some(match member_of(self.text(value), &["Shape"])? {
                "rect" => ShapeKind::Rectangle,
                "circle" => ShapeKind::Circle,
                "capsule" => ShapeKind::Capsule,
                _ => return None,
            });
        }
        let [callee, suffix] = named_children(value)[..] else {
            return None;
        };
        let callee = self.text(callee);
        if member_of(callee, &["Shape"]) == Some("rect") {
            let arguments = self.arguments(suffix)?;
            return match arguments.values[..] {
                [(Some("cornerRadius"), radius)] => self.rounded_rectangle(radius, span),
                [(Some("cornerRadius"), radius), (Some("style"), style)] => {
                    self.corner_style(style, span)?;
                    self.rounded_rectangle(radius, span)
                }
                _ => None,
            };
        }
        match self.shape(callee, span, suffix)? {
            NodeKind::Shape { shape, .. } => Some(shape),
            _ => None,
        }
    }

    fn opacity(&mut self, base: &Node, value: Syntax, span: Span) -> Option<Effect> {
        let mut opacity = self.number(value)?;
        if !opacity.is_finite() {
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!("invalid opacity {opacity} (using 1)"),
            );
            opacity = 1.0;
        }
        let opacity = opacity.clamp(0.0, 1.0);
        // On a color itself, `.opacity` makes another color.
        Some(match base.kind {
            NodeKind::Color(color) => Effect::Replace(NodeKind::Color(color.faded(opacity))),
            _ => Effect::Wrap(Modifier::Opacity(opacity)),
        })
    }

    /// `.offset(x:y:)`; either label may be omitted.
    fn offset(&mut self, arguments: &Arguments, span: Span) -> Option<Effect> {
        if arguments.closure.is_some() {
            return None;
        }
        let (x, y) = match arguments.values[..] {
            [(Some("x"), x)] => (Some(x), None),
            [(Some("y"), y)] => (None, Some(y)),
            [(Some("x"), x), (Some("y"), y)] => (Some(x), Some(y)),
            _ => return None,
        };
        let mut length = |node: Option<Syntax>| match node {
            Some(node) => self.number(node).map(|v| self.amount(v, span)),
            None => Some(0.0),
        };
        Some(Effect::Wrap(Modifier::Offset {
            x: length(x)?,
            y: length(y)?,
        }))
    }

    /// `.alignmentGuide(_:computeValue:)` with a closure that is linear in the
    /// view's size. Other closures are reported and leave the default guide.
    fn alignment_guide(&mut self, arguments: &Arguments, span: Span) -> Option<Effect> {
        let (guide, closure) = match (&arguments.values[..], arguments.closure) {
            ([(None, guide)], Some(closure)) => (*guide, closure),
            ([(None, guide), (Some("computeValue"), closure)], None) => (*guide, *closure),
            _ => return None,
        };
        let (axis, key) = self.guide_key(guide)?;
        let Some(linear) = guide_expr::parse(self.text(closure), axis) else {
            self.diags.warning(
                diag::UNSUPPORTED_ARGUMENT,
                span,
                "this .alignmentGuide closure is not a constant or a simple expression of                  the view's size; callbacks into Swift are not supported yet (using the default guide)",
            );
            return Some(Effect::Keep);
        };
        Some(Effect::Wrap(Modifier::AlignmentGuide {
            axis,
            key,
            offset: linear.offset,
            width: linear.width,
            height: linear.height,
        }))
    }

    /// The axis and key of `.leading`, `VerticalAlignment.center`, `.firstTextBaseline`, ...
    fn guide_key(&self, node: Syntax) -> Option<(Axis, f32)> {
        let text = self.text(node);
        let owner = text.strip_prefix("SwiftUI.").unwrap_or(text);
        let vertical = owner.starts_with("VerticalAlignment.");
        let name = member_of(text, &["HorizontalAlignment", "VerticalAlignment"])?;
        let explicit = owner.starts_with("HorizontalAlignment.") || vertical;
        Some(match (name, explicit) {
            ("leading", _) => (Axis::Horizontal, 0.0),
            ("trailing", _) => (Axis::Horizontal, 1.0),
            ("top", _) => (Axis::Vertical, 0.0),
            ("bottom", _) => (Axis::Vertical, 1.0),
            ("firstTextBaseline", _) => (Axis::Vertical, FIRST_BASELINE),
            ("lastTextBaseline", _) => (Axis::Vertical, LAST_BASELINE),
            // A bare `.center` does not say which axis (Swift cannot infer it either).
            ("center", true) => (
                if vertical {
                    Axis::Vertical
                } else {
                    Axis::Horizontal
                },
                0.5,
            ),
            _ => return None,
        })
    }

    /// `.fixedSize()` or `.fixedSize(horizontal:vertical:)`.
    fn fixed_size(&mut self, arguments: &Arguments) -> Option<Effect> {
        if arguments.closure.is_some() {
            return None;
        }
        let flag = |this: &Self, value: Syntax| match this.text(value) {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
        let (horizontal, vertical) = match arguments.values[..] {
            [] => (true, true),
            [(Some("horizontal"), h), (Some("vertical"), v)] => (flag(self, h)?, flag(self, v)?),
            _ => return None,
        };
        Some(Effect::Wrap(Modifier::FixedSize {
            horizontal,
            vertical,
        }))
    }

    /// `.ignoresSafeArea()`, `.ignoresSafeArea(_ regions, edges:)` and the
    /// older `.edgesIgnoringSafeArea(_)`. The keyboard region is unsupported.
    fn ignores_safe_area(&mut self, arguments: &Arguments, legacy: bool) -> Option<Effect> {
        if arguments.closure.is_some() {
            return None;
        }
        let mut edges = Edges::ALL;
        let mut seen_edges = false;
        for (index, &(label, value)) in arguments.values.iter().enumerate() {
            match (label, index, legacy) {
                (None, _, true) | (Some("edges"), _, false) if !seen_edges => {
                    edges = self.edges(value)?;
                    seen_edges = true;
                }
                (None, 0, false) => {
                    member_of(self.text(value), &["SafeAreaRegions"])
                        .filter(|r| matches!(*r, "all" | "container"))?;
                }
                _ => return None,
            }
        }
        let bit = |on: bool, bit: u8| if on { bit } else { 0 };
        let edges = bit(edges.top, scene::edges::TOP)
            | bit(edges.leading, scene::edges::LEADING)
            | bit(edges.bottom, scene::edges::BOTTOM)
            | bit(edges.trailing, scene::edges::TRAILING);
        Some(Effect::Wrap(Modifier::IgnoresSafeArea { edges }))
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
        if alignment.y < 0.0 {
            self.diags.warning(
                diag::UNSUPPORTED_ARGUMENT,
                span,
                "baseline alignment is not supported in .frame (using center)",
            );
            alignment.y = 0.5;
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
