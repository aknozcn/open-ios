//! Literal values: numbers, colors, alignments and edge sets (spec §5).

use tree_sitter::Node as Syntax;

use super::{named_children, Evaluator};
use crate::ir::Alignment;
use crate::style::Color;

/// Largest magnitude accepted for a dimension; keeps all layout sums finite.
pub(super) const MAX_DIMENSION: f32 = 1_000_000.0;

/// The name in `.name`, `Owner.name` or `SwiftUI.Owner.name`.
pub(super) fn member_of<'a>(text: &'a str, owners: &[&str]) -> Option<&'a str> {
    let text = text.strip_prefix("SwiftUI.").unwrap_or(text);
    let name = owners
        .iter()
        .find_map(|owner| text.strip_prefix(owner)?.strip_prefix('.'))
        .or_else(|| text.strip_prefix('.'))?;
    (!name.is_empty() && name.chars().all(char::is_alphanumeric)).then_some(name)
}

pub(super) fn alignment(name: &str) -> Option<Alignment> {
    let (x, y) = match name {
        "topLeading" => (0.0, 0.0),
        "top" => (0.5, 0.0),
        "topTrailing" => (1.0, 0.0),
        "leading" => (0.0, 0.5),
        "center" => (0.5, 0.5),
        "trailing" => (1.0, 0.5),
        "bottomLeading" => (0.0, 1.0),
        "bottom" => (0.5, 1.0),
        "bottomTrailing" => (1.0, 1.0),
        _ => return None,
    };
    Some(Alignment { x, y })
}

/// Which edges a padding applies to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Edges {
    pub top: bool,
    pub leading: bool,
    pub bottom: bool,
    pub trailing: bool,
}

impl Edges {
    pub(super) const ALL: Edges = Edges {
        top: true,
        leading: true,
        bottom: true,
        trailing: true,
    };

    fn add(&mut self, name: &str) -> Option<()> {
        match name {
            "top" => self.top = true,
            "leading" => self.leading = true,
            "bottom" => self.bottom = true,
            "trailing" => self.trailing = true,
            "horizontal" => {
                self.leading = true;
                self.trailing = true;
            }
            "vertical" => {
                self.top = true;
                self.bottom = true;
            }
            "all" => *self = Edges::ALL,
            _ => return None,
        }
        Some(())
    }
}

impl Evaluator<'_> {
    /// A numeric literal, possibly negated, or `.infinity` / `.nan`.
    pub(super) fn number(&self, node: Syntax) -> Option<f32> {
        let text = self.text(node);
        match node.kind() {
            "integer_literal" | "real_literal" => text.replace('_', "").parse().ok(),
            "prefix_expression" if text.starts_with('-') => {
                self.number(node.child_by_field_name("target")?).map(|n| -n)
            }
            "prefix_expression" | "navigation_expression" => {
                match member_of(text, &["CGFloat", "Double", "Float"])? {
                    "infinity" => Some(f32::INFINITY),
                    "nan" => Some(f32::NAN),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// A number or `nil`.
    pub(super) fn optional_number(&self, node: Syntax) -> Option<Option<f32>> {
        if self.text(node) == "nil" {
            Some(None)
        } else {
            self.number(node).map(Some)
        }
    }

    /// `.red`, `Color.red` or `Color(red:green:blue:)`.
    pub(super) fn color(&self, node: Syntax) -> Option<Color> {
        if node.kind() != "call_expression" {
            return Color::named(member_of(self.text(node), &["Color"])?);
        }
        let [callee, suffix] = named_children(node)[..] else {
            return None;
        };
        if !matches!(self.text(callee), "Color" | "SwiftUI.Color") {
            return None;
        }
        self.rgb(suffix)
    }

    /// The `(red:green:blue:)` arguments of a `Color` call.
    pub(super) fn rgb(&self, suffix: Syntax) -> Option<Color> {
        let arguments = self.arguments(suffix)?;
        if arguments.closure.is_some() {
            return None;
        }
        let [(Some("red"), r), (Some("green"), g), (Some("blue"), b)] = arguments.values[..] else {
            return None;
        };
        let channel = |node| {
            let value = self.number(node)?;
            value
                .is_finite()
                .then(|| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
        };
        Some(Color::rgb(channel(r)?, channel(g)?, channel(b)?))
    }

    pub(super) fn alignment_value(&self, node: Syntax) -> Option<Alignment> {
        alignment(member_of(self.text(node), &["Alignment"])?)
    }

    /// `.top`, `Edge.Set.horizontal` or an array of those.
    pub(super) fn edges(&self, node: Syntax) -> Option<Edges> {
        let items = if node.kind() == "array_literal" {
            named_children(node)
        } else {
            vec![node]
        };
        let mut edges = Edges::default();
        for item in items {
            edges.add(member_of(self.text(item), &["Edge.Set", "Edge"])?)?;
        }
        Some(edges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_names_require_a_known_owner() {
        assert_eq!(member_of(".red", &["Color"]), Some("red"));
        assert_eq!(member_of("Color.red", &["Color"]), Some("red"));
        assert_eq!(member_of("SwiftUI.Color.red", &["Color"]), Some("red"));
        assert_eq!(member_of("Theme.red", &["Color"]), None);
        assert_eq!(member_of(".red.opacity", &["Color"]), None);
        assert_eq!(member_of("red", &["Color"]), None);
    }

    #[test]
    fn alignments_map_to_factors() {
        assert_eq!(
            alignment("bottomTrailing"),
            Some(Alignment { x: 1.0, y: 1.0 })
        );
        assert_eq!(alignment("center"), Some(Alignment::CENTER));
        assert_eq!(alignment("firstTextBaseline"), None);
    }
}
