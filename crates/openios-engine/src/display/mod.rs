//! The display list: what layout hands to the rasterizer.
//!
//! Wire format (little endian): `OIDL`, u32 version, f32 width, f32 height
//! (points), u32 background RGBA; then ops, each one opcode byte followed by
//! its fields. Colors are u32 RGBA in big-endian channel order (`0xRRGGBBAA`).
//!
//! Version 1 is what the Swift runtime writes today: op 1 (`FillRRect`) and
//! op 2 (`Text`). Version 2 adds the other ops. Version 3 adds the scroll
//! region ops 13 and 14. Version 4 adds op 20 (`FillPath`, icons and the
//! spinner). Version 5 adds the transform ops 17 and 18. [`DisplayList::encode`] writes the lowest version
//! that can express every op, so lists from the old format survive a
//! parse/encode round trip unchanged.
//!
//! | op | fields |
//! |---|---|
//! | 1 FillRRect | f32 x, y, w, h, radius; rgba |
//! | 2 Text (v1) | f32 x, y, size; u16 weight; rgba; f32 max width (0 = none); u32 length; UTF-8 |
//! | 3 FillShape | f32 x, y, w, h; u8 shape (0 rect, 1 rounded, 2 circle, 3 capsule); f32 radius; rgba |
//! | 4 PushClip | f32 x, y, w, h; u8 shape; f32 radius |
//! | 5 PopClip | |
//! | 6 PushOpacity | f32 opacity |
//! | 7 PopOpacity | |
//! | 8 PushTranslate | f32 dx, dy |
//! | 9 PopTranslate | |
//! | 10 DashedBorder | f32 x, y, w, h; rgba |
//! | 11 Text (v2) | f32 x, y, size; u16 weight; rgba; u8 has max width; f32 max width; u32 line limit (0 = none); f32 alignment; u32 length; UTF-8 |
//! | 12 StrokeRRect | f32 x, y, w, h, radius, line width; rgba |
//! | 13 PushScroll (v3) | u64 region (the scene node id of the scroll view) |
//! | 14 PopScroll (v3) | |
//! | 15, 16 | reserved (PushLayer, PopLayer); not implemented |
//! | 17 PushTransform (v5) | f32 sx, ky, kx, sy, tx, ty (`x' = sx*x + kx*y + tx`) |
//! | 18 PopTransform (v5) | |
//! | 20 FillPath (v4) | u32 segment count; per segment u8 verb (0 move 1 line 2 quad 3 cubic 4 close) and 1, 1, 2, 3 or 0 points of two f32 (points); rgba; always the winding fill rule |
//!
//! `PushScroll`/`PopScroll` wrap content drawn in content coordinates. The
//! rasterizer does not know them: `compose::flatten` replaces the pair by a
//! clip to the viewport and a translation by the offset.

mod controls;
pub(crate) mod paint;
mod raster;

pub use paint::{paint, paint_frame, paint_view, paint_view_frame};
pub use raster::rasterize;

use crate::scene::ShapeKind;

const MAGIC: &[u8; 4] = b"OIDL";

/// Why bytes are not a display list.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DisplayListError {
    #[error("display list is truncated")]
    Truncated,
    #[error("bad display list header")]
    BadHeader,
    #[error("unknown display list op {0}")]
    UnknownOp(u8),
    #[error("unknown shape {0} in a display list")]
    UnknownShape(u8),
    #[error("push and pop ops do not match")]
    Unbalanced,
}

/// A shape of a frame, as drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Rectangle,
    Rounded { radius: f32 },
    Circle,
    Capsule,
}

impl From<ShapeKind> for Shape {
    fn from(kind: ShapeKind) -> Self {
        match kind {
            ShapeKind::Rectangle => Shape::Rectangle,
            ShapeKind::RoundedRectangle { radius } => Shape::Rounded { radius },
            ShapeKind::Circle => Shape::Circle,
            ShapeKind::Capsule => Shape::Capsule,
        }
    }
}

impl Shape {
    fn tag(self) -> (u8, f32) {
        match self {
            Shape::Rectangle => (0, 0.0),
            Shape::Rounded { radius } => (1, radius),
            Shape::Circle => (2, 0.0),
            Shape::Capsule => (3, 0.0),
        }
    }

    fn from_tag(tag: u8, radius: f32) -> Result<Self, DisplayListError> {
        Ok(match tag {
            0 => Shape::Rectangle,
            1 => Shape::Rounded { radius },
            2 => Shape::Circle,
            3 => Shape::Capsule,
            other => return Err(DisplayListError::UnknownShape(other)),
        })
    }
}

/// Rectangles are `[x, y, w, h]` in points.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// A rectangle with circular corners.
    FillRRect {
        rect: [f32; 4],
        radius: f32,
        rgba: [u8; 4],
    },
    /// Text. The rasterizer shapes `text` again with these parameters; shaping
    /// is deterministic, so the result is what layout measured.
    Text {
        origin: (f32, f32),
        size: f32,
        weight: u16,
        rgba: [u8; 4],
        /// Wrap width; `None` is unbounded.
        max_w: Option<f32>,
        /// Further lines are dropped and the last one ends in an ellipsis.
        line_limit: Option<u32>,
        /// 0 = leading, 0.5 = center, 1 = trailing.
        alignment: f32,
        text: String,
    },
    /// A shape of a frame; edges are snapped to whole pixels.
    FillShape {
        rect: [f32; 4],
        shape: Shape,
        rgba: [u8; 4],
    },
    /// Starts a group that is clipped to a shape of `rect` when it ends.
    PushClip {
        rect: [f32; 4],
        shape: Shape,
    },
    PopClip,
    /// Starts a group that is composited as a whole with `opacity`.
    PushOpacity(f32),
    PopOpacity,
    /// Moves the ops up to the matching pop by (dx, dy) points.
    PushTranslate {
        dx: f32,
        dy: f32,
    },
    PopTranslate,
    /// A dashed border lying just inside `rect`.
    DashedBorder {
        rect: [f32; 4],
        rgba: [u8; 4],
    },
    /// The outline of a rounded rectangle, `width` points wide.
    StrokeRRect {
        rect: [f32; 4],
        radius: f32,
        width: f32,
        rgba: [u8; 4],
    },
    /// Starts the content of scroll region `region`, in content coordinates.
    /// Must be flattened (`compose::flatten`) before it is rasterized.
    PushScroll {
        region: u64,
    },
    PopScroll,
    /// A path in points (the winding fill rule), e.g. a stand-in icon.
    FillPath {
        path: tiny_skia::Path,
        rgba: [u8; 4],
    },
    /// Starts a group that is drawn through the matrix `[sx, ky, kx, sy, tx,
    /// ty]` (`x' = sx*x + kx*y + tx`, `y' = ky*x + sy*y + ty`), in the
    /// coordinates the group's ops use. The group is composited as a picture,
    /// so text in it is resampled, not shaped again.
    PushTransform {
        matrix: [f32; 6],
    },
    PopTransform,
}

impl Op {
    /// Whether the op needs version 3.
    fn is_v3(&self) -> bool {
        matches!(self, Op::PushScroll { .. } | Op::PopScroll)
    }

    /// Whether the op needs version 4.
    fn is_v4(&self) -> bool {
        matches!(self, Op::FillPath { .. })
    }

    /// Whether the op needs version 5.
    fn is_v5(&self) -> bool {
        matches!(self, Op::PushTransform { .. } | Op::PopTransform)
    }

    /// Whether version 1 can express the op.
    fn is_v1(&self) -> bool {
        match self {
            Op::FillRRect { .. } => true,
            Op::Text {
                max_w,
                line_limit,
                alignment,
                ..
            } => max_w.is_none_or(|w| w > 0.0) && line_limit.is_none() && *alignment == 0.0,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayList {
    pub width: f32,
    pub height: f32,
    pub background: [u8; 4],
    pub ops: Vec<Op>,
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend(v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend(v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend(v.to_le_bytes());
    }
    fn f32s(&mut self, values: &[f32]) {
        for &v in values {
            self.f32(v);
        }
    }
    fn rgba(&mut self, rgba: [u8; 4]) {
        self.u32(u32::from_be_bytes(rgba));
    }
    fn text(&mut self, text: &str) {
        self.u32(text.len() as u32);
        self.0.extend(text.as_bytes());
    }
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
    fn u64(&mut self) -> Result<u64, DisplayListError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn f32(&mut self) -> Result<f32, DisplayListError> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn rect(&mut self) -> Result<[f32; 4], DisplayListError> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }
    fn rgba(&mut self) -> Result<[u8; 4], DisplayListError> {
        Ok(self.u32()?.to_be_bytes())
    }
    fn text(&mut self) -> Result<String, DisplayListError> {
        let len = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
    }
}

impl DisplayList {
    /// The wire format; version 1 if every op fits in it, else version 2.
    pub fn encode(&self) -> Vec<u8> {
        let version = if self.ops.iter().any(Op::is_v5) {
            5
        } else if self.ops.iter().any(Op::is_v4) {
            4
        } else if self.ops.iter().any(Op::is_v3) {
            3
        } else if self.ops.iter().all(Op::is_v1) {
            1
        } else {
            2
        };
        let mut w = Writer(MAGIC.to_vec());
        w.u32(version);
        w.f32s(&[self.width, self.height]);
        w.rgba(self.background);
        for op in &self.ops {
            match op {
                Op::FillRRect { rect, radius, rgba } => {
                    w.u8(1);
                    w.f32s(rect);
                    w.f32(*radius);
                    w.rgba(*rgba);
                }
                Op::Text {
                    origin,
                    size,
                    weight,
                    rgba,
                    max_w,
                    text,
                    ..
                } if version == 1 => {
                    w.u8(2);
                    w.f32s(&[origin.0, origin.1, *size]);
                    w.u16(*weight);
                    w.rgba(*rgba);
                    w.f32(max_w.unwrap_or(0.0));
                    w.text(text);
                }
                Op::Text {
                    origin,
                    size,
                    weight,
                    rgba,
                    max_w,
                    line_limit,
                    alignment,
                    text,
                } => {
                    w.u8(11);
                    w.f32s(&[origin.0, origin.1, *size]);
                    w.u16(*weight);
                    w.rgba(*rgba);
                    w.u8(u8::from(max_w.is_some()));
                    w.f32(max_w.unwrap_or(0.0));
                    w.u32(line_limit.unwrap_or(0));
                    w.f32(*alignment);
                    w.text(text);
                }
                Op::FillShape { rect, shape, rgba } => {
                    let (tag, radius) = shape.tag();
                    w.u8(3);
                    w.f32s(rect);
                    w.u8(tag);
                    w.f32(radius);
                    w.rgba(*rgba);
                }
                Op::PushClip { rect, shape } => {
                    let (tag, radius) = shape.tag();
                    w.u8(4);
                    w.f32s(rect);
                    w.u8(tag);
                    w.f32(radius);
                }
                Op::PopClip => w.u8(5),
                Op::PushOpacity(opacity) => {
                    w.u8(6);
                    w.f32(*opacity);
                }
                Op::PopOpacity => w.u8(7),
                Op::PushTranslate { dx, dy } => {
                    w.u8(8);
                    w.f32s(&[*dx, *dy]);
                }
                Op::PopTranslate => w.u8(9),
                Op::DashedBorder { rect, rgba } => {
                    w.u8(10);
                    w.f32s(rect);
                    w.rgba(*rgba);
                }
                Op::StrokeRRect {
                    rect,
                    radius,
                    width,
                    rgba,
                } => {
                    w.u8(12);
                    w.f32s(rect);
                    w.f32s(&[*radius, *width]);
                    w.rgba(*rgba);
                }
                Op::PushScroll { region } => {
                    w.u8(13);
                    w.u64(*region);
                }
                Op::PopScroll => w.u8(14),
                Op::PushTransform { matrix } => {
                    w.u8(17);
                    w.f32s(matrix);
                }
                Op::PopTransform => w.u8(18),
                Op::FillPath { path, rgba } => {
                    use tiny_skia::PathSegment;
                    w.u8(20);
                    w.u32(path.len() as u32);
                    for segment in path.segments() {
                        match segment {
                            PathSegment::MoveTo(p) => {
                                w.u8(0);
                                w.f32s(&[p.x, p.y]);
                            }
                            PathSegment::LineTo(p) => {
                                w.u8(1);
                                w.f32s(&[p.x, p.y]);
                            }
                            PathSegment::QuadTo(a, b) => {
                                w.u8(2);
                                w.f32s(&[a.x, a.y, b.x, b.y]);
                            }
                            PathSegment::CubicTo(a, b, c) => {
                                w.u8(3);
                                w.f32s(&[a.x, a.y, b.x, b.y, c.x, c.y]);
                            }
                            PathSegment::Close => w.u8(4),
                        }
                    }
                    w.rgba(*rgba);
                }
            }
        }
        w.0
    }

    /// Parses version 1 to 5 lists. Never panics on bad input.
    pub fn parse(bytes: &[u8]) -> Result<Self, DisplayListError> {
        let mut r = Reader(bytes);
        if r.take(4)? != MAGIC {
            return Err(DisplayListError::BadHeader);
        }
        let version = r.u32()?;
        if !(1..=5).contains(&version) {
            return Err(DisplayListError::BadHeader);
        }
        let width = r.f32()?;
        let height = r.f32()?;
        let background = r.rgba()?;
        let mut ops = Vec::new();
        while !r.0.is_empty() {
            let code = r.u8()?;
            // Version 1 knows only ops 1 and 2.
            if version == 1 && code > 2
                || version == 2 && code > 12
                || version == 3 && code > 14
                || version == 4 && (code == 17 || code == 18)
            {
                return Err(DisplayListError::UnknownOp(code));
            }
            ops.push(match code {
                1 => Op::FillRRect {
                    rect: r.rect()?,
                    radius: r.f32()?,
                    rgba: r.rgba()?,
                },
                2 => {
                    let origin = (r.f32()?, r.f32()?);
                    let size = r.f32()?;
                    let weight = r.u16()?;
                    let rgba = r.rgba()?;
                    let max_w = Some(r.f32()?).filter(|w| *w > 0.0);
                    Op::Text {
                        origin,
                        size,
                        weight,
                        rgba,
                        max_w,
                        line_limit: None,
                        alignment: 0.0,
                        text: r.text()?,
                    }
                }
                3 => {
                    let rect = r.rect()?;
                    let tag = r.u8()?;
                    let radius = r.f32()?;
                    Op::FillShape {
                        rect,
                        shape: Shape::from_tag(tag, radius)?,
                        rgba: r.rgba()?,
                    }
                }
                4 => {
                    let rect = r.rect()?;
                    let tag = r.u8()?;
                    let radius = r.f32()?;
                    Op::PushClip {
                        rect,
                        shape: Shape::from_tag(tag, radius)?,
                    }
                }
                5 => Op::PopClip,
                6 => Op::PushOpacity(r.f32()?),
                7 => Op::PopOpacity,
                8 => Op::PushTranslate {
                    dx: r.f32()?,
                    dy: r.f32()?,
                },
                9 => Op::PopTranslate,
                10 => Op::DashedBorder {
                    rect: r.rect()?,
                    rgba: r.rgba()?,
                },
                11 => {
                    let origin = (r.f32()?, r.f32()?);
                    let size = r.f32()?;
                    let weight = r.u16()?;
                    let rgba = r.rgba()?;
                    let has_max = r.u8()? != 0;
                    let max = r.f32()?;
                    let limit = r.u32()?;
                    let alignment = r.f32()?;
                    Op::Text {
                        origin,
                        size,
                        weight,
                        rgba,
                        max_w: has_max.then_some(max),
                        line_limit: (limit > 0).then_some(limit),
                        alignment,
                        text: r.text()?,
                    }
                }
                12 => Op::StrokeRRect {
                    rect: r.rect()?,
                    radius: r.f32()?,
                    width: r.f32()?,
                    rgba: r.rgba()?,
                },
                13 => Op::PushScroll { region: r.u64()? },
                14 => Op::PopScroll,
                17 => {
                    let mut matrix = [0.0; 6];
                    for v in &mut matrix {
                        *v = r.f32()?;
                    }
                    Op::PushTransform { matrix }
                }
                18 => Op::PopTransform,
                20 => {
                    let count = r.u32()? as usize;
                    let mut builder = tiny_skia::PathBuilder::new();
                    for _ in 0..count {
                        let point = |r: &mut Reader| Ok((r.f32()?, r.f32()?));
                        match r.u8()? {
                            0 => {
                                let (x, y) = point(&mut r)?;
                                builder.move_to(x, y);
                            }
                            1 => {
                                let (x, y) = point(&mut r)?;
                                builder.line_to(x, y);
                            }
                            2 => {
                                let (a, b) = (point(&mut r)?, point(&mut r)?);
                                builder.quad_to(a.0, a.1, b.0, b.1);
                            }
                            3 => {
                                let (a, b, c) = (point(&mut r)?, point(&mut r)?, point(&mut r)?);
                                builder.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1);
                            }
                            4 => builder.close(),
                            other => return Err(DisplayListError::UnknownOp(other)),
                        }
                    }
                    let rgba = r.rgba()?;
                    match builder.finish() {
                        Some(path) => Op::FillPath { path, rgba },
                        None => return Err(DisplayListError::BadHeader),
                    }
                }
                other => return Err(DisplayListError::UnknownOp(other)),
            });
        }
        let list = Self {
            width,
            height,
            background,
            ops,
        };
        list.check_balance()?;
        Ok(list)
    }

    /// Every push has its pop, in order.
    fn check_balance(&self) -> Result<(), DisplayListError> {
        let mut open: Vec<u8> = Vec::new();
        for op in &self.ops {
            match op {
                Op::PushClip { .. } => open.push(4),
                Op::PushOpacity(_) => open.push(6),
                Op::PushTranslate { .. } => open.push(8),
                Op::PushScroll { .. } => open.push(13),
                Op::PushTransform { .. } => open.push(17),
                Op::PopClip
                | Op::PopOpacity
                | Op::PopTranslate
                | Op::PopScroll
                | Op::PopTransform => {
                    let want = match op {
                        Op::PopClip => 4,
                        Op::PopOpacity => 6,
                        Op::PopScroll => 13,
                        Op::PopTransform => 17,
                        _ => 8,
                    };
                    if open.pop() != Some(want) {
                        return Err(DisplayListError::Unbalanced);
                    }
                }
                _ => {}
            }
        }
        if open.is_empty() {
            Ok(())
        } else {
            Err(DisplayListError::Unbalanced)
        }
    }

    /// Strings of all text ops, in paint order.
    pub fn texts(&self) -> Vec<&str> {
        self.ops
            .iter()
            .filter_map(|op| match op {
                Op::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextSystem;

    fn list(ops: Vec<Op>) -> DisplayList {
        DisplayList {
            width: 100.0,
            height: 50.0,
            background: [255, 255, 255, 255],
            ops,
        }
    }

    fn text(max_w: Option<f32>, line_limit: Option<u32>, alignment: f32) -> Op {
        Op::Text {
            origin: (10.0, 12.5),
            size: 17.0,
            weight: 600,
            rgba: [1, 2, 3, 4],
            max_w,
            line_limit,
            alignment,
            text: "Merhaba \u{15f}".into(),
        }
    }

    const RECT: [f32; 4] = [1.0, 2.0, 3.0, 4.0];

    fn v1_ops() -> Vec<Op> {
        vec![
            Op::FillRRect {
                rect: RECT,
                radius: 5.0,
                rgba: [9, 8, 7, 6],
            },
            text(None, None, 0.0),
            text(Some(80.0), None, 0.0),
        ]
    }

    fn v2_ops() -> Vec<Op> {
        let rgba = [10, 20, 30, 255];
        vec![
            Op::FillShape {
                rect: RECT,
                shape: Shape::Rectangle,
                rgba,
            },
            Op::FillShape {
                rect: RECT,
                shape: Shape::Rounded { radius: 6.0 },
                rgba,
            },
            Op::FillShape {
                rect: RECT,
                shape: Shape::Circle,
                rgba,
            },
            Op::FillShape {
                rect: RECT,
                shape: Shape::Capsule,
                rgba,
            },
            Op::PushClip {
                rect: RECT,
                shape: Shape::Circle,
            },
            Op::PushOpacity(0.5),
            Op::PushTranslate { dx: 3.0, dy: -4.0 },
            Op::DashedBorder { rect: RECT, rgba },
            Op::StrokeRRect {
                rect: RECT,
                radius: 2.0,
                width: 1.0,
                rgba,
            },
            Op::PopTranslate,
            Op::PopOpacity,
            Op::PopClip,
            text(None, Some(2), 0.5),
            text(Some(0.0), None, 1.0),
        ]
    }

    fn version(bytes: &[u8]) -> u32 {
        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    }

    #[test]
    fn version_1_lists_round_trip_as_version_1() {
        let original = list(v1_ops());
        let bytes = original.encode();
        assert_eq!(version(&bytes), 1);
        assert_eq!(DisplayList::parse(&bytes).unwrap(), original);
    }

    #[test]
    fn every_op_round_trips_in_version_2() {
        for op in v1_ops().into_iter().chain(v2_ops()) {
            // Alone where it balances, otherwise within a pair.
            let ops = match &op {
                Op::PushClip { .. } => vec![op, Op::PopClip],
                Op::PushOpacity(_) => vec![op, Op::PopOpacity],
                Op::PushTranslate { .. } => vec![op, Op::PopTranslate],
                Op::PopClip | Op::PopOpacity | Op::PopTranslate => continue,
                _ => vec![op],
            };
            let mut original = list(ops);
            // Force version 2 with an op that version 1 cannot hold.
            original.ops.push(Op::PushOpacity(1.0));
            original.ops.push(Op::PopOpacity);
            let bytes = original.encode();
            assert_eq!(version(&bytes), 2);
            assert_eq!(DisplayList::parse(&bytes).unwrap(), original);
        }
        let all = list(v1_ops().into_iter().chain(v2_ops()).collect());
        assert_eq!(DisplayList::parse(&all.encode()).unwrap(), all);
    }

    #[test]
    fn transforms_need_version_5_and_must_balance() {
        let original = list(vec![
            Op::PushTransform {
                matrix: [2.0, 0.5, -0.5, 2.0, 10.0, -3.0],
            },
            Op::PushOpacity(0.5),
            Op::PopOpacity,
            Op::PopTransform,
        ]);
        let bytes = original.encode();
        assert_eq!(version(&bytes), 5);
        assert_eq!(DisplayList::parse(&bytes).unwrap(), original);
        // A list without one keeps its old version.
        assert_eq!(version(&list(v1_ops()).encode()), 1);
        // A version 4 reader has no op 17: the same bytes under version 4 are rejected.
        let mut old = bytes.clone();
        old[4..8].copy_from_slice(&4u32.to_le_bytes());
        assert!(DisplayList::parse(&old).is_err());
        // Crossed or unclosed transforms are rejected.
        let crossed = list(vec![
            Op::PushTransform {
                matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            },
            Op::PopClip,
        ]);
        assert_eq!(
            DisplayList::parse(&crossed.encode()),
            Err(DisplayListError::Unbalanced)
        );
    }

    #[test]
    fn a_transform_scales_and_rotates_what_it_holds() {
        let square = Op::FillShape {
            rect: [0.0, 0.0, 10.0, 10.0],
            shape: Shape::Rectangle,
            rgba: [0, 0, 0, 255],
        };
        let red = |ops: Vec<Op>, x: u32, y: u32| {
            let mut text = TextSystem::new().unwrap();
            let pixmap = rasterize(&list(ops), 1.0, &mut text).unwrap();
            pixmap.pixel(x, y).unwrap().red()
        };
        let with = |matrix: [f32; 6]| {
            vec![
                Op::PushTransform { matrix },
                square.clone(),
                Op::PopTransform,
            ]
        };
        // Scaled by 2: the square reaches 20, and not 22.
        let scaled = with([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        assert_eq!(red(scaled.clone(), 15, 15), 0);
        assert_eq!(red(scaled, 22, 22), 255);
        // A quarter turn about the origin, moved right by 20: the square now
        // covers x 10..20, y 0..10 (x' = -y + 20, y' = x).
        let turned = with([0.0, 1.0, -1.0, 0.0, 20.0, 0.0]);
        assert_eq!(red(turned.clone(), 15, 5), 0);
        assert_eq!(red(turned, 5, 5), 255);
    }

    #[test]
    fn scroll_regions_need_version_3_and_must_balance() {
        let original = list(vec![
            Op::PushScroll { region: 7 },
            Op::PushScroll { region: u64::MAX },
            Op::PopScroll,
            Op::PopScroll,
        ]);
        let bytes = original.encode();
        assert_eq!(version(&bytes), 3);
        assert_eq!(DisplayList::parse(&bytes).unwrap(), original);
        // A pop of the wrong kind, and an unclosed region, are rejected.
        let crossed = list(vec![Op::PushScroll { region: 1 }, Op::PopClip]);
        assert_eq!(
            DisplayList::parse(&crossed.encode()),
            Err(DisplayListError::Unbalanced)
        );
        let open = list(vec![Op::PushScroll { region: 1 }]);
        assert_eq!(
            DisplayList::parse(&open.encode()),
            Err(DisplayListError::Unbalanced)
        );
        // Version 2 does not know op 13, and ops 15 to 18 are reserved.
        let mut bytes = list(vec![]).encode();
        bytes[4] = 2;
        bytes.push(14);
        assert_eq!(
            DisplayList::parse(&bytes),
            Err(DisplayListError::UnknownOp(14))
        );
        for reserved in 15..=18 {
            let mut bytes = list(vec![Op::PushScroll { region: 1 }, Op::PopScroll]).encode();
            bytes.push(reserved);
            assert_eq!(
                DisplayList::parse(&bytes),
                Err(DisplayListError::UnknownOp(reserved))
            );
        }
    }

    #[test]
    fn a_text_a_v1_list_cannot_hold_forces_version_2() {
        for op in [
            text(None, Some(1), 0.0),
            text(None, None, 0.5),
            text(Some(0.0), None, 0.0),
        ] {
            let original = list(vec![op]);
            let bytes = original.encode();
            assert_eq!(version(&bytes), 2);
            assert_eq!(DisplayList::parse(&bytes).unwrap(), original);
        }
    }

    #[test]
    fn rejects_bad_input_without_panicking() {
        assert_eq!(DisplayList::parse(b""), Err(DisplayListError::Truncated));
        assert_eq!(
            DisplayList::parse(b"nope"),
            Err(DisplayListError::BadHeader)
        );
        let mut bytes = list(vec![]).encode();
        bytes[4] = 9;
        assert_eq!(DisplayList::parse(&bytes), Err(DisplayListError::BadHeader));

        let mut bytes = list(vec![]).encode();
        bytes.push(99);
        assert_eq!(
            DisplayList::parse(&bytes),
            Err(DisplayListError::UnknownOp(99))
        );
        // Version 1 does not know the version 2 ops.
        let mut bytes = list(vec![]).encode();
        bytes.push(5);
        assert_eq!(
            DisplayList::parse(&bytes),
            Err(DisplayListError::UnknownOp(5))
        );
        let mut bytes = list(vec![]).encode();
        bytes[4] = 2;
        bytes.extend([3, 0, 0, 0, 0]);
        assert_eq!(DisplayList::parse(&bytes), Err(DisplayListError::Truncated));
        // An unknown shape tag.
        let mut bytes = list(vec![Op::FillShape {
            rect: RECT,
            shape: Shape::Circle,
            rgba: [0; 4],
        }])
        .encode();
        let tag = bytes.len() - 4 - 4 - 1;
        bytes[tag] = 7;
        assert_eq!(
            DisplayList::parse(&bytes),
            Err(DisplayListError::UnknownShape(7))
        );
        // Unbalanced groups.
        for ops in [
            vec![Op::PopClip],
            vec![Op::PushClip {
                rect: RECT,
                shape: Shape::Circle,
            }],
            vec![Op::PushOpacity(0.5), Op::PopClip],
        ] {
            let bytes = list(ops).encode();
            assert_eq!(
                DisplayList::parse(&bytes),
                Err(DisplayListError::Unbalanced)
            );
        }
    }

    #[test]
    fn every_truncation_and_corruption_is_handled() {
        let bytes = list(v2_ops()).encode();
        for len in 0..bytes.len() {
            // Must return, not panic; most prefixes are errors.
            let _ = DisplayList::parse(&bytes[..len]);
        }
        let mut seed = 0x1234_5678u32;
        for _ in 0..2000 {
            let mut copy = bytes.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = 8 + (seed >> 8) as usize % (copy.len() - 8);
                copy[at] = (seed >> 24) as u8;
            }
            let _ = DisplayList::parse(&copy);
        }
    }

    /// A hand-built version 1 list, as the Swift runtime writes it.
    fn old_format(s: &str) -> Vec<u8> {
        let mut v = b"OIDL".to_vec();
        v.extend(1u32.to_le_bytes());
        v.extend(100.0f32.to_le_bytes());
        v.extend(50.0f32.to_le_bytes());
        v.extend(0xFFFF_FFFFu32.to_le_bytes());
        v.push(2);
        for f in [10.0f32, 10.0, 17.0] {
            v.extend(f.to_le_bytes());
        }
        v.extend(400u16.to_le_bytes());
        v.extend(0x0000_00FFu32.to_le_bytes());
        v.extend(0f32.to_le_bytes());
        v.extend((s.len() as u32).to_le_bytes());
        v.extend(s.as_bytes());
        v
    }

    #[test]
    fn an_old_version_1_list_rasterizes() {
        let list = DisplayList::parse(&old_format("Hi")).unwrap();
        assert_eq!(list.texts(), ["Hi"]);
        let mut text = TextSystem::new().unwrap();
        let pixmap = rasterize(&list, 2.0, &mut text).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (200, 100));
        let dark = pixmap.pixels().iter().filter(|p| p.red() < 100).count();
        assert!(dark > 20, "text should leave dark pixels, got {dark}");
    }

    #[test]
    fn groups_clip_fade_and_translate() {
        let mut text = TextSystem::new().unwrap();
        let black = [0, 0, 0, 255];
        let square = |rect: [f32; 4]| Op::FillShape {
            rect,
            shape: Shape::Rectangle,
            rgba: black,
        };
        let mut pixel = |ops: Vec<Op>, x: u32, y: u32| {
            let pixmap = rasterize(&list(ops), 1.0, &mut text).unwrap();
            pixmap.pixel(x, y).unwrap().red()
        };
        let area = [0.0, 0.0, 20.0, 20.0];
        // Clipped to a circle: the corner is cut, the middle stays.
        let clipped = vec![
            Op::PushClip {
                rect: area,
                shape: Shape::Circle,
            },
            square(area),
            Op::PopClip,
        ];
        assert_eq!(pixel(clipped.clone(), 0, 0), 255);
        assert_eq!(pixel(clipped, 10, 10), 0);
        let faded = vec![Op::PushOpacity(0.5), square(area), Op::PopOpacity];
        assert!(pixel(faded, 10, 10).abs_diff(127) <= 1);
        let moved = vec![
            Op::PushTranslate { dx: 30.0, dy: 10.0 },
            square(area),
            Op::PopTranslate,
        ];
        assert_eq!(pixel(moved.clone(), 10, 10), 255);
        assert_eq!(pixel(moved, 40, 20), 0);
        // Unbalanced lists built in code are an error, not a panic.
        let bad = list(vec![Op::PopClip]);
        assert!(rasterize(&bad, 1.0, &mut text).is_err());
    }
}
