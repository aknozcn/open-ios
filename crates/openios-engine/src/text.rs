//! cosmic-text wrapper. Only the bundled Inter fonts are ever loaded, so
//! output does not depend on the fonts installed on the machine.

use std::collections::HashMap;
use std::sync::Arc;

use cosmic_text::{
    fontdb, Align, Attrs, Buffer, CacheKey, Family, FontSystem, LayoutGlyph, Metrics, Shaping,
    SwashCache, SwashContent, Weight, Wrap,
};
use tiny_skia::{ColorU8, IntSize, Pixmap, PixmapPaint, Transform};

use crate::fonts::bundled_fonts;
use crate::style::{Color, Font};
use crate::EngineError;

const FAMILY: &str = "Inter";
/// Appended to text cut short by a line limit.
const ELLIPSIS: char = '\u{2026}';
/// Rounding tolerance when fitting truncated text, in points.
const FIT_SLACK: f32 = 0.01;

/// Shaped and wrapped text, in points relative to its top-left corner.
#[derive(Debug, Clone, Default)]
pub struct TextBlock {
    pub width: f32,
    pub height: f32,
    /// Characters the bundled fonts cannot draw.
    pub missing: Vec<char>,
    lines: Arc<Vec<Line>>,
    /// What was shaped and how; `None` for empty text. Shaping the same
    /// again gives the same block.
    pub source: Option<(String, TextOptions)>,
}

/// One visual line.
#[derive(Debug, Clone, Default)]
struct Line {
    width: f32,
    /// Horizontal shift from multiline alignment.
    x: f32,
    baseline: f32,
    glyphs: Vec<LayoutGlyph>,
    /// The source paragraph and the byte offset in it where the line starts.
    paragraph: String,
    start: usize,
    /// Index of the source paragraph in the text.
    para: usize,
    /// Width of the space the line broke at. It hangs after the visible text
    /// but still counts toward the width of the block.
    trail: f32,
}

/// How to shape a string.
#[derive(Debug, Clone, Copy)]
pub struct TextOptions {
    pub font: Font,
    /// Wraps at this width (words first, then glyphs).
    pub max_width: Option<f32>,
    /// Further lines are dropped and the last one ends in an ellipsis.
    pub line_limit: Option<usize>,
    /// 0 = leading, 0.5 = center, 1 = trailing.
    pub alignment: f32,
}

impl TextOptions {
    /// Unwrapped, unlimited, leading-aligned text.
    pub fn new(font: Font) -> Self {
        Self {
            font,
            max_width: None,
            line_limit: None,
            alignment: 0.0,
        }
    }
}

impl TextBlock {
    /// Distance from the top of the block to the first line's baseline.
    pub fn first_baseline(&self) -> f32 {
        self.lines.first().map_or(self.height, |l| l.baseline)
    }

    /// Distance from the top of the block to the last line's baseline.
    pub fn last_baseline(&self) -> f32 {
        self.lines.last().map_or(self.height, |l| l.baseline)
    }

    /// Width of the last line (what a caret after the text sits behind).
    pub fn last_line_width(&self) -> f32 {
        self.lines.last().map_or(0.0, |l| l.width)
    }

    #[doc(hidden)]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }
}

/// Entries kept before a cache is emptied. Layout asks for the same few
/// strings again and again, so small caches already catch nearly everything.
const BLOCK_CACHE_MAX: usize = 4096;
const MASK_CACHE_MAX: usize = 8192;

/// Text, size, weight, width, line limit and alignment, as bits.
type BlockKey = (String, u32, u16, Option<u32>, Option<usize>, u32);

/// A colored glyph coverage mask and where it goes relative to the glyph.
struct GlyphMask {
    pixmap: Pixmap,
    left: i32,
    top: i32,
}

pub struct TextSystem {
    fonts: FontSystem,
    cache: SwashCache,
    /// Shaping is the slow part of measuring and drawing, and the same string
    /// is measured in layout and shaped again for drawing.
    blocks: HashMap<BlockKey, TextBlock>,
    line_heights: HashMap<(u32, u16), f32>,
    /// Premultiplied glyph masks by glyph and color; `None` = nothing to draw.
    masks: HashMap<(CacheKey, [u8; 4]), Option<GlyphMask>>,
}

impl Default for TextSystem {
    /// Loads the bundled fonts without checking. If that failed, which it
    /// cannot for the compiled-in fonts, every layout reports an error.
    fn default() -> Self {
        let mut db = fontdb::Database::new();
        for font in bundled_fonts() {
            db.load_font_source(fontdb::Source::Binary(Arc::new(font.data)));
        }
        Self {
            // A fixed locale keeps shaping independent of the machine.
            fonts: FontSystem::new_with_locale_and_db("en-US".to_string(), db),
            cache: SwashCache::new(),
            blocks: HashMap::new(),
            line_heights: HashMap::new(),
            masks: HashMap::new(),
        }
    }
}

impl TextSystem {
    pub fn new() -> Result<Self, EngineError> {
        let system = Self::default();
        if system.fonts.db().faces().next().is_none() {
            return Err(EngineError::Render(
                "bundled fonts could not be loaded".into(),
            ));
        }
        Ok(system)
    }

    /// Natural line height of `font`, from the font's own metrics.
    fn line_height(&mut self, font: Font) -> Result<f32, EngineError> {
        let key = (font.size.to_bits(), font.weight);
        if let Some(&height) = self.line_heights.get(&key) {
            return Ok(height);
        }
        let height = self.query_line_height(font)?;
        self.line_heights.insert(key, height);
        Ok(height)
    }

    fn query_line_height(&mut self, font: Font) -> Result<f32, EngineError> {
        let weight = Weight(font.weight);
        let query = fontdb::Query {
            families: &[Family::Name(FAMILY)],
            weight,
            ..fontdb::Query::default()
        };
        let id = self.fonts.db().query(&query);
        let face = id
            .and_then(|id| self.fonts.get_font(id, weight))
            .ok_or_else(|| EngineError::Render(format!("bundled font '{FAMILY}' not found")))?;
        let metrics = face.metrics();
        let units = metrics.ascent - metrics.descent + metrics.leading;
        Ok(units * font.size / f32::from(metrics.units_per_em))
    }

    /// Shapes `content` into lines. Results are cached.
    pub fn layout(
        &mut self,
        content: &str,
        options: TextOptions,
    ) -> Result<TextBlock, EngineError> {
        let key = (
            content.to_string(),
            options.font.size.to_bits(),
            options.font.weight,
            options.max_width.map(f32::to_bits),
            options.line_limit,
            options.alignment.to_bits(),
        );
        if let Some(hit) = self.blocks.get(&key) {
            return Ok(hit.clone());
        }
        let block = self.layout_uncached(content, options)?;
        if self.blocks.len() >= BLOCK_CACHE_MAX {
            self.blocks.clear();
        }
        self.blocks.insert(key, block.clone());
        Ok(block)
    }

    fn layout_uncached(
        &mut self,
        content: &str,
        options: TextOptions,
    ) -> Result<TextBlock, EngineError> {
        if content.is_empty() {
            return Ok(TextBlock::default());
        }
        let font = options.font;
        let line_height = self.line_height(font)?;
        let max_width = options.max_width.filter(|w| w.is_finite());
        let (mut lines, mut missing) = self.shape(content, font, line_height, max_width);
        if max_width.is_some() {
            self.push_out(font, line_height, max_width, &mut lines);
            self.hang_spaces(font, line_height, &mut lines);
        }
        let limit = options.line_limit.map(|limit| limit.max(1));
        if let Some(limit) = limit.filter(|&limit| lines.len() > limit) {
            lines.truncate(limit);
            if let Some(last) = lines.pop() {
                let rest = last.paragraph.get(last.start..).unwrap_or_default();
                let (mut cut, more) = self.truncated(rest, font, line_height, max_width);
                cut.baseline = last.baseline;
                lines.push(cut);
                for c in more {
                    if !missing.contains(&c) {
                        missing.push(c);
                    }
                }
            }
        }
        let visible = lines.iter().map(|line| line.width).fold(0.0, f32::max);
        for line in &mut lines {
            line.x = (visible - line.width) * options.alignment;
        }
        let width = lines
            .iter()
            .map(|line| line.width + line.trail)
            .fold(0.0, f32::max);
        Ok(TextBlock {
            width,
            height: lines.len() as f32 * line_height,
            missing,
            lines: Arc::new(lines),
            source: Some((content.to_string(), options)),
        })
    }

    /// The longest start of `rest` that fits on one line followed by an
    /// ellipsis (the ellipsis alone if nothing fits), and its missing glyphs.
    fn truncated(
        &mut self,
        rest: &str,
        font: Font,
        line_height: f32,
        max_width: Option<f32>,
    ) -> (Line, Vec<char>) {
        let ends: Vec<usize> = rest
            .char_indices()
            .map(|(i, _)| i)
            .chain([rest.len()])
            .collect();
        // The ellipsis is set after the text, not shaped with it: the device
        // does not kern it against the last letter (iPhone16,1, iOS 27.2.1).
        let candidate = |system: &mut Self, end: usize| {
            let text = rest[..end].trim_end();
            let (lines, mut missing) = system.shape(text, font, line_height, None);
            let mut line = lines.into_iter().next().unwrap_or_default();
            let (dots, more) = system.shape(&ELLIPSIS.to_string(), font, line_height, None);
            missing.extend(more);
            if let Some(dots) = dots.into_iter().next() {
                let shift = line.width;
                line.glyphs.extend(dots.glyphs.into_iter().map(|mut glyph| {
                    glyph.x += shift;
                    glyph.start += text.len();
                    glyph.end += text.len();
                    glyph
                }));
                line.width += dots.width;
            }
            line.paragraph = format!("{text}{ELLIPSIS}");
            line.start = 0;
            (line, missing)
        };
        // Binary search for the longest prefix that fits; widths grow with
        // the length of the prefix.
        let (mut low, mut high) = (0, ends.len() - 1);
        while low < high {
            let middle = (low + high).div_ceil(2);
            let width = candidate(self, ends[middle]).0.width;
            if max_width.is_none_or(|max| width <= max + FIT_SLACK) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        candidate(self, ends[low])
    }

    /// Avoids a last line of a wrapped paragraph that is a single word: the
    /// last word of the line before it moves down. Recorded on iPhone16,1,
    /// iOS 27.2.1 (`07-frames`); the exact threshold is not known.
    fn push_out(
        &mut self,
        font: Font,
        line_height: f32,
        max_width: Option<f32>,
        lines: &mut [Line],
    ) {
        for i in 1..lines.len() {
            let is_last = lines
                .get(i + 1)
                .is_none_or(|next| next.para != lines[i].para);
            if !is_last || lines[i - 1].para != lines[i].para {
                continue;
            }
            let paragraph = lines[i].paragraph.clone();
            let (from, split) = (lines[i - 1].start, lines[i].start);
            let (Some(before), Some(rest)) = (paragraph.get(from..split), paragraph.get(split..))
            else {
                continue;
            };
            let before = before.trim_end();
            if rest.chars().any(char::is_whitespace) {
                continue;
            }
            // The last word of the previous line and where it starts.
            let Some(gap) = before.rfind(char::is_whitespace) else {
                continue;
            };
            let word = from + gap + before[gap..].chars().next().map_or(1, char::len_utf8);
            let Some(head) = paragraph.get(from..word).map(str::trim_end) else {
                continue;
            };
            let (Some(tail), true) = (paragraph.get(word..), !head.is_empty()) else {
                continue;
            };
            let (head_lines, _) = self.shape(head, font, line_height, max_width);
            let (tail_lines, _) = self.shape(tail, font, line_height, max_width);
            if head_lines.len() != 1 || tail_lines.len() != 1 {
                continue;
            }
            for (slot, mut new, start) in [
                (i - 1, head_lines.into_iter().next(), from),
                (i, tail_lines.into_iter().next(), word),
            ] {
                if let Some(line) = new.as_mut() {
                    line.baseline = lines[slot].baseline;
                    line.paragraph = paragraph.clone();
                    line.start = start;
                    line.para = lines[slot].para;
                    lines[slot] = new.unwrap_or_default();
                }
            }
        }
    }

    /// Sets the `trail` of every line that broke at a space.
    fn hang_spaces(&mut self, font: Font, line_height: f32, lines: &mut [Line]) {
        let mut space = None;
        for i in 0..lines.len().saturating_sub(1) {
            let next = lines[i + 1].start;
            let line = &lines[i];
            if lines[i + 1].para != line.para {
                continue;
            }
            let broke_at_space = line
                .paragraph
                .get(line.start..next)
                .is_some_and(|text| text.ends_with(' '));
            if broke_at_space {
                let width = *space.get_or_insert_with(|| {
                    let (shaped, _) = self.shape(" ", font, line_height, None);
                    shaped.first().map_or(0.0, |l| l.width)
                });
                lines[i].trail = width;
            }
        }
    }

    /// The visual lines of `content` and the characters it could not draw.
    fn shape(
        &mut self,
        content: &str,
        font: Font,
        line_height: f32,
        max_width: Option<f32>,
    ) -> (Vec<Line>, Vec<char>) {
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(font.size, line_height));
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(max_width, None);
        let attrs = Attrs::new()
            .family(Family::Name(FAMILY))
            .weight(Weight(font.weight));
        buffer.set_text(content, &attrs, Shaping::Advanced, Some(Align::Left));
        buffer.shape_until_scroll(&mut self.fonts, false);

        let mut lines = Vec::new();
        let mut missing = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                if glyph.glyph_id == 0 {
                    let cluster = run.text.get(glyph.start..glyph.end).unwrap_or_default();
                    for c in cluster.chars() {
                        if !c.is_whitespace() && !c.is_control() && !missing.contains(&c) {
                            missing.push(c);
                        }
                    }
                }
            }
            lines.push(Line {
                width: run.line_w,
                x: 0.0,
                baseline: run.line_y,
                glyphs: run.glyphs.to_vec(),
                paragraph: run.text.to_string(),
                start: run.glyphs.iter().map(|g| g.start).min().unwrap_or(0),
                para: run.line_i,
                trail: 0.0,
            });
        }
        (lines, missing)
    }

    /// Draws a block with its top-left corner at (`x`, `y`) points.
    pub fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        block: &TextBlock,
        (x, y): (f32, f32),
        scale: f32,
        color: Color,
    ) {
        let glyphs = block
            .lines
            .iter()
            .flat_map(|line| line.glyphs.iter().map(move |glyph| (line, glyph)));
        for (line, glyph) in glyphs {
            let origin = ((x + line.x) * scale, ((y + line.baseline) * scale).round());
            let physical = glyph.physical(origin, scale);
            let rgba = [color.r, color.g, color.b, color.a];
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

    /// The colored mask of one glyph, built once per glyph and color.
    fn mask(&mut self, key: CacheKey, rgba: [u8; 4]) -> Option<&GlyphMask> {
        if !self.masks.contains_key(&(key, rgba)) {
            if self.masks.len() >= MASK_CACHE_MAX {
                self.masks.clear();
            }
            let built = self.build_mask(key, rgba);
            self.masks.insert((key, rgba), built);
        }
        self.masks.get(&(key, rgba)).and_then(Option::as_ref)
    }

    fn build_mask(&mut self, key: CacheKey, rgba: [u8; 4]) -> Option<GlyphMask> {
        let image = self.cache.get_image(&mut self.fonts, key).as_ref()?;
        // Inter has only outline glyphs, which rasterize to coverage masks.
        if image.content != SwashContent::Mask {
            return None;
        }
        // A blank glyph such as a space has no size.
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
        Some(GlyphMask {
            pixmap: Pixmap::from_vec(data, size)?,
            left: image.placement.left,
            top: image.placement.top,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(max_width: Option<f32>) -> TextOptions {
        TextOptions {
            max_width,
            ..TextOptions::new(Font::BODY)
        }
    }

    fn limited(line_limit: usize, max_width: Option<f32>) -> TextOptions {
        TextOptions {
            line_limit: Some(line_limit),
            ..body(max_width)
        }
    }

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
        let block = system.layout("Merhaba", body(None)).unwrap();
        assert_eq!(block.line_count(), 1);
        assert!(block.width > 50.0 && block.width < 90.0, "{}", block.width);
        // Inter: (1984 + 494) / 2048 em.
        assert!((block.height - 20.57).abs() < 0.05, "{}", block.height);
        assert!(block.missing.is_empty());
    }

    #[test]
    fn wraps_at_word_boundaries() {
        let mut system = TextSystem::new().unwrap();
        let one = system.layout("Merhaba", body(None)).unwrap();
        let two = system
            .layout("Merhaba Merhaba", body(Some(one.width + 10.0)))
            .unwrap();
        assert_eq!(two.line_count(), 2);
        // The first line keeps the space it broke at (device rule).
        let space = system.layout(" ", body(None)).unwrap().width;
        assert!(
            (two.width - one.width - space).abs() < 0.01,
            "{}",
            two.width
        );
        assert!((two.height - 2.0 * one.height).abs() < 0.01);
    }

    #[test]
    fn empty_text_has_no_size() {
        let mut system = TextSystem::new().unwrap();
        let block = system.layout("", body(None)).unwrap();
        assert_eq!((block.width, block.height), (0.0, 0.0));
    }

    #[test]
    fn reports_missing_glyphs() {
        let mut system = TextSystem::new().unwrap();
        let block = system.layout("a \u{6f22}\u{6f22}", body(None)).unwrap();
        assert_eq!(block.missing, ['\u{6f22}']);
    }

    #[test]
    fn newlines_break_lines() {
        let mut system = TextSystem::new().unwrap();
        let block = system.layout("a\n\nbbb", body(None)).unwrap();
        assert_eq!(block.line_count(), 3);
        let one = system.layout("a", body(None)).unwrap();
        assert!((block.height - 3.0 * one.height).abs() < 0.01);
    }

    #[test]
    fn long_words_break_between_glyphs() {
        let mut system = TextSystem::new().unwrap();
        let word = "x".repeat(200);
        for width in [100.0, 3.0, 0.0] {
            let block = system.layout(&word, body(Some(width))).unwrap();
            assert!(block.line_count() > 1, "{width}");
            let cut = system.layout(&word, limited(2, Some(width))).unwrap();
            assert_eq!(cut.line_count(), 2, "{width}");
        }
    }

    #[test]
    fn line_limit_truncates_the_tail() {
        let mut system = TextSystem::new().unwrap();
        let content = "one two three four five six seven eight nine ten";
        let block = system.layout(content, limited(2, Some(90.0))).unwrap();
        assert_eq!(block.line_count(), 2);
        assert!(block.width <= 90.01, "{}", block.width);
        let last = &block.lines[1].paragraph;
        assert!(last.ends_with(ELLIPSIS), "{last}");
        assert!(content.contains(last.trim_end_matches(ELLIPSIS)), "{last}");
        // Text within the limit is left alone.
        let block = system.layout(content, limited(50, Some(90.0))).unwrap();
        assert!(block.lines.iter().all(|l| !l.paragraph.contains(ELLIPSIS)));
    }

    #[test]
    fn line_limit_without_a_width_cuts_at_newlines() {
        let mut system = TextSystem::new().unwrap();
        let block = system.layout("first\nsecond", limited(1, None)).unwrap();
        assert_eq!(block.line_count(), 1);
        assert_eq!(block.lines[0].paragraph, "first\u{2026}");
    }

    #[test]
    fn alignment_shifts_shorter_lines() {
        let mut system = TextSystem::new().unwrap();
        for factor in [0.0, 0.5, 1.0] {
            let options = TextOptions {
                alignment: factor,
                ..body(None)
            };
            let block = system.layout("wide line\ni", options).unwrap();
            let short = &block.lines[1];
            assert_eq!(block.lines[0].x, 0.0);
            assert!((short.x - (block.width - short.width) * factor).abs() < 0.001);
        }
    }
}
