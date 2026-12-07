//! `Button` and `Divider`.

use tree_sitter::Node as Syntax;

use super::{placeholder, Arguments, Evaluator, StringProblem};
use crate::diag;
use openios_engine::scene::nested::{Node, NodeKind};
use openios_engine::scene::{Alignment, Axis, Span};

/// Where the label of a button comes from.
enum Label<'t> {
    Title(Syntax<'t>),
    Views(Syntax<'t>),
}

/// The label of `Button("t") {}`, `Button("t", action:)`,
/// `Button(action:) {}`, `Button(action:label:)` or `Button {} label: {}`;
/// `None` for any other form. A `role:` is ignored here.
fn label_of<'t>(arguments: &Arguments<'_, 't>) -> Option<Label<'t>> {
    let (mut title, mut action, mut label) = (None, None, None);
    for &(name, value) in &arguments.values {
        let slot = match name {
            None => &mut title,
            Some("action") => &mut action,
            Some("label") => &mut label,
            Some("role") => continue,
            Some(_) => return None,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    let closure = arguments.closure;
    let labeled = match arguments.labeled[..] {
        [] => None,
        [("label", closure)] => Some(closure),
        _ => return None,
    };
    match (title, action) {
        // The action is the only other thing a titled button takes.
        (Some(title), action) => {
            let one_action = action.is_some() != closure.is_some();
            (one_action && label.is_none() && labeled.is_none()).then_some(Label::Title(title))
        }
        (None, Some(_)) => match (closure, label, labeled) {
            (Some(views), None, None) | (None, Some(views), None) => Some(Label::Views(views)),
            _ => None,
        },
        (None, None) => match (closure, label, labeled) {
            (Some(_action), None, Some(views)) => Some(Label::Views(views)),
            _ => None,
        },
    }
}

impl Evaluator<'_> {
    /// Actions are never run, so their closures are not even read.
    pub(super) fn button(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.unsupported_button(span);
        };
        let mut label = match label_of(&arguments) {
            Some(Label::Title(title)) => match self.string(title) {
                Ok(content) => self.text_node(span, content),
                Err(problem @ (StringProblem::Interpolation | StringProblem::Escape)) => {
                    self.text_problem("Button", span, problem)
                }
                Err(StringProblem::Form) => return self.unsupported_button(span),
            },
            Some(Label::Views(lambda)) => match self.closure(lambda) {
                Some(mut views) if views.len() == 1 => views.remove(0),
                // Several views in a label are laid out side by side.
                Some(views) if !views.is_empty() => Node {
                    kind: NodeKind::Stack {
                        axis: Axis::Horizontal,
                        spacing: None,
                        alignment: Alignment::CENTER,
                        children: views,
                    },
                    span,
                },
                _ => return self.unsupported_button(span),
            },
            None => return self.unsupported_button(span),
        };
        if let Some(&(_, role)) = arguments
            .values
            .iter()
            .find(|&&(name, _)| name == Some("role"))
        {
            if !self.button_role(role, &mut label, span) {
                self.diags.warning(
                    diag::UNSUPPORTED_ARGUMENT,
                    span,
                    "unsupported button role (drawn as a default button)",
                );
            }
        }
        Node {
            kind: NodeKind::Button {
                label: Box::new(label),
            },
            span,
        }
    }

    fn unsupported_button(&mut self, span: Span) -> Node {
        self.diags.warning(
            diag::UNSUPPORTED_ARGUMENT,
            span,
            "unsupported arguments to 'Button'",
        );
        placeholder("Button", span)
    }

    pub(super) fn divider(&mut self, suffix: Syntax) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        (arguments.values.is_empty() && arguments.closure.is_none()).then_some(NodeKind::Divider)
    }
}
