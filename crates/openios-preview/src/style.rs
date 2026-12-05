//! iOS default fonts and colors, light mode (spec §8).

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
}

impl Default for Env {
    fn default() -> Self {
        Self {
            font: Font::BODY,
            foreground: Color::BLACK,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_black_body_text() {
        let env = Env::default();
        assert_eq!((env.font.size, env.font.weight), (17.0, 400));
        assert_eq!(env.foreground, Color::BLACK);
        assert_eq!(Font::CAPTION.size, 12.0);
    }
}
