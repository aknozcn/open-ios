//! Text shaping and glyph drawing with the bundled Inter fonts only.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{
    fontdb, Align, Attrs, Buffer, CacheKey, Family, FontSystem, LayoutGlyph, Metrics, Shaping,
    SwashCache, SwashContent, Weight, Wrap,
};
use openios_preview::fonts::bundled_fonts;
use tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};

const FAMILY: &str = "Inter";

/// Shaped text, in points relative to its top-left corner.
#[derive(Debug, Clone, Default)]
pub struct Shaped {
    pub width: f32,
    pub height: f32,
    lines: Arc<Vec<(f32, Vec<LayoutGlyph>)>>,
}

/// Entries kept before a cache is emptied. Layout asks for the same few
/// strings again and again, so small caches already catch nearly everything.
const SHAPE_CACHE_MAX: usize = 4096;
const MASK_CACHE_MAX: usize = 8192;

type ShapeKey = (String, u32, u16, Option<u32>);

/// A colored glyph coverage mask and where it goes relative to the glyph.
struct Mask {
    pixmap: Pixmap,
    left: i32,
    top: i32,
}

pub struct TextEngine {
    fonts: FontSystem,
    cache: SwashCache,
    /// Shaped text by (text, size, weight, width): shaping is the slow part
    /// of measuring and drawing, and the same string is measured in layout
    /// and shaped again for drawing.
    shapes: HashMap<ShapeKey, Shaped>,
    line_heights: HashMap<(u32, u16), f32>,
    /// Premultiplied glyph masks by glyph and color; `None` = nothing to draw.
    masks: HashMap<(CacheKey, [u8; 4]), Option<Mask>>,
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
            shapes: HashMap::new(),
            line_heights: HashMap::new(),
            masks: HashMap::new(),
        }
    }

    fn line_height(&mut self, size: f32, weight: u16) -> f32 {
        let key = (size.to_bits(), weight);
        if let Some(height) = self.line_heights.get(&key) {
            return *height;
        }
        let height = self.query_line_height(size, weight);
        self.line_heights.insert(key, height);
        height
    }

    fn query_line_height(&mut self, size: f32, weight: u16) -> f32 {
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
        let key = (
            text.to_string(),
            size.to_bits(),
            weight,
            max_w.map(f32::to_bits),
        );
        if let Some(hit) = self.shapes.get(&key) {
            return hit.clone();
        }
        let shaped = self.shape_uncached(text, size, weight, max_w);
        if self.shapes.len() >= SHAPE_CACHE_MAX {
            self.shapes.clear();
        }
        self.shapes.insert(key, shaped.clone());
        shaped
    }

    fn shape_uncached(&mut self, text: &str, size: f32, weight: u16, max_w: Option<f32>) -> Shaped {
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
            lines: Arc::new(lines),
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
        for (baseline, glyphs) in shaped.lines.iter() {
            for glyph in glyphs {
                let origin = (x * scale, ((y + baseline) * scale).round());
                let physical = glyph.physical(origin, scale);
                let Some(mask) = self.mask(physical.cache_key, rgba) else {
                    continue;
                };
                pixmap.draw_pixmap(
                    physical.x + mask.left,
                    physical.y - mask.top,
                    mask.pixmap.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    /// The colored mask of one glyph, built once per glyph and color.
    fn mask(&mut self, key: CacheKey, rgba: [u8; 4]) -> Option<&Mask> {
        if !self.masks.contains_key(&(key, rgba)) {
            if self.masks.len() >= MASK_CACHE_MAX {
                self.masks.clear();
            }
            let built = self.build_mask(key, rgba);
            self.masks.insert((key, rgba), built);
        }
        self.masks.get(&(key, rgba)).and_then(Option::as_ref)
    }

    fn build_mask(&mut self, key: CacheKey, rgba: [u8; 4]) -> Option<Mask> {
        let image = self.cache.get_image(&mut self.fonts, key).as_ref()?;
        if image.content != SwashContent::Mask {
            return None;
        }
        let size = IntSize::from_wh(image.placement.width, image.placement.height)?;
        let data = image
            .data
            .iter()
            .flat_map(|&coverage| {
                let alpha = (u16::from(coverage) * u16::from(rgba[3]) / 255) as u8;
                let p = ColorU8::from_rgba(rgba[0], rgba[1], rgba[2], alpha).premultiply();
                [p.red(), p.green(), p.blue(), p.alpha()]
            })
            .collect();
        Some(Mask {
            pixmap: Pixmap::from_vec(data, size)?,
            left: image.placement.left,
            top: image.placement.top,
        })
    }
}

impl Default for TextEngine {
    fn default() -> Self {
        Self::new()
    }
}
