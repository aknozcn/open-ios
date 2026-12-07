use super::*;
use crate::scene::{
    Alignment, Axis, FrameDim, Insets, Kind, Modifier, Op, SceneNode, ShapeKind, Span, Transaction,
};
use crate::style::{Color, ColorValue, EnvValue, Font};

fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n")
}

#[test]
fn checked_in_generated_files_are_current() {
    let (rust, swift) = generate().unwrap();
    assert!(
        normalized(include_str!("generated.rs")) == rust,
        "src/wire/generated.rs is stale: run `cargo run -p openios-engine --example gen_scene_wire`"
    );
    let checked_in = include_str!("../../../../runtime/Sources/SwiftUI/Generated/SceneWire.swift");
    assert!(
        normalized(checked_in) == swift,
        "SceneWire.swift is stale: run `cargo run -p openios-engine --example gen_scene_wire`"
    );
}

#[test]
fn the_schema_rejects_mistakes() {
    use schema_gen::parse;
    assert!(parse("struct A rust=x::A { a: B }").is_err(), "no version");
    assert!(parse("version 1\nstruct A rust=x::A { a: B }").is_err());
    assert!(parse("version 1\nunion A rust=x::A {\n0 X\n0 Y\n}").is_err());
    assert!(parse("version 1\nstruct A { a: u8 }").is_err());
    assert!(parse("version 1\nwhat").is_err());
}

const SPAN: Span = Span { line: 3, col: 4 };
const CENTER: Alignment = Alignment { x: 0.5, y: 0.5 };

fn node(id: u64, kind: Kind, children: &[u64]) -> SceneNode {
    SceneNode {
        id,
        kind,
        children: children.to_vec(),
        span: SPAN,
        view_name: Some("V".into()),
    }
}

fn red() -> ColorValue {
    ColorValue::Fixed(Color {
        r: 255,
        g: 1,
        b: 2,
        a: 200,
    })
}

fn modifiers() -> Vec<Modifier> {
    let flex = FrameDim::Flexible {
        min: Some(1.0),
        ideal: None,
        max: Some(f32::INFINITY),
    };
    vec![
        Modifier::Padding(Insets {
            top: 1.0,
            leading: -2.0,
            bottom: 3.0,
            trailing: 4.0,
        }),
        Modifier::Frame {
            width: FrameDim::Fixed(10.0),
            height: flex,
            alignment: CENTER,
        },
        Modifier::Background {
            alignment: CENTER,
            bleeds: true,
        },
        Modifier::Overlay {
            alignment: Alignment { x: 0.0, y: 1.0 },
            bleeds: false,
        },
        Modifier::Clip(ShapeKind::RoundedRectangle { radius: 8.0 }),
        Modifier::Clip(ShapeKind::Rectangle),
        Modifier::Clip(ShapeKind::Circle),
        Modifier::Clip(ShapeKind::Capsule),
        Modifier::Opacity(0.5),
        Modifier::Offset { x: 3.0, y: -4.0 },
        Modifier::Environment(EnvValue::Foreground(red())),
        Modifier::Environment(EnvValue::Tint(ColorValue::Accent { opacity: 0.25 })),
        Modifier::Environment(EnvValue::Font(Font::new(20.0, 600))),
        Modifier::Environment(EnvValue::FontWeight(Some(700))),
        Modifier::Environment(EnvValue::FontWeight(None)),
        Modifier::Environment(EnvValue::TextAlignment(1.0)),
        Modifier::Environment(EnvValue::LineLimit(Some(2))),
        Modifier::Environment(EnvValue::LineLimit(None)),
    ]
}

fn kinds() -> Vec<Kind> {
    let mut kinds = vec![
        Kind::Text {
            content: "Merhaba \u{15f}".into(),
        },
        Kind::Text {
            content: String::new(),
        },
        Kind::Stack {
            axis: Axis::Vertical,
            spacing: Some(4.0),
            alignment: CENTER,
        },
        Kind::Stack {
            axis: Axis::Horizontal,
            spacing: None,
            alignment: CENTER,
        },
        Kind::ZStack { alignment: CENTER },
        Kind::Spacer { min_length: None },
        Kind::Spacer {
            min_length: Some(20.0),
        },
        Kind::Shape {
            shape: ShapeKind::Circle,
            fill: None,
        },
        Kind::Shape {
            shape: ShapeKind::RoundedRectangle { radius: 2.0 },
            fill: Some(red()),
        },
        Kind::Color(red()),
        Kind::Color(ColorValue::Accent { opacity: 1.0 }),
        Kind::Button,
        Kind::Divider,
        Kind::Placeholder {
            name: "Image".into(),
        },
    ];
    kinds.extend(modifiers().into_iter().map(Kind::Modified));
    kinds
}

#[test]
fn every_kind_and_modifier_round_trips() {
    let mut ops = Vec::new();
    for (i, kind) in kinds().into_iter().enumerate() {
        let id = i as u64 + 1;
        ops.push(Op::Create(node(id, kind.clone(), &[id + 100, id + 200])));
        ops.push(Op::SetProps {
            id,
            kind,
            span: SPAN,
            view_name: None,
        });
    }
    ops.push(Op::SetChildren {
        id: 1,
        children: vec![],
    });
    ops.push(Op::SetChildren {
        id: 1,
        children: vec![u64::MAX, 0, 7],
    });
    ops.push(Op::Remove(9));
    ops.push(Op::SetRoot(1));
    let original = Transaction { ops };
    let bytes = encode(&original).unwrap();
    assert_eq!(decode(&bytes).unwrap(), original);
    let empty = Transaction::default();
    assert_eq!(decode(&encode(&empty).unwrap()).unwrap(), empty);
}

fn header(ops: u32) -> Vec<u8> {
    let mut v = b"OISC".to_vec();
    v.extend(1u32.to_le_bytes());
    v.extend(ops.to_le_bytes());
    v
}

/// What Swift writes for each op, byte for byte.
#[test]
fn each_op_has_the_documented_byte_layout() {
    // Remove(7)
    let mut bytes = header(1);
    bytes.push(3);
    bytes.extend(7u64.to_le_bytes());
    let tx = decode(&bytes).unwrap();
    assert_eq!(tx.ops, [Op::Remove(7)]);
    assert_eq!(encode(&tx).unwrap(), bytes);

    // SetRoot(2)
    let mut bytes = header(1);
    bytes.push(4);
    bytes.extend(2u64.to_le_bytes());
    assert_eq!(decode(&bytes).unwrap().ops, [Op::SetRoot(2)]);

    // SetChildren { id 5, [6, 7] }
    let mut bytes = header(1);
    bytes.push(2);
    bytes.extend(5u64.to_le_bytes());
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(6u64.to_le_bytes());
    bytes.extend(7u64.to_le_bytes());
    let want = Op::SetChildren {
        id: 5,
        children: vec![6, 7],
    };
    assert_eq!(decode(&bytes).unwrap().ops, std::slice::from_ref(&want));
    assert_eq!(encode(&Transaction { ops: vec![want] }).unwrap(), bytes);

    // SetProps { id 1, Divider, span 3:4, view name "V" }
    let mut bytes = header(1);
    bytes.push(1);
    bytes.extend(1u64.to_le_bytes());
    bytes.push(7); // Kind::Divider
    bytes.extend(3u32.to_le_bytes());
    bytes.extend(4u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(1u32.to_le_bytes());
    bytes.push(b'V');
    let want = Op::SetProps {
        id: 1,
        kind: Kind::Divider,
        span: SPAN,
        view_name: Some("V".into()),
    };
    assert_eq!(decode(&bytes).unwrap().ops, std::slice::from_ref(&want));
    assert_eq!(encode(&Transaction { ops: vec![want] }).unwrap(), bytes);

    // Create { id 9, Text "Hi", no children, span 1:2, no view name }
    let mut bytes = header(1);
    bytes.push(0);
    bytes.extend(9u64.to_le_bytes());
    bytes.push(0); // Kind::Text
    bytes.extend(2u32.to_le_bytes());
    bytes.extend(b"Hi");
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(2u32.to_le_bytes());
    bytes.push(0);
    let want = Op::Create(SceneNode {
        id: 9,
        kind: Kind::Text {
            content: "Hi".into(),
        },
        children: vec![],
        span: Span { line: 1, col: 2 },
        view_name: None,
    });
    assert_eq!(decode(&bytes).unwrap().ops, std::slice::from_ref(&want));
    assert_eq!(encode(&Transaction { ops: vec![want] }).unwrap(), bytes);

    // A modifier: Padding(1, 2, 3, 4) wraps its child.
    let mut bytes = header(1);
    bytes.push(0);
    bytes.extend(1u64.to_le_bytes());
    bytes.push(8); // Kind::Modified
    bytes.push(0); // Modifier::Padding
    for v in [1.0f32, 2.0, 3.0, 4.0] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(2u64.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.push(0);
    let want = Op::Create(SceneNode {
        id: 1,
        kind: Kind::Modified(Modifier::Padding(Insets {
            top: 1.0,
            leading: 2.0,
            bottom: 3.0,
            trailing: 4.0,
        })),
        children: vec![2],
        span: Span { line: 1, col: 1 },
        view_name: None,
    });
    assert_eq!(decode(&bytes).unwrap().ops, [want]);
}

fn sample() -> Vec<u8> {
    let ops = kinds()
        .into_iter()
        .enumerate()
        .map(|(i, kind)| Op::Create(node(i as u64 + 1, kind, &[1, 2, 3])))
        .collect();
    encode(&Transaction { ops }).unwrap()
}

#[test]
fn bad_headers_and_tags_are_errors() {
    assert_eq!(decode(b""), Err(WireError::Truncated));
    assert_eq!(decode(b"nope0000"), Err(WireError::BadHeader));
    let mut bytes = header(0);
    bytes[4] = 9;
    assert_eq!(decode(&bytes), Err(WireError::BadVersion(9)));
    let mut bytes = header(1);
    bytes.push(77);
    assert_eq!(
        decode(&bytes),
        Err(WireError::UnknownTag { ty: "Op", tag: 77 })
    );
    let mut bytes = header(0);
    bytes.push(0);
    assert_eq!(decode(&bytes), Err(WireError::TrailingBytes(1)));
    // Bad UTF-8 in a name.
    let mut bytes = header(1);
    bytes.push(0);
    bytes.extend(1u64.to_le_bytes());
    bytes.push(9); // Placeholder
    bytes.extend(1u32.to_le_bytes());
    bytes.push(0xFF);
    bytes.extend([0; 13]);
    assert_eq!(decode(&bytes), Err(WireError::BadUtf8));
    // NaN where a length is expected.
    let mut bytes = header(1);
    bytes.push(0);
    bytes.extend(1u64.to_le_bytes());
    bytes.push(3); // Spacer
    bytes.push(1);
    bytes.extend(f32::NAN.to_le_bytes());
    bytes.extend([0; 13]);
    assert_eq!(decode(&bytes), Err(WireError::Nan));
    // A boolean that is neither 0 nor 1.
    let mut bytes = header(1);
    bytes.push(0);
    bytes.extend(1u64.to_le_bytes());
    bytes.push(8);
    bytes.push(2); // Background
    bytes.extend([0; 8]);
    bytes.push(5);
    assert_eq!(decode(&bytes), Err(WireError::BadBool));
}

#[test]
fn absurd_counts_are_rejected_without_allocating() {
    // Ten billion ops in a few bytes.
    let mut bytes = header(0);
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode(&bytes), Err(WireError::TooLarge));
    // A list that claims more items than there are bytes.
    let mut bytes = header(1);
    bytes.push(2); // SetChildren
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(1_000_000u32.to_le_bytes());
    bytes.extend([0; 16]);
    assert_eq!(decode(&bytes), Err(WireError::TooLarge));
    // A string longer than the data.
    let mut bytes = header(1);
    bytes.push(0);
    bytes.extend(1u64.to_le_bytes());
    bytes.push(0);
    bytes.extend(u32::MAX.to_le_bytes());
    assert_eq!(decode(&bytes), Err(WireError::TooLarge));
}

#[test]
fn every_prefix_of_a_valid_buffer_is_handled() {
    let bytes = sample();
    assert!(decode(&bytes).is_ok());
    for len in 0..bytes.len() {
        assert!(decode(&bytes[..len]).is_err(), "prefix {len}");
    }
}

#[test]
fn random_corruption_never_panics() {
    let bytes = sample();
    let mut seed = 0x9E37_79B9u32;
    for _ in 0..2000 {
        let mut copy = bytes.clone();
        for _ in 0..4 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (seed >> 8) as usize % copy.len();
            copy[at] = (seed >> 24) as u8;
        }
        // Ok or Err, but it returns.
        let _ = decode(&copy);
    }
}

#[test]
fn oversized_input_cannot_be_encoded() {
    let big = Op::Create(node(
        1,
        Kind::Text {
            content: "x".repeat(MAX_COUNT + 1),
        },
        &[],
    ));
    assert_eq!(
        encode(&Transaction { ops: vec![big] }),
        Err(WireError::TooLarge)
    );
}

#[test]
fn scroll_and_grid_kinds_round_trip_with_their_wire_tags() {
    use crate::scene::{GridSize, GridTrack};
    let tracks = vec![
        GridTrack {
            size: GridSize::Fixed(80.0),
            spacing: Some(4.0),
            alignment: Some(Alignment { x: 0.0, y: 1.0 }),
        },
        GridTrack {
            size: GridSize::Flexible {
                min: 10.0,
                max: f32::INFINITY,
            },
            spacing: None,
            alignment: None,
        },
        GridTrack {
            size: GridSize::Adaptive {
                min: 60.0,
                max: 120.0,
            },
            spacing: None,
            alignment: None,
        },
    ];
    let kinds = [
        Kind::Scroll {
            horizontal: false,
            vertical: true,
            indicators: true,
            key_hash: 0xDEAD_BEEF_0123_4567,
        },
        Kind::LazyStack {
            axis: Axis::Horizontal,
            spacing: Some(2.0),
            alignment: CENTER,
        },
        Kind::Grid {
            axis: Axis::Vertical,
            tracks,
            spacing: None,
            alignment: CENTER,
        },
        Kind::Grid {
            axis: Axis::Horizontal,
            tracks: vec![],
            spacing: Some(1.0),
            alignment: CENTER,
        },
        Kind::Modified(Modifier::Environment(EnvValue::ScrollIndicators(false))),
        Kind::Modified(Modifier::Environment(EnvValue::ScrollDisabled(true))),
    ];
    let ops: Vec<Op> = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| Op::Create(node(i as u64 + 1, kind.clone(), &[])))
        .collect();
    let original = Transaction { ops };
    assert_eq!(decode(&encode(&original).unwrap()).unwrap(), original);
    // The tags are part of the contract with the Swift runtime: Scroll is
    // kind 20, LazyStack 21 and Grid 22 (tags 11 to 19 are reserved for the
    // alignment-guide work).
    let one = |kind: Kind| {
        encode(&Transaction {
            ops: vec![Op::SetProps {
                id: 1,
                kind,
                span: SPAN,
                view_name: None,
            }],
        })
        .unwrap()
    };
    // Header (12 bytes), op tag, id (8), then the kind tag.
    let kind_tag = |kind: Kind| one(kind)[12 + 1 + 8];
    assert_eq!(kind_tag(kinds[0].clone()), 20);
    assert_eq!(kind_tag(kinds[1].clone()), 21);
    assert_eq!(kind_tag(kinds[2].clone()), 22);
}

#[test]
fn geometry_and_custom_layout_kinds_round_trip_with_tags_30_and_31() {
    let kinds = [
        Kind::GeometryReader,
        Kind::CustomLayout {
            name: "FlowLayout".into(),
            epoch: 0xFEED_0000_0000_0001,
        },
        Kind::CustomLayout {
            name: String::new(),
            epoch: 0,
        },
    ];
    let ops: Vec<Op> = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| Op::Create(node(i as u64 + 1, kind.clone(), &[])))
        .collect();
    let original = Transaction { ops };
    let bytes = encode(&original).unwrap();
    assert_eq!(decode(&bytes).unwrap(), original);
    // The wire version did not change: the new kinds only add tags.
    assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 1);
    let tag_of = |kind: Kind| {
        let one = encode(&Transaction {
            ops: vec![Op::SetProps {
                id: 1,
                kind,
                span: SPAN,
                view_name: None,
            }],
        })
        .unwrap();
        // Header (12 bytes), op tag, id (8), then the kind tag.
        one[12 + 1 + 8]
    };
    assert_eq!(tag_of(Kind::GeometryReader), 30);
    assert_eq!(tag_of(kinds[1].clone()), 31);
}

#[test]
fn chrome_kinds_round_trip_with_their_wire_tags() {
    use crate::scene::ModalStyle;
    let kinds = [
        Kind::NavPage {
            title: Some("Home".into()),
            large: true,
            leading: true,
            trailing: false,
        },
        Kind::NavBack { label: None },
        Kind::TabView { selected: 2 },
        Kind::TabItem {
            title: "Search".into(),
            icon: Some("magnifyingglass".into()),
            selected: true,
        },
        Kind::Modal {
            style: ModalStyle::ActionSheet,
            detent: 0.5,
            dismiss: true,
        },
        Kind::Dialog {
            action_sheet: false,
            title: true,
            message: true,
            cancel_last: false,
        },
    ];
    let ops: Vec<Op> = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| Op::Create(node(i as u64 + 1, kind.clone(), &[])))
        .collect();
    let original = Transaction { ops };
    assert_eq!(decode(&encode(&original).unwrap()).unwrap(), original);
    // Tags 50 to 55 are part of the contract with the Swift runtime.
    let kind_tag = |kind: Kind| {
        encode(&Transaction {
            ops: vec![Op::SetProps {
                id: 1,
                kind,
                span: SPAN,
                view_name: None,
            }],
        })
        .unwrap()[12 + 1 + 8]
    };
    for (i, kind) in kinds.iter().enumerate() {
        assert_eq!(kind_tag(kind.clone()), 50 + i as u8);
    }
}

#[test]
fn form_kinds_round_trip_with_tags_60_to_65() {
    let kinds = [
        Kind::ListSection {
            style: 1,
            header: true,
            footer: false,
            dark: true,
        },
        Kind::Segmented {
            selected: 2,
            dark: false,
        },
        Kind::MenuPopup {
            anchor: 77,
            dark: true,
        },
        Kind::TextInput {
            text: "h\u{e9}llo".into(),
            placeholder: "Name".into(),
            caret: 3,
            focused: true,
            secure: false,
            multiline: true,
            bordered: true,
        },
        Kind::Keyboard { dark: false },
        Kind::KeyCap {
            label: "q".into(),
            special: 0,
            active: true,
            dark: false,
        },
    ];
    let ops: Vec<Op> = kinds
        .iter()
        .enumerate()
        .map(|(i, kind)| Op::Create(node(i as u64 + 1, kind.clone(), &[])))
        .collect();
    let original = Transaction { ops };
    assert_eq!(decode(&encode(&original).unwrap()).unwrap(), original);
    // The wire version did not change: the tags are additive.
    assert_eq!(encode(&original).unwrap()[4..8], 1u32.to_le_bytes());
    let kind_tag = |kind: Kind| {
        encode(&Transaction {
            ops: vec![Op::SetProps {
                id: 1,
                kind,
                span: SPAN,
                view_name: None,
            }],
        })
        .unwrap()[12 + 1 + 8]
    };
    for (i, kind) in kinds.iter().enumerate() {
        assert_eq!(kind_tag(kind.clone()), 60 + i as u8);
    }
}

#[test]
fn animation_ops_and_modifiers_round_trip_with_tags_in_the_80s() {
    use crate::scene::{AnimSpec, Curve, TransitionEffect};
    let curves = [
        Curve::None,
        Curve::Linear { duration: 0.25 },
        Curve::EaseIn { duration: 1.0 },
        Curve::EaseOut { duration: 2.0 },
        Curve::EaseInOut { duration: 0.5 },
        Curve::Spring {
            response: 0.5,
            damping: 0.8,
        },
        Curve::InterpolatingSpring {
            mass: 1.0,
            stiffness: 170.0,
            damping: 15.0,
        },
    ];
    let mut ops: Vec<Op> = curves
        .iter()
        .enumerate()
        .map(|(i, curve)| Op::Animate {
            id: i as u64 + 1,
            spec: AnimSpec {
                curve: *curve,
                delay: 0.1,
                repeat_count: 3,
                forever: i % 2 == 0,
                autoreverses: i % 3 == 0,
                speed: 2.0,
            },
        })
        .collect();
    let modifiers = [
        Modifier::ScaleEffect {
            x: 0.5,
            y: 2.0,
            anchor: CENTER,
        },
        Modifier::RotationEffect {
            degrees: -45.0,
            anchor: Alignment { x: 0.0, y: 1.0 },
        },
        Modifier::Transition {
            insertion: TransitionEffect::FADE,
            removal: TransitionEffect {
                opacity: false,
                edge: 4,
                scale: 0.5,
                offset_x: 3.0,
                offset_y: -4.0,
            },
        },
    ];
    for modifier in &modifiers {
        ops.push(Op::SetProps {
            id: 1,
            kind: Kind::Modified(modifier.clone()),
            span: SPAN,
            view_name: None,
        });
    }
    let original = Transaction { ops };
    let bytes = encode(&original).unwrap();
    assert_eq!(decode(&bytes).unwrap(), original);
    // The wire version did not change: the tags are additive.
    assert_eq!(bytes[4..8], 1u32.to_le_bytes());
    // Animate is operation tag 80.
    assert_eq!(bytes[12], 80);
    // Each modifier has the tag 80, 81 or 82 (header, op tag, id, kind tag, modifier tag).
    let modifier_tag = |modifier: Modifier| {
        encode(&Transaction {
            ops: vec![Op::SetProps {
                id: 1,
                kind: Kind::Modified(modifier),
                span: SPAN,
                view_name: None,
            }],
        })
        .unwrap()[12 + 1 + 8 + 1]
    };
    for (i, modifier) in modifiers.iter().enumerate() {
        assert_eq!(modifier_tag(modifier.clone()), 80 + i as u8);
    }
}
