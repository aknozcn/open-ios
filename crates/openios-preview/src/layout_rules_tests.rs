//! P6a modifiers and views through the interpreter (front-end A): the same
//! rules as the engine tests, written as source.

use openios_engine::diag::{Diagnostic, Diagnostics};
use openios_engine::layout::{layout_root, LayoutNode};
use openios_engine::text::TextSystem;
use openios_engine::Device;

fn run(body: &str) -> (LayoutNode, Vec<Diagnostic>) {
    let source = format!("struct V: View {{\nvar body: some View {{\n{body}\n}}\n}}\n");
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

fn kinds(node: &LayoutNode, out: &mut Vec<&'static str>) {
    out.push(node.kind);
    for child in &node.children {
        kinds(child, out);
    }
}

fn codes(body: &str) -> Vec<&'static str> {
    run(body).1.iter().map(|d| d.code).collect()
}

#[test]
fn layout_priority_reaches_the_stack() {
    let (root, diags) = run("HStack(spacing: 0) { Color.red; Color.blue.layoutPriority(1) }");
    assert!(diags.is_empty(), "{diags:?}");
    let colors: Vec<_> = root.children.iter().map(|c| c.frame.w).collect();
    assert_eq!(colors, [0.0, 393.0]);
}

#[test]
fn fixed_size_forms() {
    let (root, diags) = run("Color.red.fixedSize().frame(width: 200, height: 200)");
    assert!(diags.is_empty(), "{diags:?}");
    let fixed = &root.children[0];
    assert_eq!(
        (fixed.kind, fixed.frame.w, fixed.frame.h),
        ("FixedSize", 10.0, 10.0)
    );
    let (root, diags) = run(
        "Color.red.fixedSize(horizontal: true, vertical: false).frame(width: 200, height: 200)",
    );
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(root.children[0].frame.w, 10.0);
    assert!((root.children[0].frame.h - 200.0).abs() < 0.01);
    assert_eq!(codes("Color.red.fixedSize(horizontal: 1)"), ["OI2003"]);
}

#[test]
fn view_that_fits_places_one_alternative() {
    let body = "ViewThatFits(in: .horizontal) {\n\
        Color.red.frame(width: 300, height: 50)\n\
        Color.blue.frame(width: 100, height: 50)\n\
    }.frame(width: 200)";
    let (root, diags) = run(body);
    assert!(diags.is_empty(), "{diags:?}");
    let mut all = Vec::new();
    kinds(&root, &mut all);
    assert_eq!(all.iter().filter(|k| **k == "Color").count(), 1);
    // Both axes by default, and an array of axes.
    assert!(codes("ViewThatFits { Text(\"a\") }").is_empty());
    assert!(codes("ViewThatFits(in: [.horizontal, .vertical]) { Text(\"a\") }").is_empty());
    assert_eq!(
        codes("ViewThatFits(in: .diagonal) { Text(\"a\") }"),
        ["OI2003"]
    );
}

#[test]
fn ignoring_the_safe_area() {
    let (root, diags) = run("Color.red.ignoresSafeArea()");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!((root.frame.y, root.frame.h), (0.0, 852.0));
    let (root, _) = run("Color.red.ignoresSafeArea(.container, edges: .top)");
    assert_eq!((root.frame.y, root.frame.h), (0.0, 818.0));
    let (root, _) = run("Color.red.edgesIgnoringSafeArea(.bottom)");
    assert_eq!((root.frame.y, root.frame.h), (59.0, 793.0));
    // The keyboard region is not modelled: reported, and the view is left alone.
    assert_eq!(codes("Color.red.ignoresSafeArea(.keyboard)"), ["OI2003"]);
}

#[test]
fn truncation_arguments_are_reported_when_unsupported() {
    assert!(codes("Text(\"a\").truncationMode(.tail)").is_empty());
    assert_eq!(codes("Text(\"a\").truncationMode(.middle)"), ["OI2003"]);
    assert_eq!(codes("Text(\"a\").minimumScaleFactor(0.5)"), ["OI2002"]);
}
