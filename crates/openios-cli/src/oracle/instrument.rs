//! Source rewriter of the conformance oracle: one fixture in, the same
//! fixture with a layout probe on every view the engine places out.
//!
//! The probe is `.oiProbe("<seq>:<line>:<col>:<Kind>")`, a `.background`
//! that holds a `GeometryReader` (see `swift/OracleProbe.swift`). It is added
//! after the base view and after every modifier that makes a node in the
//! engine's layout tree, so each probe frame answers one engine node. The tag
//! names the source position the engine reports (`line`), the engine's own
//! node kind, and the position in the engine's pre-order (`seq`).
//!
//! Nothing is guessed: a construct that is not instrumented stops the whole
//! fixture with a diagnostic (`OI2301`), because a half-probed fixture would
//! produce numbers nobody could trust.

use openios_preview::{Diagnostic, Severity};
use tree_sitter::{Node, Parser, Tree};

/// The fixture cannot be instrumented.
pub const CANNOT_INSTRUMENT: &str = "OI2301";
/// A note about something the harness does differently from the fixture.
pub const INSTRUMENT_NOTE: &str = "OI2302";

/// Views the engine places and the harness knows how to probe.
const VIEWS: &[&str] = &[
    "Text",
    "VStack",
    "HStack",
    "ZStack",
    "Spacer",
    "Rectangle",
    "RoundedRectangle",
    "Circle",
    "Capsule",
    "Color",
    "Button",
    "Divider",
];

const SHAPES: &[&str] = &["Rectangle", "RoundedRectangle", "Circle", "Capsule"];

/// Modifiers that pass through untouched: they add no layout node.
const PASS_THROUGH: &[&str] = &[
    "foregroundColor",
    "foregroundStyle",
    "tint",
    "multilineTextAlignment",
    "lineLimit",
];

/// The text styles of the engine (`Font.style` in `openios-engine`); a test
/// compares this table with the engine's.
pub const TEXT_STYLES: &[(&str, f32, u16)] = &[
    ("largeTitle", 34.0, 400),
    ("title", 28.0, 400),
    ("title2", 22.0, 400),
    ("title3", 20.0, 400),
    ("headline", 17.0, 600),
    ("body", 17.0, 400),
    ("callout", 16.0, 400),
    ("subheadline", 15.0, 400),
    ("footnote", 13.0, 400),
    ("caption", 12.0, 400),
    ("caption2", 11.0, 400),
];

/// `Font.Weight` names → the bundled weight the engine uses (`weight_named`).
pub const WEIGHTS: &[(&str, u16)] = &[
    ("regular", 400),
    ("medium", 500),
    ("semibold", 600),
    ("bold", 700),
    ("ultraLight", 400),
    ("thin", 400),
    ("light", 400),
    ("heavy", 700),
    ("black", 700),
];

/// One probe of an instrumented fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub seq: u32,
    pub line: u32,
    pub col: u32,
    /// The engine's node kind: `Text`, `Padding`, `Frame`, …
    pub kind: &'static str,
}

impl Probe {
    /// The string the Swift side receives.
    pub fn tag(&self) -> String {
        format!("{}:{}:{}:{}", self.seq, self.line, self.col, self.kind)
    }
}

#[derive(Debug)]
pub struct Instrumented {
    pub source: String,
    pub probes: Vec<Probe>,
    pub notes: Vec<Diagnostic>,
}

/// Instruments the `body` of `struct ContentView` and wraps the whole file
/// in `enum <namespace> { … }` (line numbers do not change). `file` names the
/// fixture in diagnostics.
pub fn instrument(
    source: &str,
    file: &str,
    namespace: &str,
) -> Result<Instrumented, Vec<Diagnostic>> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let Some(tree) = parse(source) else {
        return Err(vec![problem(file, 1, 1, "the Swift parser failed")]);
    };
    let mut run = Run {
        source,
        file,
        edits: Vec::new(),
        probes: Vec::new(),
        problems: Vec::new(),
        notes: Vec::new(),
    };
    run.top_level(&tree, namespace);
    if !run.problems.is_empty() {
        return Err(run.problems);
    }
    if run.probes.is_empty() {
        return Err(vec![problem(file, 1, 1, "the view has no view to probe")]);
    }
    let mut out = source.to_string();
    let mut edits = run.edits;
    // Later edits first, so earlier offsets stay valid.
    edits.sort_by_key(|e| std::cmp::Reverse((e.start, e.end)));
    for edit in edits {
        out.replace_range(edit.start..edit.end, &edit.text);
    }
    Ok(Instrumented {
        source: out,
        probes: run.probes,
        notes: run.notes,
    })
}

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_swift::LANGUAGE.into())
        .ok()?;
    parser.parse(source, None)
}

fn problem(file: &str, line: u32, col: u32, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        severity: Severity::Warning,
        code: CANNOT_INSTRUMENT,
        message: message.into(),
        file: file.to_string(),
        line,
        col,
    }
}

struct Edit {
    start: usize,
    end: usize,
    text: String,
}

struct Run<'s> {
    source: &'s str,
    file: &'s str,
    edits: Vec<Edit>,
    probes: Vec<Probe>,
    problems: Vec<Diagnostic>,
    notes: Vec<Diagnostic>,
}

/// A modifier call of a chain.
struct Modifier<'t> {
    /// The `navigation_suffix` (`.padding`).
    member: Node<'t>,
    name: String,
    suffix: Node<'t>,
    /// End of the whole chain element up to this modifier.
    end: usize,
}

/// A base view followed by its modifiers (innermost first).
struct Chain<'t> {
    name: String,
    base: Node<'t>,
    base_end: usize,
    modifiers: Vec<Modifier<'t>>,
}

fn named_children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn child_of_kind<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    named_children(node).into_iter().find(|c| c.kind() == kind)
}

impl<'s> Run<'s> {
    fn text(&self, node: Node) -> &'s str {
        &self.source[node.byte_range()]
    }

    fn position(&self, node: Node) -> (u32, u32) {
        let before = &self.source[..node.start_byte()];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = u32::try_from(node.start_position().row + 1).unwrap_or(u32::MAX);
        let col = u32::try_from(before[line_start..].chars().count() + 1).unwrap_or(u32::MAX);
        (line, col)
    }

    fn fail(&mut self, node: Node, message: impl Into<String>) {
        let (line, col) = self.position(node);
        self.problems
            .push(problem(self.file, line, col, message.into()));
    }

    fn note(&mut self, node: Node, message: impl Into<String>) {
        let (line, col) = self.position(node);
        self.notes.push(Diagnostic {
            severity: Severity::Info,
            code: INSTRUMENT_NOTE,
            message: message.into(),
            file: self.file.to_string(),
            line,
            col,
        });
    }

    fn insert(&mut self, at: usize, text: String) {
        self.edits.push(Edit {
            start: at,
            end: at,
            text,
        });
    }

    /// The `ContentView` body, the namespace wrapper and the previews.
    fn top_level(&mut self, tree: &Tree, namespace: &str) {
        let root = tree.root_node();
        if root.has_error() {
            self.fail(root, "the file has syntax errors");
            return;
        }
        let mut last_import_end = None;
        let mut body = None;
        for item in named_children(root) {
            match item.kind() {
                "import_declaration" => last_import_end = Some(item.end_byte()),
                "macro_invocation" if self.is_preview(item) => {
                    // Previews cannot sit inside the namespace: blank them.
                    let blank: String = self.source[item.byte_range()]
                        .chars()
                        .map(|c| if c == '\n' || c == '\r' { c } else { ' ' })
                        .collect();
                    self.edits.push(Edit {
                        start: item.start_byte(),
                        end: item.end_byte(),
                        text: blank,
                    });
                }
                "class_declaration" if self.declared_name(item) == Some("ContentView") => {
                    body = Some(item);
                }
                _ => {}
            }
        }
        let Some(view) = body else {
            self.fail(root, "no 'struct ContentView' found");
            return;
        };
        let Some(import_end) = last_import_end else {
            self.fail(root, "no 'import SwiftUI' found");
            return;
        };
        self.insert(import_end, format!("; enum {namespace} {{"));
        self.insert(self.source.len(), "\n}\n".to_string());
        self.instrument_body(view);
    }

    fn is_preview(&self, node: Node) -> bool {
        self.text(node).starts_with('#')
            && child_of_kind(node, "simple_identifier").is_some_and(|n| self.text(n) == "Preview")
    }

    fn declared_name(&self, class: Node) -> Option<&'s str> {
        let name = class.child_by_field_name("name")?;
        Some(self.text(name))
    }

    fn instrument_body(&mut self, class: Node) {
        if !self.text(class).starts_with("struct") {
            self.fail(class, "'ContentView' is not a struct");
            return;
        }
        let Some(class_body) = class.child_by_field_name("body") else {
            self.fail(class, "'ContentView' has no body");
            return;
        };
        let mut found = false;
        for member in named_children(class_body) {
            if member.kind() != "property_declaration" {
                continue;
            }
            let Some(name) = member.child_by_field_name("name") else {
                continue;
            };
            if self.text(name) != "body" {
                continue;
            }
            let Some(computed) = member.child_by_field_name("computed_value") else {
                self.fail(member, "'body' is not a plain computed property");
                return;
            };
            found = true;
            let Some(statements) = child_of_kind(computed, "statements") else {
                self.fail(computed, "'body' has no statements");
                return;
            };
            let mut seq = 0;
            self.statements(statements, &mut seq);
        }
        if !found {
            self.fail(class, "'ContentView' has no 'var body'");
        }
    }

    /// The statements of a view builder, each a view expression.
    fn statements(&mut self, statements: Node, seq: &mut u32) {
        for statement in named_children(statements) {
            match statement.kind() {
                // Declarations add no view.
                "property_declaration" => {}
                "control_transfer_statement" if self.text(statement).starts_with("return") => {
                    match statement.child_by_field_name("result") {
                        Some(result) => self.view(result, seq),
                        None => self.fail(statement, "'return' without a view"),
                    }
                }
                _ => self.view(statement, seq),
            }
        }
    }

    fn closure(&mut self, lambda: Node, seq: &mut u32) {
        for part in named_children(lambda) {
            if part.kind() == "statements" {
                self.statements(part, seq);
            } else {
                self.fail(lambda, "a closure with parameters cannot hold views");
            }
        }
    }

    /// Splits `node` into base view and modifiers; `None` after a diagnostic.
    fn chain<'t>(&mut self, expression: Node<'t>) -> Option<Chain<'t>> {
        let mut modifiers = Vec::new();
        let mut node = expression;
        loop {
            match node.kind() {
                "call_expression" => {
                    let children = named_children(node);
                    let callee = children.first().copied();
                    let suffix = child_of_kind(node, "call_suffix");
                    let (Some(callee), Some(suffix)) = (callee, suffix) else {
                        self.fail(node, "not a view expression");
                        return None;
                    };
                    match callee.kind() {
                        "simple_identifier" => {
                            let name = self.text(callee);
                            if !VIEWS.contains(&name) {
                                self.fail(node, format!("unsupported view '{name}'"));
                                return None;
                            }
                            modifiers.reverse();
                            return Some(Chain {
                                name: name.to_string(),
                                base: node,
                                base_end: node.end_byte(),
                                modifiers,
                            });
                        }
                        "navigation_expression" => {
                            let target = callee.child_by_field_name("target")?;
                            let member = callee.child_by_field_name("suffix")?;
                            let name = member
                                .child_by_field_name("suffix")
                                .map(|n| self.text(n).to_string())?;
                            if target.kind() == "simple_identifier"
                                && self.text(target).starts_with(char::is_uppercase)
                            {
                                self.fail(
                                    node,
                                    format!("unsupported call '{}'", self.text(callee)),
                                );
                                return None;
                            }
                            modifiers.push(Modifier {
                                member,
                                name,
                                suffix,
                                end: node.end_byte(),
                            });
                            node = target;
                        }
                        _ => {
                            self.fail(node, "not a view expression");
                            return None;
                        }
                    }
                }
                "navigation_expression" => {
                    let target = node.child_by_field_name("target");
                    if target
                        .is_some_and(|t| t.kind() == "simple_identifier" && self.text(t) == "Color")
                    {
                        modifiers.reverse();
                        return Some(Chain {
                            name: "Color".to_string(),
                            base: node,
                            base_end: node.end_byte(),
                            modifiers,
                        });
                    }
                    self.fail(node, "not a view expression");
                    return None;
                }
                _ => {
                    self.fail(node, "not a view expression");
                    return None;
                }
            }
        }
    }

    /// One view expression: probes, font rewrites and nested views.
    fn view(&mut self, expression: Node, seq: &mut u32) {
        let Some(chain) = self.chain(expression) else {
            return;
        };
        let shape = SHAPES.contains(&chain.name.as_str());
        // `.fill` and `Color.opacity` change the view itself: they belong
        // to the base, as in the engine.
        let merged = match chain.modifiers.first().map(|m| m.name.as_str()) {
            Some("fill") if shape => 1,
            Some("opacity") if chain.name == "Color" => 1,
            _ => 0,
        };
        let mut kinds: Vec<Option<&'static str>> = Vec::new();
        for (index, modifier) in chain.modifiers.iter().enumerate() {
            kinds.push(self.modifier_kind(&chain, modifier, index, merged));
        }
        if !self.problems.is_empty() {
            return;
        }
        let base_end = if shape && merged == 1 {
            chain.modifiers[0].end
        } else {
            chain.base_end
        };
        // Pre-order of the engine's tree: outermost modifier first.
        self.level(&chain, &kinds, chain.modifiers.len(), base_end, seq);
    }

    fn modifier_kind(
        &mut self,
        chain: &Chain,
        modifier: &Modifier,
        index: usize,
        merged: usize,
    ) -> Option<&'static str> {
        let name = modifier.name.as_str();
        if index < merged {
            return None;
        }
        match name {
            "padding" => Some("Padding"),
            "frame" => Some("Frame"),
            "background" => Some("Background"),
            "overlay" => Some("Overlay"),
            "offset" => Some("Offset"),
            "opacity" => Some("Opacity"),
            "clipShape" | "cornerRadius" => Some("ClipShape"),
            "font" => {
                self.font_edit(modifier);
                None
            }
            "fontWeight" => {
                self.weight_edit(modifier);
                None
            }
            "bold" => {
                self.bold_edit(modifier);
                None
            }
            _ if PASS_THROUGH.contains(&name) => None,
            _ => {
                let on = chain.name.clone();
                self.fail(
                    modifier.member,
                    format!("unsupported modifier '.{name}' on '{on}'"),
                );
                None
            }
        }
    }

    /// Probes the modifier `top - 1` and what is below it, in engine order.
    fn level(
        &mut self,
        chain: &Chain,
        kinds: &[Option<&'static str>],
        top: usize,
        base_end: usize,
        seq: &mut u32,
    ) {
        if top == 0 {
            self.add_probe(chain.base, chain.name_kind(), base_end, seq);
            self.base_children(chain, seq);
            return;
        }
        let modifier = &chain.modifiers[top - 1];
        if let Some(kind) = kinds[top - 1] {
            self.add_probe(modifier.member, kind, modifier.end, seq);
        }
        match modifier.name.as_str() {
            // The engine lists the decoration first for a background …
            "background" => {
                self.decoration(modifier, seq);
                self.level(chain, kinds, top - 1, base_end, seq);
            }
            // … and last for an overlay.
            "overlay" => {
                self.level(chain, kinds, top - 1, base_end, seq);
                self.decoration(modifier, seq);
            }
            _ => self.level(chain, kinds, top - 1, base_end, seq),
        }
    }

    fn add_probe(&mut self, at: Node, kind: &'static str, end: usize, seq: &mut u32) {
        let (line, col) = self.position(at);
        let probe = Probe {
            seq: *seq,
            line,
            col,
            kind,
        };
        *seq += 1;
        self.insert(end, format!(".oiProbe(\"{}\")", probe.tag()));
        self.probes.push(probe);
    }

    /// The views inside the base: stack children and button labels.
    fn base_children(&mut self, chain: &Chain, seq: &mut u32) {
        let Some(suffix) = child_of_kind(chain.base, "call_suffix") else {
            return;
        };
        let parts = named_children(suffix);
        match chain.name.as_str() {
            "VStack" | "HStack" | "ZStack" => {
                for part in parts {
                    if part.kind() == "lambda_literal" {
                        self.closure(part, seq);
                    }
                }
            }
            "Button" => self.button_label(&parts, seq),
            _ => {}
        }
    }

    /// `Button("t") {}` has no label view; `Button(action:) { label }` and
    /// `Button {} label: { label }` have one.
    fn button_label(&mut self, parts: &[Node], seq: &mut u32) {
        let mut titled = false;
        let mut has_action = false;
        for part in parts {
            if part.kind() == "value_arguments" {
                for argument in named_children(*part) {
                    match argument.child_by_field_name("name").map(|n| self.text(n)) {
                        None => titled = true,
                        Some("action") => has_action = true,
                        Some(_) => {}
                    }
                }
            }
        }
        if titled {
            return;
        }
        let mut pending = None;
        let mut first = true;
        for part in parts {
            match part.kind() {
                "simple_identifier" => pending = Some(self.text(*part)),
                "lambda_literal" => {
                    let label = pending.take();
                    let is_label = match label {
                        Some("label") => true,
                        Some(_) => false,
                        None => first && has_action,
                    };
                    first = false;
                    if is_label {
                        self.closure(*part, seq);
                    }
                }
                _ => {}
            }
        }
    }

    /// The view of `.background(view)`, `.background { views }` and the
    /// same for `.overlay`.
    fn decoration(&mut self, modifier: &Modifier, seq: &mut u32) {
        for part in named_children(modifier.suffix) {
            match part.kind() {
                "value_arguments" => {
                    for argument in named_children(part) {
                        if argument.child_by_field_name("name").is_some() {
                            continue;
                        }
                        let Some(value) = argument.child_by_field_name("value") else {
                            continue;
                        };
                        self.decoration_view(value, seq);
                    }
                }
                "lambda_literal" => self.closure(part, seq),
                _ => {}
            }
        }
    }

    fn decoration_view(&mut self, value: Node, seq: &mut u32) {
        // `.red` and friends are shape styles, not views.
        if value.kind() == "prefix_expression" || self.text(value).starts_with('.') {
            return;
        }
        // A bare `Color.blue` stays a shape style: wrapping it would pick
        // another `background` overload.
        let bare_color = value.kind() == "navigation_expression"
            && value
                .child_by_field_name("target")
                .is_some_and(|t| t.kind() == "simple_identifier" && self.text(t) == "Color");
        if bare_color {
            return;
        }
        self.view(value, seq);
    }

    fn arguments<'t>(&self, modifier: &Modifier<'t>) -> Vec<Node<'t>> {
        let mut found = Vec::new();
        for part in named_children(modifier.suffix) {
            if part.kind() == "value_arguments" {
                for argument in named_children(part) {
                    found.push(argument);
                }
            }
        }
        found
    }

    /// Replaces `.font(X)` by `.oiFont(size, weight)`.
    fn font_edit(&mut self, modifier: &Modifier) {
        let arguments = self.arguments(modifier);
        let [argument] = arguments[..] else {
            self.fail(modifier.member, "unsupported arguments to '.font'");
            return;
        };
        if argument.child_by_field_name("name").is_some() {
            self.fail(modifier.member, "unsupported arguments to '.font'");
            return;
        }
        let Some(value) = argument.child_by_field_name("value") else {
            self.fail(modifier.member, "unsupported arguments to '.font'");
            return;
        };
        match parse_font(self.text(value)) {
            Ok((size, weight, design)) => {
                if design {
                    self.note(
                        modifier.member,
                        "font design is ignored: the harness uses Inter, as the engine does",
                    );
                }
                self.replace_call(
                    modifier,
                    &format!("oiFont({}, {weight})", swift_number(size)),
                );
            }
            Err(message) => self.fail(modifier.member, message),
        }
    }

    fn weight_edit(&mut self, modifier: &Modifier) {
        let arguments = self.arguments(modifier);
        let [argument] = arguments[..] else {
            self.fail(modifier.member, "unsupported arguments to '.fontWeight'");
            return;
        };
        let Some(value) = argument.child_by_field_name("value") else {
            self.fail(modifier.member, "unsupported arguments to '.fontWeight'");
            return;
        };
        let text = self.text(value).trim();
        let call = if text == "nil" {
            "oiWeightReset()".to_string()
        } else {
            match parse_weight(text) {
                Some(weight) => format!("oiWeight({weight})"),
                None => {
                    self.fail(modifier.member, format!("unsupported font weight '{text}'"));
                    return;
                }
            }
        };
        self.replace_call(modifier, &call);
    }

    fn bold_edit(&mut self, modifier: &Modifier) {
        let arguments = self.arguments(modifier);
        let call = match arguments[..] {
            [] => "oiWeight(700)",
            [argument] => match argument
                .child_by_field_name("value")
                .map(|v| self.text(v).trim())
            {
                Some("true") => "oiWeight(700)",
                Some("false") => "oiWeightReset()",
                _ => {
                    self.fail(modifier.member, "unsupported arguments to '.bold'");
                    return;
                }
            },
            _ => {
                self.fail(modifier.member, "unsupported arguments to '.bold'");
                return;
            }
        };
        self.replace_call(modifier, call);
    }

    /// Replaces `name(args)` of a modifier, keeping the line breaks.
    fn replace_call(&mut self, modifier: &Modifier, call: &str) {
        let Some(name) = modifier.member.child_by_field_name("suffix") else {
            return;
        };
        let range = name.start_byte()..modifier.suffix.end_byte();
        let breaks = self.source[range.clone()].matches('\n').count();
        self.edits.push(Edit {
            start: range.start,
            end: range.end,
            text: format!("{call}{}", "\n".repeat(breaks)),
        });
    }
}

impl Chain<'_> {
    /// The engine kind of the base view.
    fn name_kind(&self) -> &'static str {
        VIEWS
            .iter()
            .find(|v| **v == self.name)
            .copied()
            .unwrap_or("?")
    }
}

/// `1`, `17.5`: a Swift literal for a CGFloat.
fn swift_number(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

/// `.bold` or `Font.Weight.bold` → the bundled weight.
fn parse_weight(text: &str) -> Option<u16> {
    let text = text.trim();
    let name = text
        .strip_prefix("Font.Weight.")
        .or_else(|| text.strip_prefix("Font.Weight"))
        .or(Some(text))?
        .trim_start_matches('.');
    WEIGHTS.iter().find(|(n, _)| *n == name).map(|&(_, w)| w)
}

/// The size and weight of `.title` or `.system(size:weight:design:)`, and
/// whether a design was given.
fn parse_font(text: &str) -> Result<(f32, u16, bool), String> {
    let text = text.trim();
    let rest = text.strip_prefix("Font").unwrap_or(text);
    let Some(rest) = rest.strip_prefix('.') else {
        return Err(format!("unsupported font '{text}'"));
    };
    if let Some(args) = rest
        .strip_prefix("system(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let mut size = None;
        let mut weight = 400;
        let mut design = false;
        for part in split_top_level(args) {
            let (label, value) = part
                .split_once(':')
                .ok_or_else(|| format!("unsupported font '{text}'"))?;
            let value = value.trim();
            match label.trim() {
                "size" => size = value.parse::<f32>().ok().filter(|s| !s.is_nan()),
                "weight" => {
                    weight = parse_weight(value)
                        .ok_or_else(|| format!("unsupported weight '{value}'"))?;
                }
                "design" => design = !value.ends_with("default"),
                other => return Err(format!("unsupported font argument '{other}:'")),
            }
        }
        let size = size.ok_or_else(|| format!("unsupported font '{text}'"))?;
        return Ok((size.clamp(1.0, 500.0), weight, design));
    }
    TEXT_STYLES
        .iter()
        .find(|(name, _, _)| *name == rest)
        .map(|&(_, size, weight)| (size, weight, false))
        .ok_or_else(|| format!("unsupported font '{text}'"))
}

/// Splits on commas that are not inside brackets.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts.into_iter().filter(|p| !p.trim().is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(body: &str) -> Result<Instrumented, Vec<Diagnostic>> {
        let source = format!(
            "import SwiftUI\n\nstruct ContentView: View {{\n    var body: some View {{\n{body}\n    }}\n}}\n"
        );
        instrument(&source, "t.swift", "Fx")
    }

    fn tags(out: &Instrumented) -> Vec<String> {
        out.probes.iter().map(Probe::tag).collect()
    }

    #[test]
    fn probes_a_chain_outermost_first_and_keeps_lines() {
        let out = run("        Text(\"a\")\n            .padding()\n            .frame(width: 5)")
            .unwrap();
        // Line 5 is the Text, 6 `.padding`, 7 `.frame`.
        assert_eq!(tags(&out), ["0:7:13:Frame", "1:6:13:Padding", "2:5:9:Text"]);
        assert!(out.source.starts_with("import SwiftUI; enum Fx {\n"));
        assert!(out.source.contains("Text(\"a\").oiProbe(\"2:5:9:Text\")\n"));
        assert!(out
            .source
            .contains(".padding().oiProbe(\"1:6:13:Padding\")\n"));
        assert!(out.source.ends_with("}\n\n}\n"));
        let before = "import SwiftUI\n\nstruct ContentView: View {\n    var body: some View {\n";
        assert_eq!(
            out.source.lines().count(),
            before.lines().count() + 3 + 4 - 1 + 1
        );
    }

    #[test]
    fn background_lists_the_decoration_first_and_overlay_last() {
        let out = run(
            "        Text(\"a\")\n            .background(Circle().fill(.red))\n            .overlay { Rectangle() }",
        )
        .unwrap();
        let kinds: Vec<_> = out.probes.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            ["Overlay", "Background", "Circle", "Text", "Rectangle"]
        );
    }

    #[test]
    fn fill_and_color_opacity_belong_to_the_base() {
        let out =
            run("        Rectangle().fill(.red).frame(width: 3)\n        Color.red.opacity(0.5)")
                .unwrap();
        let kinds: Vec<_> = out.probes.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, ["Frame", "Rectangle", "Color"]);
        assert!(out
            .source
            .contains("Rectangle().fill(.red).oiProbe(\"1:5:9:Rectangle\").frame"));
        assert!(out
            .source
            .contains("Color.red.oiProbe(\"2:6:9:Color\").opacity(0.5)"));
    }

    #[test]
    fn a_bare_color_background_stays_a_shape_style() {
        let out = run("        Text(\"a\").background(Color.blue)").unwrap();
        assert_eq!(out.probes.len(), 2);
        assert!(out.source.contains(".background(Color.blue)"));
    }

    #[test]
    fn stacks_and_button_labels_are_visited() {
        let out = run(
            "        VStack {\n            Button(\"t\") { x += 1 }\n            Button { y() } label: { Text(\"l\") }\n            Button(action: z) { Spacer() }\n        }",
        )
        .unwrap();
        let kinds: Vec<_> = out.probes.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            ["VStack", "Button", "Button", "Text", "Button", "Spacer"]
        );
    }

    #[test]
    fn rewrites_fonts_to_the_inter_helpers() {
        let out = run(
            "        Text(\"a\")\n            .font(.title)\n            .fontWeight(.semibold)\n            .bold()\n            .font(.system(size: 20, weight: .bold, design: .rounded))",
        )
        .unwrap();
        assert!(out.source.contains(".oiFont(28, 400)\n"));
        assert!(out.source.contains(".oiWeight(600)\n"));
        assert!(out.source.contains(".oiWeight(700)\n"));
        assert!(out.source.contains(".oiFont(20, 700)"));
        assert_eq!(out.notes.len(), 1);
        assert_eq!(out.notes[0].code, INSTRUMENT_NOTE);
    }

    #[test]
    fn an_unsupported_construct_stops_the_fixture_with_a_position() {
        let problems = run("        VStack {\n            Image(\"x\")\n            Text(\"b\").shadow(radius: 1)\n        }").unwrap_err();
        let shown: Vec<_> = problems
            .iter()
            .map(|d| (d.code, d.line, d.message.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("OI2301", 6, "unsupported view 'Image'"),
                ("OI2301", 7, "unsupported modifier '.shadow' on 'Text'")
            ]
        );
    }

    #[test]
    fn previews_are_blanked_and_a_missing_content_view_is_reported() {
        let source = "import SwiftUI\nstruct ContentView: View {\n    var body: some View { Text(\"a\") }\n}\n#Preview {\n    ContentView()\n}\n";
        let out = instrument(source, "p.swift", "Fx").unwrap();
        assert!(!out.source.contains("#Preview"));
        assert_eq!(out.source.lines().count(), source.lines().count() + 2);
        let problems =
            instrument("import SwiftUI\nstruct Other: View {}\n", "q.swift", "Fx").unwrap_err();
        assert_eq!(problems[0].message, "no 'struct ContentView' found");
    }

    #[test]
    fn the_style_table_is_the_engines() {
        for &(name, size, weight) in TEXT_STYLES {
            let font = openios_engine::style::Font::style(name).unwrap();
            assert_eq!((font.size, font.weight), (size, weight), "{name}");
        }
        assert!(openios_engine::style::Font::style("huge").is_none());
        for &(name, weight) in WEIGHTS {
            let (nearest, _) = openios_engine::style::weight_named(name).unwrap();
            assert_eq!(nearest, weight, "{name}");
        }
    }
}
