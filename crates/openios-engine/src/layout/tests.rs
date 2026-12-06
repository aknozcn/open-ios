//! P6a rules (docs/design/layout-algorithm.md R11 to R15) with absolute frames
//! on the iPhone 16 (safe rect `0, 59, 393, 759`).

use super::*;
use crate::device::Device;
use crate::scene::edges;
use crate::scene::nested::{Modifier as M, Node, NodeKind};
use crate::style::ColorValue;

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

fn text(content: &str) -> Node {
    node(NodeKind::Text {
        content: content.into(),
    })
}

fn wrap(modifier: M, child: Node) -> Node {
    node(NodeKind::Modified {
        modifier,
        child: Box::new(child),
    })
}

fn fixed(width: Option<f32>, height: Option<f32>, child: Node) -> Node {
    let dim = |v: Option<f32>| v.map_or(FrameDim::UNSET, FrameDim::Fixed);
    wrap(
        M::Frame {
            width: dim(width),
            height: dim(height),
            alignment: Alignment::CENTER,
        },
        child,
    )
}

fn hstack(children: Vec<Node>) -> Node {
    node(NodeKind::Stack {
        axis: Axis::Horizontal,
        spacing: Some(0.0),
        alignment: Alignment::CENTER,
        children,
    })
}

fn vstack(children: Vec<Node>) -> Node {
    node(NodeKind::Stack {
        axis: Axis::Vertical,
        spacing: Some(0.0),
        alignment: Alignment::CENTER,
        children,
    })
}

fn spacer() -> Node {
    node(NodeKind::Spacer { min_length: None })
}

fn view_that_fits(horizontal: bool, vertical: bool, children: Vec<Node>) -> Node {
    node(NodeKind::ViewThatFits {
        horizontal,
        vertical,
        children,
    })
}

fn priority(value: f32, child: Node) -> Node {
    wrap(M::LayoutPriority(value), child)
}

fn layout(root: &Node) -> LayoutNode {
    let scene = root.to_scene().expect("scene");
    let mut text = TextSystem::new().expect("fonts");
    let mut diags = Diagnostics::new("t.swift");
    layout_root(&scene, &Device::Iphone16.info(), &mut text, &mut diags).expect("layout")
}

/// All nodes of one kind, in tree order.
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

/// Within a pixel at @3x.
#[track_caller]
fn assert_frame(rect: Rect, (x, y, w, h): (f32, f32, f32, f32)) {
    let close = |a: f32, b: f32| (a - b).abs() <= 0.2;
    assert!(
        close(rect.x, x) && close(rect.y, y) && close(rect.w, w) && close(rect.h, h),
        "{rect:?} != ({x}, {y}, {w}, {h})"
    );
}

#[test]
fn a_higher_priority_child_is_offered_the_room_first() {
    // Equal priority: both greedy colors share 393 pt.
    let even = layout(&hstack(vec![color(), color()]));
    let colors = find(&even, "Color");
    assert_frame(colors[0].frame, (0.0, 59.0, 196.667, 759.0));
    assert_frame(colors[1].frame, (196.667, 59.0, 196.333, 759.0));
    // The second has priority 1: it takes everything the first does not reserve.
    let root = layout(&hstack(vec![color(), priority(1.0, color())]));
    let colors = find(&root, "Color");
    assert_frame(colors[0].frame, (0.0, 59.0, 0.0, 759.0));
    assert_frame(colors[1].frame, (0.0, 59.0, 393.0, 759.0));
    // The lower group reserves its minimum (a frame's minWidth is 100 here).
    let min_100 = wrap(
        M::Frame {
            width: FrameDim::Flexible {
                min: Some(100.0),
                ideal: None,
                max: None,
            },
            height: FrameDim::UNSET,
            alignment: Alignment::CENTER,
        },
        color(),
    );
    let root = layout(&hstack(vec![min_100, priority(1.0, color())]));
    let colors = find(&root, "Color");
    assert_frame(colors[0].frame, (0.0, 59.0, 100.0, 759.0));
    assert_frame(colors[1].frame, (100.0, 59.0, 293.0, 759.0));
}

#[test]
fn spacers_stay_below_every_priority() {
    // A negative priority child still comes before the spacer.
    let root = layout(&hstack(vec![priority(-1.0, color()), spacer()]));
    let colors = find(&root, "Color");
    assert_frame(colors[0].frame, (0.0, 59.0, 385.0, 759.0));
    assert_frame(find(&root, "Spacer")[0].frame, (385.0, 438.667, 8.0, 0.0));
}

#[test]
fn priority_passes_through_other_modifiers() {
    let padded = wrap(
        M::Padding(crate::scene::Insets {
            top: 0.0,
            leading: 0.0,
            bottom: 0.0,
            trailing: 0.0,
        }),
        priority(1.0, color()),
    );
    let root = layout(&hstack(vec![color(), padded]));
    assert_frame(find(&root, "Color")[0].frame, (0.0, 59.0, 0.0, 759.0));
}

#[test]
fn fixed_size_proposes_the_ideal_size() {
    // A color's ideal size is 10 x 10 whatever the frame around it offers.
    let both = fixed(
        Some(200.0),
        Some(200.0),
        wrap(
            M::FixedSize {
                horizontal: true,
                vertical: true,
            },
            color(),
        ),
    );
    let root = layout(&both);
    assert_frame(root.frame, (96.5, 338.5, 200.0, 200.0));
    assert_frame(
        find(&root, "FixedSize")[0].frame,
        (191.5, 433.5, 10.0, 10.0),
    );
    // Only the horizontal axis is fixed: 10 wide, the offered 200 high.
    let one = fixed(
        Some(200.0),
        Some(200.0),
        wrap(
            M::FixedSize {
                horizontal: true,
                vertical: false,
            },
            color(),
        ),
    );
    let root = layout(&one);
    assert_frame(find(&root, "Color")[0].frame, (191.5, 338.5, 10.0, 200.0));
}

#[test]
fn text_is_cut_to_the_proposed_height() {
    let long = "A sentence far too long for the narrow frame it is given";
    let tall = layout(&fixed(Some(120.0), None, text(long)));
    let cut = layout(&fixed(Some(120.0), Some(44.0), text(long)));
    let lines = |root: &LayoutNode| match &find(root, "Text")[0].content {
        Content::Text { block, .. } => block.line_count(),
        _ => 0,
    };
    let (all, kept) = (lines(&tall), lines(&cut));
    assert!(all > 2, "the text wraps onto {all} lines");
    // 44 pt hold two lines of the 17 pt body font (20.667 pt each), not three.
    assert_eq!(kept, 2);
    assert_frame(
        find(&cut, "Text")[0].frame,
        (137.667, 418.0, 117.667, 41.333),
    );
    // Less than one line still shows one.
    let one = layout(&fixed(Some(120.0), Some(5.0), text(long)));
    assert_eq!(lines(&one), 1);
}

#[test]
fn a_line_limit_and_a_short_height_take_the_smaller() {
    let long = "A sentence far too long for the narrow frame it is given";
    let limited = wrap(
        M::Environment(crate::style::EnvValue::LineLimit(Some(1))),
        text(long),
    );
    let root = layout(&fixed(Some(120.0), Some(100.0), limited));
    match &find(&root, "Text")[0].content {
        Content::Text { block, .. } => assert_eq!(block.line_count(), 1),
        _ => panic!("text"),
    }
}

#[test]
fn view_that_fits_shows_the_first_alternative_that_fits() {
    let wide = fixed(Some(300.0), Some(50.0), color());
    let narrow = fixed(Some(100.0), Some(50.0), color());
    let alternatives = || vec![wide.clone(), narrow.clone()];
    // 200 pt offered: the 300 pt one does not fit, only the 100 pt one is placed.
    let root = layout(&fixed(
        Some(200.0),
        None,
        view_that_fits(true, true, alternatives()),
    ));
    let chosen = find(&root, "ViewThatFits")[0];
    assert_eq!(chosen.children.len(), 1);
    assert_frame(chosen.children[0].frame, (146.5, 413.5, 100.0, 50.0));
    // 393 pt offered: the first one fits.
    let root = layout(&view_that_fits(true, true, alternatives()));
    assert_frame(
        find(&root, "ViewThatFits")[0].children[0].frame,
        (46.5, 413.5, 300.0, 50.0),
    );
    // Nothing fits: the last one.
    let tiny = fixed(
        Some(20.0),
        None,
        view_that_fits(true, true, vec![wide.clone(), wide.clone()]),
    );
    let root = layout(&tiny);
    assert_eq!(find(&root, "ViewThatFits")[0].children.len(), 1);
    // Only the vertical axis is checked: width does not matter.
    let root = layout(&fixed(
        Some(200.0),
        None,
        view_that_fits(false, true, alternatives()),
    ));
    assert_frame(
        find(&root, "ViewThatFits")[0].children[0].frame,
        (46.5, 413.5, 300.0, 50.0),
    );
}

#[test]
fn ignoring_the_safe_area_grows_to_the_screen_edges() {
    let all = |edge_set| wrap(M::IgnoresSafeArea { edges: edge_set }, color());
    let root = layout(&all(edges::ALL));
    assert_frame(root.frame, (0.0, 0.0, 393.0, 852.0));
    assert_frame(find(&root, "Color")[0].frame, (0.0, 0.0, 393.0, 852.0));
    // Only the top: the status bar area is added, the bottom stays.
    let root = layout(&all(edges::TOP));
    assert_frame(find(&root, "Color")[0].frame, (0.0, 0.0, 393.0, 818.0));
    let root = layout(&all(edges::BOTTOM));
    assert_frame(find(&root, "Color")[0].frame, (0.0, 59.0, 393.0, 793.0));
    // A view away from the safe-area edge does not grow.
    let inner = wrap(
        M::IgnoresSafeArea { edges: edges::ALL },
        fixed(Some(100.0), Some(100.0), color()),
    );
    let root = layout(&inner);
    assert_frame(root.frame, (146.5, 388.5, 100.0, 100.0));
}

#[test]
fn a_child_that_cannot_grow_stays_in_place() {
    // A fixed 60 pt bar at the top keeps its place under the status bar.
    let bar = wrap(
        M::IgnoresSafeArea { edges: edges::TOP },
        fixed(Some(393.0), Some(60.0), color()),
    );
    let root = layout(&vstack(vec![bar, spacer()]));
    let grown = find(&root, "IgnoresSafeArea")[0];
    assert_frame(grown.frame, (0.0, 0.0, 393.0, 119.0));
    assert_frame(find(&root, "Color")[0].frame, (0.0, 59.0, 393.0, 60.0));
}
