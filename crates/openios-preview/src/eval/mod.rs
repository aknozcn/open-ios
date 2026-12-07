//! Syntax tree → [`Node`] tree, evaluating literals only (spec §5).

mod chrome;
mod controls;
mod forms;
mod geometry;
mod guide_expr;
mod literal;
mod modifiers;
mod scroll;
mod state;
mod system;
#[cfg(test)]
mod tests_forms;
#[cfg(test)]
mod tests_m3;
#[cfg(test)]
mod tests_system;

use tree_sitter::{Node as Syntax, Tree};

use crate::diag::{self, Diagnostics};
use crate::style::ColorValue;
pub(crate) use geometry::Proxies;
use literal::{member_of, MAX_DIMENSION};
use openios_engine::scene::nested::{Node, NodeKind};
use openios_engine::scene::{Alignment, Axis, ShapeKind, Span, FIRST_BASELINE, LAST_BASELINE};
use state::State;

/// The evaluated body of one view struct.
#[derive(Debug)]
pub(crate) struct View {
    pub name: String,
    pub root: Node,
}

const MAX_SYNTAX_ERRORS: usize = 10;

/// Evaluates the requested view. Returns `None` after reporting an error.
#[cfg(test)]
pub(crate) fn eval_file(
    tree: &Tree,
    source: &str,
    wanted: Option<&str>,
    diags: &mut Diagnostics,
) -> Option<View> {
    eval_file_with(tree, source, wanted, diags, &Proxies::new())
}

/// Like [`eval_file`], with the proxy each `GeometryReader` closure sees (by
/// the source position of the reader; zero where missing).
pub(crate) fn eval_file_with(
    tree: &Tree,
    source: &str,
    wanted: Option<&str>,
    diags: &mut Diagnostics,
    proxies: &Proxies,
) -> Option<View> {
    let mut eval = Evaluator {
        source,
        diags,
        state: State::default(),
        chrome: chrome::Pending::default(),
        proxies,
        scope: Vec::new(),
        layout_types: Vec::new(),
    };
    let root = tree.root_node();
    if root.has_error() {
        eval.report_syntax_errors(root);
        return None;
    }
    eval.layout_types = eval.find_layout_types(root);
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
    eval.state = eval.state_of(declaration, body);
    eval.report_with_animation(declaration);
    let root = eval.body(body);
    Some(View { name, root })
}

impl Evaluator<'_> {
    /// `withAnimation { }` changes state, which the preview never runs, so it
    /// is said once per call instead of dropped without a word.
    fn report_with_animation(&mut self, node: Syntax) {
        if node.kind() == "call_expression" {
            let callee = node.named_child(0).map(|c| &self.source[c.byte_range()]);
            if callee == Some("withAnimation") {
                let span = self.span(node);
                self.diags.warning(
                    diag::ANIMATION_NOT_PLAYED,
                    span,
                    "'withAnimation' is not played in the preview: it shows the end state (ignored)",
                );
            }
        }
        for child in children(node) {
            self.report_with_animation(child);
        }
    }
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

/// The arguments of one call.
struct Arguments<'a, 't> {
    /// Parenthesized arguments as (label, value).
    values: Vec<(Option<&'a str>, Syntax<'t>)>,
    /// The trailing closure.
    closure: Option<Syntax<'t>>,
    /// Further trailing closures, with their labels.
    labeled: Vec<(&'a str, Syntax<'t>)>,
}

struct Evaluator<'a> {
    source: &'a str,
    diags: &'a mut Diagnostics,
    /// `@State` properties of the view being evaluated.
    state: State<'a>,
    /// What a `NavigationStack` or `TabView` reads from the modifiers of the
    /// views inside it.
    chrome: chrome::Pending,
    /// The proxy of each `GeometryReader` (see `geometry.rs`).
    proxies: &'a Proxies,
    /// The parameters of the `GeometryReader` closures being evaluated.
    scope: Vec<(&'a str, openios_engine::geometry::Proxy)>,
    /// Structs of the file that conform to `Layout`.
    layout_types: Vec<&'a str>,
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
                            modifiers.push((member, Some(suffix)));
                            node = target;
                        }
                        _ => break self.unsupported_expression(node),
                    }
                }
                "navigation_expression" => {
                    if let Some(color) = self.color_view(node) {
                        break color;
                    }
                    match navigation(node) {
                        // A modifier written without an argument list.
                        Some((target, member)) if target.kind() == "call_expression" => {
                            modifiers.push((member, None));
                            node = target;
                        }
                        _ => break self.unsupported_expression(node),
                    }
                }
                _ => break self.unsupported_expression(node),
            }
        };
        modifiers
            .into_iter()
            .rev()
            .fold(base, |view, (member, suffix)| {
                self.modify(view, member, suffix)
            })
    }

    /// `Color.red` used as a view.
    fn color_view(&self, node: Syntax) -> Option<Node> {
        let text = self.text(node);
        if text.starts_with('.') {
            return None;
        }
        let color = ColorValue::named(member_of(text, &["Color"])?)?;
        Some(Node {
            kind: NodeKind::Color(color),
            span: self.span(node),
        })
    }

    /// The contents of a `call_suffix` with at most one trailing closure;
    /// `None` for forms we do not read.
    fn arguments<'t>(&self, suffix: Syntax<'t>) -> Option<Arguments<'a, 't>> {
        self.all_arguments(suffix)
            .filter(|arguments| arguments.labeled.is_empty())
    }

    /// Like [`Self::arguments`], also reading labeled trailing closures.
    fn all_arguments<'t>(&self, suffix: Syntax<'t>) -> Option<Arguments<'a, 't>> {
        let mut arguments = Arguments {
            values: Vec::new(),
            closure: None,
            labeled: Vec::new(),
        };
        let mut pending = None;
        for part in named_children(suffix) {
            match part.kind() {
                "value_arguments" if self.text(part).starts_with('(') => {
                    for argument in named_children(part) {
                        let label = argument
                            .child_by_field_name("name")
                            .map(|label| self.text(label));
                        let value = argument.child_by_field_name("value")?;
                        if named_children(argument).len() != 1 + usize::from(label.is_some()) {
                            return None;
                        }
                        arguments.values.push((label, self.resolve(value)));
                    }
                }
                "simple_identifier" if arguments.closure.is_some() && pending.is_none() => {
                    pending = Some(self.text(part));
                }
                "lambda_literal" => match pending.take() {
                    Some(label) => arguments.labeled.push((label, part)),
                    None if arguments.closure.is_none() => arguments.closure = Some(part),
                    None => return None,
                },
                _ => return None,
            }
        }
        pending.is_none().then_some(arguments)
    }

    /// The child views of a `{ ... }` view builder; `None` if it takes
    /// parameters or has any other form.
    fn closure(&mut self, lambda: Syntax) -> Option<Vec<Node>> {
        let mut views = Vec::new();
        for part in named_children(lambda) {
            if part.kind() != "statements" {
                return None;
            }
            for statement in named_children(part) {
                views.extend(self.statement(statement));
            }
        }
        Some(views)
    }

    fn member_name(&self, member: Syntax) -> &'a str {
        self.text(member).trim_start_matches('.').trim()
    }

    fn unsupported_expression(&mut self, node: Syntax) -> Node {
        let name = leading_name(self.text(node));
        self.unsupported_view(node, &name)
    }

    /// A struct of this file that conforms to `Layout`: the interpreter cannot
    /// run its `sizeThatFits` and `placeSubviews`, so it says so and shows a
    /// box instead of guessing a layout.
    fn custom_layout(&mut self, node: Syntax, name: &str) -> Node {
        let span = self.span(node);
        self.diags.warning(
            diag::UNSUPPORTED_VIEW,
            span,
            format!(
                "custom Layout '{name}' cannot be evaluated by the interpreter \
                 (needs the compiled runtime); its container is shown as a placeholder"
            ),
        );
        placeholder(&format!("{name} (custom Layout)"), span)
    }

    /// The names of the structs declared with a `Layout` conformance.
    fn find_layout_types(&self, root: Syntax<'a>) -> Vec<&'a str> {
        let mut found = Vec::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            if node.kind() == "class_declaration"
                && children(node).into_iter().any(|c| {
                    c.kind() == "inheritance_specifier"
                        && matches!(self.text(c), "Layout" | "SwiftUI.Layout")
                })
            {
                if let Some(name) = node.child_by_field_name("name") {
                    found.push(self.text(name));
                }
            }
            stack.extend(named_children(node));
        }
        found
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
        let span = self.span(call);
        let kind = match name {
            "Text" => return self.text_view(span, suffix),
            "VStack" | "HStack" | "ZStack" => self.stack(name, suffix),
            "Spacer" => self.spacer(span, suffix),
            "Rectangle" | "RoundedRectangle" | "Circle" | "Capsule" => {
                self.shape(name, span, suffix)
            }
            "Color" => self.rgb(suffix).map(|color| NodeKind::Color(color.into())),
            "Button" => return self.button(span, suffix),
            "Image" => return self.image(call, suffix),
            "Label" => return self.label(span, suffix),
            "Toggle" => return self.toggle(span, suffix),
            "Slider" => return self.slider(span, suffix),
            "ProgressView" => return self.progress_view(span, suffix),
            "Stepper" => return self.stepper(span, suffix),
            "List" | "Form" => return self.list(name, call, span, suffix),
            "Section" => return self.section(span, suffix),
            "TextField" | "SecureField" | "TextEditor" => {
                return self.text_input(name, call, span, suffix)
            }
            "Picker" => return self.picker(call, span, suffix),
            "Divider" => self.divider(suffix),
            "ViewThatFits" => self.view_that_fits(suffix),
            "GeometryReader" => {
                return match self.geometry_reader(span, suffix) {
                    Some(node) => node,
                    None => self.bad_arguments(name, span),
                }
            }
            // The built-in stack layouts are the stacks themselves.
            "HStackLayout" => self.stack("HStack", suffix),
            "VStackLayout" => self.stack("VStack", suffix),
            "ZStackLayout" => self.stack("ZStack", suffix),
            _ if self.is_layout_type(name) => return self.custom_layout(call, name),
            "ScrollView" => {
                return match self.scroll_view(span, suffix) {
                    Some(node) => node,
                    None => self.bad_arguments(name, span),
                }
            }
            "NavigationStack" | "NavigationView" => {
                return self.navigation_stack(name, span, suffix)
            }
            "NavigationLink" => return self.navigation_link(span, suffix),
            "TabView" => return self.tab_view(span, suffix),
            "LazyVStack" | "LazyHStack" => self.lazy_stack(name, span, suffix),
            "LazyVGrid" | "LazyHGrid" => self.grid(name, span, suffix),
            _ => return self.unsupported_view(call, name),
        };
        match kind {
            Some(kind) => Node { kind, span },
            None => self.bad_arguments(name, span),
        }
    }

    /// A placeholder for a view whose arguments are not understood.
    fn bad_arguments(&mut self, name: &str, span: Span) -> Node {
        self.diags.warning(
            diag::UNSUPPORTED_ARGUMENT,
            span,
            format!("unsupported arguments to '{name}'"),
        );
        placeholder(name, span)
    }

    fn stack(&mut self, name: &str, suffix: Syntax) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        let lambda = arguments.closure?;
        let axis = match name {
            "VStack" => Some(Axis::Vertical),
            "HStack" => Some(Axis::Horizontal),
            _ => None,
        };
        let mut alignment = Alignment::CENTER;
        let mut spacing = None;
        for &(label, value) in &arguments.values {
            match (label?, axis) {
                ("alignment", None) => alignment = self.alignment_value(value)?,
                ("alignment", Some(Axis::Vertical)) => {
                    alignment.x = match member_of(self.text(value), &["HorizontalAlignment"])? {
                        "leading" => 0.0,
                        "center" => 0.5,
                        "trailing" => 1.0,
                        _ => return None,
                    };
                }
                ("alignment", Some(Axis::Horizontal)) => {
                    alignment.y = match member_of(self.text(value), &["VerticalAlignment"])? {
                        "top" => 0.0,
                        "center" => 0.5,
                        "bottom" => 1.0,
                        "firstTextBaseline" => FIRST_BASELINE,
                        "lastTextBaseline" => LAST_BASELINE,
                        _ => return None,
                    };
                }
                ("spacing", Some(_)) => {
                    spacing = self.optional_number(value)?;
                    if spacing.is_some_and(|s| !(-MAX_DIMENSION..=MAX_DIMENSION).contains(&s)) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        let children = self.closure(lambda)?;
        Some(match axis {
            Some(axis) => NodeKind::Stack {
                axis,
                spacing,
                alignment,
                children,
            },
            None => NodeKind::ZStack {
                alignment,
                children,
            },
        })
    }

    /// `ViewThatFits { ... }` or `ViewThatFits(in: .horizontal) { ... }`.
    fn view_that_fits(&mut self, suffix: Syntax) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        let lambda = arguments.closure?;
        let (mut horizontal, mut vertical) = (true, true);
        match arguments.values[..] {
            [] => {}
            [(Some("in"), value)] => {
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
            _ => return None,
        }
        let children = self.closure(lambda)?;
        Some(NodeKind::ViewThatFits {
            horizontal,
            vertical,
            children,
        })
    }

    fn spacer(&mut self, span: Span, suffix: Syntax) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        if arguments.closure.is_some() {
            return None;
        }
        let mut min_length = match arguments.values[..] {
            [] => None,
            [(Some("minLength"), value)] => self.optional_number(value)?,
            _ => return None,
        };
        if let Some(m) = min_length.filter(|m| !(0.0..=MAX_DIMENSION).contains(m)) {
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!("invalid 'minLength: {m}' (ignored)"),
            );
            min_length = None;
        }
        Some(NodeKind::Spacer { min_length })
    }

    fn shape(&mut self, name: &str, span: Span, suffix: Syntax) -> Option<NodeKind> {
        let arguments = self.arguments(suffix)?;
        if arguments.closure.is_some() {
            return None;
        }
        let shape = match (name, &arguments.values[..]) {
            ("Rectangle", []) => ShapeKind::Rectangle,
            ("Circle", []) => ShapeKind::Circle,
            ("Capsule", []) => ShapeKind::Capsule,
            ("Capsule", &[(Some("style"), style)]) => {
                self.corner_style(style, span)?;
                ShapeKind::Capsule
            }
            ("RoundedRectangle", &[(Some("cornerRadius"), radius)]) => {
                self.rounded_rectangle(radius, span)?
            }
            ("RoundedRectangle", &[(Some("cornerRadius"), radius), (Some("style"), style)]) => {
                self.corner_style(style, span)?;
                self.rounded_rectangle(radius, span)?
            }
            _ => return None,
        };
        Some(NodeKind::Shape { shape, fill: None })
    }

    fn rounded_rectangle(&mut self, radius: Syntax, span: Span) -> Option<ShapeKind> {
        let mut radius = self.number(radius)?;
        if radius.is_nan() || radius < 0.0 {
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!("invalid corner radius {radius} (using 0)"),
            );
            radius = 0.0;
        }
        Some(ShapeKind::RoundedRectangle { radius })
    }

    fn text_view(&mut self, span: Span, suffix: Syntax) -> Node {
        match self.string_argument(suffix) {
            Ok(content) => self.text_node(span, content),
            Err(problem) => self.text_problem("Text", span, problem),
        }
    }

    /// A `Text` node for an evaluated string.
    fn text_node(&mut self, span: Span, content: String) -> Node {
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

    /// Reports why the string of the view `name` cannot be used.
    fn text_problem(&mut self, name: &str, span: Span, problem: StringProblem) -> Node {
        let (code, message) = match problem {
            StringProblem::Form => (
                diag::UNSUPPORTED_ARGUMENT,
                format!("unsupported arguments to '{name}' (only a plain string is supported)"),
            ),
            StringProblem::Interpolation => (
                diag::UNSUPPORTED_INTERPOLATION,
                "string interpolation is unsupported".to_string(),
            ),
            StringProblem::Escape => (
                diag::UNSUPPORTED_ARGUMENT,
                "unsupported escape sequence in string literal".to_string(),
            ),
        };
        self.diags.warning(code, span, message);
        placeholder(name, span)
    }

    /// The value of `Text`'s only supported form: one unlabeled string.
    fn string_argument(&self, suffix: Syntax) -> Result<String, StringProblem> {
        let [arguments] = named_children(suffix)[..] else {
            return Err(StringProblem::Form);
        };
        if arguments.kind() != "value_arguments" {
            return Err(StringProblem::Form);
        }
        let [argument] = named_children(arguments)[..] else {
            return Err(StringProblem::Form);
        };
        // A label would be a second named child.
        let [value] = named_children(argument)[..] else {
            return Err(StringProblem::Form);
        };
        self.string(self.resolve(value))
    }

    /// The value of a single-line string literal.
    fn string(&self, value: Syntax) -> Result<String, StringProblem> {
        if value.kind() != "line_string_literal" {
            return Err(StringProblem::Form);
        }
        if child_of_kind(value, "interpolated_expression").is_some() {
            return Err(StringProblem::Interpolation);
        }
        unescape(self.text(value)).ok_or(StringProblem::Escape)
    }
}

/// Why a string argument cannot be used.
#[derive(Debug, Clone, Copy)]
enum StringProblem {
    /// Not a string literal.
    Form,
    Interpolation,
    Escape,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Diagnostic;
    use crate::style::Color;
    use openios_engine::scene::nested::Modifier;
    use openios_engine::scene::{FrameDim, Insets};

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
            ("ForEach(items) { Text($0) }", "ForEach"),
            ("Color.chartreuse", "Color.chartreuse"),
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
        let (kind, diags) = eval_body("Text(\"a\")\n  .italic()\n  .bold");
        assert_eq!(kind, text("a"));
        assert_eq!(diags, [("OI2002", 4, 3), ("OI2002", 5, 3)]);
        let (kind, diags) = eval_body("Color.red.shadow(radius: 2)");
        assert_eq!(kind, NodeKind::Color(Color::named("red").unwrap().into()));
        assert_eq!(diags, [("OI2002", 3, 10)]);
    }

    /// The modifier of a node evaluated without diagnostics.
    fn modifier(body: &str) -> Modifier {
        let (kind, diags) = eval_body(body);
        assert!(diags.is_empty(), "{body}: {diags:?}");
        let NodeKind::Modified { modifier, .. } = kind else {
            panic!("{body}: {kind:?}");
        };
        modifier
    }

    fn insets(top: f32, leading: f32, bottom: f32, trailing: f32) -> Modifier {
        Modifier::Padding(Insets {
            top,
            leading,
            bottom,
            trailing,
        })
    }

    #[test]
    fn evaluates_every_padding_form() {
        for (arguments, expected) in [
            ("", insets(16.0, 16.0, 16.0, 16.0)),
            ("8", insets(8.0, 8.0, 8.0, 8.0)),
            ("-4.5", insets(-4.5, -4.5, -4.5, -4.5)),
            (".horizontal", insets(0.0, 16.0, 0.0, 16.0)),
            ("Edge.Set.vertical, 3", insets(3.0, 0.0, 3.0, 0.0)),
            ("[.top, .trailing], 5", insets(5.0, 0.0, 0.0, 5.0)),
            (".bottom, nil", insets(0.0, 0.0, 16.0, 0.0)),
            (
                "EdgeInsets(top: 1, leading: 2, bottom: 3, trailing: 4)",
                insets(1.0, 2.0, 3.0, 4.0),
            ),
        ] {
            let body = format!("Text(\"a\").padding({arguments})");
            assert_eq!(modifier(&body), expected, "{body}");
        }
        let (_, diags) = eval_body("Circle().padding(.infinity)");
        assert_eq!(diags, [("OI3003", 3, 9)]);
    }

    #[test]
    fn evaluates_frames_and_sanitizes_them() {
        assert_eq!(
            modifier("Circle().frame(width: 10, alignment: .top)"),
            Modifier::Frame {
                width: FrameDim::Fixed(10.0),
                height: FrameDim::UNSET,
                alignment: Alignment { x: 0.5, y: 0.0 },
            }
        );
        let unbounded = Modifier::Frame {
            width: FrameDim::Flexible {
                min: None,
                ideal: None,
                max: Some(f32::INFINITY),
            },
            height: FrameDim::UNSET,
            alignment: Alignment::CENTER,
        };
        for body in [
            "Circle().frame(width: .infinity)",
            "Circle().frame(maxWidth: .infinity, minHeight: -1)",
            "Circle().frame(maxWidth: .infinity, idealHeight: .infinity)",
            "Circle().frame(maxWidth: .infinity, maxHeight: .nan)",
        ] {
            let (kind, diags) = eval_body(body);
            assert_eq!(diags, [("OI3003", 3, 9)], "{body}");
            let NodeKind::Modified { modifier, .. } = kind else {
                panic!("{body}");
            };
            assert_eq!(modifier, unbounded, "{body}");
        }
        let (_, diags) = eval_body("Circle().frame(minWidth: 9, maxWidth: 1)");
        assert_eq!(diags, [("OI3003", 3, 9)]);
    }

    #[test]
    fn unsupported_modifier_arguments_are_ignored_with_a_warning() {
        for modifier in [
            ".padding(gap)",
            ".padding(.horizontal, gap)",
            ".frame()",
            ".frame(width: w)",
            ".frame(width: 1, maxHeight: 2)",
            ".frame(depth: 1)",
            ".background(.thinMaterial)",
            ".background(.blue, in: Circle())",
            ".overlay { x in Circle() }",
            ".foregroundColor(theme)",
            ".foregroundStyle(.red, .blue)",
            ".fill(gradient)",
        ] {
            let (kind, diags) = eval_body(&format!("Circle()\n{modifier}"));
            assert!(matches!(kind, NodeKind::Shape { .. }), "{modifier}");
            assert_eq!(diags, [("OI2003", 4, 1)], "{modifier}");
        }
    }

    #[test]
    fn evaluates_shapes_and_fill() {
        let (kind, diags) = eval_body("Circle().fill(Color(red: 1, green: 0.5, blue: -1))");
        assert!(diags.is_empty());
        let expected = NodeKind::Shape {
            shape: ShapeKind::Circle,
            fill: Some(Color::rgb(255, 128, 0).into()),
        };
        assert_eq!(kind, expected);
        let rounded = |radius| NodeKind::Shape {
            shape: ShapeKind::RoundedRectangle { radius },
            fill: None,
        };
        assert_eq!(
            eval_body("RoundedRectangle(cornerRadius: 9, style: .circular)"),
            (rounded(9.0), vec![])
        );
        assert_eq!(
            eval_body("RoundedRectangle(cornerRadius: 9, style: .continuous)"),
            (rounded(9.0), vec![("OI2003", 3, 1)])
        );
        assert_eq!(
            eval_body("RoundedRectangle(cornerRadius: -1)"),
            (rounded(0.0), vec![("OI3003", 3, 1)])
        );
        for body in ["Text(\"a\").fill(.red)", "Circle().padding().fill(.red)"] {
            assert_eq!(eval_body(body).1[0].0, "OI2002", "{body}");
        }
    }

    #[test]
    fn only_a_color_argument_without_alignment_bleeds() {
        for (suffix, expected) in [
            (".background(.red)", true),
            (".background(Color.red)", true),
            (".overlay(Color(red: 0, green: 0, blue: 0))", true),
            (".background(.red, alignment: .top)", false),
            (".background { Color.red }", false),
            (".background(Circle())", false),
        ] {
            let (Modifier::Background(d) | Modifier::Overlay(d)) =
                modifier(&format!("Text(\"a\"){suffix}"))
            else {
                panic!("{suffix}");
            };
            assert_eq!(d.bleeds, expected, "{suffix}");
        }
        let Modifier::Overlay(d) =
            modifier("Text(\"a\").overlay(alignment: .top) { Circle()\n Capsule() }")
        else {
            panic!("expected an overlay");
        };
        assert!(matches!(d.view.kind, NodeKind::ZStack { .. }));
        assert_eq!(d.alignment, Alignment { x: 0.5, y: 0.0 });
    }

    #[test]
    fn unsupported_content_inside_containers_is_diagnosed() {
        let (kind, diags) =
            eval_body("VStack {\nImage(\"a\")\nText(\"b\").blur()\nif x { Circle() }\n}");
        let NodeKind::Stack { children, .. } = kind else {
            panic!("expected a stack");
        };
        assert_eq!(children.len(), 3);
        assert_eq!(
            diags,
            [("OI2001", 4, 1), ("OI2002", 5, 10), ("OI2001", 6, 1)]
        );
        let (_, diags) = eval_body("Circle().overlay(Image(\"a\"))");
        assert_eq!(diags[0].0, "OI2001");
    }

    #[test]
    fn stack_arguments_are_checked() {
        let (kind, diags) = eval_body("HStack(alignment: .firstTextBaseline, spacing: 3) { }");
        assert!(matches!(
            kind,
            NodeKind::Stack {
                axis: Axis::Horizontal,
                spacing: Some(s),
                alignment,
                ..
            } if s == 3.0 && alignment.y == FIRST_BASELINE
        ));
        // P6b: baseline alignment is supported now (it used to warn and centre).
        assert_eq!(diags, []);
        for body in [
            "VStack(alignment: .top) { }",
            "VStack(spacing: gap) { }",
            "ZStack(spacing: 1) { }",
            "VStack()",
            "Spacer(width: 1)",
            "Circle(size: 1)",
            "RoundedRectangle()",
            "Color(\"brand\")",
        ] {
            let (kind, diags) = eval_body(body);
            assert!(matches!(kind, NodeKind::Placeholder { .. }), "{body}");
            assert_eq!(diags, [("OI2003", 3, 1)], "{body}");
        }
    }

    #[test]
    fn columns_count_characters() {
        let (_, diags) = eval_body("Text(\"\u{131}\u{15f}\").blur()");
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
