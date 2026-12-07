//! `NavigationStack`, `NavigationLink`, `TabView` and the presentation
//! modifiers (P7c). The preview shows one static frame, so it shows the root of
//! a stack (a link is a button that goes nowhere), the first tab (or the one a
//! literal selection names) and what a literal `@State` flag says is presented.

use std::collections::HashMap;

use tree_sitter::Node as Syntax;

use super::literal::member_of;
use super::{named_children, placeholder, Arguments, Evaluator};
use crate::diag;
use crate::style::{Color, ColorValue, EnvValue, Font, REGULAR, SEMIBOLD};
use openios_engine::scene::nested::{Modifier, Node, NodeKind};
use openios_engine::scene::{Kind, ModalStyle, Span};

/// What the views inside a stack or a tab view left behind for it.
#[derive(Default)]
pub(super) struct Pending {
    title: Option<String>,
    large: Option<bool>,
    /// `.tag(x)` by the span of the tagged view.
    pub(super) tags: HashMap<(u32, u32), String>,
    /// Spans of the cancel buttons seen while evaluating dialog actions.
    pub(super) cancel: Vec<Span>,
    /// Whether the actions of an alert or dialog are being evaluated.
    pub(super) in_dialog: bool,
    noted_link: bool,
}

/// Gray used for the title and message of a confirmation dialog.
const DIALOG_GRAY: Color = Color::rgb(0x8E, 0x8E, 0x93);

fn wrap(modifier: Modifier, child: Node) -> Node {
    let span = child.span;
    Node {
        kind: NodeKind::Modified {
            modifier,
            child: Box::new(child),
        },
        span,
    }
}

fn chrome(kind: Kind, children: Vec<Node>, span: Span) -> Node {
    Node {
        kind: NodeKind::Chrome { kind, children },
        span,
    }
}

/// Text with the font and color a dialog gives its parts.
fn styled(node: Node, size: f32, weight: u16, color: Color) -> Node {
    let node = wrap(
        Modifier::Environment(EnvValue::Foreground(ColorValue::Fixed(color))),
        node,
    );
    wrap(
        Modifier::Environment(EnvValue::Font(Font::new(size, weight))),
        node,
    )
}

/// One view for a list of views: the only one, or a stack.
fn group(mut views: Vec<Node>, span: Span) -> Node {
    if views.len() == 1 {
        return views.remove(0);
    }
    Node {
        kind: NodeKind::Stack {
            axis: openios_engine::scene::Axis::Vertical,
            spacing: Some(0.0),
            alignment: openios_engine::scene::Alignment::CENTER,
            children: views,
        },
        span,
    }
}

impl Evaluator<'_> {
    pub(super) fn navigation_stack(&mut self, name: &str, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.arguments(suffix) else {
            return self.bad_arguments(name, span);
        };
        // A `path:` binding is state the preview cannot know.
        let plain = arguments
            .values
            .iter()
            .all(|&(label, _)| label == Some("path"));
        let Some(lambda) = arguments.closure.filter(|_| plain) else {
            return self.bad_arguments(name, span);
        };
        let saved = (self.chrome.title.take(), self.chrome.large.take());
        let views = self.closure(lambda);
        let (title, large) = (self.chrome.title.take(), self.chrome.large.take());
        (self.chrome.title, self.chrome.large) = saved;
        let Some(views) = views else {
            return self.bad_arguments(name, span);
        };
        let content = group(views, span);
        chrome(
            Kind::NavPage {
                title,
                large: large.unwrap_or(true),
                leading: false,
                trailing: false,
            },
            vec![content],
            span,
        )
    }

    pub(super) fn navigation_link(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.bad_arguments("NavigationLink", span);
        };
        let title = arguments
            .values
            .iter()
            .find(|&&(label, _)| label.is_none())
            .map(|&(_, value)| value);
        let has_target = arguments
            .values
            .iter()
            .any(|&(label, _)| matches!(label, Some("destination" | "value")));
        let label = match (title, arguments.labeled.as_slice(), arguments.closure) {
            (Some(title), _, _) => match self.string(title) {
                Ok(content) => Some(self.text_node(span, content)),
                Err(_) => None,
            },
            (None, [("label", lambda)], _) => self.closure(*lambda).map(|v| group(v, span)),
            (None, [], Some(lambda)) if has_target => self.closure(lambda).map(|v| group(v, span)),
            _ => None,
        };
        let Some(label) = label else {
            return self.bad_arguments("NavigationLink", span);
        };
        if !self.chrome.noted_link {
            self.chrome.noted_link = true;
            self.diags.warning(
                diag::NAVIGATION_STATIC,
                span,
                "the destination of a NavigationLink is not shown (the preview is one static frame)",
            );
        }
        Node {
            kind: NodeKind::Button {
                label: Box::new(label),
            },
            span,
        }
    }

    pub(super) fn tab_view(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.arguments(suffix) else {
            return self.bad_arguments("TabView", span);
        };
        let selection = match arguments.values[..] {
            [] => None,
            [(Some("selection"), value)] => Some(value),
            _ => return self.bad_arguments("TabView", span),
        };
        let Some(views) = arguments.closure.and_then(|lambda| self.closure(lambda)) else {
            return self.bad_arguments("TabView", span);
        };
        if views.is_empty() {
            return self.bad_arguments("TabView", span);
        }
        // (page, title, icon, tag)
        let mut tabs = Vec::new();
        for view in views {
            let tag = self
                .chrome
                .tags
                .get(&(view.span.line, view.span.col))
                .cloned();
            match view.kind {
                NodeKind::Chrome {
                    kind: Kind::TabItem { title, icon, .. },
                    mut children,
                } if children.len() == 1 => tabs.push((children.remove(0), title, icon, tag)),
                _ => tabs.push((view, String::new(), None, tag)),
            }
        }
        let wanted = selection.and_then(|value| self.state_text(value));
        let selected = wanted
            .and_then(|wanted| {
                tabs.iter()
                    .position(|(_, _, _, tag)| tag.as_deref() == Some(wanted.as_str()))
                    .or_else(|| wanted.parse::<usize>().ok().filter(|&i| i < tabs.len()))
            })
            .unwrap_or(0);
        let mut children = Vec::new();
        let mut items = Vec::new();
        for (i, (page, title, icon, _)) in tabs.into_iter().enumerate() {
            if i == selected {
                children.push(page);
            }
            items.push(Node {
                kind: NodeKind::Button {
                    label: Box::new(chrome(
                        Kind::TabItem {
                            title,
                            icon,
                            selected: i == selected,
                        },
                        Vec::new(),
                        span,
                    )),
                },
                span,
            });
        }
        children.extend(items);
        chrome(
            Kind::TabView {
                selected: selected as u32,
            },
            children,
            span,
        )
    }

    /// The literal a `@State` reference or a literal stands for, as source text.
    pub(super) fn state_text(&self, value: Syntax) -> Option<String> {
        let text = self.text(value).trim();
        let name = text.strip_prefix('$').unwrap_or(text);
        match self.state_source(name) {
            Some(literal) => Some(literal.trim().trim_matches('"').to_string()),
            None if name == text => Some(text.trim_matches('"').to_string()),
            None => None,
        }
    }

    /// `.navigationTitle`, `.tabItem`, `.sheet` and the other modifiers of this
    /// module; the unchanged `base` if `name` is none of them.
    pub(super) fn chrome_modifier(
        &mut self,
        base: Node,
        name: &str,
        span: Span,
        suffix: Option<Syntax>,
    ) -> Result<Node, Node> {
        let Some(suffix) = suffix else {
            return Err(base);
        };
        match name {
            "navigationTitle" => {
                match self.arguments(suffix).as_ref().map(|a| &a.values[..]) {
                    Some(&[(None, value)]) => match self.string(value) {
                        Ok(title) => self.chrome.title = Some(title),
                        Err(_) => self.diags.warning(
                            diag::UNSUPPORTED_ARGUMENT,
                            span,
                            "only a plain string is supported in '.navigationTitle' (ignored)",
                        ),
                    },
                    _ => self.diags.warning(
                        diag::UNSUPPORTED_ARGUMENT,
                        span,
                        "unsupported arguments to '.navigationTitle' (ignored)",
                    ),
                }
                Ok(base)
            }
            "navigationBarTitleDisplayMode" => {
                if let Some(&[(None, value)]) =
                    self.arguments(suffix).as_ref().map(|a| &a.values[..])
                {
                    match member_of(
                        self.text(value),
                        &["NavigationBarItem.TitleDisplayMode", "TitleDisplayMode"],
                    ) {
                        Some("inline") => self.chrome.large = Some(false),
                        Some("large" | "automatic") => self.chrome.large = Some(true),
                        _ => {}
                    }
                }
                Ok(base)
            }
            // What the preview cannot push is not drawn: nothing to report.
            "navigationDestination" | "navigationBarBackButtonHidden" => Ok(base),
            // Styles are read where the view is built (see `forms.rs`); the rest only matters
            // while the view is used.
            "pickerStyle"
            | "listStyle"
            | "textFieldStyle"
            | "focused"
            | "onSubmit"
            | "submitLabel"
            | "autocorrectionDisabled"
            | "textInputAutocapitalization"
            | "keyboardType" => Ok(base),
            "tag" => {
                if let Some(&[(None, value)]) =
                    self.arguments(suffix).as_ref().map(|a| &a.values[..])
                {
                    let text = self.text(value).trim().trim_matches('"').to_string();
                    self.chrome
                        .tags
                        .insert((base.span.line, base.span.col), text);
                }
                Ok(base)
            }
            "tabItem" => {
                let Some(lambda) = self.arguments(suffix).and_then(|a| a.closure) else {
                    return Err(base);
                };
                let (title, icon) = self.tab_label(lambda);
                let span = base.span;
                Ok(chrome(
                    Kind::TabItem {
                        title: title.unwrap_or_default(),
                        icon,
                        selected: false,
                    },
                    vec![base],
                    span,
                ))
            }
            "sheet" | "fullScreenCover" | "alert" | "confirmationDialog" => {
                Ok(self.presentation(base, name, span, suffix))
            }
            _ => Err(base),
        }
    }

    /// The title and the SF Symbol name written in a `.tabItem` closure: `Label`,
    /// `Text` and `Image(systemName:)`.
    fn tab_label(&mut self, lambda: Syntax) -> (Option<String>, Option<String>) {
        let (mut title, mut icon) = (None, None);
        let mut stack = vec![lambda];
        while let Some(node) = stack.pop() {
            if node.kind() == "call_expression" {
                let callee = named_children(node).first().map(|c| self.text(*c));
                if let (Some(callee), Some(suffix)) = (
                    callee,
                    node.children(&mut node.walk())
                        .find(|c| c.kind() == "call_suffix"),
                ) {
                    let arguments = self.arguments(suffix);
                    let strings: Vec<(Option<&str>, String)> = arguments
                        .iter()
                        .flat_map(|a| a.values.iter())
                        .filter_map(|&(label, value)| Some((label, self.string(value).ok()?)))
                        .collect();
                    match callee {
                        "Label" => {
                            title = title.or_else(|| {
                                strings
                                    .iter()
                                    .find(|(l, _)| l.is_none())
                                    .map(|(_, s)| s.clone())
                            });
                            icon = icon.or_else(|| {
                                strings
                                    .iter()
                                    .find(|(l, _)| *l == Some("systemImage"))
                                    .map(|(_, s)| s.clone())
                            });
                        }
                        "Text" => {
                            title = title.or_else(|| strings.first().map(|(_, s)| s.clone()));
                        }
                        "Image" => {
                            icon = icon.or_else(|| {
                                strings
                                    .iter()
                                    .find(|(l, _)| *l == Some("systemName"))
                                    .map(|(_, s)| s.clone())
                            });
                        }
                        _ => {}
                    }
                    continue;
                }
            }
            stack.extend(named_children(node).into_iter().rev());
        }
        (title, icon)
    }

    /// Whether the `isPresented:` (or `item:`) argument says "shown": a literal
    /// `@State`; anything else is reported and counts as not shown.
    fn is_shown(&mut self, arguments: &Arguments, span: Span, name: &str) -> bool {
        let flag = arguments
            .values
            .iter()
            .find(|&&(label, _)| matches!(label, Some("isPresented" | "item")));
        let shown = flag.and_then(|&(label, value)| {
            let text = self.state_text(value)?;
            Some(if label == Some("item") {
                text != "nil"
            } else {
                text == "true"
            })
        });
        if shown.is_none() {
            self.diags.warning(
                diag::NAVIGATION_STATIC,
                span,
                format!("'.{name}' is only shown when its state is a literal (not shown)"),
            );
        }
        shown.unwrap_or(false)
    }

    fn presentation(&mut self, base: Node, name: &str, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            self.diags.warning(
                diag::UNSUPPORTED_ARGUMENT,
                span,
                format!("unsupported arguments to '.{name}' (ignored)"),
            );
            return base;
        };
        if !self.is_shown(&arguments, span, name) {
            return base;
        }
        let at = base.span;
        let presented = if matches!(name, "sheet" | "fullScreenCover") {
            let Some(views) = arguments.closure.and_then(|lambda| self.closure(lambda)) else {
                self.diags.warning(
                    diag::UNSUPPORTED_ARGUMENT,
                    span,
                    format!("unsupported content in '.{name}' (not shown)"),
                );
                return base;
            };
            let style = if name == "sheet" {
                ModalStyle::Sheet
            } else {
                ModalStyle::Cover
            };
            (style, group(views, at), name == "sheet")
        } else {
            let Some(dialog) = self.dialog(&arguments, name == "confirmationDialog", span) else {
                return base;
            };
            let style = if name == "alert" {
                ModalStyle::Alert
            } else {
                ModalStyle::ActionSheet
            };
            (style, dialog, name == "confirmationDialog")
        };
        chrome(
            Kind::Modal {
                style: presented.0,
                detent: 0.0,
                dismiss: presented.2,
            },
            vec![base, presented.1],
            at,
        )
    }

    /// The body of an alert or confirmation dialog.
    fn dialog(&mut self, arguments: &Arguments, action_sheet: bool, span: Span) -> Option<Node> {
        let title = arguments
            .values
            .iter()
            .find(|&&(label, _)| label.is_none())
            .and_then(|&(_, value)| self.string(value).ok())?;
        let title_visible = !action_sheet
            || arguments.values.iter().any(|&(label, value)| {
                label == Some("titleVisibility") && self.text(value).ends_with("visible")
            });
        self.chrome.in_dialog = true;
        self.chrome.cancel.clear();
        let actions = arguments
            .closure
            .map_or(Some(Vec::new()), |lambda| self.closure(lambda));
        let cancels = std::mem::take(&mut self.chrome.cancel);
        self.chrome.in_dialog = false;
        let mut buttons = actions?;
        let message = arguments
            .labeled
            .iter()
            .find(|&&(label, _)| label == "message")
            .and_then(|&(_, lambda)| self.closure(lambda))
            .unwrap_or_default();

        let primary = if action_sheet {
            DIALOG_GRAY
        } else {
            Color::BLACK
        };
        let mut kids = Vec::new();
        let show_title = !title.is_empty() && title_visible;
        if show_title {
            let text = self.text_node(span, title);
            kids.push(if action_sheet {
                styled(text, 13.0, SEMIBOLD, DIALOG_GRAY)
            } else {
                styled(text, 17.0, SEMIBOLD, Color::BLACK)
            });
        }
        let has_message = !message.is_empty();
        if has_message {
            kids.push(styled(group(message, span), 13.0, REGULAR, primary));
        }
        // The cancel button goes last (a confirmation dialog adds one when there
        // is none); an alert shows it first of two. A lone default button is
        // added when an alert has none.
        let cancel = buttons.iter().position(|b| cancels.contains(&b.span));
        let auto = |text: &str, evaluator: &mut Self| Node {
            kind: NodeKind::Button {
                label: Box::new(wrap(
                    Modifier::Environment(EnvValue::Font(Font::new(17.0, SEMIBOLD))),
                    evaluator.text_node(span, text.to_string()),
                )),
            },
            span,
        };
        if action_sheet {
            match cancel {
                Some(i) => {
                    let item = buttons.remove(i);
                    buttons.push(item);
                }
                None => buttons.push(auto("Cancel", self)),
            }
        } else if buttons.is_empty() {
            buttons.push(auto("OK", self));
        } else if let Some(i) = cancel.filter(|_| buttons.len() > 1) {
            let item = buttons.remove(i);
            if buttons.len() == 1 {
                buttons.insert(0, item);
            } else {
                buttons.push(item);
            }
        }
        kids.extend(buttons);
        Some(chrome(
            Kind::Dialog {
                action_sheet,
                title: show_title,
                message: has_message,
                cancel_last: action_sheet,
            },
            kids,
            span,
        ))
    }

    /// The role argument of a `Button`: wraps the label for `.destructive` and
    /// (inside a dialog) `.cancel`. `false` if the role is not one we know.
    pub(super) fn button_role(&mut self, value: Syntax, label: &mut Node, span: Span) -> bool {
        let role = match member_of(self.text(value), &["ButtonRole"]) {
            Some(role) => role,
            None => return false,
        };
        let placeholder_label = placeholder("", span);
        match role {
            "destructive" => {
                let inner = std::mem::replace(label, placeholder_label);
                *label = wrap(
                    Modifier::Environment(EnvValue::Foreground(ColorValue::Fixed(Color::rgb(
                        0xFF, 0x3B, 0x30,
                    )))),
                    inner,
                );
            }
            "cancel" => {
                self.chrome.cancel.push(span);
                if self.chrome.in_dialog {
                    let inner = std::mem::replace(label, placeholder_label);
                    *label = wrap(
                        Modifier::Environment(EnvValue::FontWeight(Some(SEMIBOLD))),
                        inner,
                    );
                }
            }
            _ => {}
        }
        true
    }
}
