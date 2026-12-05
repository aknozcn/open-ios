//! Layout tree → PNG (spec §7).

use tiny_skia::{Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform};

use crate::device::DeviceInfo;
use crate::layout::{Content, LayoutNode, Rect};
use crate::style::Color;
use crate::text::TextSystem;
use crate::Error;

/// Placeholder border width and dash length, in points.
const BORDER: f32 = 1.0;
const DASH: f32 = 4.0;

pub(crate) fn render_png(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<Vec<u8>, Error> {
    render(root, device, text)?
        .encode_png()
        .map_err(|e| Error::Render(e.to_string()))
}

fn render(root: &LayoutNode, device: &DeviceInfo, text: &mut TextSystem) -> Result<Pixmap, Error> {
    let mut pixmap = Pixmap::new(
        device.width_pt * device.scale,
        device.height_pt * device.scale,
    )
    .ok_or_else(|| Error::Render("cannot allocate the canvas".into()))?;
    let Color { r, g, b, a } = Color::WHITE;
    pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, a));
    draw(&mut pixmap, root, device.scale as f32, text);
    Ok(pixmap)
}

fn draw(pixmap: &mut Pixmap, node: &LayoutNode, scale: f32, text: &mut TextSystem) {
    let frame = node.frame;
    match &node.content {
        Content::Text { block, env } => {
            text.draw(pixmap, block, (frame.x, frame.y), scale, env.foreground);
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
        draw(pixmap, child, scale, text);
    }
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
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r, color.g, color.b, color.a);
    paint.anti_alias = true;
    let stroke = Stroke {
        width: BORDER,
        dash: StrokeDash::new(vec![DASH, DASH], 0.0),
        ..Stroke::default()
    };
    pixmap.stroke_path(
        &PathBuilder::from_rect(rect),
        &paint,
        &stroke,
        Transform::from_scale(scale, scale),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Diagnostics;
    use crate::ir::{Node, NodeKind, Span};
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
}
