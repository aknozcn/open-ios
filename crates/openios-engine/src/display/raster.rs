//! Display list → pixels.

use tiny_skia::{
    FillRule, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Stroke, StrokeDash, Transform,
};

use super::{DisplayList, Op, Shape};
use crate::layout::Rect;
use crate::style::{Color, Font};
use crate::text::{TextOptions, TextSystem};
use crate::EngineError;

/// Placeholder border width and dash length, in points.
const BORDER: f32 = 1.0;
const DASH: f32 = 4.0;
/// Control point distance of a cubic approximating a quarter circle.
const KAPPA: f32 = 0.552_284_8;

/// A group being drawn on its own layer.
enum Group {
    Clip(Rect, Shape),
    Opacity(f32),
    /// The matrix and the translation in effect when the group started.
    Transform([f32; 6], (f32, f32)),
}

enum Entry {
    Layer {
        pixmap: Pixmap,
        group: Group,
    },
    /// The offset in effect before the translation.
    Translate((f32, f32)),
}

fn unbalanced() -> EngineError {
    EngineError::Render("unbalanced display list".into())
}

/// Rasterizes `list` at `scale` pixels per point.
pub fn rasterize(
    list: &DisplayList,
    scale: f32,
    text: &mut TextSystem,
) -> Result<Pixmap, EngineError> {
    let (w, h) = (
        (list.width * scale).round() as u32,
        (list.height * scale).round() as u32,
    );
    let mut base = canvas(w, h)?;
    let [r, g, b, a] = list.background;
    base.fill(tiny_skia::Color::from_rgba8(r, g, b, a));
    let mut stack: Vec<Entry> = Vec::new();
    let mut offset = (0.0f32, 0.0f32);
    for op in &list.ops {
        let target = match stack.iter_mut().rev().find_map(|entry| match entry {
            Entry::Layer { pixmap, .. } => Some(pixmap),
            Entry::Translate(_) => None,
        }) {
            Some(pixmap) => pixmap,
            None => &mut base,
        };
        let moved = |rect: &[f32; 4]| Rect {
            x: rect[0] + offset.0,
            y: rect[1] + offset.1,
            w: rect[2],
            h: rect[3],
        };
        match op {
            Op::FillRRect { rect, radius, rgba } => {
                let frame = moved(rect);
                let path = tiny_skia::Rect::from_xywh(frame.x, frame.y, frame.w, frame.h).and_then(
                    |rect| {
                        let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
                        rounded_rect(rect, radius)
                    },
                );
                if let Some(path) = path {
                    target.fill_path(
                        &path,
                        &paint_of(*rgba),
                        FillRule::Winding,
                        Transform::from_scale(scale, scale),
                        None,
                    );
                }
            }
            Op::StrokeRRect {
                rect,
                radius,
                width,
                rgba,
            } => {
                let frame = moved(rect);
                let path = tiny_skia::Rect::from_xywh(frame.x, frame.y, frame.w, frame.h)
                    .and_then(|rect| rounded_rect(rect, *radius));
                if let Some(path) = path {
                    let stroke = Stroke {
                        width: *width,
                        ..Stroke::default()
                    };
                    target.stroke_path(
                        &path,
                        &paint_of(*rgba),
                        &stroke,
                        Transform::from_scale(scale, scale),
                        None,
                    );
                }
            }
            Op::FillShape { rect, shape, rgba } => {
                if let Some(path) = shape_path(moved(rect), *shape, scale) {
                    target.fill_path(
                        &path,
                        &paint_of(*rgba),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            Op::FillPath { path, rgba } => {
                target.fill_path(
                    path,
                    &paint_of(*rgba),
                    FillRule::Winding,
                    Transform::from_translate(offset.0, offset.1).post_scale(scale, scale),
                    None,
                );
            }
            Op::Text {
                origin,
                size,
                weight,
                rgba,
                max_w,
                line_limit,
                alignment,
                text: content,
            } => {
                if size.is_nan() || *size <= 0.0 || content.is_empty() {
                    continue;
                }
                let options = TextOptions {
                    font: Font::new(*size, *weight),
                    max_width: *max_w,
                    line_limit: line_limit.map(|limit| limit as usize),
                    alignment: *alignment,
                };
                let block = text.layout(content, options)?;
                let color = Color {
                    r: rgba[0],
                    g: rgba[1],
                    b: rgba[2],
                    a: rgba[3],
                };
                let origin = (origin.0 + offset.0, origin.1 + offset.1);
                text.draw(target, &block, origin, scale, color);
            }
            Op::DashedBorder { rect, rgba } => {
                dashed_border(target, moved(rect), scale, *rgba);
            }
            Op::PushClip { rect, shape } => {
                let rect = moved(rect);
                stack.push(Entry::Layer {
                    pixmap: canvas(w, h)?,
                    group: Group::Clip(rect, *shape),
                });
            }
            Op::PushOpacity(opacity) => stack.push(Entry::Layer {
                pixmap: canvas(w, h)?,
                group: Group::Opacity(*opacity),
            }),
            Op::PushTransform { matrix } => stack.push(Entry::Layer {
                pixmap: canvas(w, h)?,
                group: Group::Transform(*matrix, offset),
            }),
            Op::PushTranslate { dx, dy } => {
                stack.push(Entry::Translate(offset));
                offset = (offset.0 + dx, offset.1 + dy);
            }
            Op::PopClip | Op::PopOpacity | Op::PopTransform => {
                let Some(Entry::Layer {
                    pixmap: layer,
                    group,
                }) = stack.pop()
                else {
                    return Err(unbalanced());
                };
                let parent = match stack.iter_mut().rev().find_map(|entry| match entry {
                    Entry::Layer { pixmap, .. } => Some(pixmap),
                    Entry::Translate(_) => None,
                }) {
                    Some(pixmap) => pixmap,
                    None => &mut base,
                };
                match (op, group) {
                    (Op::PopClip, Group::Clip(rect, shape)) => {
                        let mut mask = Mask::new(w, h).ok_or_else(|| {
                            EngineError::Render("cannot allocate a clip mask".into())
                        })?;
                        // An empty shape leaves the mask empty: nothing shows.
                        if let Some(path) = shape_path(rect, shape, scale) {
                            mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
                        }
                        let paint = PixmapPaint::default();
                        parent.draw_pixmap(
                            0,
                            0,
                            layer.as_ref(),
                            &paint,
                            Transform::identity(),
                            Some(&mask),
                        );
                    }
                    (Op::PopOpacity, Group::Opacity(opacity)) => {
                        let paint = PixmapPaint {
                            opacity,
                            ..PixmapPaint::default()
                        };
                        parent.draw_pixmap(
                            0,
                            0,
                            layer.as_ref(),
                            &paint,
                            Transform::identity(),
                            None,
                        );
                    }
                    (Op::PopTransform, Group::Transform(matrix, at)) => {
                        let paint = PixmapPaint {
                            quality: tiny_skia::FilterQuality::Bilinear,
                            ..PixmapPaint::default()
                        };
                        parent.draw_pixmap(
                            0,
                            0,
                            layer.as_ref(),
                            &paint,
                            pixel_transform(matrix, at, scale),
                            None,
                        );
                    }
                    _ => return Err(unbalanced()),
                }
            }
            Op::PopTranslate => {
                let Some(Entry::Translate(before)) = stack.pop() else {
                    return Err(unbalanced());
                };
                offset = before;
            }
            Op::PushScroll { .. } | Op::PopScroll => {
                return Err(EngineError::Render(
                    "scroll regions must be flattened (compose::flatten) before rasterizing".into(),
                ));
            }
        }
    }
    if stack.is_empty() {
        Ok(base)
    } else {
        Err(unbalanced())
    }
}

/// The matrix of a transform group in pixels. The group's ops were drawn at the
/// translation `at`, in points, so the matrix is conjugated by it, and by the
/// scale: `S * T(at) * M * T(-at) * S^-1`.
fn pixel_transform(m: [f32; 6], at: (f32, f32), scale: f32) -> Transform {
    let [a, b, c, d, e, f] = m;
    // x' = a x + c y + e, y' = b x + d y + f, in the translated coordinates.
    // Moving the origin to `at`: t = e + at - M at.
    let tx = e + at.0 - (a * at.0 + c * at.1);
    let ty = f + at.1 - (b * at.0 + d * at.1);
    Transform::from_row(a, b, c, d, tx * scale, ty * scale)
}

/// A transparent pixmap.
fn canvas(width: u32, height: u32) -> Result<Pixmap, EngineError> {
    Pixmap::new(width, height)
        .ok_or_else(|| EngineError::Render(format!("cannot allocate a {width}x{height} canvas")))
}

fn paint_of(rgba: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    paint.anti_alias = true;
    paint
}

/// The outline of `shape` in `frame`, in pixels; `None` if it is empty.
fn shape_path(frame: Rect, shape: Shape, scale: f32) -> Option<Path> {
    // Frames are snapped, so rounding only removes floating point noise and
    // adjacent views share an edge exactly.
    let px = |v: f32| (v * scale).round();
    let (mut left, mut top) = (px(frame.x), px(frame.y));
    let (mut right, mut bottom) = (px(frame.x + frame.w), px(frame.y + frame.h));
    if right <= left || bottom <= top {
        return None;
    }
    let radius = match shape {
        Shape::Rectangle => 0.0,
        Shape::Rounded { radius } => radius * scale,
        Shape::Capsule => f32::INFINITY,
        Shape::Circle => {
            let side = (right - left).min(bottom - top);
            left += (right - left - side) / 2.0;
            top += (bottom - top - side) / 2.0;
            right = left + side;
            bottom = top + side;
            f32::INFINITY
        }
    };
    let rect = tiny_skia::Rect::from_ltrb(left, top, right, bottom)?;
    let radius = radius.min(rect.width() / 2.0).min(rect.height() / 2.0);
    rounded_rect(rect, radius)
}

/// A rectangle with circular corners; `radius` is at most half of each side.
fn rounded_rect(rect: tiny_skia::Rect, radius: f32) -> Option<Path> {
    if radius <= 0.0 {
        return Some(PathBuilder::from_rect(rect));
    }
    let (l, t, r, b) = (rect.left(), rect.top(), rect.right(), rect.bottom());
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

/// A dashed border lying just inside `frame`.
fn dashed_border(pixmap: &mut Pixmap, frame: Rect, scale: f32, rgba: [u8; 4]) {
    let Some(rect) = tiny_skia::Rect::from_xywh(
        frame.x + BORDER / 2.0,
        frame.y + BORDER / 2.0,
        frame.w - BORDER,
        frame.h - BORDER,
    ) else {
        return;
    };
    let stroke = Stroke {
        width: BORDER,
        dash: StrokeDash::new(vec![DASH, DASH], 0.0),
        ..Stroke::default()
    };
    pixmap.stroke_path(
        &PathBuilder::from_rect(rect),
        &paint_of(rgba),
        &stroke,
        Transform::from_scale(scale, scale),
        None,
    );
}
