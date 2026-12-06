//! Diagnostics (spec §9). Codes are the `OI*` constants defined below.

use std::fmt;

use crate::ir::Span;

pub(crate) const SYNTAX_ERROR: &str = "OI1001";
pub(crate) const VIEW_NOT_FOUND: &str = "OI1002";
pub(crate) const MISSING_BODY: &str = "OI1003";
pub(crate) const IGNORED_DECLARATION: &str = "OI1004";
pub(crate) const UNSUPPORTED_VIEW: &str = "OI2001";
pub(crate) const UNSUPPORTED_MODIFIER: &str = "OI2002";
pub(crate) const UNSUPPORTED_ARGUMENT: &str = "OI2003";
pub(crate) const UNSUPPORTED_INTERPOLATION: &str = "OI2004";
pub(crate) const MULTIPLE_VIEWS: &str = "OI2005";
pub(crate) const MARKDOWN_NOT_INTERPRETED: &str = "OI2006";
pub(crate) const MISSING_GLYPH: &str = "OI3001";
pub(crate) const CONTENT_OVERFLOW: &str = "OI3002";
pub(crate) const INVALID_DIMENSION: &str = "OI3003";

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

/// rustc-style, two lines, without a trailing newline.
impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}[{}]: {}", self.severity, self.code, self.message)?;
        write!(f, "  --> {}:{}:{}", self.file, self.line, self.col)
    }
}

/// Collects diagnostics for one source file.
#[derive(Debug)]
pub(crate) struct Diagnostics {
    file: String,
    items: Vec<Diagnostic>,
}

impl Diagnostics {
    pub(crate) fn new(file: &str) -> Self {
        Self {
            file: file.to_string(),
            items: Vec::new(),
        }
    }

    pub(crate) fn error(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        self.push(Severity::Error, code, span, message.into());
    }

    pub(crate) fn warning(&mut self, code: &'static str, span: Span, message: impl Into<String>) {
        self.push(Severity::Warning, code, span, message.into());
    }

    fn push(&mut self, severity: Severity, code: &'static str, span: Span, message: String) {
        self.items.push(Diagnostic {
            severity,
            code,
            // Messages are one line by contract.
            message: message.replace(['\r', '\n'], " "),
            file: self.file.clone(),
            line: span.line,
            col: span.col,
        });
    }

    pub(crate) fn into_vec(self) -> Vec<Diagnostic> {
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
    fn messages_stay_on_one_line() {
        let mut diags = Diagnostics::new("a.swift");
        diags.error(SYNTAX_ERROR, Span { line: 1, col: 1 }, "a\nb");
        assert_eq!(diags.into_vec()[0].message, "a b");
    }
}
