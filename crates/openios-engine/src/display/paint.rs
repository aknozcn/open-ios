//! Layout tree → display list.

use super::{DisplayList, Op, Shape};
use crate::compose::{self, Compositor, Frame};
use crate::device::DeviceInfo;
use crate::icons;
use crate::layout::{Content, Deco, LayoutNode, Rect};
use crate::render::status_bar;
use crate::scene::ShapeKind;
use crate::style::Color;
use crate::text::{TextBlock, TextSystem};
use crate::EngineError;

/// The whole screen: the view and the status bar on top of it, with every
/// scroll region at offset 0 (what a static render shows).
pub fn paint(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<DisplayList, EngineError> {
    Ok(Compositor::new().flatten(&paint_frame(root, device, text)?, 0))
}

/// The view without the status bar, scroll regions at offset 0.
pub fn paint_view(root: &LayoutNode, device: &DeviceInfo) -> DisplayList {
    Compositor::new().flatten(&paint_view_frame(root, device), 0)
}

/// The whole screen as a frame: scrolled content is between `PushScroll` and
/// `PopScroll` and has to go through [`Compositor::flatten`].
pub fn paint_frame(
    root: &LayoutNode,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<Frame, EngineError> {
    let mut frame = paint_view_frame(root, device);
    frame.list.ops.extend(status_bar::ops(device, text)?);
    Ok(frame)
}

/// The view without the status bar, as a frame.
pub fn paint_view_frame(root: &LayoutNode, device: &DeviceInfo) -> Frame {
    let mut ops = Vec::new();
    walk(root, &mut ops);
    Frame {
        list: DisplayList {
            width: device.width_pt as f32,
            height: device.height_pt as f32,
            background: rgba(Color::WHITE),
            ops,
        },
        regions: compose::regions(root),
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
        Content::Chrome(chrome) => {
            for slot in 0..=node.children.len() {
                for (_, deco) in chrome.decos.iter().filter(|(at, _)| *at == slot) {
                    deco_op(deco, ops);
                }
                if let Some(child) = node.children.get(slot) {
                    walk(child, ops);
                }
            }
            return;
        }
        Content::Scroll(_) => {
            ops.push(Op::PushScroll { region: node.node });
            node.children.iter().for_each(|child| walk(child, ops));
            ops.push(Op::PopScroll);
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
        Content::Effect(effect) if !effect.is_identity() => {
            if effect.opacity <= 0.0 {
                return;
            }
            let faded = effect.opacity < 1.0;
            if faded {
                ops.push(Op::PushOpacity(effect.opacity));
            }
            if effect.is_untransformed() {
                node.children.iter().for_each(|child| walk(child, ops));
            } else if effect.is_translation() {
                ops.push(Op::PushTranslate {
                    dx: effect.dx,
                    dy: effect.dy,
                });
                node.children.iter().for_each(|child| walk(child, ops));
                ops.push(Op::PopTranslate);
            } else {
                ops.push(Op::PushTransform {
                    matrix: effect.matrix(frame),
                });
                node.children.iter().for_each(|child| walk(child, ops));
                ops.push(Op::PopTransform);
            }
            if faded {
                ops.push(Op::PopOpacity);
            }
            return;
        }
        Content::Effect(_) => {}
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
        Content::Symbol { .. }
        | Content::Switch { .. }
        | Content::Slider { .. }
        | Content::Progress { .. }
        | Content::Stepper { .. } => {
            super::controls::push(&node.content, frame, ops);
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

/// What a chrome node draws itself.
fn deco_op(deco: &Deco, ops: &mut Vec<Op>) {
    match deco {
        Deco::Rect {
            rect: frame,
            radius,
            color,
        } => ops.push(if *radius > 0.0 {
            Op::FillRRect {
                rect: rect(*frame),
                radius: *radius,
                rgba: rgba(*color),
            }
        } else {
            Op::FillShape {
                rect: rect(*frame),
                shape: Shape::Rectangle,
                rgba: rgba(*color),
            }
        }),
        Deco::Text {
            block,
            origin,
            color,
        } => ops.extend(text_op(block, *origin, *color)),
        Deco::Icon {
            name,
            bold,
            origin,
            size,
            color,
        } => {
            let weight = if *bold {
                icons::Weight::Bold
            } else {
                icons::Weight::Regular
            };
            // A name without a stand-in draws nothing.
            if let Some(path) = icons::lookup(name, weight)
                .and_then(|icon| icon.to_path_at(origin.0, origin.1, *size))
            {
                ops.push(Op::FillPath {
                    path,
                    rgba: rgba(*color),
                });
            }
        }
    }
}
