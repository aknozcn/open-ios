//! iOS default fonts and colors, light mode (spec §8).

use crate::ir::Axis;

/// An sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub(crate) const BLACK: Color = Color::rgb(0, 0, 0);
    pub(crate) const WHITE: Color = Color::rgb(255, 255, 255);
    /// Used only to mark unsupported content.
    pub(crate) const MAGENTA: Color = Color::rgb(255, 0, 255);

    pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// The system color called `name`, as in `Color.<name>`.
    pub(crate) fn named(name: &str) -> Option<Color> {
        Some(match name {
            "red" => Color::rgb(0xFF, 0x3B, 0x30),
            "orange" => Color::rgb(0xFF, 0x95, 0x00),
            "yellow" => Color::rgb(0xFF, 0xCC, 0x00),
            "green" => Color::rgb(0x34, 0xC7, 0x59),
            "mint" => Color::rgb(0x00, 0xC7, 0xBE),
            "teal" => Color::rgb(0x30, 0xB0, 0xC7),
            "cyan" => Color::rgb(0x32, 0xAD, 0xE6),
            "blue" | "accentColor" => Color::rgb(0x00, 0x7A, 0xFF),
            "indigo" => Color::rgb(0x58, 0x56, 0xD6),
            "purple" => Color::rgb(0xAF, 0x52, 0xDE),
            "pink" => Color::rgb(0xFF, 0x2D, 0x55),
            "brown" => Color::rgb(0xA2, 0x84, 0x5E),
            "gray" => Color::rgb(0x8E, 0x8E, 0x93),
            "black" | "primary" => Color::BLACK,
            "white" => Color::WHITE,
            // 60% alpha.
            "secondary" => Color {
                r: 0x3C,
                g: 0x3C,
                b: 0x43,
                a: 153,
            },
            "clear" => Color {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Font {
    /// Size in points.
    pub size: f32,
    /// CSS-style weight, 400 = regular.
    pub weight: u16,
}

impl Font {
    pub(crate) const BODY: Font = Font {
        size: 17.0,
        weight: 400,
    };
    pub(crate) const CAPTION: Font = Font {
        size: 12.0,
        weight: 400,
    };
}

/// Environment values inherited by descendants (spec §4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Env {
    pub font: Font,
    pub foreground: Color,
    /// Axis of the nearest enclosing stack; decides how a `Spacer` grows.
    pub stack_axis: Option<Axis>,
}

impl Env {
    /// This environment inside a container with the given stack axis.
    pub(crate) fn within(&self, stack_axis: Option<Axis>) -> Env {
        Env {
            stack_axis,
            ..*self
        }
    }

    /// This environment with another foreground color.
    pub(crate) fn colored(&self, foreground: Color) -> Env {
        Env {
            foreground,
            ..*self
        }
    }
}

impl Default for Env {
    fn default() -> Self {
        Self {
            font: Font::BODY,
            foreground: Color::BLACK,
            stack_axis: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_colors_match_the_table() {
        assert_eq!(Color::named("red"), Some(Color::rgb(255, 59, 48)));
        assert_eq!(Color::named("accentColor"), Color::named("blue"));
        assert_eq!(Color::named("primary"), Some(Color::BLACK));
        assert_eq!(Color::named("secondary").map(|c| c.a), Some(153));
        assert_eq!(Color::named("clear").map(|c| c.a), Some(0));
        assert_eq!(Color::named("chartreuse"), None);
    }

    #[test]
    fn defaults_are_black_body_text() {
        let env = Env::default();
        assert_eq!((env.font.size, env.font.weight), (17.0, 400));
        assert_eq!(env.foreground, Color::BLACK);
        assert_eq!(Font::CAPTION.size, 12.0);
    }
}
