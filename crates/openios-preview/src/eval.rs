//! Syntax tree → [`Node`] tree, evaluating literals only (spec §5).

use tree_sitter::{Node as Syntax, Tree};

use crate::diag::{self, Diagnostics};
use crate::ir::{Node, NodeKind, Span};

/// The evaluated body of one view struct.
#[derive(Debug)]
pub(crate) struct View {
    pub name: String,
    pub root: Node,
}

const MAX_SYNTAX_ERRORS: usize = 10;

/// Evaluates the requested view. Returns `None` after reporting an error.
pub(crate) fn eval_file(
    tree: &Tree,
    source: &str,
    wanted: Option<&str>,
    diags: &mut Diagnostics,
) -> Option<View> {
    let mut eval = Evaluator { source, diags };
    let root = tree.root_node();
    if root.has_error() {
        eval.report_syntax_errors(root);
        return None;
    }
    let (name, declaration) = eval.find_view(root, wanted)?;
    let Some(body) = eval.body_of(declaration) else {
        let span = eval.span(declaration);
        eval.diags.error(
            diag::MISSING_BODY,
            span,
            format!("view '{name}' has no 'var body: some View {{ ... }}'"),
        );
        return None;
    };
    let root = eval.body(body);
    Some(View { name, root })
}

fn children(node: Syntax<'_>) -> Vec<Syntax<'_>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).collect()
}

/// Named children without comments.
fn named_children(node: Syntax<'_>) -> Vec<Syntax<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|child| !child.is_extra())
        .collect()
}

fn child_of_kind<'t>(node: Syntax<'t>, kind: &str) -> Option<Syntax<'t>> {
    children(node).into_iter().find(|c| c.kind() == kind)
}

/// Splits `target.member` into the target and the `.member` suffix.
fn navigation(node: Syntax<'_>) -> Option<(Syntax<'_>, Syntax<'_>)> {
    Some((
        node.child_by_field_name("target")?,
        node.child_by_field_name("suffix")?,
    ))
}

/// The leading identifier-like part of a snippet, used to name placeholders.
fn leading_name(snippet: &str) -> String {
    let name: String = snippet
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '#'))
        .collect();
    if name.is_empty() {
        "expression".to_string()
    } else {
        name
    }
}

/// Resolves the escapes of a single-line Swift string literal, quotes included.
fn unescape(literal: &str) -> Option<String> {
    let inner = literal.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            c @ ('\\' | '"' | '\'') => c,
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let hex: String = chars.by_ref().take_while(|&c| c != '}').collect();
                char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
            }
            _ => return None,
        });
    }
    Some(out)
}

fn looks_like_markdown(text: &str) -> bool {
    ["`", "](", "~~", "__"].iter().any(|m| text.contains(m)) || text.matches('*').count() >= 2
}

fn placeholder(name: &str, span: Span) -> Node {
    Node {
        kind: NodeKind::Placeholder {
            name: name.to_string(),
        },
        span,
    }
}

struct Evaluator<'a> {
    source: &'a str,
    diags: &'a mut Diagnostics,
}

impl<'a> Evaluator<'a> {
    fn text(&self, node: Syntax) -> &'a str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    fn span(&self, node: Syntax) -> Span {
        let before = self.source.get(..node.start_byte()).unwrap_or_default();
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        Span {
            line: node.start_position().row as u32 + 1,
            col: before[line_start..].chars().count() as u32 + 1,
        }
    }

    fn report_syntax_errors(&mut self, root: Syntax) {
        let mut stack = vec![root];
        let mut count = 0;
        while let Some(node) = stack.pop() {
            if node.is_error() || node.is_missing() {
                let message = if node.is_missing() {
                    format!("syntax error: missing '{}'", node.kind())
                } else {
                    "syntax error".to_string()
                };
                let span = self.span(node);
                self.diags.error(diag::SYNTAX_ERROR, span, message);
                count += 1;
                if count == MAX_SYNTAX_ERRORS {
                    return;
                }
            } else if node.has_error() {
                stack.extend(children(node).into_iter().rev());
            }
        }
        if count == 0 {
            let span = self.span(root);
            self.diags.error(diag::SYNTAX_ERROR, span, "syntax error");
        }
    }

    /// The first `struct X: View` in document order, or the one named `wanted`.
    fn find_view<'t>(
        &mut self,
        root: Syntax<'t>,
        wanted: Option<&str>,
    ) -> Option<(String, Syntax<'t>)> {
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if self.is_view_struct(node) {
                if let Some(name) = node.child_by_field_name("name") {
                    let name = self.text(name);
                    if wanted.is_none_or(|w| w == name) {
                        return Some((name.to_string(), node));
                    }
                }
            }
            stack.extend(named_children(node).into_iter().rev());
        }
        let message = match wanted {
            Some(name) => format!("no 'struct {name}: View' found"),
            None => "no 'struct <Name>: View' found".to_string(),
        };
        let span = Span { line: 1, col: 1 };
        self.diags.error(diag::VIEW_NOT_FOUND, span, message);
        None
    }

    fn is_view_struct(&self, node: Syntax) -> bool {
        node.kind() == "class_declaration"
            && node
                .child_by_field_name("declaration_kind")
                .is_some_and(|k| k.kind() == "struct")
            && children(node).into_iter().any(|c| {
                c.kind() == "inheritance_specifier"
                    && matches!(self.text(c), "View" | "SwiftUI.View")
            })
    }

    /// The `statements` of `var body`, or the enclosing block if it is empty.
    fn body_of<'t>(&self, declaration: Syntax<'t>) -> Option<Syntax<'t>> {
        let members = declaration.child_by_field_name("body")?;
        let computed = named_children(members)
            .into_iter()
            .filter(|m| m.kind() == "property_declaration")
            .find(|m| {
                m.child_by_field_name("name")
                    .is_some_and(|n| self.text(n) == "body")
            })?
            .child_by_field_name("computed_value")?;
        let block = child_of_kind(computed, "computed_getter").unwrap_or(computed);
        Some(child_of_kind(block, "statements").unwrap_or(block))
    }

    fn body(&mut self, body: Syntax) -> Node {
        let span = self.span(body);
        let mut views = Vec::new();
        if body.kind() == "statements" {
            for statement in named_children(body) {
                views.extend(self.statement(statement));
            }
        }
        let mut views = views.into_iter();
        match (views.next(), views.next()) {
            (Some(only), None) => only,
            (None, _) => {
                self.diags.warning(
                    diag::UNSUPPORTED_VIEW,
                    span,
                    "empty view body is unsupported",
                );
                placeholder("EmptyView", span)
            }
            (Some(_), Some(second)) => {
                self.diags.warning(
                    diag::MULTIPLE_VIEWS,
                    second.span,
                    "multiple top-level views in body are unsupported (none rendered)",
                );
                placeholder("multiple views", span)
            }
        }
    }

    fn statement(&mut self, node: Syntax) -> Option<Node> {
        match node.kind() {
            "property_declaration" => {
                let span = self.span(node);
                self.diags.warning(
                    diag::IGNORED_DECLARATION,
                    span,
                    "declarations inside body are unsupported (ignored)",
                );
                None
            }
            "control_transfer_statement" if self.text(node).starts_with("return") => {
                Some(match node.child_by_field_name("result") {
                    Some(result) => self.view(result),
                    None => self.unsupported_view(node, "return"),
                })
            }
            _ => Some(self.view(node)),
        }
    }

    /// Evaluates a view expression: a base view followed by a modifier chain.
    fn view(&mut self, expression: Syntax) -> Node {
        let mut modifiers = Vec::new();
        let mut node = expression;
        let base = loop {
            match node.kind() {
                "call_expression" => {
                    let callee = named_children(node).first().copied();
                    let (Some(callee), Some(suffix)) = (callee, child_of_kind(node, "call_suffix"))
                    else {
                        break self.unsupported_expression(node);
                    };
                    match callee.kind() {
                        "simple_identifier" => {
                            break self.constructor(node, self.text(callee), suffix)
                        }
                        "navigation_expression" => {
                            let Some((target, member)) = navigation(callee) else {
                                break self.unsupported_expression(node);
                            };
                            if target.kind() == "simple_identifier" {
                                let owner = self.text(target);
                                if owner == "SwiftUI" {
                                    break self.constructor(node, self.member_name(member), suffix);
                                }
                                // `Type.make()` is a static call, not a modifier.
                                if owner.starts_with(char::is_uppercase) {
                                    break self.unsupported_expression(callee);
                                }
                            }
                            modifiers.push(member);
                            node = target;
                        }
                        _ => break self.unsupported_expression(node),
                    }
                }
                "navigation_expression" => match navigation(node) {
                    Some((target, member)) if target.kind() == "call_expression" => {
                        modifiers.push(member);
                        node = target;
                    }
                    _ => break self.unsupported_expression(node),
                },
                _ => break self.unsupported_expression(node),
            }
        };
        for member in modifiers.into_iter().rev() {
            let span = self.span(member);
            let name = self.member_name(member);
            self.diags.warning(
                diag::UNSUPPORTED_MODIFIER,
                span,
                format!("unsupported modifier '.{name}' (ignored)"),
            );
        }
        base
    }

    fn member_name(&self, member: Syntax) -> &'a str {
        self.text(member).trim_start_matches('.').trim()
    }

    fn unsupported_expression(&mut self, node: Syntax) -> Node {
        let name = leading_name(self.text(node));
        self.unsupported_view(node, &name)
    }

    fn unsupported_view(&mut self, node: Syntax, name: &str) -> Node {
        let span = self.span(node);
        self.diags.warning(
            diag::UNSUPPORTED_VIEW,
            span,
            format!("unsupported view '{name}'"),
        );
        placeholder(name, span)
    }

    fn constructor(&mut self, call: Syntax, name: &str, suffix: Syntax) -> Node {
        if name != "Text" {
            return self.unsupported_view(call, name);
        }
        let span = self.span(call);
        match self.string_argument(suffix) {
            Ok(content) => {
                if looks_like_markdown(&content) {
                    self.diags.warning(
                        diag::MARKDOWN_NOT_INTERPRETED,
                        span,
                        "Markdown in Text is not interpreted (shown literally)",
                    );
                }
                Node {
                    kind: NodeKind::Text { content },
                    span,
                }
            }
            Err((code, message)) => {
                self.diags.warning(code, span, message);
                placeholder("Text", span)
            }
        }
    }

    /// The value of `Text`'s only supported form: one unlabeled string literal.
    fn string_argument(&self, suffix: Syntax) -> Result<String, (&'static str, &'static str)> {
        const UNSUPPORTED: (&str, &str) = (
            diag::UNSUPPORTED_ARGUMENT,
            "unsupported arguments to 'Text' (only one plain string literal is supported)",
        );
        let [arguments] = named_children(suffix)[..] else {
            return Err(UNSUPPORTED);
        };
        if arguments.kind() != "value_arguments" {
            return Err(UNSUPPORTED);
        }
        let [argument] = named_children(arguments)[..] else {
            return Err(UNSUPPORTED);
        };
        // A label would be a second named child.
        let [value] = named_children(argument)[..] else {
            return Err(UNSUPPORTED);
        };
        if value.kind() != "line_string_literal" {
            return Err(UNSUPPORTED);
        }
        if child_of_kind(value, "interpolated_expression").is_some() {
            return Err((
                diag::UNSUPPORTED_INTERPOLATION,
                "string interpolation is unsupported",
            ));
        }
        unescape(self.text(value)).ok_or((
            diag::UNSUPPORTED_ARGUMENT,
            "unsupported escape sequence in string literal",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Diagnostic;

    fn eval(source: &str, wanted: Option<&str>) -> (Option<View>, Vec<Diagnostic>) {
        let tree = crate::parse::parse(source).unwrap();
        let mut diags = Diagnostics::new("t.swift");
        let view = eval_file(&tree, source, wanted, &mut diags);
        (view, diags.into_vec())
    }

    /// Evaluates `body` placed on its own line 3, column 1.
    fn eval_body(body: &str) -> (NodeKind, Vec<(&'static str, u32, u32)>) {
        let source = format!("struct V: View {{\nvar body: some View {{\n{body}\n}}\n}}\n");
        let (view, diags) = eval(&source, None);
        let found = diags.iter().map(|d| (d.code, d.line, d.col)).collect();
        (view.unwrap().root.kind, found)
    }

    fn text(content: &str) -> NodeKind {
        NodeKind::Text {
            content: content.to_string(),
        }
    }

    fn boxed(name: &str) -> NodeKind {
        NodeKind::Placeholder {
            name: name.to_string(),
        }
    }

    #[test]
    fn evaluates_a_text_literal() {
        assert_eq!(eval_body("Text(\"Merhaba\")"), (text("Merhaba"), vec![]));
        assert_eq!(eval_body("SwiftUI.Text(\"a\")"), (text("a"), vec![]));
        assert_eq!(eval_body("// c\nreturn Text(\"a\")"), (text("a"), vec![]));
    }

    #[test]
    fn evaluates_escapes() {
        let (kind, diags) = eval_body(r#"Text("a\n\"b\" \u{131}")"#);
        assert_eq!(kind, text("a\n\"b\" \u{131}"));
        assert!(diags.is_empty());
        assert_eq!(unescape(r#""\q""#), None);
        assert_eq!(unescape(r#""\u{d800}""#), None);
    }

    #[test]
    fn selects_views_by_order_or_name() {
        let source = "struct M { }\nstruct A: View { var body: some View { Text(\"a\") } }\n\
                      struct B: SwiftUI.View { var body: some View { get { Text(\"b\") } } }";
        assert_eq!(eval(source, None).0.unwrap().name, "A");
        assert_eq!(eval(source, Some("B")).0.unwrap().root.kind, text("b"));
        let (view, diags) = eval(source, Some("M"));
        assert!(view.is_none());
        assert_eq!(diags[0].code, "OI1002");
    }

    #[test]
    fn missing_body_is_an_error() {
        let (view, diags) = eval("struct A: View { }", None);
        assert!(view.is_none());
        assert_eq!(diags[0].code, "OI1003");
    }

    #[test]
    fn syntax_errors_are_located() {
        let (view, diags) = eval("struct A: View {\n", None);
        assert!(view.is_none());
        assert_eq!(diags[0].code, "OI1001");
        assert_eq!(diags[0].severity, crate::Severity::Error);
    }

    #[test]
    fn unsupported_views_become_placeholders() {
        for (body, name) in [
            ("VStack { Text(\"a\") }", "VStack"),
            ("Color.red", "Color.red"),
            ("Color.random()", "Color.random"),
            ("title", "title"),
            ("if true { Text(\"a\") }", "if"),
        ] {
            assert_eq!(
                eval_body(body),
                (boxed(name), vec![("OI2001", 3, 1)]),
                "{body}"
            );
        }
    }

    #[test]
    fn unsupported_modifiers_keep_the_child() {
        let (kind, diags) = eval_body("Text(\"a\")\n  .font(.title)\n  .bold");
        assert_eq!(kind, text("a"));
        assert_eq!(diags, [("OI2002", 4, 3), ("OI2002", 5, 3)]);
        let (kind, diags) = eval_body("Color.red.opacity(0.5)");
        assert_eq!(kind, boxed("Color.red"));
        assert_eq!(diags.len(), 2);
    }

    #[test]
    fn columns_count_characters() {
        let (_, diags) = eval_body("Text(\"\u{131}\u{15f}\").bold()");
        assert_eq!(diags, [("OI2002", 3, 11)]);
    }

    #[test]
    fn unsupported_text_arguments_are_not_guessed() {
        for body in [
            "Text(verbatim: \"a\")",
            "Text(\"a\", bundle: nil)",
            "Text(name)",
            "Text(\"a\" + \"b\")",
            "Text(#\"a\"#)",
            "Text(\"a\") { }",
            "Text()",
        ] {
            assert_eq!(
                eval_body(body),
                (boxed("Text"), vec![("OI2003", 3, 1)]),
                "{body}"
            );
        }
        assert_eq!(
            eval_body("Text(\"a \\(b)\")"),
            (boxed("Text"), vec![("OI2004", 3, 1)])
        );
    }

    #[test]
    fn markdown_is_flagged() {
        let (kind, diags) = eval_body("Text(\"**a**\")");
        assert_eq!(kind, text("**a**"));
        assert_eq!(diags, [("OI2006", 3, 1)]);
    }

    #[test]
    fn multiple_empty_and_declaring_bodies_are_diagnosed() {
        let (kind, diags) = eval_body("Text(\"a\")\nImage(\"b\")");
        assert_eq!(kind, boxed("multiple views"));
        assert_eq!(diags, [("OI2001", 4, 1), ("OI2005", 4, 1)]);
        assert_eq!(eval_body("").0, boxed("EmptyView"));
        let (kind, diags) = eval_body("let x = 1\nreturn Text(\"a\")");
        assert_eq!(kind, text("a"));
        assert_eq!(diags, [("OI1004", 3, 1)]);
    }
}
