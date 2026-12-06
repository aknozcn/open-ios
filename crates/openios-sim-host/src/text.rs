//! Text measuring and drawing for the host, on the engine's text system.

use openios_engine::style::{Color, Font};
use openios_engine::text::{TextBlock, TextOptions, TextSystem};
use tiny_skia::Pixmap;

/// Shaped text; `width` and `height` are in points.
pub type Shaped = TextBlock;

/// Shapes and draws text with the bundled Inter fonts. Shaping and glyph
/// masks are cached by the engine.
#[derive(Default)]
pub struct TextEngine {
    system: TextSystem,
}

impl TextEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// The engine's text system, for rasterizing display lists.
    pub fn system(&mut self) -> &mut TextSystem {
        &mut self.system
    }

    /// Shapes `text`. A width that is not positive and finite means no
    /// wrapping; text that cannot be shaped comes back empty.
    pub fn shape(&mut self, text: &str, size: f32, weight: u16, max_w: Option<f32>) -> Shaped {
        if text.is_empty() || size <= 0.0 {
            return Shaped::default();
        }
        let options = TextOptions {
            max_width: max_w.filter(|w| w.is_finite() && *w > 0.0),
            ..TextOptions::new(Font::new(size, weight))
        };
        self.system.layout(text, options).unwrap_or_default()
    }

    /// Draws `shaped` with its top-left corner at (`x`, `y`) points.
    pub fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        shaped: &Shaped,
        origin: (f32, f32),
        scale: f32,
        rgba: [u8; 4],
    ) {
        let [r, g, b, a] = rgba;
        self.system
            .draw(pixmap, shaped, origin, scale, Color { r, g, b, a });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_text() {
        let mut engine = TextEngine::new();
        let one = engine.shape("Merhaba", 17.0, 400, None);
        assert!(one.width > 50.0 && one.width < 90.0);
        assert!((one.height - 20.57).abs() < 0.05);
    }
}
