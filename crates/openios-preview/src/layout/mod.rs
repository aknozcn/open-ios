//! Node tree → frames in points (spec §6).

use crate::device::DeviceInfo;
use crate::diag::{self, Diagnostics};
use crate::ir::{Node, NodeKind, Span};
use crate::style::{Env, Font};
use crate::text::{TextBlock, TextSystem};
use crate::Error;

/// Inner margin around a placeholder's label.
const PLACEHOLDER_PADDING: f32 = 8.0;
/// Slack so that re-wrapping at a measured width does not add a line.
const WRAP_SLACK: f32 = 0.01;

/// `None` = ideal, 0 = minimum, infinity = maximum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Proposal {
    pub w: Option<f32>,
    pub h: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Size {
    pub w: f32,
    pub h: f32,
}

/// A frame in points, in absolute screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A placed view.
#[derive(Debug, Clone)]
pub struct LayoutNode {
    /// View kind, e.g. `Text` or `Placeholder`.
    pub kind: &'static str,
    pub frame: Rect,
    /// 1-based source line.
    pub line: u32,
    pub children: Vec<LayoutNode>,
    pub(crate) content: Content,
}

#[derive(Debug, Clone)]
pub(crate) enum Content {
    Text { block: TextBlock, env: Env },
    Placeholder { label: TextBlock },
}

/// Lays out the root view, centered in the device's safe area.
pub(crate) fn layout_root(
    node: &Node,
    device: &DeviceInfo,
    text: &mut TextSystem,
    diags: &mut Diagnostics,
) -> Result<LayoutNode, Error> {
    let safe = Rect {
        x: 0.0,
        y: device.safe_top as f32,
        w: device.width_pt as f32,
        h: (device.height_pt - device.safe_top - device.safe_bottom) as f32,
    };
    let env = Env::default();
    let mut layout = Layout { text, diags };
    let proposal = Proposal {
        w: Some(safe.w),
        h: Some(safe.h),
    };
    let size = layout.size_that_fits(node, proposal, &env)?;
    if size.w > safe.w + WRAP_SLACK || size.h > safe.h + WRAP_SLACK {
        layout.diags.warning(
            diag::CONTENT_OVERFLOW,
            node.span,
            "content does not fit the safe area (truncation is not implemented)",
        );
    }
    let origin = (
        safe.x + (safe.w - size.w) / 2.0,
        safe.y + (safe.h - size.h) / 2.0,
    );
    layout.place(node, origin, size, &env)
}

struct Layout<'a> {
    text: &'a mut TextSystem,
    diags: &'a mut Diagnostics,
}

impl Layout<'_> {
    fn size_that_fits(
        &mut self,
        node: &Node,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, Error> {
        match &node.kind {
            NodeKind::Text { content } => {
                let block = self.text.layout(content, env.font, proposal.w)?;
                Ok(Size {
                    w: proposal.w.map_or(block.width, |w| block.width.min(w)),
                    h: block.height,
                })
            }
            NodeKind::Placeholder { name } => {
                let inner = proposal.w.map(|w| (w - 2.0 * PLACEHOLDER_PADDING).max(0.0));
                let label = self.text.layout(name, Font::CAPTION, inner)?;
                let width = label.width + 2.0 * PLACEHOLDER_PADDING;
                Ok(Size {
                    w: proposal.w.map_or(width, |w| width.min(w)),
                    h: label.height + 2.0 * PLACEHOLDER_PADDING,
                })
            }
        }
    }

    fn place(
        &mut self,
        node: &Node,
        (x, y): (f32, f32),
        size: Size,
        env: &Env,
    ) -> Result<LayoutNode, Error> {
        let (kind, content) = match &node.kind {
            NodeKind::Text { content } => {
                let width = Some(size.w + WRAP_SLACK);
                let block = self.text.layout(content, env.font, width)?;
                self.report_missing(&block, node.span);
                ("Text", Content::Text { block, env: *env })
            }
            NodeKind::Placeholder { name } => {
                let width = Some((size.w - 2.0 * PLACEHOLDER_PADDING).max(0.0) + WRAP_SLACK);
                let label = self.text.layout(name, Font::CAPTION, width)?;
                self.report_missing(&label, node.span);
                ("Placeholder", Content::Placeholder { label })
            }
        };
        Ok(LayoutNode {
            kind,
            frame: Rect {
                x,
                y,
                w: size.w,
                h: size.h,
            },
            line: node.span.line,
            children: Vec::new(),
            content,
        })
    }

    fn report_missing(&mut self, block: &TextBlock, span: Span) {
        if block.missing.is_empty() {
            return;
        }
        let list: Vec<String> = block
            .missing
            .iter()
            .map(|&c| format!("U+{:04X}", u32::from(c)))
            .collect();
        self.diags.warning(
            diag::MISSING_GLYPH,
            span,
            format!("no glyph in the bundled fonts for {}", list.join(", ")),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Diagnostic;
    use crate::Device;

    fn text_node(content: &str) -> Node {
        Node {
            kind: NodeKind::Text {
                content: content.to_string(),
            },
            span: Span { line: 3, col: 9 },
        }
    }

    fn layout(node: &Node, device: Device) -> (LayoutNode, Vec<Diagnostic>) {
        let mut text = TextSystem::new().unwrap();
        let mut diags = Diagnostics::new("t.swift");
        let result = layout_root(node, &device.info(), &mut text, &mut diags).unwrap();
        (result, diags.into_vec())
    }

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01, "{a} != {b}");
    }

    #[test]
    fn root_is_centered_in_the_safe_area() {
        for (device, mid_x, mid_y) in [
            (Device::Iphone16, 196.5, 59.0 + 759.0 / 2.0),
            (Device::IphoneSe, 187.5, 20.0 + 647.0 / 2.0),
        ] {
            let (node, diags) = layout(&text_node("Merhaba"), device);
            assert!(diags.is_empty());
            assert_eq!((node.kind, node.line), ("Text", 3));
            assert_close(node.frame.x + node.frame.w / 2.0, mid_x);
            assert_close(node.frame.y + node.frame.h / 2.0, mid_y);
        }
    }

    #[test]
    fn long_text_wraps_within_the_safe_width() {
        let (one, _) = layout(&text_node("Merhaba"), Device::Iphone16);
        let (many, _) = layout(&text_node(&"Merhaba ".repeat(12)), Device::Iphone16);
        assert!(many.frame.w <= 393.0);
        assert!(many.frame.h > one.frame.h * 1.5);
        let Content::Text { block, .. } = &many.content else {
            panic!("expected text");
        };
        assert_close(block.height, many.frame.h);
    }

    #[test]
    fn text_without_a_width_proposal_stays_on_one_line() {
        let mut text = TextSystem::new().unwrap();
        let mut diags = Diagnostics::new("t.swift");
        let mut layout = Layout {
            text: &mut text,
            diags: &mut diags,
        };
        let node = text_node(&"Merhaba ".repeat(30));
        let ideal = Proposal { w: None, h: None };
        let size = layout
            .size_that_fits(&node, ideal, &Env::default())
            .unwrap();
        assert!(size.w > 393.0);
        assert!(size.h < 21.0);
    }

    #[test]
    fn placeholder_pads_its_label() {
        let node = Node {
            kind: NodeKind::Placeholder {
                name: "Image".to_string(),
            },
            span: Span { line: 1, col: 1 },
        };
        let (placed, _) = layout(&node, Device::Iphone16);
        let Content::Placeholder { label } = &placed.content else {
            panic!("expected placeholder");
        };
        assert_close(placed.frame.w, label.width + 16.0);
        assert_close(placed.frame.h, label.height + 16.0);
        assert_eq!(label.line_count, 1);
    }

    #[test]
    fn overflow_and_missing_glyphs_are_diagnosed() {
        let (_, diags) = layout(&text_node(&"a\n".repeat(60)), Device::IphoneSe);
        assert_eq!(diags[0].code, "OI3002");
        let (_, diags) = layout(&text_node("\u{6f22}"), Device::Iphone16);
        assert_eq!(diags[0].code, "OI3001");
    }
}
