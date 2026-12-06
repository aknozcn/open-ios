//! Display list parsing and rasterization.
//!
//! Wire format (little endian): `OIDL`, u32 version (1), f32 width, f32
//! height (points), u32 background RGBA; then ops. Op 1 = FillRRect (f32 x,
//! y, w, h, radius; u32 RGBA). Op 2 = Text (f32 x, y, size; u16 weight; u32
//! RGBA; f32 max width, 0 = none; u32 byte length; UTF-8 bytes).

use thiserror::Error;
use tiny_skia::{Paint, Path, PathBuilder, Pixmap, Transform};

use crate::text::TextEngine;

const KAPPA: f32 = 0.552_284_8;
const VERSION: u32 = 1;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DisplayListError {
    #[error("display list is truncated")]
    Truncated,
    #[error("bad display list header")]
    BadHeader,
    #[error("unknown display list op {0}")]
    UnknownOp(u8),
    #[error("cannot allocate a {0}x{1} canvas")]
    Canvas(u32, u32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    FillRRect {
        rect: [f32; 4],
        radius: f32,
        rgba: [u8; 4],
    },
    Text {
        origin: (f32, f32),
        size: f32,
        weight: u16,
        rgba: [u8; 4],
        max_w: Option<f32>,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    pub width: f32,
    pub height: f32,
    pub background: [u8; 4],
    pub ops: Vec<Op>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], DisplayListError> {
        if self.0.len() < n {
            return Err(DisplayListError::Truncated);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8, DisplayListError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, DisplayListError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, DisplayListError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Result<f32, DisplayListError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn rgba(&mut self) -> Result<[u8; 4], DisplayListError> {
        Ok(self.u32()?.to_be_bytes())
    }
}

impl DisplayList {
    pub fn parse(bytes: &[u8]) -> Result<Self, DisplayListError> {
        let mut r = Reader(bytes);
        if r.take(4)? != b"OIDL" || r.u32()? != VERSION {
            return Err(DisplayListError::BadHeader);
        }
        let width = r.f32()?;
        let height = r.f32()?;
        let background = r.rgba()?;
        let mut ops = Vec::new();
        while !r.0.is_empty() {
            match r.u8()? {
                1 => {
                    let rect = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                    let radius = r.f32()?;
                    ops.push(Op::FillRRect {
                        rect,
                        radius,
                        rgba: r.rgba()?,
                    });
                }
                2 => {
                    let origin = (r.f32()?, r.f32()?);
                    let size = r.f32()?;
                    let weight = r.u16()?;
                    let rgba = r.rgba()?;
                    let max_w = Some(r.f32()?).filter(|w| *w > 0.0);
                    let len = r.u32()? as usize;
                    let text = String::from_utf8_lossy(r.take(len)?).into_owned();
                    ops.push(Op::Text {
                        origin,
                        size,
                        weight,
                        rgba,
                        max_w,
                        text,
                    });
                }
                other => return Err(DisplayListError::UnknownOp(other)),
            }
        }
        Ok(Self {
            width,
            height,
            background,
            ops,
        })
    }

    /// Strings of all text ops, in paint order.
    pub fn texts(&self) -> Vec<&str> {
        self.ops
            .iter()
            .filter_map(|op| match op {
                Op::Text { text, .. } => Some(text.as_str()),
                Op::FillRRect { .. } => None,
            })
            .collect()
    }
}

fn paint(rgba: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    p.anti_alias = true;
    p
}

fn rounded_rect(rect: tiny_skia::Rect, radius: f32) -> Option<Path> {
    if radius <= 0.0 {
        return Some(PathBuilder::from_rect(rect));
    }
    let (l, t, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let k = radius * (1.0 - KAPPA);
    let mut path = PathBuilder::new();
    path.move_to(l + radius, t);
    path.line_to(r - radius, t);
    path.cubic_to(r - k, t, r, t + k, r, t + radius);
    path.line_to(r, b - radius);
    path.cubic_to(r, b - k, r - k, b, r - radius, b);
    path.line_to(l + radius, b);
    path.cubic_to(l + k, b, l, b - k, l, b - radius);
    path.line_to(l, t + radius);
    path.cubic_to(l, t + k, l + k, t, l + radius, t);
    path.close();
    path.finish()
}

/// Rasterizes `list` at `scale` pixels per point.
pub fn rasterize(
    list: &DisplayList,
    scale: f32,
    text: &mut TextEngine,
) -> Result<Pixmap, DisplayListError> {
    let (w, h) = (
        (list.width * scale).round() as u32,
        (list.height * scale).round() as u32,
    );
    let mut pixmap = Pixmap::new(w, h).ok_or(DisplayListError::Canvas(w, h))?;
    let bg = list.background;
    pixmap.fill(tiny_skia::Color::from_rgba8(bg[0], bg[1], bg[2], bg[3]));
    for op in &list.ops {
        match op {
            Op::FillRRect { rect, radius, rgba } => {
                let Some(r) = tiny_skia::Rect::from_xywh(
                    rect[0] * scale,
                    rect[1] * scale,
                    rect[2] * scale,
                    rect[3] * scale,
                ) else {
                    continue;
                };
                if let Some(path) = rounded_rect(r, radius * scale) {
                    pixmap.fill_path(
                        &path,
                        &paint(*rgba),
                        tiny_skia::FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            Op::Text {
                origin,
                size,
                weight,
                rgba,
                max_w,
                text: content,
            } => {
                let shaped = text.shape(content, *size, *weight, *max_w);
                text.draw(&mut pixmap, &shaped, *origin, scale, *rgba);
            }
        }
    }
    Ok(pixmap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(w: f32, h: f32) -> Vec<u8> {
        let mut v = b"OIDL".to_vec();
        v.extend(1u32.to_le_bytes());
        v.extend(w.to_le_bytes());
        v.extend(h.to_le_bytes());
        v.extend(0xFFFF_FFFFu32.to_le_bytes());
        v
    }

    fn text_op(v: &mut Vec<u8>, s: &str) {
        v.push(2);
        for f in [10.0f32, 10.0, 17.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend(400u16.to_le_bytes());
        v.extend(0x0000_00FFu32.to_le_bytes());
        v.extend(0f32.to_le_bytes());
        v.extend((s.len() as u32).to_le_bytes());
        v.extend(s.as_bytes());
    }

    #[test]
    fn parses_and_rasterizes_text() {
        let mut bytes = header(100.0, 50.0);
        text_op(&mut bytes, "Hi");
        let list = DisplayList::parse(&bytes).unwrap();
        assert_eq!(list.texts(), ["Hi"]);
        let mut engine = TextEngine::new();
        let pixmap = rasterize(&list, 2.0, &mut engine).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (200, 100));
        let dark = pixmap.pixels().iter().filter(|p| p.red() < 100).count();
        assert!(dark > 20, "text should leave dark pixels, got {dark}");
    }

    /// A screen with many text ops, like a list of rows.
    fn busy_list() -> DisplayList {
        let mut bytes = header(393.0, 852.0);
        for row in 0..40 {
            text_op(
                &mut bytes,
                &format!("Row number {row}: the quick brown fox"),
            );
        }
        DisplayList::parse(&bytes).unwrap()
    }

    #[test]
    fn cached_text_draws_the_same_pixels() {
        let list = busy_list();
        let mut engine = TextEngine::new();
        let cold = rasterize(&list, 1.0, &mut engine).unwrap();
        let warm = rasterize(&list, 1.0, &mut engine).unwrap();
        assert_eq!(cold.data(), warm.data());
        let fresh = rasterize(&list, 1.0, &mut TextEngine::new()).unwrap();
        assert_eq!(cold.data(), fresh.data());
    }

    /// `cargo test -p openios-sim-host --release -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark"]
    fn bench_rasterize_text_heavy_screen() {
        let list = busy_list();
        let mut engine = TextEngine::new();
        let time = |engine: &mut TextEngine| {
            let started = std::time::Instant::now();
            rasterize(&list, 1.0, engine).unwrap();
            started.elapsed()
        };
        let cold = time(&mut engine);
        let warm: Vec<_> = (0..20).map(|_| time(&mut engine)).collect();
        println!(
            "rasterize 40 text rows: first {cold:?}, warm median {:?}",
            {
                let mut w = warm.clone();
                w.sort();
                w[w.len() / 2]
            }
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(
            DisplayList::parse(b"nope"),
            Err(DisplayListError::BadHeader)
        );
        let mut bytes = header(1.0, 1.0);
        bytes.push(9);
        assert_eq!(
            DisplayList::parse(&bytes),
            Err(DisplayListError::UnknownOp(9))
        );
        let mut bytes = header(1.0, 1.0);
        bytes.push(1);
        assert_eq!(DisplayList::parse(&bytes), Err(DisplayListError::Truncated));
    }

    #[test]
    fn measures_text() {
        let mut engine = TextEngine::new();
        let one = engine.shape("Merhaba", 17.0, 400, None);
        assert!(one.width > 50.0 && one.width < 90.0);
        assert!((one.height - 20.57).abs() < 0.05);
    }
}
