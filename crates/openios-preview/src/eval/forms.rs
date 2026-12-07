//! `List`, `Form`, `Section`, `Picker`, `TextField`, `SecureField` and
//! `TextEditor` (P7d). The preview is one static frame, so a field shows the
//! text its literal `@State` starts with (never focused, no keyboard) and a
//! picker shows the option its selection names. A menu picker is closed.
//! A picker's and a list's style, and a field's `.roundedBorder`, are read
//! from the modifiers written right after the view. Rows are not lazy and
//! `ForEach` is not evaluated (it is reported, like everywhere else).

use tree_sitter::Node as Syntax;

use super::Evaluator;
use crate::diag;
use crate::style::{Color, ColorValue, EnvValue, Font, REGULAR};
use openios_engine::scene::nested::{Decoration, Modifier, Node, NodeKind};
use openios_engine::scene::{list_style, Alignment, Axis, Insets, Kind, Span};

/// The page behind the cards of a grouped list.
const PAGE_GRAY: Color = Color::rgb(242, 242, 247);

fn chrome(kind: Kind, children: Vec<Node>, span: Span) -> Node {
    Node {
        kind: NodeKind::Chrome { kind, children },
        span,
    }
}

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

fn secondary(node: Node) -> Node {
    let color = Color::named("secondary").unwrap_or(Color::BLACK);
    wrap(
        Modifier::Environment(EnvValue::Foreground(ColorValue::Fixed(color))),
        node,
    )
}

/// The label of a button in a form is not tinted.
fn primary(node: Node) -> Node {
    let color = Color::named("primary").unwrap_or(Color::BLACK);
    wrap(
        Modifier::Environment(EnvValue::Foreground(ColorValue::Fixed(color))),
        node,
    )
}

fn font(node: Node, size: f32, weight: u16) -> Node {
    wrap(
        Modifier::Environment(EnvValue::Font(Font::new(size, weight))),
        node,
    )
}

fn stack(axis: Axis, spacing: Option<f32>, children: Vec<Node>, span: Span) -> Node {
    Node {
        kind: NodeKind::Stack {
            axis,
            spacing,
            alignment: Alignment::CENTER,
            children,
        },
        span,
    }
}

impl Evaluator<'_> {
    /// The modifiers written right after `call`, as source text
    /// (`.pickerStyle(.segmented).padding()`), for the ones that change what
    /// a view is rather than how it is drawn.
    fn written_after(&self, call: Syntax) -> &str {
        let mut top = call;
        while let Some(parent) = top.parent() {
            let first = parent.named_child(0).map(|c| c.id());
            let chain = matches!(parent.kind(), "navigation_expression" | "call_expression")
                && first == Some(top.id());
            if !chain {
                break;
            }
            top = parent;
        }
        self.source
            .get(call.end_byte()..top.end_byte())
            .unwrap_or("")
    }

    /// One view for the views of a closure.
    fn closure_group(&mut self, span: Span, lambda: Syntax) -> Option<Node> {
        let mut views = self.closure(lambda)?;
        Some(match views.len() {
            1 => views.remove(0),
            _ => stack(Axis::Vertical, Some(0.0), views, span),
        })
    }

    /// `List { rows }` and `Form { rows }`: the sections (loose rows share
    /// one) in a scroll view over the page color.
    pub(super) fn list(&mut self, name: &str, call: Syntax, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.arguments(suffix) else {
            return self.bad_arguments(name, span);
        };
        let Some(lambda) = arguments.closure.filter(|_| arguments.values.is_empty()) else {
            return self.bad_arguments(name, span);
        };
        let Some(views) = self.closure(lambda) else {
            return self.bad_arguments(name, span);
        };
        let written = self.written_after(call);
        let style = if name == "Form" {
            list_style::INSET_GROUPED
        } else if written.contains(".listStyle(.plain)") || written.contains(".listStyle(.inset)") {
            list_style::PLAIN
        } else if written.contains(".listStyle(.grouped)") {
            list_style::GROUPED
        } else {
            list_style::INSET_GROUPED
        };
        let mut sections = Vec::new();
        let mut loose: Vec<Node> = Vec::new();
        let flush = |loose: &mut Vec<Node>, sections: &mut Vec<Node>| {
            if !loose.is_empty() {
                let rows = std::mem::take(loose);
                sections.push(chrome(
                    Kind::ListSection {
                        style,
                        header: false,
                        footer: false,
                        dark: false,
                    },
                    rows,
                    span,
                ));
            }
        };
        for view in views {
            let is_section = matches!(
                view.kind,
                NodeKind::Chrome {
                    kind: Kind::ListSection { .. },
                    ..
                }
            );
            if is_section {
                flush(&mut loose, &mut sections);
                sections.push(with_style(view, style));
            } else {
                loose.push(view);
            }
        }
        flush(&mut loose, &mut sections);
        let column = stack(Axis::Vertical, Some(0.0), sections, span);
        let bottom = if style == list_style::PLAIN {
            0.0
        } else {
            20.0
        };
        let padded = wrap(
            Modifier::Padding(Insets {
                top: 0.0,
                leading: 0.0,
                bottom,
                trailing: 0.0,
            }),
            column,
        );
        let scroll = Node {
            kind: NodeKind::ScrollView {
                horizontal: false,
                vertical: true,
                indicators: true,
                key_hash: (u64::from(span.line) << 32) | u64::from(span.col),
                content: Box::new(padded),
            },
            span,
        };
        let page = if style == list_style::PLAIN {
            Color::WHITE
        } else {
            PAGE_GRAY
        };
        wrap(
            Modifier::Background(Decoration {
                view: Box::new(Node {
                    kind: NodeKind::Color(ColorValue::Fixed(page)),
                    span,
                }),
                alignment: Alignment::CENTER,
                bleeds: true,
            }),
            scroll,
        )
    }

    /// `Section("T") { rows }`, `Section { rows } header: { } footer: { }` and
    /// `Section(header: Text("T")) { rows }`.
    pub(super) fn section(&mut self, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.bad_arguments("Section", span);
        };
        let Some(lambda) = arguments.closure else {
            return self.bad_arguments("Section", span);
        };
        let mut header = None;
        let mut footer = None;
        for &(label, value) in &arguments.values {
            match label {
                None if header.is_none() => {
                    header = Some(match self.string(self.resolve(value)) {
                        Ok(title) => self.text_node(span, title),
                        Err(problem) => self.text_problem("Section", span, problem),
                    });
                }
                Some("header") => header = self.statement(value),
                Some("footer") => footer = self.statement(value),
                _ => return self.bad_arguments("Section", span),
            }
        }
        for &(label, lambda) in &arguments.labeled {
            match label {
                "header" => header = self.closure_group(span, lambda),
                "footer" => footer = self.closure_group(span, lambda),
                _ => return self.bad_arguments("Section", span),
            }
        }
        let Some(rows) = self.closure(lambda) else {
            return self.bad_arguments("Section", span);
        };
        let mut children = Vec::new();
        let has_header = header.is_some();
        let has_footer = footer.is_some();
        // The header is small gray capitals, the footer small gray text.
        if let Some(header) = header {
            children.push(font(secondary(uppercased(header)), 13.0, REGULAR));
        }
        if let Some(footer) = footer {
            children.push(font(secondary(footer), 13.0, REGULAR));
        }
        children.extend(rows);
        chrome(
            Kind::ListSection {
                style: list_style::INSET_GROUPED,
                header: has_header,
                footer: has_footer,
                dark: false,
            },
            children,
            span,
        )
    }

    /// `TextField("placeholder", text: $s)`, `SecureField` and `TextEditor(text: $s)`.
    pub(super) fn text_input(
        &mut self,
        name: &str,
        call: Syntax,
        span: Span,
        suffix: Syntax,
    ) -> Node {
        let Some(arguments) = self.arguments(suffix) else {
            return self.bad_arguments(name, span);
        };
        if arguments.closure.is_some() {
            return self.bad_arguments(name, span);
        }
        let (mut title, mut binding, mut prompt, mut vertical) = (None, None, None, false);
        for &(label, value) in &arguments.values {
            match label {
                None if title.is_none() && name != "TextEditor" => title = Some(value),
                Some("text") => binding = Some(value),
                Some("prompt") => prompt = Some(value),
                Some("axis") => vertical = self.text(value).ends_with("vertical"),
                _ => return self.bad_arguments(name, span),
            }
        }
        let Some(binding) = binding else {
            return self.bad_arguments(name, span);
        };
        let text = match self.binding(binding).and_then(|v| self.string(v).ok()) {
            Some(text) => text,
            None => {
                self.diags.warning(
                    diag::UNSUPPORTED_ARGUMENT,
                    span,
                    format!(
                        "{name}: the binding is not a literal @State or .constant (drawn empty)"
                    ),
                );
                String::new()
            }
        };
        let placeholder = match prompt.or(title) {
            Some(value) => {
                // `prompt: Text("x")` holds the string inside a `Text`.
                let inner = self.text(value);
                let inner = inner
                    .strip_prefix("Text(")
                    .and_then(|s| s.strip_suffix(')'))
                    .and_then(|s| s.trim().strip_prefix('"')?.strip_suffix('"'))
                    .map(str::to_string);
                match (inner, self.string(self.resolve(value))) {
                    (Some(text), _) | (None, Ok(text)) => text,
                    (None, Err(_)) => String::new(),
                }
            }
            None => String::new(),
        };
        let bordered = self
            .written_after(call)
            .contains(".textFieldStyle(.roundedBorder)");
        // A button around it, as in the Swift runtime (where a tap focuses the field).
        let field = chrome(
            Kind::TextInput {
                caret: u32::try_from(text.chars().count()).unwrap_or(u32::MAX),
                text,
                placeholder,
                focused: false,
                secure: name == "SecureField",
                multiline: name == "TextEditor" || vertical,
                bordered,
            },
            Vec::new(),
            span,
        );
        Node {
            kind: NodeKind::Button {
                label: Box::new(primary(field)),
            },
            span,
        }
    }

    /// `Picker("Title", selection: $s) { options }` in the menu, segmented or
    /// inline style (the last one as a stack of rows).
    pub(super) fn picker(&mut self, call: Syntax, span: Span, suffix: Syntax) -> Node {
        let Some(arguments) = self.all_arguments(suffix) else {
            return self.bad_arguments("Picker", span);
        };
        let mut title = None;
        let mut selection = None;
        for &(label, value) in &arguments.values {
            match label {
                None if title.is_none() => title = Some(value),
                Some("selection") => selection = Some(value),
                _ => return self.bad_arguments("Picker", span),
            }
        }
        let (Some(selection), Some(lambda)) = (selection, arguments.closure) else {
            return self.bad_arguments("Picker", span);
        };
        let label = match (title, &arguments.labeled[..]) {
            (Some(title), []) => Some(match self.string(self.resolve(title)) {
                Ok(title) => self.text_node(span, title),
                Err(problem) => self.text_problem("Picker", span, problem),
            }),
            (None, &[("label", label)]) => self.closure_group(span, label),
            _ => None,
        };
        let Some(label) = label else {
            return self.bad_arguments("Picker", span);
        };
        let Some(options) = self.closure(lambda) else {
            return self.bad_arguments("Picker", span);
        };
        let wanted = self.state_text(selection);
        let chosen = wanted.and_then(|wanted| {
            options.iter().position(|option| {
                self.chrome.tags.get(&(option.span.line, option.span.col)) == Some(&wanted)
            })
        });
        let written = self.written_after(call);
        let segmented = written.contains(".pickerStyle(.segmented)");
        let inline = written.contains(".pickerStyle(.inline)");
        if segmented {
            let segments = options
                .into_iter()
                .map(|option| {
                    let span = option.span;
                    Node {
                        kind: NodeKind::Button {
                            label: Box::new(primary(font(option, 13.0, 500))),
                        },
                        span,
                    }
                })
                .collect();
            return chrome(
                Kind::Segmented {
                    selected: chosen.map_or(u32::MAX, |i| i as u32),
                    dark: false,
                },
                segments,
                span,
            );
        }
        if inline {
            let rows = options
                .into_iter()
                .enumerate()
                .map(|(i, option)| {
                    let span = option.span;
                    let mut parts = vec![
                        primary(option),
                        Node {
                            kind: NodeKind::Spacer { min_length: None },
                            span,
                        },
                    ];
                    if Some(i) == chosen {
                        parts.push(font(self.symbol(span, "checkmark".to_string()), 15.0, 600));
                    }
                    Node {
                        kind: NodeKind::Button {
                            label: Box::new(stack(Axis::Horizontal, Some(8.0), parts, span)),
                        },
                        span,
                    }
                })
                .collect();
            return stack(Axis::Vertical, Some(0.0), rows, span);
        }
        // The menu style: the title, the chosen option and a chevron.
        let mut value = Vec::new();
        if let Some(option) = chosen.and_then(|i| options.get(i)) {
            value.push(secondary(option.clone()));
        }
        value.push(secondary(font(
            self.symbol(span, "chevron.up.chevron.down".to_string()),
            13.0,
            600,
        )));
        let spacer = Node {
            kind: NodeKind::Spacer { min_length: None },
            span,
        };
        let row = stack(
            Axis::Horizontal,
            Some(8.0),
            vec![
                primary(label),
                spacer,
                stack(Axis::Horizontal, Some(6.0), value, span),
            ],
            span,
        );
        Node {
            kind: NodeKind::Button {
                label: Box::new(row),
            },
            span,
        }
    }
}

/// A section takes the style of the list around it.
fn with_style(mut section: Node, style: u8) -> Node {
    if let NodeKind::Chrome {
        kind: Kind::ListSection { style: own, .. },
        ..
    } = &mut section.kind
    {
        *own = style;
    }
    section
}

/// Headers are capitals (a `Text` is the only header the preview can change).
fn uppercased(mut node: Node) -> Node {
    if let NodeKind::Text { content } = &mut node.kind {
        *content = content.to_uppercase();
    }
    node
}
