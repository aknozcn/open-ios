//! Text shaping and glyph drawing with the bundled Inter fonts only.

use std::sync::Arc;

use cosmic_text::{
    fontdb, Align, Attrs, Buffer, Family, FontSystem, LayoutGlyph, Metrics, Shaping, SwashCache,
    SwashContent, Weight, Wrap,
};
use openios_preview::fonts::bundled_fonts;
use tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};

const FAMILY: &str = "Inter";

/// Shaped text, in points relative to its top-left corner.
#[derive(Debug, Clone, Default)]
pub struct Shaped {
    pub width: f32,
    pub height: f32,
    lines: Vec<(f32, Vec<LayoutGlyph>)>,
}

pub struct TextEngine {
    fonts: FontSystem,
    cache: SwashCache,
}

impl TextEngine {
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        for font in bundled_fonts() {
            db.load_font_source(fontdb::Source::Binary(Arc::new(font.data)));
        }
        Self {
            fonts: FontSystem::new_with_locale_and_db("en-US".to_string(), db),
            cache: SwashCache::new(),
        }
    }

    fn line_height(&mut self, size: f32, weight: u16) -> f32 {
        let weight = Weight(weight);
        let query = fontdb::Query {
            families: &[Family::Name(FAMILY)],
            weight,
            ..fontdb::Query::default()
        };
        let metrics = self
            .fonts
            .db()
            .query(&query)
            .and_then(|id| self.fonts.get_font(id, weight))
            .map(|face| {
                let m = face.metrics();
                (m.ascent, m.descent, m.leading, m.units_per_em)
            });
        match metrics {
            Some((asc, desc, lead, upm)) => (asc - desc + lead) * size / f32::from(upm),
            None => size * 1.21,
        }
    }

    pub fn shape(&mut self, text: &str, size: f32, weight: u16, max_w: Option<f32>) -> Shaped {
        if text.is_empty() || size <= 0.0 {
            return Shaped::default();
        }
        let line_height = self.line_height(size, weight);
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(size, line_height));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(max_w.filter(|w| w.is_finite() && *w > 0.0), None);
        let attrs = Attrs::new()
            .family(Family::Name(FAMILY))
            .weight(Weight(weight));
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut self.fonts, false);
        let mut lines = Vec::new();
        let mut width = 0.0f32;
        for run in buffer.layout_runs() {
            width = width.max(run.line_w);
            lines.push((run.line_y, run.glyphs.to_vec()));
        }
        Shaped {
            width,
            height: lines.len() as f32 * line_height,
            lines,
        }
    }

    /// Draws `shaped` with its top-left corner at (`x`, `y`) points.
    pub fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        shaped: &Shaped,
        (x, y): (f32, f32),
        scale: f32,
        rgba: [u8; 4],
    ) {
        for (baseline, glyphs) in &shaped.lines {
            for glyph in glyphs {
                let origin = (x * scale, ((y + baseline) * scale).round());
                let physical = glyph.physical(origin, scale);
                let Some(image) = self.cache.get_image(&mut self.fonts, physical.cache_key) else {
                    continue;
                };
                if image.content != SwashContent::Mask {
                    continue;
                }
                let Some(size) = IntSize::from_wh(image.placement.width, image.placement.height)
                else {
                    continue;
                };
                let data = image
                    .data
                    .iter()
                    .flat_map(|&coverage| {
                        let alpha = (u16::from(coverage) * u16::from(rgba[3]) / 255) as u8;
                        let p = ColorU8::from_rgba(rgba[0], rgba[1], rgba[2], alpha).premultiply();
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
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}
