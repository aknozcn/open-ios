//! cosmic-text wrapper. Only the bundled Inter fonts are ever loaded, so
//! output does not depend on the fonts installed on the machine.

use std::sync::Arc;

use cosmic_text::{
    fontdb, Align, Attrs, Buffer, Family, FontSystem, LayoutGlyph, Metrics, Shaping, SwashCache,
    SwashContent, Weight, Wrap,
};
use tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};

use crate::fonts::bundled_fonts;
use crate::style::{Color, Font};
use crate::Error;

const FAMILY: &str = "Inter";

/// Shaped and wrapped text, in points relative to its top-left corner.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextBlock {
    pub width: f32,
    pub height: f32,
    pub line_count: usize,
    /// Characters the bundled fonts cannot draw.
    pub missing: Vec<char>,
    /// Glyphs with the baseline of their line.
    glyphs: Vec<(LayoutGlyph, f32)>,
}

pub(crate) struct TextSystem {
    fonts: FontSystem,
    cache: SwashCache,
}

impl TextSystem {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut db = fontdb::Database::new();
        for font in bundled_fonts() {
            db.load_font_source(fontdb::Source::Binary(Arc::new(font.data)));
        }
        if db.faces().next().is_none() {
            return Err(Error::Render("bundled fonts could not be loaded".into()));
        }
        Ok(Self {
            // A fixed locale keeps shaping independent of the machine.
            fonts: FontSystem::new_with_locale_and_db("en-US".to_string(), db),
            cache: SwashCache::new(),
        })
    }

    /// Natural line height of `font`, from the font's own metrics.
    fn line_height(&mut self, font: Font) -> Result<f32, Error> {
        let weight = Weight(font.weight);
        let query = fontdb::Query {
            families: &[Family::Name(FAMILY)],
            weight,
            ..fontdb::Query::default()
        };
        let id = self.fonts.db().query(&query);
        let face = id
            .and_then(|id| self.fonts.get_font(id, weight))
            .ok_or_else(|| Error::Render(format!("bundled font '{FAMILY}' not found")))?;
        let metrics = face.metrics();
        let units = metrics.ascent - metrics.descent + metrics.leading;
        Ok(units * font.size / f32::from(metrics.units_per_em))
    }

    /// Shapes `content`, wrapping at `max_width` if given (words first, then glyphs).
    pub(crate) fn layout(
        &mut self,
        content: &str,
        font: Font,
        max_width: Option<f32>,
    ) -> Result<TextBlock, Error> {
        if content.is_empty() {
            return Ok(TextBlock::default());
        }
        let line_height = self.line_height(font)?;
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(font.size, line_height));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(max_width.filter(|w| w.is_finite()), None);
        let attrs = Attrs::new()
            .family(Family::Name(FAMILY))
            .weight(Weight(font.weight));
        buffer.set_text(content, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut self.fonts, false);

        let mut block = TextBlock::default();
        for run in buffer.layout_runs() {
            block.line_count += 1;
            block.width = block.width.max(run.line_w);
            block.height = block.height.max(run.line_top + run.line_height);
            for glyph in run.glyphs {
                if glyph.glyph_id == 0 {
                    let cluster = run.text.get(glyph.start..glyph.end).unwrap_or_default();
                    for c in cluster.chars() {
                        if !c.is_whitespace() && !c.is_control() && !block.missing.contains(&c) {
                            block.missing.push(c);
                        }
                    }
                }
                block.glyphs.push((glyph.clone(), run.line_y));
            }
        }
        Ok(block)
    }

    /// Draws a block with its top-left corner at (`x`, `y`) points.
    pub(crate) fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        block: &TextBlock,
        (x, y): (f32, f32),
        scale: f32,
        color: Color,
    ) {
        for (glyph, baseline) in &block.glyphs {
            let physical = glyph.physical((x * scale, ((y + baseline) * scale).round()), scale);
            let Some(image) = self.cache.get_image(&mut self.fonts, physical.cache_key) else {
                continue;
            };
            // Inter has only outline glyphs, which rasterize to coverage masks.
            if image.content != SwashContent::Mask {
                continue;
            }
            let Some(size) = IntSize::from_wh(image.placement.width, image.placement.height) else {
                continue; // blank glyph such as a space
            };
            let data = image
                .data
                .iter()
                .flat_map(|&coverage| {
                    let alpha = (u16::from(coverage) * u16::from(color.a) / 255) as u8;
                    let p = ColorU8::from_rgba(color.r, color.g, color.b, alpha).premultiply();
                    [p.red(), p.green(), p.blue(), p.alpha()]
                })
                .collect();
            if let Some(mask) = Pixmap::from_vec(data, size) {
                pixmap.draw_pixmap(
                    physical.x + image.placement.left,
                    physical.y - image.placement.top,
                    mask.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_only_bundled_inter() {
        let system = TextSystem::new().unwrap();
        let faces: Vec<_> = system.fonts.db().faces().collect();
        assert_eq!(faces.len(), bundled_fonts().len());
        assert!(faces.iter().all(|f| f.families[0].0 == FAMILY));
    }

    #[test]
    fn single_line_uses_font_line_height() {
        let mut system = TextSystem::new().unwrap();
        let block = system.layout("Merhaba", Font::BODY, None).unwrap();
        assert_eq!(block.line_count, 1);
        assert!(block.width > 50.0 && block.width < 90.0, "{}", block.width);
        // Inter: (1984 + 494) / 2048 em.
        assert!((block.height - 20.57).abs() < 0.05, "{}", block.height);
        assert!(block.missing.is_empty());
    }

    #[test]
    fn wraps_at_word_boundaries() {
        let mut system = TextSystem::new().unwrap();
        let one = system.layout("Merhaba", Font::BODY, None).unwrap();
        let two = system
            .layout("Merhaba Merhaba", Font::BODY, Some(one.width + 10.0))
            .unwrap();
        assert_eq!(two.line_count, 2);
        assert!((two.width - one.width).abs() < 0.01);
        assert!((two.height - 2.0 * one.height).abs() < 0.01);
    }

    #[test]
    fn empty_text_has_no_size() {
        let mut system = TextSystem::new().unwrap();
        let block = system.layout("", Font::BODY, None).unwrap();
        assert_eq!((block.width, block.height), (0.0, 0.0));
    }

    #[test]
    fn reports_missing_glyphs() {
        let mut system = TextSystem::new().unwrap();
        let block = system
            .layout("a \u{6f22}\u{6f22}", Font::BODY, None)
            .unwrap();
        assert_eq!(block.missing, ['\u{6f22}']);
    }
}
