//! Layout tree → display list.

use super::{DisplayList, Op, Shape};
use crate::device::DeviceInfo;
use crate::layout::{Content, LayoutNode, Rect};
use crate::render::status_bar;
use crate::scene::ShapeKind;
use crate::style::Color;
use crate::text::{TextBlock, TextSystem};
use crate::EngineError;

/// The whole screen: the view and the status bar on top of it.
pub fn paint(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<DisplayList, EngineError> {
    let mut list = paint_view(root, device);
    list.ops.extend(status_bar::ops(device, text)?);
    Ok(list)
}

/// The view without the status bar.
pub fn paint_view(root: &LayoutNode, device: &DeviceInfo) -> DisplayList {
    let mut ops = Vec::new();
    walk(root, &mut ops);
    DisplayList {
        width: device.width_pt as f32,
        height: device.height_pt as f32,
        background: rgba(Color::WHITE),
        ops,
    }
}

fn rgba(color: Color) -> [u8; 4] {
    [color.r, color.g, color.b, color.a]
}

fn rect(frame: Rect) -> [f32; 4] {
    [frame.x, frame.y, frame.w, frame.h]
}

/// The op for a shaped block drawn with its top-left corner at `origin`.
pub(crate) fn text_op(block: &TextBlock, origin: (f32, f32), color: Color) -> Option<Op> {
    let (text, options) = block.source.as_ref()?;
    Some(Op::Text {
        origin,
        size: options.font.size,
        weight: options.font.weight,
        rgba: rgba(color),
        max_w: options.max_width,
        line_limit: options.line_limit.map(|limit| limit as u32),
        alignment: options.alignment,
        text: text.clone(),
    })
}

fn walk(node: &LayoutNode, ops: &mut Vec<Op>) {
    let frame = node.frame;
    match &node.content {
        Content::Nothing => {}
        Content::Clip(shape) => {
            ops.push(Op::PushClip {
                rect: rect(frame),
                shape: Shape::from(*shape),
            });
            node.children.iter().for_each(|child| walk(child, ops));
            ops.push(Op::PopClip);
            return;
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
                return;
            }
            if opacity < 1.0 {
                ops.push(Op::PushOpacity(opacity));
                group.children.iter().for_each(|child| walk(child, ops));
                ops.push(Op::PopOpacity);
                return;
            }
        }
        Content::Fill { color, paint } => ops.push(Op::FillShape {
            rect: rect(*paint),
            shape: Shape::from(ShapeKind::Rectangle),
            rgba: rgba(*color),
        }),
        Content::Shape { shape, color } => ops.push(Op::FillShape {
            rect: rect(frame),
            shape: Shape::from(*shape),
            rgba: rgba(*color),
        }),
        Content::Text { block, color } => {
            ops.extend(text_op(block, (frame.x, frame.y), *color));
        }
        Content::Placeholder { label } => {
            ops.push(Op::DashedBorder {
                rect: rect(frame),
                rgba: rgba(Color::MAGENTA),
            });
            let origin = (
                frame.x + (frame.w - label.width) / 2.0,
                frame.y + (frame.h - label.height) / 2.0,
            );
            ops.extend(text_op(label, origin, Color::MAGENTA));
        }
    }
    node.children.iter().for_each(|child| walk(child, ops));
}
