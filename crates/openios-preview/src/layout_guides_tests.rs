//! P6b through the interpreter (front-end A): baselines and `.alignmentGuide`.

use openios_engine::diag::{Diagnostic, Diagnostics};
use openios_engine::layout::{layout_root, Content, LayoutNode};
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

fn find<'a>(node: &'a LayoutNode, kind: &str, out: &mut Vec<&'a LayoutNode>) {
    if node.kind == kind {
        out.push(node);
    }
    for child in &node.children {
        find(child, kind, out);
    }
}

fn codes(body: &str) -> Vec<&'static str> {
    run(body).1.iter().map(|d| d.code).collect()
}

#[test]
fn first_text_baselines_line_up() {
    let (root, diags) = run("HStack(alignment: .firstTextBaseline) {\n\
         Text(\"Big\").font(.largeTitle)\n\
         Text(\"small\").font(.caption)\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    let mut texts = Vec::new();
    find(&root, "Text", &mut texts);
    let base = |n: &LayoutNode| match &n.content {
        Content::Text { block, .. } => n.frame.y + block.first_baseline(),
        _ => panic!("text"),
    };
    assert!((base(texts[0]) - base(texts[1])).abs() < 0.34);
}

#[test]
fn guides_with_constants_and_sizes() {
    let (root, diags) = run("VStack(alignment: .leading, spacing: 0) {\n\
         Color.red.frame(width: 100, height: 20)\n\
         Color.blue.frame(width: 100, height: 20).alignmentGuide(.leading) { _ in 30 }\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    let mut colors = Vec::new();
    find(&root, "Color", &mut colors);
    // The blue view's leading guide is 30, so red moves 30 pt right of blue.
    assert!((colors[0].frame.x - colors[1].frame.x - 30.0).abs() < 0.34);
    let (root, _) = run("VStack(alignment: .leading, spacing: 0) {\n\
         Color.red.frame(width: 100, height: 20)\n\
         Color.blue.frame(width: 60, height: 20).alignmentGuide(.leading) { d in d.width / 2 }\n\
     }");
    let mut colors = Vec::new();
    find(&root, "Color", &mut colors);
    assert!((colors[0].frame.x - colors[1].frame.x - 30.0).abs() < 0.34);
}

#[test]
fn unsupported_closures_and_keys_are_reported() {
    let guarded = "Text(\"a\").alignmentGuide(.leading) { d in compute(d) }";
    assert_eq!(codes(guarded), ["OI2003"]);
    // The default guide is kept: the view still lays out.
    assert!(run(guarded).0.frame.w > 0.0);
    assert_eq!(
        codes("Text(\"a\").alignmentGuide(.center) { _ in 1 }"),
        ["OI2003"]
    );
    assert!(codes("Text(\"a\").alignmentGuide(VerticalAlignment.center) { _ in 1 }").is_empty());
    assert_eq!(
        codes("Text(\"a\").frame(width: 100, alignment: .leadingFirstTextBaseline)"),
        ["OI2003"]
    );
    assert!(codes("ZStack(alignment: .leadingFirstTextBaseline) { Text(\"a\") }").is_empty());
}
