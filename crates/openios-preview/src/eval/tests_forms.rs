//! `List`, `Form`, `Section`, `Picker` and the text fields (P7d).

use super::*;
use openios_engine::scene::{list_style, Kind};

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

/// The sections of a list: the scroll view's content, one stack of them.
fn sections(list: &Node) -> Vec<&Node> {
    let NodeKind::Modified { child, .. } = &list.kind else {
        panic!("{list:?}");
    };
    let NodeKind::ScrollView { content, .. } = &child.kind else {
        panic!("{child:?}");
    };
    let NodeKind::Modified { child, .. } = &content.kind else {
        panic!("{content:?}");
    };
    let NodeKind::Stack { children, .. } = &child.kind else {
        panic!("{child:?}");
    };
    children.iter().collect()
}

fn section_kind(node: &Node) -> (u8, bool, bool, usize) {
    match &node.kind {
        NodeKind::Chrome {
            kind:
                Kind::ListSection {
                    style,
                    header,
                    footer,
                    ..
                },
            children,
        } => (*style, *header, *footer, children.len()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_list_groups_loose_rows_and_keeps_sections() {
    let (node, diags) = eval_struct(
        "",
        "List {\n Text(\"a\")\n Section(\"Group\") { Text(\"b\")\n Text(\"c\") }\n Text(\"d\")\n}",
    );
    assert!(diags.is_empty(), "{diags:?}");
    let all = sections(&node);
    // Loose rows, the section (header + two rows), loose rows.
    let kinds: Vec<_> = all.iter().map(|s| section_kind(s)).collect();
    assert_eq!(
        kinds,
        [
            (list_style::INSET_GROUPED, false, false, 1),
            (list_style::INSET_GROUPED, true, false, 3),
            (list_style::INSET_GROUPED, false, false, 1),
        ]
    );
}

#[test]
fn a_plain_list_style_is_read_from_the_modifier() {
    let (node, diags) = eval_struct("", "List { Text(\"a\") }.listStyle(.plain)");
    assert!(diags.is_empty(), "{diags:?}");
    // The modifier chain wraps the list; the list itself is inside.
    let NodeKind::Modified { .. } = &node.kind else {
        panic!("{node:?}");
    };
    assert_eq!(section_kind(sections(&node)[0]).0, list_style::PLAIN);
}

#[test]
fn a_section_reads_header_and_footer_in_every_form() {
    for body in [
        "Form { Section { Text(\"a\") } header: { Text(\"H\") } footer: { Text(\"F\") } }",
        "Form { Section(header: Text(\"H\"), footer: Text(\"F\")) { Text(\"a\") } }",
    ] {
        let (node, diags) = eval_struct("", body);
        assert!(diags.is_empty(), "{body}: {diags:?}");
        assert_eq!(
            section_kind(sections(&node)[0]),
            (1, true, true, 3),
            "{body}"
        );
    }
}

fn input(node: &Node) -> (&str, &str, u32, bool, bool, bool) {
    // The field is the label of a button.
    let NodeKind::Button { label } = &node.kind else {
        panic!("{node:?}");
    };
    // ... with the primary color set on it.
    let NodeKind::Modified { child, .. } = &label.kind else {
        panic!("{label:?}");
    };
    match &child.kind {
        NodeKind::Chrome {
            kind:
                Kind::TextInput {
                    text,
                    placeholder,
                    caret,
                    secure,
                    multiline,
                    bordered,
                    focused: false,
                },
            ..
        } => (text, placeholder, *caret, *secure, *multiline, *bordered),
        other => panic!("{other:?}"),
    }
}

#[test]
fn text_fields_show_the_text_of_their_state() {
    let (node, diags) = eval_struct(
        "@State private var name = \"Ada\"",
        "TextField(\"Name\", text: $name)",
    );
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(input(&node), ("Ada", "Name", 3, false, false, false));
    let (node, _) = eval_struct(
        "@State private var pw = \"abc\"",
        "SecureField(\"Password\", text: $pw)",
    );
    assert_eq!(input(&node), ("abc", "Password", 3, true, false, false));
    let (node, _) = eval_struct("@State private var t = \"\"", "TextEditor(text: $t)");
    assert_eq!(input(&node), ("", "", 0, false, true, false));
    let (node, _) = eval_struct(
        "@State private var q = \"\"",
        "TextField(\"Search\", text: $q).textFieldStyle(.roundedBorder)",
    );
    assert!(input(&node).5);
}

#[test]
fn a_field_with_an_unreadable_binding_is_empty_and_reported() {
    let (node, diags) = eval_struct("", "TextField(\"Name\", text: model.name)");
    assert_eq!(input(&node), ("", "Name", 0, false, false, false));
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].0, "OI2003");
}

#[test]
fn a_segmented_picker_marks_the_chosen_option() {
    let (node, diags) = eval_struct(
        "@State private var c = \"b\"",
        "Picker(\"C\", selection: $c) { Text(\"A\").tag(\"a\")\n Text(\"B\").tag(\"b\") }.pickerStyle(.segmented)",
    );
    assert!(diags.is_empty(), "{diags:?}");
    let NodeKind::Chrome {
        kind: Kind::Segmented { selected, .. },
        children,
    } = &node.kind
    else {
        panic!("{node:?}");
    };
    assert_eq!((*selected, children.len()), (1, 2));
}

#[test]
fn a_menu_picker_is_a_row_with_the_chosen_option() {
    let (node, diags) = eval_struct(
        "@State private var s = \"M\"",
        "Picker(\"Size\", selection: $s) { Text(\"S\").tag(\"S\")\n Text(\"M\").tag(\"M\") }",
    );
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(node.kind, NodeKind::Button { .. }), "{node:?}");
}

#[test]
fn a_for_each_inside_a_list_is_still_reported() {
    let (_, diags) = eval_struct("", "List { ForEach(items) { Text($0) } }");
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].0, "OI2001");
}
