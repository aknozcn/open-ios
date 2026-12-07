//! `@State var x = <literal>`: a constant holding its initial value (spec §5).

use std::collections::HashMap;
use std::ops::Range;

use tree_sitter::Node as Syntax;

use super::{child_of_kind, named_children, Evaluator};

#[derive(Debug, Default)]
pub(super) struct State<'a> {
    /// Byte range of each literal initial value, by property name.
    values: HashMap<&'a str, Range<usize>>,
    /// References are only replaced inside `body`, so initial values that
    /// mention other properties can never form a cycle.
    body: Range<usize>,
}

/// Whether `value` is written like a literal: a string, number, boolean,
/// `nil`, or a color or font value.
fn is_literal(value: Syntax, text: &str) -> bool {
    match value.kind() {
        "line_string_literal"
        | "integer_literal"
        | "real_literal"
        | "boolean_literal"
        | "prefix_expression"
        | "navigation_expression" => true,
        "call_expression" => ["Color", "Font", "."]
            .iter()
            .any(|start| text.starts_with(start)),
        _ => text == "nil",
    }
}

impl<'a> Evaluator<'a> {
    /// The `@State` properties of a view struct that have a literal value.
    pub(super) fn state_of(&self, declaration: Syntax, body: Syntax) -> State<'a> {
        let members = declaration
            .child_by_field_name("body")
            .map(named_children)
            .unwrap_or_default();
        let values = members
            .into_iter()
            .filter(|member| member.kind() == "property_declaration")
            .filter(|member| {
                child_of_kind(*member, "modifiers").is_some_and(|modifiers| {
                    named_children(modifiers)
                        .into_iter()
                        .any(|m| matches!(self.text(m), "@State" | "@SwiftUI.State"))
                })
            })
            .filter_map(|member| {
                let name = self.text(member.child_by_field_name("name")?);
                let value = member.child_by_field_name("value")?;
                is_literal(value, self.text(value)).then(|| (name, value.byte_range()))
            })
            .collect();
        State {
            values,
            body: body.byte_range(),
        }
    }

    /// The source text of the literal initial value of the `@State` property `name`.
    pub(super) fn state_source(&self, name: &str) -> Option<&'a str> {
        let range = self.state.values.get(name)?;
        self.source.get(range.clone())
    }

    /// The initial value if `node` names a `@State` property, else `node`.
    /// Anything unknown stays as it is and is diagnosed where it is used.
    pub(super) fn resolve<'t>(&self, node: Syntax<'t>) -> Syntax<'t> {
        if node.kind() != "simple_identifier" || !self.state.body.contains(&node.start_byte()) {
            return node;
        }
        let Some(range) = self.state.values.get(self.text(node)) else {
            return node;
        };
        let mut root = node;
        while let Some(parent) = root.parent() {
            root = parent;
        }
        root.named_descendant_for_byte_range(range.start, range.end)
            .unwrap_or(node)
    }
}

impl<'a> Evaluator<'a> {
    /// The initial value of the `@State` property `name` (a literal), found
    /// in the tree of `anchor`. Only inside the `body`.
    pub(super) fn state_literal<'t>(&self, name: &str, anchor: Syntax<'t>) -> Option<Syntax<'t>> {
        if !self.state.body.contains(&anchor.start_byte()) {
            return None;
        }
        let range = self.state.values.get(name)?;
        let mut root = anchor;
        while let Some(parent) = root.parent() {
            root = parent;
        }
        root.named_descendant_for_byte_range(range.start, range.end)
    }
}
