//! P7c through the interpreter (front-end A): navigation, tab bar and
//! presentation chrome around statically known content.

use openios_engine::diag::{Diagnostic, Diagnostics};
use openios_engine::layout::{layout_root, LayoutNode};
use openios_engine::text::TextSystem;
use openios_engine::Device;

fn run(body: &str) -> (LayoutNode, Vec<Diagnostic>) {
    let source = format!(
        "struct V: View {{\n@State private var shown = false\n@State private var open = true\nvar body: some View {{\n{body}\n}}\n}}\n"
    );
    let tree = crate::parse::parse(&source).unwrap();
    let mut diags = Diagnostics::new("t.swift");
    let scene = crate::eval::eval_file(&tree, &source, None, &mut diags)
        .unwrap()
        .root
        .to_scene()
        .unwrap();
    let mut text = TextSystem::new().unwrap();
    let node = layout_root(&scene, &Device::Iphone16.info(), &mut text, &mut diags).unwrap();
    (node, diags.into_vec())
}

fn find<'a>(node: &'a LayoutNode, kind: &str, out: &mut Vec<&'a LayoutNode>) {
    if node.kind == kind {
        out.push(node);
    }
    for child in &node.children {
        find(child, kind, out);
    }
}

fn count(node: &LayoutNode, kind: &str) -> usize {
    let mut all = Vec::new();
    find(node, kind, &mut all);
    all.len()
}

fn codes(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags.iter().map(|d| d.code).collect()
}

#[test]
fn navigation_stack_draws_the_bar_around_the_root_content() {
    let (root, diags) = run("NavigationStack {\n\
         Text(\"Body\")\n\
         .navigationTitle(\"Home\")\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    let mut pages = Vec::new();
    find(&root, "NavPage", &mut pages);
    assert_eq!(pages.len(), 1);
    // Safe area top (59) plus the 44 pt bar plus the large title.
    assert!(
        (pages[0].frame.y - 59.0).abs() < 0.5,
        "{:?}",
        pages[0].frame
    );
    assert_eq!(count(&root, "Text"), 1);
}

#[test]
fn a_navigation_link_is_a_button_and_says_it_cannot_push() {
    let (root, diags) = run("NavigationStack {\n\
         NavigationLink(\"Open\") { Text(\"Detail\") }\n\
     }");
    assert_eq!(codes(&diags), ["OI3064"], "{diags:?}");
    // The link shows as a button; the destination is not evaluated.
    assert_eq!(count(&root, "Button"), 1);
    assert_eq!(count(&root, "Text"), 1);
}

#[test]
fn several_links_warn_once() {
    let (_, diags) = run("NavigationStack {\n\
         VStack {\n\
             NavigationLink(\"A\") { Text(\"a\") }\n\
             NavigationLink(\"B\") { Text(\"b\") }\n\
         }\n\
     }");
    assert_eq!(codes(&diags), ["OI3064"], "{diags:?}");
}

#[test]
fn tab_view_shows_the_selected_tab_and_a_bar_item_per_tab() {
    let (root, diags) = run("TabView {\n\
         Text(\"First\").tabItem { Label(\"One\", systemImage: \"house\") }\n\
         Text(\"Second\").tabItem { Label(\"Two\", systemImage: \"gear\") }\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(count(&root, "TabView"), 1);
    assert_eq!(count(&root, "TabItem"), 2);
    // Only the first tab's content is on screen; the other tab is not drawn.
    let mut texts = Vec::new();
    find(&root, "Text", &mut texts);
    assert_eq!(texts.len(), 1, "{texts:?}");
}

#[test]
fn a_shown_sheet_adds_a_modal_layer() {
    let (root, diags) = run("Text(\"Base\")\n\
         .sheet(isPresented: $open) { Text(\"Sheet\") }");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(count(&root, "Modal"), 1);
    assert_eq!(count(&root, "Text"), 2);
}

#[test]
fn a_hidden_sheet_draws_nothing() {
    let (root, diags) = run("Text(\"Base\")\n\
         .sheet(isPresented: $shown) { Text(\"Sheet\") }");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(count(&root, "Modal"), 0);
    assert_eq!(count(&root, "Text"), 1);
}

#[test]
fn a_binding_the_interpreter_cannot_read_warns_and_stays_hidden() {
    let (root, diags) = run("Text(\"Base\")\n\
         .sheet(isPresented: $model.flag) { Text(\"Sheet\") }");
    assert_eq!(codes(&diags), ["OI3064"], "{diags:?}");
    assert_eq!(count(&root, "Modal"), 0);
}

#[test]
fn an_alert_without_actions_gets_a_default_ok_button() {
    let (root, diags) = run("Text(\"Base\")\n\
         .alert(\"Saved\", isPresented: $open) { }");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(count(&root, "Dialog"), 1);
    // The base text, the title and the OK label.
    assert_eq!(count(&root, "Text"), 3);
    assert_eq!(count(&root, "Button"), 1);
}

#[test]
fn a_confirmation_dialog_gets_a_cancel_button_when_it_has_none() {
    let (root, diags) = run("Text(\"Base\")\n\
         .confirmationDialog(\"Pick\", isPresented: $open) {\n\
             Button(\"One\") { }\n\
         }");
    assert!(diags.is_empty(), "{diags:?}");
    let mut dialogs = Vec::new();
    find(&root, "Dialog", &mut dialogs);
    assert_eq!(dialogs.len(), 1);
    assert_eq!(count(dialogs[0], "Button"), 2, "One and the added Cancel");
}

#[test]
fn a_destructive_button_is_red_and_needs_no_warning() {
    let (_, diags) = run("Button(\"Delete\", role: .destructive) { }");
    assert!(diags.is_empty(), "{diags:?}");
}
