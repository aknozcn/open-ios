//! P6d through the interpreter (front-end A): `GeometryReader` closures
//! evaluated for the proxy the engine reports, and custom `Layout` types.

use openios_engine::diag::Diagnostic;
use openios_engine::layout::LayoutNode;

use crate::{render_source, Options};

fn run(body: &str) -> (LayoutNode, Vec<Diagnostic>) {
    run_file(&format!(
        "struct V: View {{\nvar body: some View {{\n{body}\n}}\n}}\n"
    ))
}

fn run_file(source: &str) -> (LayoutNode, Vec<Diagnostic>) {
    let out = render_source(source, "t.swift", &Options::default()).unwrap();
    (out.layout, out.diagnostics)
}

fn find<'a>(node: &'a LayoutNode, kind: &str, out: &mut Vec<&'a LayoutNode>) {
    if node.kind == kind {
        out.push(node);
    }
    for child in &node.children {
        find(child, kind, out);
    }
}

fn all<'a>(root: &'a LayoutNode, kind: &str) -> Vec<&'a LayoutNode> {
    let mut out = Vec::new();
    find(root, kind, &mut out);
    out
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.34
}

#[test]
fn the_closure_sees_the_size_the_reader_takes() {
    let (root, diags) = run("GeometryReader { geo in\n\
         Color.red.frame(width: geo.size.width / 2, height: geo.size.height * 0.25)\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    let reader = all(&root, "GeometryReader")[0];
    assert_eq!((reader.frame.w, reader.frame.h), (393.0, 759.0));
    let color = all(&root, "Color")[0];
    assert!(near(color.frame.w, 196.5), "{:?}", color.frame);
    assert!(near(color.frame.h, 189.75), "{:?}", color.frame);
    // Top leading corner of the reader.
    assert_eq!((color.frame.x, color.frame.y), (0.0, 59.0));
}

#[test]
fn the_reader_size_comes_from_its_own_frame() {
    let (root, diags) = run("GeometryReader { proxy in\n\
         Color.blue.frame(width: proxy.size.width - 20, height: min(proxy.size.height, 30))\n\
     }\n\
     .frame(width: 200, height: 100)");
    assert!(diags.is_empty(), "{diags:?}");
    let color = all(&root, "Color")[0];
    assert!(
        near(color.frame.w, 180.0) && near(color.frame.h, 30.0),
        "{:?}",
        color.frame
    );
}

#[test]
fn nested_readers_and_shadowed_names() {
    let (root, diags) = run("GeometryReader { geo in\n\
         GeometryReader { geo in\n\
             Color.green.frame(width: geo.size.width / 2)\n\
         }\n\
         .frame(width: 100, height: 50)\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    let color = all(&root, "Color")[0];
    assert!(near(color.frame.w, 50.0), "{:?}", color.frame);
}

#[test]
fn safe_area_insets_and_frames_in_both_spaces() {
    let (root, diags) = run("GeometryReader { geo in\n\
         VStack(spacing: 0) {\n\
             Color.blue.frame(height: geo.safeAreaInsets.top)\n\
             Color.red.frame(width: geo.frame(in: .local).maxX / 3, height: 10)\n\
             Color.green.frame(width: geo.frame(in: .global).minY, height: 10)\n\
         }\n\
     }\n\
     .ignoresSafeArea()");
    assert!(diags.is_empty(), "{diags:?}");
    let colors = all(&root, "Color");
    assert!(near(colors[0].frame.h, 59.0), "{:?}", colors[0].frame);
    assert!(near(colors[1].frame.w, 131.0), "{:?}", colors[1].frame);
    // The ignoring reader starts at y = 0.
    assert!(colors[2].frame.w < 0.5, "{:?}", colors[2].frame);
}

#[test]
fn an_unknown_expression_in_the_closure_is_diagnosed() {
    let (_, diags) = run("GeometryReader { geo in\n\
         Color.red.frame(width: geo.size.diagonal)\n\
     }");
    assert!(
        diags.iter().any(|d| d.code == "OI2003"),
        "the argument is not understood: {diags:?}"
    );
}

#[test]
fn a_named_coordinate_space_is_not_guessed() {
    let (_, diags) = run("GeometryReader { geo in\n\
         Color.red.frame(width: geo.frame(in: .named(\"a\")).minX)\n\
     }");
    assert!(diags.iter().any(|d| d.code == "OI2003"), "{diags:?}");
}

#[test]
fn arithmetic_outside_a_reader_stays_unsupported() {
    let (_, diags) = run("Color.red.frame(width: 10 + 5)");
    assert!(diags.iter().any(|d| d.code == "OI2003"), "{diags:?}");
}

#[test]
fn a_custom_layout_is_a_placeholder_with_a_diagnostic() {
    let source = "struct Mine: Layout {\n\
        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize { .zero }\n\
        func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {}\n\
    }\n\
    struct V: View {\n\
        var body: some View {\n\
            Mine { Text(\"a\") }\n\
        }\n\
    }\n";
    let (root, diags) = run_file(source);
    let boxes = all(&root, "Placeholder");
    assert_eq!(boxes.len(), 1, "never silently dropped");
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert_eq!(diags[0].code, "OI2001");
    assert!(
        diags[0].message.contains("custom Layout 'Mine'"),
        "{diags:?}"
    );
    // Nothing of the layout's subviews is invented.
    assert!(all(&root, "Text").is_empty());
}

#[test]
fn the_built_in_stack_layouts_are_stacks() {
    let (root, diags) = run("HStackLayout(spacing: 10) {\n\
         Color.red.frame(width: 40, height: 20)\n\
         Color.blue.frame(width: 60, height: 20)\n\
     }");
    assert!(diags.is_empty(), "{diags:?}");
    let colors = all(&root, "Color");
    assert!(near(colors[1].frame.x - colors[0].frame.x, 50.0));
}
