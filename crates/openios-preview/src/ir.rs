//! View tree produced by evaluation (spec §4).

/// Source position, 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub kind: NodeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NodeKind {
    Text {
        content: String,
    },
    /// Unsupported input, drawn as a visible dashed box.
    Placeholder {
        name: String,
    },
}
