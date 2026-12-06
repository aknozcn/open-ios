//! P6b rules (docs/design/layout-algorithm.md R16 to R20): baselines and
//! alignment guides, absolute frames on the iPhone 16.

use super::*;
use crate::device::Device;
use crate::scene::nested::{Modifier as M, Node, NodeKind};
use crate::scene::{FIRST_BASELINE, LAST_BASELINE};
use crate::style::{ColorValue, EnvValue};

const SPAN: Span = Span { line: 1, col: 1 };

fn node(kind: NodeKind) -> Node {
    Node { kind, span: SPAN }
}

fn color() -> Node {
    node(NodeKind::Color(ColorValue::Fixed(Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    })))
}

fn text(content: &str, size: f32) -> Node {
    wrap(
        M::Environment(EnvValue::Font(Font { size, weight: 400 })),
        node(NodeKind::Text {
            content: content.into(),
        }),
    )
}

fn wrap(modifier: M, child: Node) -> Node {
    node(NodeKind::Modified {
        modifier,
        child: Box::new(child),
    })
}

fn sized(w: f32, h: f32) -> Node {
    wrap(
        M::Frame {
            width: FrameDim::Fixed(w),
            height: FrameDim::Fixed(h),
            alignment: Alignment::CENTER,
        },
        color(),
    )
}

fn guide(axis: Axis, key: f32, offset: f32, width: f32, height: f32, child: Node) -> Node {
    wrap(
        M::AlignmentGuide {
            axis,
            key,
            offset,
            width,
            height,
        },
        child,
    )
}

fn stack(axis: Axis, key: f32, children: Vec<Node>) -> Node {
    node(NodeKind::Stack {
        axis,
        spacing: Some(0.0),
        alignment: Alignment { x: key, y: key },
        children,
    })
}

fn layout(root: &Node) -> LayoutNode {
    let scene = root.to_scene().expect("scene");
    let mut text = TextSystem::new().expect("fonts");
    let mut diags = Diagnostics::new("t.swift");
    layout_root(&scene, &Device::Iphone16.info(), &mut text, &mut diags).expect("layout")
}

fn find<'a>(node: &'a LayoutNode, kind: &str) -> Vec<&'a LayoutNode> {
    let mut found = Vec::new();
    if node.kind == kind {
        found.push(node);
    }
    for child in &node.children {
        found.extend(find(child, kind));
    }
    found
}

#[track_caller]
fn assert_frame(rect: Rect, (x, y, w, h): (f32, f32, f32, f32)) {
    let close = |a: f32, b: f32| (a - b).abs() <= 0.2;
    assert!(
        close(rect.x, x) && close(rect.y, y) && close(rect.w, w) && close(rect.h, h),
        "{rect:?} != ({x}, {y}, {w}, {h})"
    );
}

fn baselines(node: &LayoutNode) -> (f32, f32) {
    match &node.content {
        Content::Text { block, .. } => (block.first_baseline(), block.last_baseline()),
        _ => panic!("text"),
    }
}

#[test]
fn views_without_text_have_their_bottom_edge_as_baseline() {
    let root = layout(&stack(
        Axis::Horizontal,
        FIRST_BASELINE,
        vec![sized(20.0, 30.0), sized(20.0, 50.0)],
    ));
    let colors = find(&root, "Color");
    assert_frame(root.frame, (176.5, 413.5, 40.0, 50.0));
    assert_frame(colors[0].frame, (176.5, 433.5, 20.0, 30.0));
    assert_frame(colors[1].frame, (196.5, 413.5, 20.0, 50.0));
}

#[test]
fn text_of_different_sizes_shares_a_first_baseline() {
    let root = layout(&stack(
        Axis::Horizontal,
        FIRST_BASELINE,
        vec![text("Big", 34.0), text("small", 12.0)],
    ));
    let texts = find(&root, "Text");
    let (big, small) = (baselines(texts[0]).0, baselines(texts[1]).0);
    assert!(big > small + 5.0);
    let line = |i: usize, b: f32| texts[i].frame.y + b;
    assert!((line(0, big) - line(1, small)).abs() < 0.34);
    // The taller text defines the stack: it starts at the stack's top.
    assert!((texts[0].frame.y - root.frame.y).abs() < 0.34);
}

#[test]
fn last_baseline_uses_the_last_line_of_wrapped_text() {
    let long = "A sentence long enough to wrap onto at least two lines in a narrow stack";
    let wrapped = wrap(
        M::Frame {
            width: FrameDim::Fixed(120.0),
            height: FrameDim::UNSET,
            alignment: Alignment::CENTER,
        },
        text(long, 17.0),
    );
    let root = layout(&stack(
        Axis::Horizontal,
        LAST_BASELINE,
        vec![wrapped, text("one", 17.0)],
    ));
    let texts = find(&root, "Text");
    let (a, b) = (baselines(texts[0]).1, baselines(texts[1]).1);
    assert!(a > b, "the wrapped text has a lower last baseline");
    assert!((texts[0].frame.y + a - (texts[1].frame.y + b)).abs() < 0.34);
}

#[test]
fn an_alignment_guide_moves_a_child_along_the_alignment() {
    // Leading guides 0 and 30: the second child is pulled 30 pt to the left.
    let root = layout(&stack(
        Axis::Vertical,
        0.0,
        vec![
            sized(100.0, 20.0),
            guide(Axis::Horizontal, 0.0, 30.0, 0.0, 0.0, sized(100.0, 20.0)),
        ],
    ));
    let colors = find(&root, "Color");
    assert_frame(root.frame, (131.5, 418.5, 130.0, 40.0));
    assert_frame(colors[0].frame, (161.5, 418.5, 100.0, 20.0));
    assert_frame(colors[1].frame, (131.5, 438.5, 100.0, 20.0));
}

#[test]
fn guide_values_may_depend_on_the_view_size() {
    // `d.width / 2` of a 60 pt wide child is 30, as the constant above.
    let root = layout(&stack(
        Axis::Vertical,
        0.0,
        vec![
            sized(100.0, 20.0),
            guide(Axis::Horizontal, 0.0, 0.0, 0.5, 0.0, sized(60.0, 20.0)),
        ],
    ));
    let colors = find(&root, "Color");
    assert_frame(colors[0].frame, (161.5, 418.5, 100.0, 20.0));
    assert_frame(colors[1].frame, (131.5, 438.5, 60.0, 20.0));
}

#[test]
fn a_guide_on_another_key_does_not_matter() {
    // The stack aligns on leading; a trailing override changes nothing.
    let root = layout(&stack(
        Axis::Vertical,
        0.0,
        vec![
            sized(100.0, 20.0),
            guide(Axis::Horizontal, 1.0, 50.0, 0.0, 0.0, sized(60.0, 20.0)),
        ],
    ));
    let colors = find(&root, "Color");
    assert_frame(colors[1].frame, (146.5, 438.5, 60.0, 20.0));
}

#[test]
fn a_stack_reports_its_first_baseline_to_its_parent() {
    // Inner VStack: its first baseline is that of "A". The outer HStack lines
    // "C" (a bigger font) up with it.
    let inner = stack(Axis::Vertical, 0.5, vec![text("A", 12.0), text("B", 12.0)]);
    let root = layout(&stack(
        Axis::Horizontal,
        FIRST_BASELINE,
        vec![inner, text("C", 34.0)],
    ));
    let texts = find(&root, "Text");
    let (a, c) = (baselines(texts[0]).0, baselines(texts[2]).0);
    assert!((texts[0].frame.y + a - (texts[2].frame.y + c)).abs() < 0.34);
}

#[test]
fn a_zstack_aligns_baselines_on_both_axes() {
    let z = node(NodeKind::ZStack {
        alignment: Alignment {
            x: 0.0,
            y: FIRST_BASELINE,
        },
        children: vec![sized(20.0, 30.0), sized(20.0, 50.0)],
    });
    let root = layout(&z);
    let colors = find(&root, "Color");
    assert_frame(root.frame, (186.5, 413.5, 20.0, 50.0));
    assert_frame(colors[0].frame, (186.5, 433.5, 20.0, 30.0));
    assert_frame(colors[1].frame, (186.5, 413.5, 20.0, 50.0));
}

#[test]
fn an_overlay_lines_its_guide_up_with_the_primary() {
    // The decoration's leading guide is 20, so it hangs 20 pt left of the primary.
    let overlay = wrap(
        M::Overlay(crate::scene::nested::Decoration {
            view: Box::new(guide(
                Axis::Horizontal,
                0.0,
                20.0,
                0.0,
                0.0,
                sized(20.0, 20.0),
            )),
            alignment: Alignment { x: 0.0, y: 0.5 },
            bleeds: false,
        }),
        sized(60.0, 60.0),
    );
    let root = layout(&overlay);
    let colors = find(&root, "Color");
    assert_frame(root.frame, (166.5, 408.5, 60.0, 60.0));
    assert_frame(colors[1].frame, (146.5, 428.5, 20.0, 20.0));
}

#[test]
fn a_frame_honours_a_guide_of_its_child() {
    // `.frame(width: 200, alignment: .leading)` with the child's leading guide at 15.
    let child = guide(Axis::Horizontal, 0.0, 15.0, 0.0, 0.0, sized(50.0, 20.0));
    let framed = wrap(
        M::Frame {
            width: FrameDim::Fixed(200.0),
            height: FrameDim::UNSET,
            alignment: Alignment { x: 0.0, y: 0.5 },
        },
        child,
    );
    let root = layout(&framed);
    assert_frame(root.frame, (96.5, 428.5, 200.0, 20.0));
    assert_frame(find(&root, "Color")[0].frame, (81.5, 428.5, 50.0, 20.0));
}
