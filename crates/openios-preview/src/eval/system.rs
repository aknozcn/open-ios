//! `Image(systemName:)`, `Label`, `Toggle`, `Slider`, `ProgressView` and
//! `Stepper` (P7b). The look is the engine's; bindings are read once, from
//! the initial value of a literal `@State` property or `.constant(...)`.
//! Anything else is shown in its resting state and reported.

use tree_sitter::Node as Syntax;

use super::{named_children, Arguments, Evaluator};
use crate::diag;
use openios_engine::scene::nested::{Decoration, Modifier, Node, NodeKind};
use openios_engine::scene::{symbol_mode, Alignment, Axis, ShapeKind, Span};
use openios_engine::style::Color;

/// Space between the icon and the title of a `Label`, and between the title
/// and the control of a `Toggle` or `Stepper` (the Swift runtime uses the same).
const LABEL_SPACING: f32 = 6.0;
const ROW_SPACING: f32 = 8.0;

impl Evaluator<'_> {
    /// `Image(systemName: "name")`; every other `Image` is unsupported.
    pub(super) fn image(&mut self, call: Syntax, suffix: Syntax) -> Node {
        let span = self.span(call);
        if let Some(arguments) = self.arguments(suffix) {
            if let ([(Some("systemName"), name)], None) = (&arguments.values[..], arguments.closure)
            {
                if let Ok(name) = self.string(self.resolve(*name)) {
                    return self.symbol(span, name);
                }
            }
        }
        self.unsupported_view(call, "Image")
    }

    pub(super) fn symbol(&self, span: Span, name: String) -> Node {
        Node {
            kind: NodeKind::Symbol {
                name,
                mode: symbol_mode::MONOCHROME,
                resizable: false,
            },
            span,
        }
    }

    /// A string argument as a `Text` node, or a placeholder and a diagnostic.
    pub(super) fn title_node(&mut self, view: &str, span: Span, value: Syntax) -> Node {
        match self.string(self.resolve(value)) {
            Ok(content) => self.text_node(span, content),
            Err(problem) => self.text_problem(view, span, problem),
        }
    }

    /// The only view of a closure, or several side by side.
    fn closure_view(&mut self, span: Span, lambda: Syntax) -> Option<Node> {
        let mut views = self.closure(lambda)?;
        match views.len() {
            0 => None,
            1 => Some(views.remove(0)),
            _ => Some(row(span, Some(ROW_SPACING), views)),
        }
    }

    /// `Label("Title", systemImage: "name")` and `Label { title } icon: { icon }`:
    /// the icon, then the title, side by side.
    pub(super) fn label(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.bad_arguments("Label", span);
        };
        let views = match (
            &arguments.values[..],
            arguments.closure,
            &arguments.labeled[..],
        ) {
            ([(None, title), (Some("systemImage"), name)], None, []) => {
                let icon = match self.string(self.resolve(*name)) {
                    Ok(name) => self.symbol(span, name),
                    Err(problem) => self.text_problem("Label", span, problem),
                };
                Some((icon, self.title_node("Label", span, *title)))
            }
            ([], Some(title), [("icon", icon)]) => {
                match (
                    self.closure_view(span, title),
                    self.closure_view(span, *icon),
                ) {
                    (Some(title), Some(icon)) => Some((icon, title)),
                    _ => None,
                }
            }
            _ => None,
        };
        match views {
            Some((icon, title)) => row(span, Some(LABEL_SPACING), vec![icon, title]),
            None => self.bad_arguments("Label", span),
        }
    }

    /// The view of a form like `Toggle("title", isOn: $flag)` or
    /// `Toggle(isOn: $flag) { label }`: `Some((title, binding, others))`.
    fn titled_control<'t>(
        &mut self,
        name: &str,
        span: Span,
        arguments: &Arguments<'_, 't>,
    ) -> Option<(Node, Vec<(&'static str, Syntax<'t>)>)> {
        let mut title = None;
        let mut named = Vec::new();
        for &(label, value) in &arguments.values {
            match label {
                None if title.is_none() => title = Some(value),
                Some(label) => named.push((label, value)),
                None => return None,
            }
        }
        let mut found = Vec::new();
        for (label, value) in named {
            let known = ["isOn", "value", "in", "total", "step"]
                .into_iter()
                .find(|known| *known == label)?;
            found.push((known, value));
        }
        let label = match (title, arguments.closure) {
            (Some(title), None) => self.title_node(name, span, title),
            (None, Some(lambda)) => self.closure_view(span, lambda)?,
            _ => return None,
        };
        Some((label, found))
    }

    /// The value of a binding argument: `$flag` of a literal `@State`,
    /// `.constant(literal)` or `Binding.constant(literal)`.
    pub(super) fn binding<'t>(&self, node: Syntax<'t>) -> Option<Syntax<'t>> {
        let text = self.text(node);
        if let Some(name) = text.strip_prefix('$') {
            return self.state_literal(name, node);
        }
        if node.kind() == "call_expression"
            && (text.starts_with(".constant(") || text.starts_with("Binding.constant("))
        {
            let suffix = named_children(node).into_iter().last()?;
            let [argument] = named_children(suffix)[..] else {
                return None;
            };
            let [value] = named_children(argument)[..] else {
                return None;
            };
            return Some(self.resolve(value));
        }
        None
    }

    fn number_binding(&self, node: Syntax) -> Option<f32> {
        let value = self.binding(node)?;
        self.number(value)
    }

    /// `a...b` with numeric bounds.
    fn closed_range(&self, node: Syntax) -> Option<(f32, f32)> {
        let (low, high) = self.text(node).split_once("...")?;
        let parse = |text: &str| text.trim().replace('_', "").parse::<f32>().ok();
        let (low, high) = (parse(low)?, parse(high)?);
        (low.is_finite() && high.is_finite() && low <= high).then_some((low, high))
    }

    /// A control that cannot read its binding is drawn at rest.
    fn unreadable(&mut self, name: &str, span: Span) {
        self.diags.warning(
            diag::UNSUPPORTED_ARGUMENT,
            span,
            format!("{name}: the binding is not a literal @State or .constant (drawn at rest)"),
        );
    }

    fn tappable(&self, span: Span, view: NodeKind) -> Node {
        Node {
            kind: NodeKind::Button {
                label: Box::new(Node { kind: view, span }),
            },
            span,
        }
    }

    pub(super) fn toggle(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.bad_arguments("Toggle", span);
        };
        let Some((label, named)) = self.titled_control("Toggle", span, &arguments) else {
            return self.bad_arguments("Toggle", span);
        };
        let [("isOn", binding)] = named[..] else {
            return self.bad_arguments("Toggle", span);
        };
        let on = match self.binding(binding).and_then(|v| self.flag(v)) {
            Some(on) => on,
            None => {
                self.unreadable("Toggle", span);
                false
            }
        };
        let switch = self.tappable(span, NodeKind::Switch { on });
        let spacer = Node {
            kind: NodeKind::Spacer { min_length: None },
            span,
        };
        row(span, Some(ROW_SPACING), vec![label, spacer, switch])
    }

    pub(super) fn slider(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.arguments(suffix) else {
            return self.bad_arguments("Slider", span);
        };
        let (mut value, mut range) = (None, (0.0, 1.0));
        for &(label, argument) in &arguments.values {
            match label {
                Some("value") => value = Some(argument),
                Some("in") => match self.closed_range(argument) {
                    Some(bounds) => range = bounds,
                    None => return self.bad_arguments("Slider", span),
                },
                // The step changes what a drag can reach, not how it looks.
                Some("step") => {}
                _ => return self.bad_arguments("Slider", span),
            }
        }
        let Some(value) = value else {
            return self.bad_arguments("Slider", span);
        };
        let fraction = match self.number_binding(value) {
            Some(v) if range.1 > range.0 => ((v - range.0) / (range.1 - range.0)).clamp(0.0, 1.0),
            Some(_) => 0.0,
            None => {
                self.unreadable("Slider", span);
                0.0
            }
        };
        self.tappable(span, NodeKind::Slider { fraction })
    }

    /// `ProgressView()`, `ProgressView("title")`, `ProgressView(value:total:)`
    /// and `ProgressView("title", value:total:)`.
    pub(super) fn progress_view(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.arguments(suffix) else {
            return self.bad_arguments("ProgressView", span);
        };
        if arguments.closure.is_some() {
            return self.bad_arguments("ProgressView", span);
        }
        let (mut title, mut value, mut total) = (None, None, None);
        for &(label, argument) in &arguments.values {
            let slot = match label {
                None if title.is_none() => &mut title,
                Some("value") => &mut value,
                Some("total") => &mut total,
                _ => return self.bad_arguments("ProgressView", span),
            };
            *slot = Some(argument);
        }
        let fraction = match value {
            None => None,
            Some(value) => {
                let total = match total.map(|t| self.number(t)) {
                    None => Some(1.0),
                    Some(total) => total.filter(|t| *t > 0.0),
                };
                // A literal or a literal @State (`value:` is a plain number here).
                let current = self.number(self.resolve(value));
                match (current, total) {
                    (Some(v), Some(t)) => Some((v / t).clamp(0.0, 1.0)),
                    _ => return self.bad_arguments("ProgressView", span),
                }
            }
        };
        let bar = Node {
            kind: NodeKind::Progress { fraction },
            span,
        };
        let Some(title) = title else { return bar };
        let title = self.title_node("ProgressView", span, title);
        // A linear bar has its title above it, aligned to the leading edge; a
        // spinner has it below.
        let (children, alignment) = if fraction.is_some() {
            (vec![title, bar], 0.0)
        } else {
            (vec![bar, title], 0.5)
        };
        Node {
            kind: NodeKind::Stack {
                axis: Axis::Vertical,
                spacing: None,
                alignment: Alignment {
                    x: alignment,
                    y: alignment,
                },
                children,
            },
            span,
        }
    }

    /// `Stepper("title", value: $n, in: range, step: s)`: the title and the
    /// pill with a tap area on each half.
    pub(super) fn stepper(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.bad_arguments("Stepper", span);
        };
        let Some((label, named)) = self.titled_control("Stepper", span, &arguments) else {
            return self.bad_arguments("Stepper", span);
        };
        let ok = named.iter().all(|(name, argument)| match *name {
            "value" => true,
            "in" => self.closed_range(*argument).is_some(),
            "step" => self.number(*argument).is_some(),
            _ => false,
        });
        if !ok || !named.iter().any(|(name, _)| *name == "value") {
            return self.bad_arguments("Stepper", span);
        }
        let area = |span: Span| Node {
            kind: NodeKind::Button {
                label: Box::new(Node {
                    kind: NodeKind::Shape {
                        shape: ShapeKind::Rectangle,
                        fill: Some(Color::named("clear").unwrap().into()),
                    },
                    span,
                }),
            },
            span,
        };
        let halves = row(span, Some(0.0), vec![area(span), area(span)]);
        let pill = Node {
            kind: NodeKind::Modified {
                modifier: Modifier::Overlay(Decoration {
                    view: Box::new(halves),
                    alignment: Alignment::CENTER,
                    bleeds: false,
                }),
                child: Box::new(Node {
                    kind: NodeKind::Stepper,
                    span,
                }),
            },
            span,
        };
        let spacer = Node {
            kind: NodeKind::Spacer { min_length: None },
            span,
        };
        row(span, Some(ROW_SPACING), vec![label, spacer, pill])
    }

    /// `.symbolRenderingMode(.mode)` on a symbol.
    pub(super) fn symbol_mode(&mut self, base: &Node, value: Syntax) -> Option<NodeKind> {
        let NodeKind::Symbol {
            name, resizable, ..
        } = &base.kind
        else {
            return None;
        };
        let mode = match super::literal::member_of(self.text(value), &["SymbolRenderingMode"])? {
            "monochrome" => symbol_mode::MONOCHROME,
            "hierarchical" => symbol_mode::HIERARCHICAL,
            "palette" => symbol_mode::PALETTE,
            "multicolor" => symbol_mode::MULTICOLOR,
            _ => return None,
        };
        Some(NodeKind::Symbol {
            name: name.clone(),
            mode,
            resizable: *resizable,
        })
    }

    /// `.resizable()` on a symbol.
    pub(super) fn resizable(&mut self, base: &Node, arguments: &Arguments) -> Option<NodeKind> {
        let NodeKind::Symbol { name, mode, .. } = &base.kind else {
            return None;
        };
        arguments.values.is_empty().then(|| NodeKind::Symbol {
            name: name.clone(),
            mode: *mode,
            resizable: true,
        })
    }
}

/// An `HStack` with centred alignment.
fn row(span: Span, spacing: Option<f32>, children: Vec<Node>) -> Node {
    Node {
        kind: NodeKind::Stack {
            axis: Axis::Horizontal,
            spacing,
            alignment: Alignment::CENTER,
            children,
        },
        span,
    }
}
