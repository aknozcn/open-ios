//! P6c rules (docs/design/layout-algorithm.md R16 and R17) with absolute frames
//! on the iPhone 16 (safe rect `0, 59, 393, 759`).

use super::*;
use crate::device::Device;
use crate::display::{paint_view, Op};
use crate::scene::nested::{Modifier as M, Node, NodeKind};
use crate::scene::{GridSize, GridTrack, MAX_LAZY_CHILDREN};
use crate::style::{ColorValue, EnvValue};

pub(crate) const SPAN: Span = Span { line: 1, col: 1 };
pub(crate) const SAFE_TOP: f32 = 59.0;
pub(crate) const SAFE_HEIGHT: f32 = 759.0;

pub(crate) fn node(kind: NodeKind) -> Node {
    Node { kind, span: SPAN }
}

pub(crate) fn color() -> Node {
    node(NodeKind::Color(ColorValue::Fixed(Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    })))
}

pub(crate) fn wrap(modifier: M, child: Node) -> Node {
    node(NodeKind::Modified {
        modifier,
        child: Box::new(child),
    })
}

pub(crate) fn sized(width: Option<f32>, height: Option<f32>, child: Node) -> Node {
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

pub(crate) fn stack(axis: Axis, children: Vec<Node>) -> Node {
    node(NodeKind::Stack {
        axis,
        spacing: Some(0.0),
        alignment: Alignment::CENTER,
        children,
    })
}

pub(crate) fn scroll_view(horizontal: bool, vertical: bool, content: Node) -> Node {
    node(NodeKind::ScrollView {
        horizontal,
        vertical,
        indicators: true,
        key_hash: 0,
        content: Box::new(content),
    })
}

/// A vertical scroll view of `rows` buttons, each 100 pt high.
pub(crate) fn column(rows: usize) -> Node {
    let button = || {
        node(NodeKind::Button {
            label: Box::new(sized(None, Some(100.0), color())),
        })
    };
    scroll_view(
        false,
        true,
        stack(Axis::Vertical, (0..rows).map(|_| button()).collect()),
    )
}

pub(crate) fn lay(scene: &Scene) -> (LayoutNode, Diagnostics) {
    let mut text = TextSystem::new().expect("fonts");
    let mut diags = Diagnostics::new("t.swift");
    let layout =
        layout_root(scene, &Device::Iphone16.info(), &mut text, &mut diags).expect("layout");
    (layout, diags)
}

pub(crate) fn scene_of(root: &Node) -> Scene {
    root.to_scene().expect("scene")
}

pub(crate) fn layout(root: &Node) -> LayoutNode {
    lay(&scene_of(root)).0
}

pub(crate) fn find<'a>(node: &'a LayoutNode, kind: &str) -> Vec<&'a LayoutNode> {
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
pub(crate) fn assert_frame(rect: Rect, (x, y, w, h): (f32, f32, f32, f32)) {
    let close = |a: f32, b: f32| (a - b).abs() <= 0.2;
    assert!(
        close(rect.x, x) && close(rect.y, y) && close(rect.w, w) && close(rect.h, h),
        "{rect:?} != ({x}, {y}, {w}, {h})"
    );
}

pub(crate) fn ops_of(layout: &LayoutNode) -> Vec<Op> {
    paint_view(layout, &Device::Iphone16.info()).ops
}

// ---- R16: ScrollView ----------------------------------------------------

#[test]
fn a_scroll_view_takes_the_proposal_and_measures_its_content_ideally() {
    let root = column(20);
    let scene = scene_of(&root);
    let (layout, _) = lay(&scene);
    assert_eq!(layout.kind, "ScrollView");
    assert_frame(layout.frame, (0.0, SAFE_TOP, 393.0, SAFE_HEIGHT));
    let info = layout.scroll_info().expect("scroll info");
    // 20 rows of 100 pt: the content is as tall as it wants to be.
    assert_eq!(info.content, (393.0, 2000.0));
    assert_eq!(info.max_offset, (0.0, 2000.0 - SAFE_HEIGHT));
    assert!(info.vertical && !info.horizontal);
    // The first row starts at the top of the viewport, the stack is 2000 tall.
    let buttons = find(&layout, "Button");
    assert_eq!(buttons.len(), 20);
    assert_frame(buttons[0].frame, (0.0, SAFE_TOP, 393.0, 100.0));
    assert_frame(buttons[19].frame, (0.0, SAFE_TOP + 1900.0, 393.0, 100.0));
}

#[test]
fn content_smaller_than_the_viewport_starts_at_the_top_and_is_centered_across() {
    let content = sized(Some(100.0), Some(200.0), color());
    let layout = layout(&scroll_view(false, true, content));
    let info = layout.scroll_info().unwrap();
    assert_eq!(info.max_offset, (0.0, 0.0));
    let color = find(&layout, "Color")[0].frame;
    // 393 - 100 = 293, half of it on the left; the top is the top of the viewport.
    assert_frame(color, (146.5, SAFE_TOP, 100.0, 200.0));
    // Nothing to scroll to: no indicator.
    let ops = ops_of(&layout);
    assert!(!ops.iter().any(|op| matches!(op, Op::FillRRect { .. })));
    // The same content on a horizontal scroll view starts at the leading edge
    // and is centered vertically.
    let content = sized(Some(100.0), Some(200.0), self::color());
    let layout = self::layout(&scroll_view(true, false, content));
    let color = find(&layout, "Color")[0].frame;
    assert_frame(
        color,
        (0.0, SAFE_TOP + (SAFE_HEIGHT - 200.0) / 2.0, 100.0, 200.0),
    );
}

#[test]
fn a_horizontal_scroll_view_scrolls_sideways() {
    let cells = (0..10).map(|_| sized(Some(100.0), None, color())).collect();
    let root = scroll_view(true, false, stack(Axis::Horizontal, cells));
    let layout = layout(&root);
    let info = layout.scroll_info().unwrap();
    // The cross axis is proposed the viewport height, so nothing scrolls there.
    assert_eq!(info.content, (1000.0, SAFE_HEIGHT));
    assert_eq!(info.max_offset, (1000.0 - 393.0, 0.0));
    assert!(info.horizontal && !info.vertical);
    // Frames are those of the content at offset 0.
    let colors = find(&layout, "Color");
    assert_frame(colors[0].frame, (0.0, SAFE_TOP, 100.0, SAFE_HEIGHT));
    assert_frame(colors[3].frame, (300.0, SAFE_TOP, 100.0, SAFE_HEIGHT));
}

#[test]
fn both_axes_scroll_with_an_ideal_content() {
    let content = sized(Some(600.0), Some(900.0), color());
    let root = scroll_view(true, true, content);
    let layout = layout(&root);
    let info = layout.scroll_info().unwrap();
    assert_eq!(info.content, (600.0, 900.0));
    assert_eq!(info.max_offset, (600.0 - 393.0, 900.0 - SAFE_HEIGHT));
    assert_frame(
        find(&layout, "Color")[0].frame,
        (0.0, SAFE_TOP, 600.0, 900.0),
    );
}

#[test]
fn a_scroll_view_in_a_stack_gets_what_the_other_children_leave() {
    let header = sized(None, Some(100.0), color());
    let root = stack(Axis::Vertical, vec![header, column(20)]);
    let layout = layout(&root);
    let scroll = find(&layout, "ScrollView")[0];
    assert_frame(
        scroll.frame,
        (0.0, SAFE_TOP + 100.0, 393.0, SAFE_HEIGHT - 100.0),
    );
    assert_eq!(scroll.scroll_info().unwrap().viewport, scroll.frame);
}

#[test]
fn without_a_proposal_the_scroll_view_is_as_big_as_its_content() {
    // Inside `.fixedSize` the proposal is nil on both axes.
    let content = sized(Some(100.0), Some(200.0), color());
    let root = wrap(
        M::FixedSize {
            horizontal: true,
            vertical: true,
        },
        scroll_view(false, true, content),
    );
    let layout = layout(&root);
    let scroll = find(&layout, "ScrollView")[0];
    assert_frame(scroll.frame, (146.5, 338.5, 100.0, 200.0));
    assert_eq!(scroll.scroll_info().unwrap().max_offset, (0.0, 0.0));
}

#[test]
fn the_environment_decides_indicators_and_scroll_disabled() {
    let root = wrap(
        M::Environment(EnvValue::ScrollIndicators(false)),
        column(20),
    );
    let layout = layout(&root);
    // Environment modifiers add no layout node.
    assert_eq!(layout.kind, "ScrollView");
    assert!(!layout.scroll_info().unwrap().indicators);
    assert!(!ops_of(&layout)
        .iter()
        .any(|op| matches!(op, Op::FillRRect { .. })));
    let root = wrap(M::Environment(EnvValue::ScrollDisabled(true)), column(20));
    let layout = self::layout(&root);
    assert!(layout.scroll_info().unwrap().disabled);
    // The default environment shows the indicator.
    assert!(self::layout(&column(20)).scroll_info().unwrap().indicators);
}

// ---- paint, clip and hit tests -------------------------------------------

// ---- R17: lazy stacks and grids ------------------------------------------

fn rows(n: usize) -> Vec<Node> {
    (0..n).map(|_| sized(None, Some(10.0), color())).collect()
}

fn lazy_stack(axis: Axis, children: Vec<Node>) -> Node {
    node(NodeKind::LazyStack {
        axis,
        spacing: Some(0.0),
        alignment: Alignment::CENTER,
        children,
    })
}

#[test]
fn a_lazy_stack_lays_out_like_a_stack() {
    let lazy = layout(&lazy_stack(Axis::Vertical, rows(3)));
    let plain = layout(&stack(Axis::Vertical, rows(3)));
    assert_eq!(lazy.kind, "LazyVStack");
    assert_eq!(lazy.frame, plain.frame);
    let (a, b) = (find(&lazy, "Color"), find(&plain, "Color"));
    assert_eq!(a.len(), 3);
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.frame, b.frame);
    }
    assert_eq!(
        layout_kind(&lazy_stack(Axis::Horizontal, rows(1))),
        "LazyHStack"
    );
}

fn layout_kind(root: &Node) -> &'static str {
    layout(root).kind
}

#[test]
fn a_lazy_stack_is_cut_at_the_cap_with_a_visible_row_and_a_diagnostic() {
    let count = MAX_LAZY_CHILDREN + 5;
    let scene = scene_of(&lazy_stack(Axis::Vertical, rows(count)));
    let (layout, diags) = lay(&scene);
    let colors = find(&layout, "Color");
    assert_eq!(colors.len(), MAX_LAZY_CHILDREN);
    let placeholders = find(&layout, "Placeholder");
    assert_eq!(placeholders.len(), 1);
    // The row comes after the last kept child.
    assert!(placeholders[0].frame.y >= colors[MAX_LAZY_CHILDREN - 1].frame.y);
    assert!(matches!(
        placeholders[0].content,
        Content::Placeholder { .. }
    ));
    let found = lazy_diagnostics(diags);
    assert_eq!(found.len(), 1, "{found:?}");
    // Exactly at the cap nothing is cut.
    let scene = scene_of(&lazy_stack(Axis::Vertical, rows(MAX_LAZY_CHILDREN)));
    let (layout, diags) = lay(&scene);
    assert!(find(&layout, "Placeholder").is_empty());
    assert!(lazy_diagnostics(diags).is_empty());
}

/// The lazy-container warnings (a long list also overflows the screen).
fn lazy_diagnostics(diags: Diagnostics) -> Vec<crate::diag::Diagnostic> {
    diags
        .into_vec()
        .into_iter()
        .filter(|d| d.code == diag::LAZY_APPROXIMATED)
        .collect()
}

fn flexible(min: f32, max: f32) -> GridTrack {
    GridTrack {
        size: GridSize::Flexible { min, max },
        spacing: None,
        alignment: None,
    }
}

fn track(size: GridSize) -> GridTrack {
    GridTrack {
        size,
        spacing: None,
        alignment: None,
    }
}

fn grid(axis: Axis, tracks: Vec<GridTrack>, spacing: Option<f32>, children: Vec<Node>) -> Node {
    node(NodeKind::Grid {
        axis,
        tracks,
        spacing,
        alignment: Alignment::CENTER,
        children,
    })
}

fn lengths(tracks: &[GridTrack], available: Option<f32>) -> Vec<f32> {
    super::grid::plan_tracks(tracks, available)
        .iter()
        .map(|t| t.length)
        .collect()
}

#[test]
fn flexible_tracks_share_the_width_after_the_spacing() {
    let three = [flexible(10.0, f32::INFINITY); 3];
    // (393 - 2 * 8) / 3
    let widths = lengths(&three, Some(393.0));
    assert!(
        widths.iter().all(|w| (w - 125.667).abs() < 0.01),
        "{widths:?}"
    );
    // One with a maximum gives back what it cannot use.
    let capped = [
        flexible(10.0, 50.0),
        flexible(10.0, f32::INFINITY),
        flexible(10.0, f32::INFINITY),
    ];
    let widths = lengths(&capped, Some(393.0));
    assert_eq!(widths[0], 50.0);
    assert!(
        (widths[1] - 163.5).abs() < 0.01 && (widths[2] - 163.5).abs() < 0.01,
        "{widths:?}"
    );
    // A minimum above the share is kept (the grid overflows).
    let wide = [
        flexible(300.0, f32::INFINITY),
        flexible(300.0, f32::INFINITY),
    ];
    assert_eq!(lengths(&wide, Some(393.0)), vec![300.0, 300.0]);
    // Fixed tracks first, flexible ones take the rest: 393 - 100 - 8.
    let mixed = [track(GridSize::Fixed(100.0)), flexible(10.0, f32::INFINITY)];
    assert_eq!(lengths(&mixed, Some(393.0)), vec![100.0, 285.0]);
    // No proposal: every track takes its minimum.
    assert_eq!(lengths(&mixed, None), vec![100.0, 10.0]);
}

#[test]
fn adaptive_tracks_hold_as_many_columns_as_fit() {
    let adaptive = |min| {
        [track(GridSize::Adaptive {
            min,
            max: f32::INFINITY,
        })]
    };
    // floor((393 + 8) / (80 + 8)) = 4 columns of (393 - 3 * 8) / 4.
    let widths = lengths(&adaptive(80.0), Some(393.0));
    assert_eq!(widths.len(), 4);
    assert!(
        widths.iter().all(|w| (w - 92.25).abs() < 0.01),
        "{widths:?}"
    );
    // Too narrow for two: one column.
    assert_eq!(lengths(&adaptive(300.0), Some(393.0)), vec![393.0]);
    assert_eq!(lengths(&adaptive(500.0), Some(393.0)), vec![500.0]);
    // A maximum caps the columns, they do not stretch.
    let capped = [track(GridSize::Adaptive {
        min: 80.0,
        max: 90.0,
    })];
    assert_eq!(lengths(&capped, Some(393.0)), vec![90.0; 4]);
}

#[test]
fn a_vertical_grid_fills_rows_left_to_right() {
    let cell = |h: f32| sized(None, Some(h), color());
    let root = grid(
        Axis::Vertical,
        vec![flexible(10.0, f32::INFINITY); 2],
        Some(10.0),
        vec![cell(40.0), cell(60.0), cell(20.0)],
    );
    let layout = layout(&root);
    assert_eq!(layout.kind, "LazyVGrid");
    // Columns (393 - 8) / 2 = 192.5 wide; the first row is 60 tall, the next
    // starts after 10 pt of spacing.
    assert_frame(
        layout.frame,
        (0.0, 59.0 + (759.0 - 90.0) / 2.0, 393.0, 90.0),
    );
    let top = layout.frame.y;
    let colors = find(&layout, "Color");
    // A shorter cell is centered in its row.
    assert_frame(colors[0].frame, (0.0, top + 10.0, 192.5, 40.0));
    assert_frame(colors[1].frame, (200.5, top, 192.5, 60.0));
    assert_frame(colors[2].frame, (0.0, top + 70.0, 192.5, 20.0));
}

#[test]
fn grid_items_follow_the_track_alignment_and_a_horizontal_grid_fills_columns() {
    let leading = GridTrack {
        alignment: Some(Alignment { x: 0.0, y: 0.0 }),
        ..track(GridSize::Fixed(100.0))
    };
    let small = || sized(Some(30.0), Some(20.0), color());
    let root = grid(
        Axis::Vertical,
        vec![leading, leading],
        Some(0.0),
        vec![small(), small()],
    );
    let layout = layout(&root);
    let top = layout.frame.y;
    let colors = find(&layout, "Color");
    assert_frame(colors[0].frame, (layout.frame.x, top, 30.0, 20.0));
    // The tracks of a horizontal grid are rows; items fill a column at a time.
    let cell = |w: f32| sized(Some(w), None, color());
    let root = grid(
        Axis::Horizontal,
        vec![track(GridSize::Fixed(50.0)), track(GridSize::Fixed(70.0))],
        Some(5.0),
        vec![cell(30.0), cell(40.0), cell(20.0)],
    );
    let layout = self::layout(&root);
    assert_eq!(layout.kind, "LazyHGrid");
    // Two rows (50 and 70, 8 apart), columns 40 and 20 wide, 5 apart.
    assert_frame(
        layout.frame,
        (
            (393.0 - 65.0) / 2.0,
            59.0 + (759.0 - 128.0) / 2.0,
            65.0,
            128.0,
        ),
    );
    let (x, y) = (layout.frame.x, layout.frame.y);
    let colors = find(&layout, "Color");
    assert_frame(colors[0].frame, (x + 5.0, y, 30.0, 50.0));
    assert_frame(colors[1].frame, (x, y + 58.0, 40.0, 70.0));
    assert_frame(colors[2].frame, (x + 45.0, y, 20.0, 50.0));
}

#[test]
fn a_grid_is_cut_at_the_cap_too() {
    let count = MAX_LAZY_CHILDREN + 3;
    let root = grid(
        Axis::Vertical,
        vec![flexible(10.0, f32::INFINITY); 4],
        Some(0.0),
        rows(count),
    );
    let scene = scene_of(&root);
    let (layout, diags) = lay(&scene);
    assert_eq!(find(&layout, "Color").len(), MAX_LAZY_CHILDREN);
    assert_eq!(find(&layout, "Placeholder").len(), 1);
    let found = lazy_diagnostics(diags);
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_grid_without_tracks_says_so() {
    let scene = scene_of(&grid(Axis::Vertical, vec![], None, rows(2)));
    let (layout, diags) = lay(&scene);
    assert!(find(&layout, "Color").is_empty());
    assert_eq!(diags.into_vec().len(), 1);
}

#[test]
fn a_scrolling_grid_reports_its_content_size() {
    let cell = || sized(None, Some(100.0), color());
    let content = grid(
        Axis::Vertical,
        vec![track(GridSize::Adaptive {
            min: 80.0,
            max: f32::INFINITY,
        })],
        Some(8.0),
        (0..40).map(|_| cell()).collect(),
    );
    let layout = layout(&scroll_view(false, true, content));
    // 4 columns, 10 rows of 100 pt with 8 pt between them.
    assert_eq!(
        layout.scroll_info().unwrap().content,
        (393.0, 10.0 * 100.0 + 9.0 * 8.0)
    );
}
