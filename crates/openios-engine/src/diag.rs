//! Diagnostics (spec §9). Codes are the `OI*` constants defined below.

use std::fmt;

use crate::scene::Span;

pub const SYNTAX_ERROR: &str = "OI1001";
pub const VIEW_NOT_FOUND: &str = "OI1002";
pub const MISSING_BODY: &str = "OI1003";
pub const IGNORED_DECLARATION: &str = "OI1004";
pub const CANNOT_READ: &str = "OI1005";
pub const UNSUPPORTED_VIEW: &str = "OI2001";
pub const UNSUPPORTED_MODIFIER: &str = "OI2002";
pub const UNSUPPORTED_ARGUMENT: &str = "OI2003";
pub const UNSUPPORTED_INTERPOLATION: &str = "OI2004";
pub const MULTIPLE_VIEWS: &str = "OI2005";
pub const MARKDOWN_NOT_INTERPRETED: &str = "OI2006";
pub const MISSING_GLYPH: &str = "OI3001";
pub const CONTENT_OVERFLOW: &str = "OI3002";
pub const INVALID_DIMENSION: &str = "OI3003";
/// A lazy container is laid out eagerly and capped (`scene::MAX_LAZY_CHILDREN`).
pub const LAZY_APPROXIMATED: &str = "OI3050";
/// `ScrollViewReader` / `scrollTo` and similar: accepted, no effect.
pub const SCROLL_UNSUPPORTED: &str = "OI3051";
/// A navigation link, or a presentation whose state is not a literal: the
/// static preview shows the root view and what is presented by a literal.
pub const NAVIGATION_STATIC: &str = "OI3064";
/// A `GeometryReader` did not settle within `geometry::MAX_ROUNDS` rounds.
pub const GEOMETRY_UNSETTLED: &str = "OI3062";
/// A custom `Layout` could not run or broke a rule (no callbacks, bad size,
/// a subview not placed or placed twice).
pub const CUSTOM_LAYOUT: &str = "OI3063";
/// `withAnimation`, `.animation`, `.transition` or `.matchedGeometryEffect` in
/// the interpreter: only the end state is drawn, nothing moves (the compiled
/// runtime plays it).
pub const ANIMATION_NOT_PLAYED: &str = "OI3070";
/// An `Image(systemName:)` without a stand-in icon (drawn as a placeholder).
pub const UNKNOWN_SYMBOL: &str = "OI3060";
/// `.symbolRenderingMode(.palette)` or `.multicolor`: drawn in one color.
pub const SYMBOL_MODE_APPROXIMATED: &str = "OI3061";
/// The parser or renderer failed.
pub const INTERNAL_ERROR: &str = "OI9001";
/// An output file could not be written.
pub const CANNOT_WRITE: &str = "OI9002";
/// The input file could not be watched for changes.
pub const CANNOT_WATCH: &str = "OI9003";
/// An output path names the input file or the other output.
pub const PATH_CONFLICT: &str = "OI9004";
/// A request to a server front end is invalid.
pub const INVALID_REQUEST: &str = "OI9005";

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        })
    }
}

/// One problem found in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub file: String,
    /// 1-based line.
    pub line: u32,
    /// 1-based column, counted in characters.
    pub col: u32,
}

impl Diagnostic {
    /// An error about a whole file, which has no source position: it points
    /// at line 1, column 1.
    pub fn file_error(code: &'static str, file: &str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: one_line(&message.into()),
            file: file.to_string(),
            line: 1,
            col: 1,
        }
    }
}

/// Messages are one line by contract.
fn one_line(message: &str) -> String {
    message.replace(['\r', '\n'], " ")
}

/// rustc-style, two lines, without a trailing newline.
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}[{}]: {}", self.severity, self.code, self.message)?;
        write!(f, "  --> {}:{}:{}", self.file, self.line, self.col)
    }
}

/// Collects diagnostics for one source file.
#[derive(Debug)]
pub struct Diagnostics {
    file: String,
    items: Vec<Diagnostic>,
}

impl Diagnostics {
    pub fn new(file: &str) -> Self {
        Self {
            file: file.to_string(),
            items: Vec::new(),
        }
    }

    pub fn error(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        self.push(Severity::Error, code, span, message.into());
    }

    pub fn warning(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        self.push(Severity::Warning, code, span, message.into());
    }

    fn push(&mut self, severity: Severity, code: &'static str, span: Span, message: String) {
        self.items.push(Diagnostic {
            severity,
            code,
            message: one_line(&message),
            file: self.file.clone(),
            line: span.line,
            col: span.col,
        });
    }

    pub fn into_vec(self) -> Vec<Diagnostic> {
        self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rustc_style() {
        let mut diags = Diagnostics::new("ContentView.swift");
        diags.warning(
            UNSUPPORTED_MODIFIER,
            Span { line: 12, col: 9 },
            "unsupported modifier '.shadow' (ignored)",
        );
        assert_eq!(
            diags.into_vec()[0].to_string(),
            "warning[OI2002]: unsupported modifier '.shadow' (ignored)\n  --> ContentView.swift:12:9"
        );
    }

    #[test]
    fn formats_errors_rustc_style() {
        let error = Diagnostic::file_error(CANNOT_WRITE, "out.png", "cannot write\nout.png");
        assert_eq!(
            error.to_string(),
            "error[OI9002]: cannot write out.png\n  --> out.png:1:1"
        );
    }

    #[test]
    fn messages_stay_on_one_line() {
        let mut diags = Diagnostics::new("a.swift");
        diags.error(SYNTAX_ERROR, Span { line: 1, col: 1 }, "a\nb");
        assert_eq!(diags.into_vec()[0].message, "a b");
    }
}
