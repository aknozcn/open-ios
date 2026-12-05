//! Source text → tree-sitter syntax tree.

use tree_sitter::{Parser, Tree};

use crate::Error;

/// Parses Swift source. Syntax errors are recorded inside the tree.
pub(crate) fn parse(source: &str) -> Result<Tree, Error> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_swift::LANGUAGE.into())
        .map_err(|e| Error::Parser(e.to_string()))?;
    parser
        .parse(source, None)
        .ok_or_else(|| Error::Parser("parsing was cancelled".to_string()))
}

/// The tree-sitter S-expression of a source file (for `openios debug ast`).
pub fn debug_ast(path: &std::path::Path) -> Result<String, Error> {
    let source = crate::read_source(path)?;
    Ok(parse(&source)?.root_node().to_sexp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_call_with_a_modifier() {
        let tree = parse("Text(\"a\").bold()").unwrap();
        let sexp = tree.root_node().to_sexp();
        assert!(!tree.root_node().has_error());
        assert!(sexp.contains("navigation_expression"));
        assert!(sexp.contains("line_string_literal"));
    }

    #[test]
    fn records_syntax_errors_in_the_tree() {
        assert!(parse("struct A {").unwrap().root_node().has_error());
    }
}
