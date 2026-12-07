//! `Image(systemName:)`, `Label`, `Toggle`, `Slider`, `ProgressView`, `Stepper`.

use super::*;
use openios_engine::scene::nested::Modifier;
use openios_engine::scene::symbol_mode;

fn eval_struct(members: &str, body: &str) -> (Node, Vec<(&'static str, String)>) {
    let source = format!("struct V: View {{\n{members}\nvar body: some View {{\n{body}\n}}\n}}\n");
    let tree = crate::parse::parse(&source).unwrap();
    let mut diags = Diagnostics::new("t.swift");
    let view = eval_file(&tree, &source, None, &mut diags);
    let found = diags
        .into_vec()
        .into_iter()
        .map(|d| (d.code, d.message))
        .collect();
    (view.unwrap().root, found)
}

fn eval(body: &str) -> (Node, Vec<(&'static str, String)>) {
    eval_struct("", body)
}

fn symbol(node: &Node) -> (&str, u8, bool) {
    match &node.kind {
        NodeKind::Symbol {
            name,
            mode,
            resizable,
        } => (name, *mode, *resizable),
        other => panic!("{other:?}"),
    }
}

fn children(node: &Node) -> &[Node] {
    match &node.kind {
        NodeKind::Stack { children, .. } => children,
        other => panic!("{other:?}"),
    }
}

fn label_of(node: &Node) -> &Node {
    match &node.kind {
        NodeKind::Button { label } => label,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_system_image_becomes_a_symbol() {
    let (node, diags) = eval("Image(systemName: \"heart.fill\")");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(
        symbol(&node),
        ("heart.fill", symbol_mode::MONOCHROME, false)
    );
    let (node, diags) =
        eval("Image(systemName: \"star\").symbolRenderingMode(.hierarchical).resizable()");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(symbol(&node), ("star", symbol_mode::HIERARCHICAL, true));
}

#[test]
fn other_images_and_forms_are_diagnosed_not_guessed() {
    for body in [
        "Image(\"logo\")",
        "Image(systemName: name)",
        "Image(systemName: \"a\", variableValue: 0.5)",
    ] {
        let (node, diags) = eval(body);
        assert!(
            matches!(node.kind, NodeKind::Placeholder { .. }),
            "{body}: {node:?}"
        );
        assert_eq!(diags.len(), 1, "{body}: {diags:?}");
    }
    // The rendering mode of something that is not a symbol is reported.
    let (_, diags) = eval("Text(\"a\").symbolRenderingMode(.palette)");
    assert_eq!(diags.len(), 1);
    assert_eq!(diags[0].0, "OI2003");
}

#[test]
fn a_label_is_its_icon_then_its_title() {
    let (node, diags) = eval("Label(\"Settings\", systemImage: \"gear\")");
    assert!(diags.is_empty(), "{diags:?}");
    let parts = children(&node);
    assert_eq!(symbol(&parts[0]).0, "gear");
    assert!(matches!(&parts[1].kind, NodeKind::Text { content } if content == "Settings"));
    let (node, diags) = eval("Label { Text(\"Home\") } icon: { Image(systemName: \"house\") }");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(symbol(&children(&node)[0]).0, "house");
}

#[test]
fn a_toggle_reads_its_state_and_a_constant() {
    let members = "@State private var wifi = true\n@State var night = false";
    let (node, diags) = eval_struct(members, "Toggle(\"Wi-Fi\", isOn: $wifi)");
    assert!(diags.is_empty(), "{diags:?}");
    let parts = children(&node);
    assert_eq!(parts.len(), 3, "title, spacer, switch");
    assert!(matches!(
        label_of(&parts[2]).kind,
        NodeKind::Switch { on: true }
    ));
    let (node, _) = eval_struct(members, "Toggle(isOn: $night) { Text(\"Night\") }");
    assert!(matches!(
        label_of(&children(&node)[2]).kind,
        NodeKind::Switch { on: false }
    ));
    let (node, diags) = eval("Toggle(\"x\", isOn: .constant(true))");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(
        label_of(&children(&node)[2]).kind,
        NodeKind::Switch { on: true }
    ));
}

#[test]
fn an_unreadable_binding_is_drawn_at_rest_with_a_warning() {
    let (node, diags) = eval("Toggle(\"x\", isOn: $model.flag)");
    assert!(matches!(
        label_of(&children(&node)[2]).kind,
        NodeKind::Switch { on: false }
    ));
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].0, "OI2003");
}

#[test]
fn a_slider_position_comes_from_the_state_and_the_range() {
    let members = "@State var volume = 0.25\n@State var level = 30.0";
    let (node, diags) = eval_struct(members, "Slider(value: $volume)");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(label_of(&node).kind, NodeKind::Slider { fraction } if fraction == 0.25));
    let (node, diags) = eval_struct(members, "Slider(value: $level, in: 0...120, step: 5)");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(label_of(&node).kind, NodeKind::Slider { fraction } if fraction == 0.25));
    let (_, diags) = eval("Slider(value: $volume, onEditingChanged: { _ in })");
    assert_eq!(diags.len(), 1, "{diags:?}");
}

#[test]
fn progress_views_are_linear_or_a_spinner() {
    let (node, diags) = eval("ProgressView()");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(node.kind, NodeKind::Progress { fraction: None }));
    let (node, _) = eval("ProgressView(value: 30, total: 120)");
    assert!(matches!(node.kind, NodeKind::Progress { fraction: Some(f) } if f == 0.25));
    let (node, _) = eval("ProgressView(value: 2.0)");
    assert!(matches!(node.kind, NodeKind::Progress { fraction: Some(f) } if f == 1.0));
    let (node, diags) = eval("ProgressView(\"Loading\")");
    assert!(diags.is_empty(), "{diags:?}");
    let parts = children(&node);
    assert!(matches!(
        parts[0].kind,
        NodeKind::Progress { fraction: None }
    ));
    assert!(matches!(parts[1].kind, NodeKind::Text { .. }));
    let (node, _) = eval("ProgressView(\"Sync\", value: 0.5)");
    assert!(matches!(children(&node)[0].kind, NodeKind::Text { .. }));
    let (_, diags) = eval("ProgressView(value: progress)");
    assert_eq!(diags.len(), 1, "{diags:?}");
}

#[test]
fn a_stepper_is_a_title_and_a_pill_with_two_tap_areas() {
    let (node, diags) = eval_struct(
        "@State var n = 1",
        "Stepper(\"Count\", value: $n, in: 0...10)",
    );
    assert!(diags.is_empty(), "{diags:?}");
    let parts = children(&node);
    assert_eq!(parts.len(), 3);
    let NodeKind::Modified { modifier, child } = &parts[2].kind else {
        panic!("{:?}", parts[2]);
    };
    assert!(matches!(child.kind, NodeKind::Stepper));
    let Modifier::Overlay(deco) = modifier else {
        panic!("{modifier:?}");
    };
    let areas = children(&deco.view);
    assert_eq!(areas.len(), 2);
    assert!(areas
        .iter()
        .all(|a| matches!(a.kind, NodeKind::Button { .. })));
}
