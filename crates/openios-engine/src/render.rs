//! Layout tree → PNG (spec §7): paint a display list, then rasterize it.

use tiny_skia::Pixmap;

use crate::device::DeviceInfo;
use crate::display::{paint, paint_view, rasterize};
use crate::layout::LayoutNode;
use crate::text::TextSystem;
use crate::EngineError;

pub(crate) mod status_bar;

pub fn render_png(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<Vec<u8>, EngineError> {
    let list = paint(root, device, text)?;
    let pixmap = rasterize(&list, device.scale as f32, text)?;
    pixmap
        .encode_png()
        .map_err(|e| EngineError::Render(e.to_string()))
}

/// Draws the layout without the status bar.
#[doc(hidden)]
pub fn render(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<Pixmap, EngineError> {
    rasterize(&paint_view(root, device), device.scale as f32, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Diagnostics;
    use crate::layout::Rect;
    use crate::scene::nested::{Modifier, Node, NodeKind};
    use crate::scene::ShapeKind;
    use crate::scene::{Alignment, FrameDim, Span};
    use crate::style::Color;
    use crate::Device;

    fn rendered(kind: NodeKind) -> (Pixmap, Rect) {
        let device = Device::IphoneSe.info();
        let mut text = TextSystem::new().unwrap();
        let mut diags = Diagnostics::new("t.swift");
        let node = Node {
            kind,
            span: Span { line: 1, col: 1 },
        };
        let scene = node.to_scene().unwrap();
        let layout = crate::layout::layout_root(&scene, &device, &mut text, &mut diags).unwrap();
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
}
