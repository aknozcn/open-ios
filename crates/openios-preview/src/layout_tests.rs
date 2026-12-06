//! Memo test cases (docs/design/layout-algorithm.md) with exact frames.

use openios_engine::diag::{Diagnostic, Diagnostics};
use openios_engine::layout::{layout_root, Content, Layout, LayoutNode, Proposal, Rect};
use openios_engine::scene::nested::Node;
use openios_engine::style::{Color, Env};
use openios_engine::text::TextSystem;
use openios_engine::Device;

type Frame = (f32, f32, f32, f32);

fn evaluate(body: &str, diags: &mut Diagnostics) -> Node {
    let source = format!("struct V: View {{\nvar body: some View {{\n{body}\n}}\n}}\n");
    let tree = crate::parse::parse(&source).unwrap();
    crate::eval::eval_file(&tree, &source, None, diags)
        .unwrap()
        .root
}

fn layout_on(body: &str, device: Device) -> (LayoutNode, Vec<Diagnostic>) {
    let mut text = TextSystem::new().unwrap();
    let mut diags = Diagnostics::new("t.swift");
    let scene = evaluate(body, &mut diags).to_scene().unwrap();
    let result = layout_root(&scene, &device.info(), &mut text, &mut diags).unwrap();
    (result, diags.into_vec())
}

fn layout(body: &str) -> LayoutNode {
    let (node, diags) = layout_on(body, Device::Iphone16);
    assert!(diags.is_empty(), "{body}: {diags:?}");
    node
}

/// Size of `body` for a proposal, outside any stack.
fn measure(body: &str, w: Option<f32>, h: Option<f32>) -> (f32, f32) {
    let mut text = TextSystem::new().unwrap();
    let mut diags = Diagnostics::new("t.swift");
    let scene = evaluate(body, &mut diags).to_scene().unwrap();
    let root = scene.root().unwrap();
    let mut layout = Layout::new(&scene, &Device::Iphone16.info(), &mut text, &mut diags);
    let size = layout
        .size_that_fits(root, Proposal { w, h }, &Env::default())
        .unwrap();
    (size.w, size.h)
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

#[track_caller]
fn assert_rect(rect: Rect, (x, y, w, h): Frame) {
    let close = |a: f32, b: f32| (a - b).abs() < 0.001;
    assert!(
        close(rect.x, x) && close(rect.y, y) && close(rect.w, w) && close(rect.h, h),
        "{rect:?} != ({x}, {y}, {w}, {h})"
    );
}

#[track_caller]
fn assert_frames(root: &LayoutNode, kind: &str, expected: &[Frame]) {
    let found = find(root, kind);
    assert_eq!(found.len(), expected.len(), "{kind}: {found:#?}");
    for (node, &frame) in found.iter().zip(expected) {
        assert_rect(node.frame, frame);
    }
}

fn paint(node: &LayoutNode) -> Rect {
    let Content::Fill { paint, .. } = node.content else {
        panic!("expected a color");
    };
    paint
}

const SAFE: Frame = (0.0, 59.0, 393.0, 759.0);

#[test]
fn t01_color_fills_the_safe_area() {
    let root = layout("Color.red");
    assert_frames(&root, "Color", &[SAFE]);
    assert_rect(paint(&root), SAFE);
}

#[test]
fn t02_fixed_frame() {
    let root = layout("Color.red.frame(width: 193, height: 159)");
    let frame = (100.0, 359.0, 193.0, 159.0);
    assert_frames(&root, "Frame", &[frame]);
    assert_frames(&root, "Color", &[frame]);
}

#[test]
fn t03_circle_is_square() {
    assert_frames(&layout("Circle()"), "Circle", &[(0.0, 242.0, 393.0, 393.0)]);
}

#[test]
fn t04_default_padding() {
    let root = layout("Color.red.padding()");
    assert_frames(&root, "Padding", &[SAFE]);
    assert_frames(&root, "Color", &[(16.0, 75.0, 361.0, 727.0)]);
}

#[test]
fn t05_edge_padding() {
    let root = layout("Color.red.frame(width: 93, height: 59).padding(.top, 100)");
    assert_frames(&root, "Padding", &[(150.0, 359.0, 93.0, 159.0)]);
    assert_frames(&root, "Frame", &[(150.0, 459.0, 93.0, 59.0)]);
}

#[test]
fn t06_vstack_shares_its_height() {
    let root =
        layout("VStack { Color.red; Color.green; Color.blue }.frame(width: 193, height: 157)");
    assert_frames(&root, "VStack", &[(100.0, 360.0, 193.0, 157.0)]);
    assert_frames(
        &root,
        "Color",
        &[
            (100.0, 360.0, 193.0, 47.0),
            (100.0, 415.0, 193.0, 47.0),
            (100.0, 470.0, 193.0, 47.0),
        ],
    );
}

#[test]
fn t07_fixed_then_greedy() {
    let root = layout("HStack { Color.red.frame(width: 93); Color.blue }");
    assert_frames(
        &root,
        "Color",
        &[(0.0, 59.0, 93.0, 759.0), (101.0, 59.0, 292.0, 759.0)],
    );
}

#[test]
fn t08_least_flexible_first() {
    let root = layout("HStack(spacing: 0) { Color.blue; Color.red.frame(width: 93) }");
    assert_frames(
        &root,
        "Color",
        &[(0.0, 59.0, 300.0, 759.0), (300.0, 59.0, 93.0, 759.0)],
    );
}

#[test]
fn t09_two_circles() {
    let root = layout("HStack(spacing: 11) { Circle(); Circle() }");
    assert_frames(&root, "HStack", &[(0.0, 343.0, 393.0, 191.0)]);
    assert_frames(
        &root,
        "Circle",
        &[(0.0, 343.0, 191.0, 191.0), (202.0, 343.0, 191.0, 191.0)],
    );
}

#[test]
fn t10_trailing_spacer() {
    let root = layout(
        "VStack(alignment: .leading) { Color.red.frame(width: 193, height: 100); Spacer() }",
    );
    assert_frames(&root, "VStack", &[(100.0, 59.0, 193.0, 759.0)]);
    assert_frames(&root, "Color", &[(100.0, 59.0, 193.0, 100.0)]);
    assert_frames(&root, "Spacer", &[(100.0, 159.0, 0.0, 659.0)]);
}

#[test]
fn t11_spacers_split_the_rest() {
    let root = layout(
        "VStack(alignment: .leading) { Spacer(); Color.red.frame(width: 193, height: 159); \
         Spacer() }",
    );
    assert_frames(
        &root,
        "Spacer",
        &[(100.0, 59.0, 0.0, 300.0), (100.0, 518.0, 0.0, 300.0)],
    );
    assert_frames(&root, "Color", &[(100.0, 359.0, 193.0, 159.0)]);
}

#[test]
fn t12_spacer_yields_to_a_greedy_view() {
    let root = layout("VStack(alignment: .leading) { Color.red; Spacer() }");
    assert_frames(&root, "Color", &[(0.0, 59.0, 393.0, 751.0)]);
    assert_frames(&root, "Spacer", &[(0.0, 810.0, 0.0, 8.0)]);
}

#[test]
fn t13_larger_minimum_goes_first() {
    let root = layout("HStack(spacing: 0) { Color.red; Color.blue.frame(minWidth: 293) }");
    assert_frames(
        &root,
        "Color",
        &[(0.0, 59.0, 100.0, 759.0), (100.0, 59.0, 293.0, 759.0)],
    );
}

#[test]
fn t14_infinite_frame_aligns_its_child() {
    let root = layout(
        "Color.red.frame(width: 93, height: 59)\
         .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)",
    );
    assert_frames(&root, "Frame", &[SAFE, (300.0, 759.0, 93.0, 59.0)]);
}

#[test]
fn t15_minimum_overflows_symmetrically() {
    let (root, diags) = layout_on(
        "Color.red.frame(minWidth: 493, maxHeight: 159)",
        Device::Iphone16,
    );
    let frame = (-50.0, 359.0, 493.0, 159.0);
    assert_frames(&root, "Frame", &[frame]);
    assert_frames(&root, "Color", &[frame]);
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].code, "OI3002");
}

#[test]
fn t16_edges_snap_to_pixels() {
    let root = layout("HStack(spacing: 0) { Color.red; Color.blue }");
    let edge = 590.0 / 3.0;
    assert_frames(
        &root,
        "Color",
        &[(0.0, 59.0, edge, 759.0), (edge, 59.0, 393.0 - edge, 759.0)],
    );
}

#[test]
fn t17_zstack_alignment() {
    let root = layout(
        "ZStack(alignment: .bottomTrailing) { Color.red.frame(width: 193, height: 159); \
         Color.blue.frame(width: 50, height: 50) }",
    );
    assert_frames(&root, "ZStack", &[(100.0, 359.0, 193.0, 159.0)]);
    assert_rect(find(&root, "Color")[1].frame, (243.0, 468.0, 50.0, 50.0));
}

#[test]
fn t18_overlay_alignment() {
    let root = layout(
        "Color.red.frame(width: 193, height: 159)\
         .overlay(Color.blue.frame(width: 50, height: 50), alignment: .topTrailing)",
    );
    assert_frames(&root, "Overlay", &[(100.0, 359.0, 193.0, 159.0)]);
    assert_rect(find(&root, "Color")[1].frame, (243.0, 359.0, 50.0, 50.0));
}

#[test]
fn t19_larger_background_does_not_change_the_size() {
    let root = layout(
        "Color.clear.frame(width: 93, height: 59)\
         .background(Color.blue.frame(width: 193, height: 159))",
    );
    assert_frames(&root, "Background", &[(150.0, 409.0, 93.0, 59.0)]);
    // The background comes first.
    let secondary = &root.children[0];
    assert_rect(secondary.frame, (100.0, 359.0, 193.0, 159.0));
    assert_rect(root.children[1].frame, (150.0, 409.0, 93.0, 59.0));
    assert_rect(paint(&secondary.children[0]), (100.0, 359.0, 193.0, 159.0));
}

#[test]
fn t20_background_color_bleeds_into_the_safe_area() {
    let root = layout(
        "Text(\"Hi\").frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)\
         .background(Color.blue)",
    );
    assert_frames(&root, "Frame", &[SAFE]);
    let text = find(&root, "Text")[0].frame;
    assert_eq!((text.x, text.y), (0.0, 59.0));
    let color = find(&root, "Color")[0];
    assert_rect(color.frame, SAFE);
    assert_rect(paint(color), (0.0, 0.0, 393.0, 852.0));
}

#[test]
fn bleed_needs_a_touching_edge_and_no_alignment() {
    let root = layout("Color.clear.background(.blue, alignment: .center)");
    assert_rect(paint(&root.children[0]), SAFE);
    let root = layout("VStack(spacing: 0) { Color.red.background(.blue); Color.green }");
    let background = &find(&root, "Background")[0].children[0];
    assert_rect(paint(background), (0.0, 0.0, 393.0, 438.667));
}

#[test]
fn unit_level_sizes() {
    assert_eq!(measure("Rectangle()", None, None), (10.0, 10.0));
    assert_eq!(measure("Rectangle()", None, Some(50.0)), (10.0, 50.0));
    assert_eq!(measure("Circle()", Some(100.0), None), (10.0, 10.0));
    assert_eq!(
        measure("Circle()", Some(f32::INFINITY), Some(759.0)),
        (759.0, 759.0)
    );
    let stack = "VStack { Color.red; Spacer(); Color.blue }";
    assert_eq!(measure(stack, Some(393.0), None), (393.0, 28.0));
    let unbounded = "Color.red.frame(maxWidth: .infinity)";
    assert_eq!(measure(unbounded, None, None), (10.0, 10.0));
    let bounded = "Color.red.frame(minWidth: 50, maxWidth: 150)";
    for (proposed, width) in [(Some(300.0), 150.0), (Some(20.0), 50.0), (None, 50.0)] {
        assert_eq!(measure(bounded, proposed, None).0, width, "{proposed:?}");
    }
}

#[test]
fn ideal_applies_to_an_unspecified_proposal() {
    let ideal = "Color.red.frame(idealWidth: 40, maxWidth: 30)";
    assert_eq!(measure(ideal, None, None).0, 30.0);
    assert_eq!(measure(ideal, Some(20.0), None).0, 20.0);
}

#[test]
fn spacers_follow_the_stack_axis() {
    assert_eq!(measure("Spacer()", None, Some(40.0)), (8.0, 40.0));
    assert_eq!(
        measure("HStack { Spacer(minLength: 20) }", None, None),
        (20.0, 0.0)
    );
    // A ZStack resets the axis.
    assert_eq!(
        measure("VStack { ZStack { Spacer() } }", Some(50.0), None),
        (50.0, 8.0)
    );
    // A framed spacer keeps spacer spacing.
    let framed = "VStack { Color.red; Spacer().frame(width: 3); Color.blue }";
    assert_eq!(measure(framed, None, None), (10.0, 28.0));
    // Explicit spacing also applies next to spacers.
    let spaced = "VStack(spacing: 5) { Color.red; Spacer() }";
    assert_eq!(measure(spaced, None, None), (10.0, 23.0));
    assert_eq!(measure("VStack { }", Some(50.0), Some(50.0)), (0.0, 0.0));
}

#[test]
fn text_beside_a_spacer_gets_the_rest_of_the_width() {
    let long = "Merhaba ".repeat(12);
    let root = layout(&format!("HStack {{ Text(\"{long}\"); Spacer() }}"));
    let text = find(&root, "Text")[0].frame;
    assert!(text.w > 300.0 && text.w <= 385.0, "{text:?}");
    assert!(find(&root, "Spacer")[0].frame.w >= 8.0 - 0.001);
}

#[test]
fn padding_may_be_negative_and_never_proposes_below_zero() {
    let square = (Some(20.0), Some(20.0));
    assert_eq!(
        measure("Color.red.padding(-4)", square.0, square.1),
        (20.0, 20.0)
    );
    assert_eq!(
        measure("Color.red.padding(30)", square.0, square.1),
        (60.0, 60.0)
    );
}

#[test]
fn foreground_color_is_inherited_and_adds_no_node() {
    let root = layout("VStack { Circle(); Rectangle().fill(.blue) }.foregroundStyle(.red)");
    assert_eq!(root.kind, "VStack");
    let colors: Vec<_> = root
        .children
        .iter()
        .map(|child| match child.content {
            Content::Shape { color, .. } => Some(color),
            _ => None,
        })
        .collect();
    assert_eq!(colors, [Color::named("red"), Color::named("blue")]);
}

#[test]
fn deeply_nested_stacks_stay_fast() {
    let body = format!(
        "{}Color.red{}",
        "VStack { Color.blue; ".repeat(14),
        " }".repeat(14)
    );
    assert_eq!(find(&layout(&body), "VStack").len(), 14);
}

#[test]
fn root_is_centered_in_the_safe_area() {
    for (device, mid_x, mid_y, half_pixel) in [
        (Device::Iphone16, 196.5, 59.0 + 759.0 / 2.0, 0.5 / 3.0),
        (Device::IphoneSe, 187.5, 20.0 + 647.0 / 2.0, 0.5 / 2.0),
    ] {
        let (node, diags) = layout_on("Text(\"Merhaba\")", device);
        assert!(diags.is_empty());
        assert_eq!((node.kind, node.line), ("Text", 3));
        assert!((node.frame.x + node.frame.w / 2.0 - mid_x).abs() <= half_pixel + 0.001);
        assert!((node.frame.y + node.frame.h / 2.0 - mid_y).abs() <= half_pixel + 0.001);
    }
}

#[test]
fn long_text_wraps_within_the_safe_width() {
    let one = layout("Text(\"Merhaba\")");
    let many = layout(&format!("Text(\"{}\")", "Merhaba ".repeat(12)));
    assert!(many.frame.w <= 393.0);
    assert!(many.frame.h > one.frame.h * 1.5);
    let Content::Text { block, .. } = &many.content else {
        panic!("expected text");
    };
    assert!(many.frame.h >= block.height - 0.01 && many.frame.h < block.height + 0.34);
}

#[test]
fn text_without_a_width_proposal_stays_on_one_line() {
    let (w, h) = measure(&format!("Text(\"{}\")", "Merhaba ".repeat(30)), None, None);
    assert!(w > 393.0);
    assert!(h < 21.0);
    // Whole pixels at @3x.
    assert!((w * 3.0 - (w * 3.0).round()).abs() < 0.001);
}

#[test]
fn placeholder_pads_its_label() {
    let (placed, _) = layout_on("Image(\"a\")", Device::Iphone16);
    let Content::Placeholder { label } = &placed.content else {
        panic!("expected placeholder");
    };
    assert!((placed.frame.w - label.width - 16.0).abs() < 0.34);
    assert!((placed.frame.h - label.height - 16.0).abs() < 0.34);
    assert_eq!(label.line_count(), 1);
}

#[test]
fn overflow_and_missing_glyphs_are_diagnosed() {
    // P6a: a single tall Text is now truncated to the proposed height (old input:
    // one Text of 60 lines); sixty Texts in a stack still overflow.
    let tall = format!("VStack(spacing: 0) {{\n{}}}", "Text(\"a\")\n".repeat(60));
    let (_, diags) = layout_on(&tall, Device::IphoneSe);
    assert_eq!(diags[0].code, "OI3002");
    let (_, diags) = layout_on("Text(\"\u{6f22}\")", Device::Iphone16);
    assert_eq!(diags[0].code, "OI3001");
}

#[test]
fn dividers_follow_the_stack_axis() {
    let line = 1.0 / 3.0;
    let root = layout("VStack { Color.red.frame(width: 93, height: 59); Divider() }");
    let divider = find(&root, "Divider")[0].frame;
    assert!((divider.w - 393.0).abs() < 0.001 && (divider.h - line).abs() < 0.001);
    let root = layout("HStack { Color.red; Divider() }.frame(height: 59)");
    let divider = find(&root, "Divider")[0].frame;
    assert!((divider.w - line).abs() < 0.001 && (divider.h - 59.0).abs() < 0.001);
    // Outside a stack it is horizontal.
    let (w, h) = measure("Divider()", Some(100.0), Some(100.0));
    assert!(w == 100.0 && (h - line).abs() < 0.001);
}

#[test]
fn a_button_is_the_size_of_its_label() {
    let root = layout("Button(\"Go\") { }");
    assert_eq!(root.kind, "Button");
    let text = &root.children[0];
    assert_eq!(text.kind, "Text");
    assert_eq!(text.frame, root.frame);
    assert_eq!(text.frame, layout("Text(\"Go\")").frame);
}

#[test]
fn fonts_change_text_metrics() {
    // Inter line height is (1984 + 494) / 2048 em, rounded up to a pixel.
    let (_, h) = measure("Text(\"a\").font(.largeTitle)", None, None);
    assert!((h - 124.0 / 3.0).abs() < 0.001, "{h}");
    let regular = measure("Text(\"Merhaba\")", None, None);
    let bold = measure("Text(\"Merhaba\").bold()", None, None);
    assert!(bold.0 > regular.0);
    let inherited = measure("VStack { Text(\"Merhaba\") }.bold()", None, None);
    assert_eq!(inherited, bold);
}

#[test]
fn effects_do_not_change_the_layout() {
    let root = layout(
        "VStack(spacing: 0) { Color.red.frame(width: 93, height: 59).offset(x: 10, y: 20)\n\
         Color.blue.frame(width: 93, height: 60).cornerRadius(5).opacity(0.5) }",
    );
    assert_frames(&root, "VStack", &[(150.0, 379.0, 93.0, 119.0)]);
    assert_frames(&root, "Offset", &[(150.0, 379.0, 93.0, 59.0)]);
    assert_frames(
        &root,
        "Color",
        &[(160.0, 399.0, 93.0, 59.0), (150.0, 438.0, 93.0, 60.0)],
    );
    assert_frames(&root, "Opacity", &[(150.0, 438.0, 93.0, 60.0)]);
    assert_frames(&root, "ClipShape", &[(150.0, 438.0, 93.0, 60.0)]);
}

#[test]
fn a_modified_spacer_still_yields() {
    let root = layout("VStack { Color.red; Spacer().opacity(0.5) }");
    assert_frames(&root, "Color", &[(0.0, 59.0, 393.0, 751.0)]);
}

#[test]
fn line_limit_bounds_the_height() {
    let long = "Text(\"one two three four five six seven eight nine ten\")";
    let one = measure(long, None, None).1;
    let (_, h) = measure(&format!("{long}.lineLimit(2)"), Some(60.0), None);
    assert!((h - 2.0 * one).abs() < 0.5, "{h}");
    assert!(measure(long, Some(60.0), None).1 > h);
}
