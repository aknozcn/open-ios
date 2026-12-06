//! Source rewrites for SwiftUI macros whose compiler plugins Apple ships only
//! for macOS. Only temporary copies are rewritten.

use std::ops::Range;

use openios_preview::{Diagnostic, Severity};
use tree_sitter::{Node, Parser, Tree};

/// The name `@State` is rewritten to.
const STATE_ALIAS: &str = "__OpenIOSState";

/// The extra source file that declares [`STATE_ALIAS`].
pub const SUPPORT_SOURCE: &str = "import SwiftUI\ntypealias __OpenIOSState = SwiftUI.State\n";

const REWROTE_STATE: &str = "OI2007";
const REMOVED_PREVIEW: &str = "OI2008";

/// A rewritten copy of one source file.
#[derive(Debug)]
pub struct Rewritten {
    pub source: String,
    /// One info diagnostic per rewrite, in source order.
    pub notes: Vec<Diagnostic>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot load the Swift grammar: {0}")]
    Grammar(#[from] tree_sitter::LanguageError),
    #[error("parsing was cancelled")]
    Cancelled,
}

struct Edit {
    range: Range<usize>,
    replacement: String,
    code: &'static str,
    message: &'static str,
}

/// [`rewrite_in_place`] for a copy that lives elsewhere: it starts with a
/// `#sourceLocation` directive, so that the compiler reports `file`; every
/// following line keeps its number.
pub fn rewrite(source: &str, file: &str) -> Result<Rewritten, Error> {
    let mut rewritten = rewrite_in_place(source, file)?;
    let location = format!(
        "#sourceLocation(file:\"{}\", line:1)\n",
        location_name(file)
    );
    rewritten.source.insert_str(0, &location);
    Ok(rewritten)
}

/// Rewrites `@State` and removes top-level `#Preview`, keeping line numbers.
/// The notes name `file`.
pub fn rewrite_in_place(source: &str, file: &str) -> Result<Rewritten, Error> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let tree = parse(source)?;
    let mut edits = Vec::new();
    collect(&tree, source, &mut edits);
    edits.sort_by_key(|edit| edit.range.start);

    let mut out = String::with_capacity(source.len());
    let mut notes = Vec::new();
    let mut done = 0;
    for edit in edits {
        // An edit inside a removed region is gone with it.
        if edit.range.start < done {
            continue;
        }
        out.push_str(&source[done..edit.range.start]);
        out.push_str(&edit.replacement);
        done = edit.range.end;
        notes.push(note(source, file, &edit));
    }
    out.push_str(&source[done..]);
    Ok(Rewritten { source: out, notes })
}

fn parse(source: &str) -> Result<Tree, Error> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_swift::LANGUAGE.into())?;
    parser.parse(source, None).ok_or(Error::Cancelled)
}

/// Swift accepts no escapes in `#sourceLocation`, so Windows separators become
/// `/` and characters that would end the literal become `_`.
fn location_name(file: &str) -> String {
    file.chars()
        .map(|c| match c {
            '\\' => '/',
            '"' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect()
}

/// Visits every node without recursion, however deep the source nests.
fn collect(tree: &Tree, source: &str, edits: &mut Vec<Edit>) {
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        match node.kind() {
            "attribute" => edits.extend(state_attribute(node, source)),
            "macro_invocation" => edits.extend(preview_macro(node, source)),
            _ => {}
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

fn named_child<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    let found = node.named_children(&mut cursor).find(|c| c.kind() == kind);
    found
}

/// `@State` or `@SwiftUI.State`, with or without arguments.
fn state_attribute(attribute: Node, source: &str) -> Option<Edit> {
    let user_type = named_child(attribute, "user_type")?;
    let mut cursor = user_type.walk();
    let path: Vec<Node> = user_type
        .named_children(&mut cursor)
        .filter(|c| c.kind() == "type_identifier")
        .collect();
    let names: Vec<&str> = path.iter().map(|n| &source[n.byte_range()]).collect();
    if !matches!(names[..], ["State"] | ["SwiftUI", "State"]) {
        return None;
    }
    let range = path.first()?.start_byte()..path.last()?.end_byte();
    let newlines = source[range.clone()].matches('\n').count();
    Some(Edit {
        replacement: format!("{STATE_ALIAS}{}", "\n".repeat(newlines)),
        range,
        code: REWROTE_STATE,
        message: "'@State' rewritten to '@__OpenIOSState' in the compiled copy",
    })
}

/// A top-level `#Preview`. One that did not parse cleanly is left to the
/// compiler, because its extent is not certain.
fn preview_macro(node: Node, source: &str) -> Option<Edit> {
    if node.parent()?.kind() != "source_file" || node.has_error() {
        return None;
    }
    let name = named_child(node, "simple_identifier")?;
    if &source[name.byte_range()] != "Preview" || !source[node.byte_range()].starts_with('#') {
        return None;
    }
    let start = node.start_byte();
    let mut end = node.end_byte();
    // A `;` left on its own would not compile.
    let rest = source[end..].trim_start_matches([' ', '\t']);
    if rest.starts_with(';') {
        end = source.len() - rest.len() + 1;
    }
    Some(Edit {
        range: start..end,
        replacement: blank(&source[start..end]),
        code: REMOVED_PREVIEW,
        message: "top-level '#Preview' removed from the compiled copy",
    })
}

/// Spaces with the same line breaks, so that lines and columns stay put.
fn blank(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'\n' => '\n',
            b'\r' => '\r',
            _ => ' ',
        })
        .collect()
}

fn note(source: &str, file: &str, edit: &Edit) -> Diagnostic {
    let mut before = &source[..edit.range.start];
    // The edit of an attribute starts after its `@`, which is where to point.
    if edit.code == REWROTE_STATE {
        before = before.trim_end().strip_suffix('@').unwrap_or(before);
    }
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let number = |n: usize| u32::try_from(n + 1).unwrap_or(u32::MAX);
    Diagnostic {
        severity: Severity::Info,
        code: edit.code,
        message: edit.message.to_string(),
        file: file.to_string(),
        line: number(before.matches('\n').count()),
        col: number(before[line_start..].chars().count()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rewritten source without the `#sourceLocation` line.
    fn body(source: &str) -> String {
        let out = rewrite(source, "a.swift").unwrap().source;
        out.split_once('\n').unwrap().1.to_string()
    }

    #[test]
    fn rewrites_state_attributes() {
        let source = "struct A: View {\n    @State private var a = 0\n    @SwiftUI.State var b: Int\n    @State(initialValue: 1) var c: Int\n    private\n    @State\n    var d = 2\n    struct B { @State var e = 0 }\n    func f() { @State var g = 0 }\n}\n";
        let expected = source
            .replace("@SwiftUI.State", "@__OpenIOSState")
            .replace("@State", "@__OpenIOSState");
        assert_eq!(body(source), expected);
    }

    #[test]
    fn leaves_other_attributes_strings_and_comments() {
        let source = "struct A: View {\n    @StateObject var m = M()\n    @GestureState var g = 0\n    @Other.State var o = 0\n    // @State #Preview { A() }\n    /* @State\n    #Preview { A() } */\n    let s = \"@State #Preview\"\n    let t = \"\"\"\n    #Preview { }\n    @State\n    \"\"\"\n    var x: State<Int>\n}\n";
        assert_eq!(body(source), source);
        assert!(rewrite(source, "a.swift").unwrap().notes.is_empty());
    }

    #[test]
    fn removes_top_level_previews_keeping_lines_and_columns() {
        let source = "let a = 1\n#Preview {\n    A()\n}\n#Preview(\"x\", traits: .sizeThatFitsLayout) {\n    @Previewable @State var n = 0\n    A()\n}; let q = 1\n#if DEBUG\n#Preview { A() }\n#endif\nlet z = 2\n";
        let out = body(source);
        assert_eq!(out.lines().count(), source.lines().count());
        let kept: Vec<&str> = out.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            kept,
            [
                "let a = 1",
                "   let q = 1",
                "#if DEBUG",
                "#endif",
                "let z = 2"
            ]
        );
        for (new, old) in out.lines().zip(source.lines()) {
            assert_eq!(new.len(), old.len());
        }
        let notes = rewrite(source, "a.swift").unwrap().notes;
        let at: Vec<_> = notes.iter().map(|n| (n.code, n.line, n.col)).collect();
        // The `@State` inside a removed preview is not reported.
        assert_eq!(at, [("OI2008", 2, 1), ("OI2008", 5, 1), ("OI2008", 10, 1)]);
    }

    #[test]
    fn keeps_nested_previews_and_other_macros() {
        let source = "func f() { #Preview { A() } }\n#warning(\"x\")\n";
        assert_eq!(body(source), source);
    }

    #[test]
    fn keeps_crlf_line_endings() {
        let out = body("#Preview {\r\n    A()\r\n}\r\n");
        assert_eq!(out.matches("\r\n").count(), 3);
        assert!(out.trim().is_empty());
    }

    #[test]
    fn reports_each_state_rewrite_at_the_attribute() {
        let rewritten = rewrite("struct A {\n    @State var a = 0\n}\n", "a.swift").unwrap();
        assert_eq!(
            rewritten.notes[0].to_string(),
            "info[OI2007]: '@State' rewritten to '@__OpenIOSState' in the compiled copy\n  --> a.swift:2:5"
        );
    }

    #[test]
    fn starts_with_the_original_location() {
        let out = rewrite("\u{feff}let a = 1\n", r#"C:\new dir\ü"x.swift"#).unwrap();
        assert_eq!(
            out.source,
            "#sourceLocation(file:\"C:/new dir/ü_x.swift\", line:1)\nlet a = 1\n"
        );
    }
}
