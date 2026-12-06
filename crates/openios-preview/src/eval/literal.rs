//! Literal values: numbers, colors, alignments and edge sets (spec §5).

use tree_sitter::Node as Syntax;

use super::{named_children, navigation, Evaluator};
use crate::diag;
use crate::style::{weight_named, Color, ColorValue, Font};
use openios_engine::scene::{Alignment, Span, FIRST_BASELINE, LAST_BASELINE};

/// Largest magnitude accepted for a dimension; keeps all layout sums finite.
pub(super) const MAX_DIMENSION: f32 = 1_000_000.0;

/// Accepted range of explicit font sizes, in points.
const FONT_SIZES: std::ops::RangeInclusive<f32> = 1.0..=500.0;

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
        "leadingFirstTextBaseline" => (0.0, FIRST_BASELINE),
        "centerFirstTextBaseline" => (0.5, FIRST_BASELINE),
        "trailingFirstTextBaseline" => (1.0, FIRST_BASELINE),
        "leadingLastTextBaseline" => (0.0, LAST_BASELINE),
        "centerLastTextBaseline" => (0.5, LAST_BASELINE),
        "trailingLastTextBaseline" => (1.0, LAST_BASELINE),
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
        // Proxy members and arithmetic over them, inside a GeometryReader.
        if let Some(value) = self.proxy_number(node) {
            return Some(value);
        }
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

    /// `.red`, `Color.red` or `Color(red:green:blue:)`, optionally followed
    /// by `.opacity(x)`.
    pub(super) fn color(&self, node: Syntax) -> Option<ColorValue> {
        let node = self.resolve(node);
        if node.kind() != "call_expression" {
            return ColorValue::named(member_of(self.text(node), &["Color"])?);
        }
        let [callee, suffix] = named_children(node)[..] else {
            return None;
        };
        if matches!(self.text(callee), "Color" | "SwiftUI.Color") {
            return self.rgb(suffix).map(ColorValue::Fixed);
        }
        let base = match callee.kind() {
            // `Color.red.opacity` or `Color(...).opacity`.
            "navigation_expression" => {
                let (target, member) = navigation(callee)?;
                (self.member_name(member) == "opacity").then(|| self.color(target))??
            }
            // `.red.opacity` parses as a prefix `.` before `red.opacity`.
            "prefix_expression" if self.text(callee).starts_with('.') => {
                let (target, member) = navigation(callee.child_by_field_name("target")?)?;
                (self.member_name(member) == "opacity")
                    .then(|| ColorValue::named(self.text(target)))??
            }
            _ => return None,
        };
        let arguments = self.arguments(suffix)?;
        match arguments.values[..] {
            [(None, amount)] if arguments.closure.is_none() => {
                let amount = self.number(amount).filter(|a| a.is_finite())?;
                Some(base.faded(amount))
            }
            _ => None,
        }
    }

    /// The `(red:green:blue:)` or `(red:green:blue:opacity:)` arguments of a
    /// `Color` call.
    pub(super) fn rgb(&self, suffix: Syntax) -> Option<Color> {
        let arguments = self.arguments(suffix)?;
        if arguments.closure.is_some() {
            return None;
        }
        let (rgb, opacity) = match arguments.values[..] {
            [ref rgb @ .., (Some("opacity"), opacity)] => (rgb, Some(opacity)),
            ref rgb => (rgb, None),
        };
        let &[(Some("red"), r), (Some("green"), g), (Some("blue"), b)] = rgb else {
            return None;
        };
        let unit = |node| {
            let value = self.number(node)?;
            value.is_finite().then(|| value.clamp(0.0, 1.0))
        };
        let channel = |node| Some((unit(node)? * 255.0).round() as u8);
        let color = Color::rgb(channel(r)?, channel(g)?, channel(b)?);
        match opacity {
            Some(opacity) => Some(color.faded(unit(opacity)?)),
            None => Some(color),
        }
    }

    /// A text style such as `.title`, or `.system(size:weight:design:)`.
    pub(super) fn font(&mut self, node: Syntax, span: Span) -> Option<Font> {
        if node.kind() != "call_expression" {
            return Font::style(member_of(self.text(node), &["Font"])?);
        }
        let [callee, suffix] = named_children(node)[..] else {
            return None;
        };
        if member_of(self.text(callee), &["Font"])? != "system" {
            return None;
        }
        let arguments = self.arguments(suffix)?;
        if arguments.closure.is_some() {
            return None;
        }
        let mut size = None;
        let mut weight = None;
        let mut design = None;
        for &(label, value) in &arguments.values {
            match label? {
                "size" => size = Some(self.number(value).filter(|s| !s.is_nan())?),
                "weight" => weight = Some(value),
                "design" => design = Some(member_of(self.text(value), &["Font.Design"])?),
                _ => return None,
            }
        }
        let mut size = size?;
        let weight = match weight {
            Some(weight) => self.font_weight(weight, span)?,
            None => None,
        };
        if !FONT_SIZES.contains(&size) {
            let adjusted = size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
            self.diags.warning(
                diag::INVALID_DIMENSION,
                span,
                format!("invalid font size {size} (using {adjusted})"),
            );
            size = adjusted;
        }
        if let Some(design) = design.filter(|&d| d != "default") {
            self.diags.warning(
                diag::UNSUPPORTED_ARGUMENT,
                span,
                format!("font design '.{design}' is unsupported (using the default design)"),
            );
        }
        Some(Font::new(size, weight.unwrap_or(Font::BODY.weight)))
    }

    /// A weight such as `.bold`, or `nil`. Weights without a bundled font are
    /// replaced by the nearest one, with a warning.
    pub(super) fn font_weight(&mut self, node: Syntax, span: Span) -> Option<Option<u16>> {
        if self.text(node) == "nil" {
            return Some(None);
        }
        let name = member_of(self.text(node), &["Font.Weight"])?;
        let (weight, exact) = weight_named(name)?;
        if !exact {
            let used = if weight > Font::BODY.weight {
                "bold"
            } else {
                "regular"
            };
            self.diags.warning(
                diag::UNSUPPORTED_ARGUMENT,
                span,
                format!("font weight '.{name}' is not bundled (using .{used})"),
            );
        }
        Some(Some(weight))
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
