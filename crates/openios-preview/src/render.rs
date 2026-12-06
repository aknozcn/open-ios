//! Layout tree → PNG (spec §7).

use tiny_skia::{
    FillRule, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Stroke, StrokeDash, Transform,
};

use crate::device::DeviceInfo;
use crate::ir::ShapeKind;
use crate::layout::{Content, LayoutNode, Rect};
use crate::style::Color;
use crate::text::TextSystem;
use crate::Error;

mod status_bar;

/// Placeholder border width and dash length, in points.
const BORDER: f32 = 1.0;
const DASH: f32 = 4.0;
/// Control point distance of a cubic approximating a quarter circle.
const KAPPA: f32 = 0.552_284_8;

pub(crate) fn render_png(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<Vec<u8>, Error> {
    let mut pixmap = render(root, device, text)?;
    status_bar::draw(&mut pixmap, device, text)?;
    pixmap
        .encode_png()
        .map_err(|e| Error::Render(e.to_string()))
}

fn render(root: &LayoutNode, device: &DeviceInfo, text: &mut TextSystem) -> Result<Pixmap, Error> {
    let mut pixmap = canvas(
        device.width_pt * device.scale,
        device.height_pt * device.scale,
    )?;
    let Color { r, g, b, a } = Color::WHITE;
    pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, a));
    draw(&mut pixmap, root, device.scale as f32, text)?;
    Ok(pixmap)
}

/// A transparent pixmap.
fn canvas(width: u32, height: u32) -> Result<Pixmap, Error> {
    Pixmap::new(width, height).ok_or_else(|| Error::Render("cannot allocate the canvas".into()))
}

fn draw(
    pixmap: &mut Pixmap,
    node: &LayoutNode,
    scale: f32,
    text: &mut TextSystem,
) -> Result<(), Error> {
    let frame = node.frame;
    match &node.content {
        Content::Nothing => {}
        Content::Clip(shape) => {
            let mut mask = Mask::new(pixmap.width(), pixmap.height())
                .ok_or_else(|| Error::Render("cannot allocate a clip mask".into()))?;
            // An empty shape leaves the mask empty: nothing shows.
            if let Some(path) = shape_path(frame, *shape, scale) {
                mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
            }
            return draw_group(pixmap, &node.children, scale, text, 1.0, Some(&mask));
        }
        Content::Opacity(opacity) => {
            // Directly nested opacities multiply, so one layer is enough.
            let (mut opacity, mut group) = (*opacity, node);
            while let [only] = &group.children[..] {
                let Content::Opacity(inner) = only.content else {
                    break;
                };
                opacity *= inner;
                group = only;
            }
            if opacity <= 0.0 {
                return Ok(());
            }
            if opacity < 1.0 {
                return draw_group(pixmap, &group.children, scale, text, opacity, None);
            }
        }
        Content::Fill { color, paint } => {
            fill_shape(pixmap, *paint, ShapeKind::Rectangle, scale, *color);
        }
        Content::Shape { shape, color } => fill_shape(pixmap, frame, *shape, scale, *color),
        Content::Text { block, color } => {
            text.draw(pixmap, block, (frame.x, frame.y), scale, *color);
        }
        Content::Placeholder { label } => {
            dashed_border(pixmap, frame, scale, Color::MAGENTA);
            let origin = (
                frame.x + (frame.w - label.width) / 2.0,
                frame.y + (frame.h - label.height) / 2.0,
            );
            text.draw(pixmap, label, origin, scale, Color::MAGENTA);
        }
    }
    for child in &node.children {
        draw(pixmap, child, scale, text)?;
    }
    Ok(())
}

/// Draws `nodes` on their own layer, then composites the layer as a whole.
fn draw_group(
    pixmap: &mut Pixmap,
    nodes: &[LayoutNode],
    scale: f32,
    text: &mut TextSystem,
    opacity: f32,
    mask: Option<&Mask>,
) -> Result<(), Error> {
    let mut layer = canvas(pixmap.width(), pixmap.height())?;
    for node in nodes {
        draw(&mut layer, node, scale, text)?;
    }
    let paint = PixmapPaint {
        opacity,
        ..PixmapPaint::default()
    };
    pixmap.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), mask);
    Ok(())
}

fn paint_of(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    paint.anti_alias = true;
    paint
}

fn fill_shape(pixmap: &mut Pixmap, frame: Rect, shape: ShapeKind, scale: f32, color: Color) {
    if let Some(path) = shape_path(frame, shape, scale) {
        pixmap.fill_path(
            &path,
            &paint_of(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// The outline of `shape` in `frame`, in pixels; `None` if it is empty.
fn shape_path(frame: Rect, shape: ShapeKind, scale: f32) -> Option<Path> {
    // Frames are snapped, so rounding only removes floating point noise and
    // adjacent views share an edge exactly.
    let px = |v: f32| (v * scale).round();
    let (mut left, mut top) = (px(frame.x), px(frame.y));
    let (mut right, mut bottom) = (px(frame.x + frame.w), px(frame.y + frame.h));
    if right <= left || bottom <= top {
        return None;
    }
    let radius = match shape {
        ShapeKind::Rectangle => 0.0,
        ShapeKind::RoundedRectangle { radius } => radius * scale,
        ShapeKind::Capsule => f32::INFINITY,
        ShapeKind::Circle => {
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
fn dashed_border(pixmap: &mut Pixmap, frame: Rect, scale: f32, color: Color) {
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
        &paint_of(color),
        &stroke,
        Transform::from_scale(scale, scale),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Diagnostics;
    use crate::ir::{Alignment, FrameDim, Modifier, Node, NodeKind, Span};
    use crate::Device;

    fn rendered(kind: NodeKind) -> (Pixmap, Rect) {
        let device = Device::IphoneSe.info();
        let mut text = TextSystem::new().unwrap();
        let mut diags = Diagnostics::new("t.swift");
        let node = Node {
            kind,
            span: Span { line: 1, col: 1 },
        };
        let layout = crate::layout::layout_root(&node, &device, &mut text, &mut diags).unwrap();
        (render(&layout, &device, &mut text).unwrap(), layout.frame)
    }

    /// Non-white pixels, split into inside and outside `frame` (1 px slack).
    fn ink(pixmap: &Pixmap, frame: Rect) -> (Vec<(u8, u8, u8)>, usize) {
        let mut inside = Vec::new();
        let mut outside = 0;
        for (i, p) in pixmap.pixels().iter().enumerate() {
            if (p.red(), p.green(), p.blue()) == (255, 255, 255) {
                continue;
            }
            let x = (i as u32 % pixmap.width()) as f32;
            let y = (i as u32 / pixmap.width()) as f32;
            let horizontal = x >= frame.x * 2.0 - 1.0 && x <= (frame.x + frame.w) * 2.0 + 1.0;
            let vertical = y >= frame.y * 2.0 - 1.0 && y <= (frame.y + frame.h) * 2.0 + 1.0;
            if horizontal && vertical {
                inside.push((p.red(), p.green(), p.blue()));
            } else {
                outside += 1;
            }
        }
        (inside, outside)
    }

    #[test]
    fn text_is_black_on_white_inside_its_frame() {
        let (pixmap, frame) = rendered(NodeKind::Text {
            content: "Merhaba".to_string(),
        });
        assert_eq!((pixmap.width(), pixmap.height()), (750, 1334));
        let (inside, outside) = ink(&pixmap, frame);
        assert!(inside.contains(&(0, 0, 0)));
        assert!(inside.iter().all(|&(r, g, b)| r == g && g == b));
        assert_eq!(outside, 0);
    }

    fn shape(shape: ShapeKind) -> (Pixmap, Rect) {
        rendered(NodeKind::Shape { shape, fill: None })
    }

    fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
        let p = pixmap.pixel(x, y).unwrap();
        (p.red(), p.green(), p.blue())
    }

    #[test]
    fn color_paints_exactly_its_frame() {
        let (pixmap, frame) = rendered(NodeKind::Color(Color::MAGENTA.into()));
        let (inside, outside) = ink(&pixmap, frame);
        // The iPhone SE safe area: 750 x 1294 pixels.
        assert_eq!(inside.len(), 750 * 1294);
        assert!(inside.iter().all(|&p| p == (255, 0, 255)));
        assert_eq!(outside, 0);
    }

    #[test]
    fn shapes_default_to_black_and_round_their_corners() {
        let (rect, _) = shape(ShapeKind::Rectangle);
        assert_eq!(pixel(&rect, 0, 40), (0, 0, 0));
        assert_eq!(pixel(&rect, 749, 1333), (0, 0, 0));
        assert_eq!(pixel(&rect, 0, 39), (255, 255, 255));
        for kind in [
            ShapeKind::RoundedRectangle { radius: 20.0 },
            ShapeKind::Capsule,
        ] {
            let (pixmap, _) = shape(kind);
            assert_eq!(pixel(&pixmap, 1, 41), (255, 255, 255), "{kind:?}");
            assert_eq!(pixel(&pixmap, 375, 41), (0, 0, 0), "{kind:?}");
        }
        let (circle, frame) = shape(ShapeKind::Circle);
        assert_eq!((frame.w, frame.h), (375.0, 375.0));
        assert_eq!(pixel(&circle, 375, 687), (0, 0, 0));
        assert_eq!(ink(&circle, frame).1, 0);
    }

    #[test]
    fn huge_and_empty_frames_do_not_fail() {
        for (w, h) in [(0.0, 5.0), (1_000_000.0, 1_000_000.0)] {
            let child = Node {
                kind: NodeKind::Shape {
                    shape: ShapeKind::Capsule,
                    fill: None,
                },
                span: Span { line: 1, col: 1 },
            };
            rendered(NodeKind::Modified {
                modifier: Modifier::Frame {
                    width: FrameDim::Fixed(w),
                    height: FrameDim::Fixed(h),
                    alignment: Alignment::CENTER,
                },
                child: Box::new(child),
            });
        }
    }

    #[test]
    fn placeholder_is_drawn_in_magenta() {
        let (pixmap, frame) = rendered(NodeKind::Placeholder {
            name: "Image".to_string(),
        });
        let (inside, outside) = ink(&pixmap, frame);
        assert!(inside.contains(&(255, 0, 255)));
        assert!(inside.iter().all(|&(r, _, b)| r == 255 && b == 255));
        assert_eq!(outside, 0);
    }

    /// Renders a view body on an iPhone SE, without the status bar.
    fn body(source: &str) -> Pixmap {
        let source = format!("struct V: View {{\nvar body: some View {{\n{source}\n}}\n}}\n");
        let tree = crate::parse::parse(&source).unwrap();
        let mut diags = Diagnostics::new("t.swift");
        let view = crate::eval::eval_file(&tree, &source, None, &mut diags).unwrap();
        let device = Device::IphoneSe.info();
        let mut text = TextSystem::new().unwrap();
        let layout =
            crate::layout::layout_root(&view.root, &device, &mut text, &mut diags).unwrap();
        assert_eq!(diags.into_vec(), [], "{source}");
        render(&layout, &device, &mut text).unwrap()
    }

    /// The center of an iPhone SE safe area, in pixels.
    const MIDDLE: (u32, u32) = (375, 687);

    #[test]
    fn opacity_composites_the_whole_group() {
        let pixmap = body(
            "ZStack { Color.black.frame(width: 100, height: 100)\n\
             Color.black.frame(width: 100, height: 100) }.opacity(0.5)",
        );
        // Applied per primitive, the overlap would be 75% black.
        let (value, ..) = pixel(&pixmap, MIDDLE.0, MIDDLE.1);
        assert!(value.abs_diff(127) <= 1, "{value}");
        let nested = body("Color.black.padding().opacity(0.5).opacity(0.5)");
        let (value, ..) = pixel(&nested, MIDDLE.0, MIDDLE.1);
        assert!(value.abs_diff(191) <= 1, "{value}");
        let hidden = body("Color.black.padding().opacity(0)");
        assert_eq!(pixel(&hidden, MIDDLE.0, MIDDLE.1), (255, 255, 255));
    }

    #[test]
    fn clipping_removes_what_is_outside_the_shape() {
        for modifier in [".cornerRadius(40)", ".clipShape(Circle())"] {
            let pixmap = body(&format!(
                "Color.black.frame(width: 100, height: 100){modifier}"
            ));
            assert_eq!(pixel(&pixmap, MIDDLE.0, MIDDLE.1), (0, 0, 0), "{modifier}");
            // The top-left corner of the 200 px square.
            assert_eq!(pixel(&pixmap, 277, 589), (255, 255, 255), "{modifier}");
        }
        // Content larger than the clipped frame is cut.
        let pixmap = body(
            "Color.black.frame(width: 300, height: 300).frame(width: 100, height: 100)\
             .clipShape(Rectangle())",
        );
        assert_eq!(pixel(&pixmap, 270, 687), (255, 255, 255));
        assert_eq!(pixel(&pixmap, 280, 687), (0, 0, 0));
        let empty = body("Color.black.frame(width: 0, height: 0).cornerRadius(3)");
        assert!(empty.pixels().iter().all(|p| p.red() == 255));
    }

    #[test]
    fn offset_moves_only_the_drawing() {
        let pixmap = body("Color.black.frame(width: 10, height: 10).offset(x: 50, y: -20)");
        assert_eq!(pixel(&pixmap, MIDDLE.0, MIDDLE.1), (255, 255, 255));
        assert_eq!(pixel(&pixmap, MIDDLE.0 + 100, MIDDLE.1 - 40), (0, 0, 0));
    }
}
