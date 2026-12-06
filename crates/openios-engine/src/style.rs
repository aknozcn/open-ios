//! iOS default fonts and colors, light mode (spec §8).

use crate::scene::Axis;

/// An sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    /// The default accent color.
    pub const BLUE: Color = Color::rgb(0x00, 0x7A, 0xFF);
    /// 29% alpha.
    pub const DIVIDER: Color = Color {
        r: 0x3C,
        g: 0x3C,
        b: 0x43,
        a: 74,
    };
    /// The system green: an `on` switch.
    pub const GREEN: Color = Color::rgb(0x34, 0xC7, 0x59);
    /// Used only to mark unsupported content.
    pub const MAGENTA: Color = Color::rgb(255, 0, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// This color with its alpha multiplied by `opacity` (0 to 1).
    pub fn faded(self, opacity: f32) -> Color {
        Color {
            a: (f32::from(self.a) * opacity.clamp(0.0, 1.0)).round() as u8,
            ..self
        }
    }

    /// The system color called `name`, as in `Color.<name>`.
    pub fn named(name: &str) -> Option<Color> {
        Some(match name {
            "red" => Color::rgb(0xFF, 0x3B, 0x30),
            "orange" => Color::rgb(0xFF, 0x95, 0x00),
            "yellow" => Color::rgb(0xFF, 0xCC, 0x00),
            "green" => Color::rgb(0x34, 0xC7, 0x59),
            "mint" => Color::rgb(0x00, 0xC7, 0xBE),
            "teal" => Color::rgb(0x30, 0xB0, 0xC7),
            "cyan" => Color::rgb(0x32, 0xAD, 0xE6),
            "blue" => Color::BLUE,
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

/// A color as written in the source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorValue {
    Fixed(Color),
    /// `Color.accentColor`, which follows `.tint`.
    Accent {
        opacity: f32,
    },
}

impl ColorValue {
    /// The color called `name`, as in `Color.<name>`.
    pub fn named(name: &str) -> Option<ColorValue> {
        if name == "accentColor" {
            return Some(ColorValue::Accent { opacity: 1.0 });
        }
        Color::named(name).map(ColorValue::Fixed)
    }

    pub fn faded(self, by: f32) -> ColorValue {
        match self {
            ColorValue::Fixed(color) => ColorValue::Fixed(color.faded(by)),
            ColorValue::Accent { opacity } => ColorValue::Accent {
                opacity: opacity * by.clamp(0.0, 1.0),
            },
        }
    }

    pub fn resolve(self, env: &Env) -> Color {
        match self {
            ColorValue::Fixed(color) => color,
            ColorValue::Accent { opacity } => env.tint.faded(opacity),
        }
    }
}

impl From<Color> for ColorValue {
    fn from(color: Color) -> Self {
        ColorValue::Fixed(color)
    }
}

pub const REGULAR: u16 = 400;
pub const MEDIUM: u16 = 500;
pub const SEMIBOLD: u16 = 600;
pub const BOLD: u16 = 700;

/// A font weight by name: the nearest bundled weight, and whether that is the
/// requested one.
pub fn weight_named(name: &str) -> Option<(u16, bool)> {
    Some(match name {
        "regular" => (REGULAR, true),
        "medium" => (MEDIUM, true),
        "semibold" => (SEMIBOLD, true),
        "bold" => (BOLD, true),
        "ultraLight" | "thin" | "light" => (REGULAR, false),
        "heavy" | "black" => (BOLD, false),
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Font {
    /// Size in points.
    pub size: f32,
    /// CSS-style weight, 400 = regular.
    pub weight: u16,
}

impl Font {
    pub const fn new(size: f32, weight: u16) -> Self {
        Self { size, weight }
    }

    pub const BODY: Font = Font::new(17.0, REGULAR);
    pub const CAPTION: Font = Font::new(12.0, REGULAR);

    /// The text style called `name`, as in `Font.<name>`.
    pub fn style(name: &str) -> Option<Font> {
        Some(match name {
            "largeTitle" => Font::new(34.0, REGULAR),
            "title" => Font::new(28.0, REGULAR),
            "title2" => Font::new(22.0, REGULAR),
            "title3" => Font::new(20.0, REGULAR),
            "headline" => Font::new(17.0, SEMIBOLD),
            "body" => Font::BODY,
            "callout" => Font::new(16.0, REGULAR),
            "subheadline" => Font::new(15.0, REGULAR),
            "footnote" => Font::new(13.0, REGULAR),
            "caption" => Font::CAPTION,
            "caption2" => Font::new(11.0, REGULAR),
            _ => return None,
        })
    }
}

/// A modifier that only changes the environment of its subtree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnvValue {
    Foreground(ColorValue),
    Tint(ColorValue),
    Font(Font),
    /// `.fontWeight` and `.bold`; `None` restores the font's own weight.
    FontWeight(Option<u16>),
    /// 0 = leading, 0.5 = center, 1 = trailing.
    TextAlignment(f32),
    LineLimit(Option<usize>),
    /// `.scrollIndicators`: whether scroll views below draw their indicator.
    ScrollIndicators(bool),
    /// `.scrollDisabled`: scroll views below cannot be scrolled.
    ScrollDisabled(bool),
}

/// Environment values inherited by descendants (spec §4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Env {
    font: Font,
    weight: Option<u16>,
    /// `None` until something sets it: black, or the tint inside a button.
    foreground: Option<Color>,
    tint: Color,
    /// A `.tint` was applied (a switch is green until then).
    tint_set: bool,
    /// Axis of the nearest enclosing stack; decides how a `Spacer` grows.
    pub stack_axis: Option<Axis>,
    pub text_alignment: f32,
    pub line_limit: Option<usize>,
    /// Scroll views draw an indicator (default true).
    pub scroll_indicators: bool,
    /// Scroll views ignore scrolling (default false).
    pub scroll_disabled: bool,
}

impl Env {
    /// This environment inside a container with the given stack axis.
    pub fn within(&self, stack_axis: Option<Axis>) -> Env {
        Env {
            stack_axis,
            ..*self
        }
    }

    /// This environment with one value changed.
    pub fn with(&self, value: EnvValue) -> Env {
        let mut env = *self;
        match value {
            EnvValue::Foreground(color) => env.foreground = Some(color.resolve(self)),
            EnvValue::Tint(color) => {
                env.tint = color.resolve(self);
                env.tint_set = true;
            }
            EnvValue::Font(font) => env.font = font,
            EnvValue::FontWeight(weight) => env.weight = weight,
            EnvValue::TextAlignment(factor) => env.text_alignment = factor,
            EnvValue::LineLimit(limit) => env.line_limit = limit,
            EnvValue::ScrollIndicators(shown) => env.scroll_indicators = shown,
            EnvValue::ScrollDisabled(disabled) => env.scroll_disabled = disabled,
        }
        env
    }

    /// The environment of a button's label: the accent color unless a
    /// foreground color was set outside.
    pub fn button_label(&self) -> Env {
        Env {
            foreground: Some(self.foreground.unwrap_or(self.tint)),
            stack_axis: None,
            ..*self
        }
    }

    pub fn foreground(&self) -> Color {
        self.foreground.unwrap_or(Color::BLACK)
    }

    /// The accent color: blue until a `.tint` changes it.
    pub fn tint(&self) -> Color {
        self.tint
    }

    /// Whether a `.tint` was applied on the way down.
    pub fn tint_set(&self) -> bool {
        self.tint_set
    }

    /// The font text is drawn in, weight overrides applied.
    pub fn text_font(&self) -> Font {
        Font {
            weight: self.weight.unwrap_or(self.font.weight),
            ..self.font
        }
    }
}

impl Default for Env {
    fn default() -> Self {
        Self {
            font: Font::BODY,
            weight: None,
            foreground: None,
            tint: Color::BLUE,
            tint_set: false,
            stack_axis: None,
            text_alignment: 0.0,
            line_limit: None,
            scroll_indicators: true,
            scroll_disabled: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_colors_match_the_table() {
        assert_eq!(Color::named("red"), Some(Color::rgb(255, 59, 48)));
        assert_eq!(
            ColorValue::named("accentColor").map(|c| c.resolve(&Env::default())),
            Color::named("blue")
        );
        assert_eq!(Color::named("primary"), Some(Color::BLACK));
        assert_eq!(Color::named("secondary").map(|c| c.a), Some(153));
        assert_eq!(Color::named("clear").map(|c| c.a), Some(0));
        assert_eq!(Color::named("chartreuse"), None);
    }

    #[test]
    fn defaults_are_black_body_text() {
        let env = Env::default();
        assert_eq!(env.text_font(), Font::new(17.0, 400));
        assert_eq!(env.foreground(), Color::BLACK);
        assert_eq!(Font::CAPTION.size, 12.0);
    }

    #[test]
    fn text_styles_match_the_table() {
        for (name, size, weight) in [
            ("largeTitle", 34.0, 400),
            ("title", 28.0, 400),
            ("title2", 22.0, 400),
            ("title3", 20.0, 400),
            ("headline", 17.0, 600),
            ("body", 17.0, 400),
            ("callout", 16.0, 400),
            ("subheadline", 15.0, 400),
            ("footnote", 13.0, 400),
            ("caption", 12.0, 400),
            ("caption2", 11.0, 400),
        ] {
            assert_eq!(Font::style(name), Some(Font::new(size, weight)), "{name}");
        }
        assert_eq!(Font::style("huge"), None);
    }

    #[test]
    fn weights_fall_back_to_bundled_ones() {
        assert_eq!(weight_named("semibold"), Some((600, true)));
        assert_eq!(weight_named("light"), Some((400, false)));
        assert_eq!(weight_named("black"), Some((700, false)));
        assert_eq!(weight_named("chunky"), None);
    }

    #[test]
    fn tint_drives_accent_and_button_labels() {
        let env = Env::default();
        assert_eq!(env.button_label().foreground(), Color::BLUE);
        let red = Color::rgb(255, 0, 0);
        let tinted = env.with(EnvValue::Tint(red.into()));
        assert_eq!(tinted.button_label().foreground(), red);
        let accent = ColorValue::Accent { opacity: 0.5 };
        assert_eq!(accent.resolve(&tinted), red.faded(0.5));
        let white = tinted.with(EnvValue::Foreground(Color::WHITE.into()));
        assert_eq!(white.button_label().foreground(), Color::WHITE);
    }

    #[test]
    fn weight_override_applies_over_any_font() {
        let env = Env::default()
            .with(EnvValue::FontWeight(Some(BOLD)))
            .with(EnvValue::Font(Font::new(28.0, REGULAR)));
        assert_eq!(env.text_font(), Font::new(28.0, BOLD));
        let reset = env.with(EnvValue::FontWeight(None));
        assert_eq!(reset.text_font(), Font::new(28.0, REGULAR));
    }
}
