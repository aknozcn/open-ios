//! Symbols and basic controls: sizes, environment, diagnostics and paint.

use crate::device::Device;
use crate::diag::{self, Diagnostics};
use crate::display::{paint_view, DisplayList, Op};
use crate::layout::{layout_root, LayoutNode};
use crate::scene::nested::{Modifier as M, Node, NodeKind};
use crate::scene::{symbol_mode, Alignment, Axis, Span};
use crate::style::{Color, EnvValue, Font};
use crate::text::TextSystem;

const SPAN: Span = Span { line: 1, col: 1 };

fn node(kind: NodeKind) -> Node {
    Node { kind, span: SPAN }
}

fn symbol(name: &str) -> Node {
    node(NodeKind::Symbol {
        name: name.into(),
        mode: symbol_mode::MONOCHROME,
        resizable: false,
    })
}

fn env(value: EnvValue, child: Node) -> Node {
    node(NodeKind::Modified {
        modifier: M::Environment(value),
        child: Box::new(child),
    })
}

fn laid_out(root: &Node) -> (LayoutNode, Vec<crate::Diagnostic>, DisplayList) {
    let device = Device::default().info();
    let mut text = TextSystem::new().unwrap();
    let mut diags = Diagnostics::new("t.swift");
    let scene = root.to_scene().unwrap();
    let layout = layout_root(&scene, &device, &mut text, &mut diags).unwrap();
    let list = paint_view(&layout, &device);
    (layout, diags.into_vec(), list)
}

fn size(root: &Node) -> (f32, f32) {
    let (layout, _, _) = laid_out(root);
    (layout.frame.w, layout.frame.h)
}

fn paths(list: &DisplayList) -> usize {
    list.ops
        .iter()
        .filter(|op| matches!(op, Op::FillPath { .. }))
        .count()
}

#[test]
fn a_symbol_is_a_square_that_follows_the_font_size() {
    let near = |(w, h): (f32, f32), side: f32| (w - side).abs() < 0.5 && (h - side).abs() < 0.5;
    assert!(near(size(&symbol("heart")), 20.4), "17 pt * 1.2");
    let big = env(EnvValue::Font(Font::new(40.0, 400)), symbol("heart"));
    assert!(near(size(&big), 48.0));
}

#[test]
fn a_known_symbol_is_drawn_with_the_foreground_color_and_a_fill_name_changes_the_shape() {
    let red = env(
        EnvValue::Foreground(Color::rgb(255, 0, 0).into()),
        symbol("heart"),
    );
    let (layout, diags, list) = laid_out(&red);
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(layout.kind, "Symbol");
    let [Op::FillPath { path, rgba }] = &list.ops[..] else {
        panic!("{:?}", list.ops);
    };
    assert_eq!(*rgba, [255, 0, 0, 255]);
    let (_, _, filled) = laid_out(&symbol("heart.fill"));
    let [Op::FillPath { path: solid, .. }] = &filled.ops[..] else {
        panic!("{:?}", filled.ops);
    };
    assert_ne!(path, solid, "heart and heart.fill are different icons");
    // The icon sits inside the frame.
    let b = path.bounds();
    assert!(b.left() >= layout.frame.x && b.right() <= layout.frame.x + layout.frame.w);
}

#[test]
fn semibold_and_heavier_symbols_use_the_bold_stand_in() {
    let (_, _, regular) = laid_out(&symbol("star"));
    let bold = env(EnvValue::FontWeight(Some(700)), symbol("star"));
    let (_, _, heavy) = laid_out(&bold);
    assert_ne!(regular.ops, heavy.ops);
}

#[test]
fn an_unknown_symbol_gets_a_placeholder_and_a_diagnostic() {
    let (layout, diags, list) = laid_out(&symbol("not.a.real.symbol"));
    assert_eq!(layout.kind, "Symbol");
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].code, diag::UNKNOWN_SYMBOL);
    assert!(diags[0].message.contains("not.a.real.symbol"));
    assert!(list
        .ops
        .iter()
        .any(|op| matches!(op, Op::DashedBorder { .. })));
    assert_eq!(paths(&list), 0);
}

#[test]
fn palette_and_multicolor_are_reported_as_approximations() {
    for mode in [symbol_mode::PALETTE, symbol_mode::MULTICOLOR] {
        let (_, diags, list) = laid_out(&node(NodeKind::Symbol {
            name: "heart".into(),
            mode,
            resizable: false,
        }));
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].code, diag::SYMBOL_MODE_APPROXIMATED);
        assert_eq!(paths(&list), 1, "still drawn");
    }
    let (_, diags, _) = laid_out(&node(NodeKind::Symbol {
        name: "heart".into(),
        mode: symbol_mode::HIERARCHICAL,
        resizable: false,
    }));
    assert!(diags.is_empty());
}

#[test]
fn a_resizable_symbol_takes_the_space_it_is_offered() {
    let resizable = node(NodeKind::Symbol {
        name: "heart".into(),
        mode: 0,
        resizable: true,
    });
    let framed = node(NodeKind::Modified {
        modifier: M::Frame {
            width: crate::scene::FrameDim::Fixed(60.0),
            height: crate::scene::FrameDim::Fixed(40.0),
            alignment: Alignment::CENTER,
        },
        child: Box::new(resizable),
    });
    let (layout, _, list) = laid_out(&framed);
    assert_eq!((layout.frame.w, layout.frame.h), (60.0, 40.0));
    // The icon is a square of the shorter side, centred.
    let [Op::FillPath { path, .. }] = &list.ops[..] else {
        panic!("{:?}", list.ops);
    };
    let b = path.bounds();
    assert!(b.height() <= 40.0 && b.width() <= 40.0);
}

#[test]
fn control_sizes_follow_ios() {
    assert_eq!(size(&node(NodeKind::Switch { on: true })), (51.0, 31.0));
    assert_eq!(size(&node(NodeKind::Stepper)), (94.0, 32.0));
    assert_eq!(
        size(&node(NodeKind::Progress { fraction: None })),
        (20.0, 20.0)
    );
    // A slider and a linear progress view take the width they are offered.
    assert_eq!(
        size(&node(NodeKind::Slider { fraction: 0.5 })),
        (393.0, 28.0)
    );
    assert_eq!(
        size(&node(NodeKind::Progress {
            fraction: Some(0.5)
        })),
        (393.0, 4.0)
    );
}

fn fills(list: &DisplayList) -> Vec<[u8; 4]> {
    list.ops
        .iter()
        .filter_map(|op| match op {
            Op::FillRRect { rgba, .. } => Some(*rgba),
            _ => None,
        })
        .collect()
}

#[test]
fn a_switch_is_green_unless_a_tint_was_set_and_its_knob_moves() {
    let (_, _, on) = laid_out(&node(NodeKind::Switch { on: true }));
    assert_eq!(fills(&on)[0], [0x34, 0xC7, 0x59, 255]);
    let tinted = env(
        EnvValue::Tint(Color::rgb(255, 0, 0).into()),
        node(NodeKind::Switch { on: true }),
    );
    assert_eq!(fills(&laid_out(&tinted).2)[0], [255, 0, 0, 255]);
    let (_, _, off) = laid_out(&node(NodeKind::Switch { on: false }));
    assert_eq!(fills(&off)[0], [120, 120, 128, 41]);
    let knob_x = |list: &DisplayList| match list.ops.last() {
        Some(Op::FillRRect { rect, .. }) => rect[0],
        other => panic!("{other:?}"),
    };
    assert!(knob_x(&on) > knob_x(&off) + 15.0);
}

#[test]
fn a_slider_fills_its_track_up_to_the_knob() {
    let tinted = |f: f32| {
        env(
            EnvValue::Tint(Color::rgb(255, 0, 0).into()),
            node(NodeKind::Slider { fraction: f }),
        )
    };
    let done = |f: f32| {
        let (_, _, list) = laid_out(&tinted(f));
        list.ops.iter().find_map(|op| match op {
            Op::FillRRect { rect, rgba, .. } if *rgba == [255, 0, 0, 255] => Some(rect[2]),
            _ => None,
        })
    };
    assert_eq!(done(0.0), Some(14.0), "only up to the middle of the knob");
    let (half, full) = (done(0.5).unwrap(), done(1.0).unwrap());
    assert!(half > 150.0 && half < 250.0, "{half}");
    assert!(
        (full - 379.0).abs() < 0.01,
        "the knob centre is 14 pt from the edge: {full}"
    );
}

#[test]
fn a_spinner_is_eight_petals_and_a_stepper_has_two_glyphs() {
    let (_, _, spinner) = laid_out(&node(NodeKind::Progress { fraction: None }));
    assert_eq!(paths(&spinner), 8);
    let (_, _, stepper) = laid_out(&node(NodeKind::Stepper));
    // The pill, the divider, minus, plus (two bars).
    assert_eq!(fills(&stepper).len(), 5);
}

#[test]
fn controls_survive_a_display_list_round_trip() {
    let row = node(NodeKind::Stack {
        axis: Axis::Horizontal,
        spacing: Some(4.0),
        alignment: Alignment::CENTER,
        children: vec![
            symbol("heart.fill"),
            node(NodeKind::Progress { fraction: None }),
            node(NodeKind::Stepper),
        ],
    });
    let (_, _, list) = laid_out(&row);
    assert!(paths(&list) > 1);
    let bytes = list.encode();
    assert_eq!(&bytes[4..8], &4u32.to_le_bytes(), "paths need version 4");
    assert_eq!(DisplayList::parse(&bytes).unwrap(), list);
    assert!(DisplayList::parse(&bytes[..bytes.len() - 2]).is_err());
}

#[test]
fn rasterizing_draws_ink() {
    let device = Device::default().info();
    let mut text = TextSystem::new().unwrap();
    let (_, _, list) = laid_out(&symbol("heart.fill"));
    let pixmap = crate::display::rasterize(&list, device.scale as f32, &mut text).unwrap();
    let ink = pixmap
        .pixels()
        .iter()
        .filter(|p| p.red() != 255 || p.green() != 255)
        .count();
    assert!(ink > 100, "{ink}");
}

#[test]
fn symbol_and_control_kinds_round_trip_with_their_wire_tags() {
    use crate::scene::{Kind, Op, SceneNode, Transaction};
    use crate::wire::{decode, encode};
    let kinds = [
        Kind::Symbol {
            name: "heart.fill".into(),
            mode: symbol_mode::HIERARCHICAL,
            resizable: true,
        },
        Kind::Switch { on: true },
        Kind::Slider { fraction: 0.25 },
        Kind::Progress {
            fraction: Some(0.5),
        },
        Kind::Progress { fraction: None },
        Kind::Stepper,
    ];
    let one = |kind: &Kind| Transaction {
        ops: vec![Op::Create(SceneNode {
            id: 1,
            kind: kind.clone(),
            children: vec![],
            span: SPAN,
            view_name: None,
        })],
    };
    for (kind, tag) in kinds.iter().zip([40u8, 41, 42, 43, 43, 44]) {
        let bytes = encode(&one(kind)).unwrap();
        assert_eq!(decode(&bytes).unwrap(), one(kind));
        // Header (12 bytes), op tag, id (8), then the kind tag.
        assert_eq!(bytes[12 + 1 + 8], tag, "{kind:?}");
    }
}
