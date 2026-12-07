//! Fonts, text modifiers, buttons, dividers, effects and `@State`.

use super::*;
use crate::style::{Color, EnvValue, Font};
use openios_engine::scene::nested::Modifier;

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

fn eval(body: &str) -> (Node, Vec<&'static str>) {
    let (node, diags) = eval_struct("", body);
    (node, diags.into_iter().map(|d| d.0).collect())
}

/// The outermost modifier of a body evaluated without diagnostics.
#[track_caller]
fn modifier(body: &str) -> Modifier {
    let (node, diags) = eval(body);
    assert!(diags.is_empty(), "{body}: {diags:?}");
    let NodeKind::Modified { modifier, .. } = node.kind else {
        panic!("{body}: {node:?}");
    };
    modifier
}

#[track_caller]
fn environment(modifier_text: &str) -> EnvValue {
    let Modifier::Environment(value) = modifier(&format!("Text(\"a\"){modifier_text}")) else {
        panic!("{modifier_text}");
    };
    value
}

fn red() -> Color {
    Color::named("red").unwrap()
}

#[test]
fn evaluates_fonts_and_text_modifiers() {
    for (text, expected) in [
        (".font(.title2)", EnvValue::Font(Font::new(22.0, 400))),
        (".font(Font.headline)", EnvValue::Font(Font::new(17.0, 600))),
        (
            ".font(.system(size: 40))",
            EnvValue::Font(Font::new(40.0, 400)),
        ),
        (
            ".font(.system(size: 11.5, weight: .medium, design: .default))",
            EnvValue::Font(Font::new(11.5, 500)),
        ),
        (".fontWeight(.semibold)", EnvValue::FontWeight(Some(600))),
        (
            ".fontWeight(Font.Weight.bold)",
            EnvValue::FontWeight(Some(700)),
        ),
        (".fontWeight(nil)", EnvValue::FontWeight(None)),
        (".bold()", EnvValue::FontWeight(Some(700))),
        (".bold(false)", EnvValue::FontWeight(None)),
        (
            ".multilineTextAlignment(.trailing)",
            EnvValue::TextAlignment(1.0),
        ),
        (".lineLimit(3)", EnvValue::LineLimit(Some(3))),
        (".lineLimit(nil)", EnvValue::LineLimit(None)),
    ] {
        assert_eq!(environment(text), expected, "{text}");
    }
}

#[test]
fn approximated_fonts_are_applied_and_diagnosed() {
    for (text, expected, code) in [
        (
            ".fontWeight(.light)",
            EnvValue::FontWeight(Some(400)),
            "OI2003",
        ),
        (
            ".fontWeight(.heavy)",
            EnvValue::FontWeight(Some(700)),
            "OI2003",
        ),
        (
            ".font(.system(size: 20, design: .rounded))",
            EnvValue::Font(Font::new(20.0, 400)),
            "OI2003",
        ),
        (
            ".font(.system(size: 9000))",
            EnvValue::Font(Font::new(500.0, 400)),
            "OI3003",
        ),
        (
            ".font(.system(size: 0))",
            EnvValue::Font(Font::new(1.0, 400)),
            "OI3003",
        ),
        (".lineLimit(0)", EnvValue::LineLimit(Some(1)), "OI3003"),
    ] {
        let (node, diags) = eval(&format!("Text(\"a\"){text}"));
        assert_eq!(diags, [code], "{text}");
        let NodeKind::Modified { modifier, .. } = node.kind else {
            panic!("{text}");
        };
        assert_eq!(modifier, Modifier::Environment(expected), "{text}");
    }
}

#[test]
fn unsupported_arguments_are_ignored() {
    for text in [
        ".font(.huge)",
        ".font(.title.bold())",
        ".font(.system(.title))",
        ".font(.custom(\"x\", size: 3))",
        ".fontWeight(weight)",
        ".bold(flag)",
        ".multilineTextAlignment(.justified)",
        ".lineLimit(1...3)",
        ".lineLimit(2, reservesSpace: true)",
        ".tint(brand)",
        ".opacity(x)",
        ".offset(CGSize(width: 1, height: 2))",
        ".offset()",
        ".clipShape(Star())",
        ".cornerRadius(r)",
        ".foregroundStyle(.red.gradient)",
    ] {
        let (node, diags) = eval(&format!("Text(\"a\"){text}"));
        assert_eq!(diags, ["OI2003"], "{text}");
        assert!(matches!(node.kind, NodeKind::Text { .. }), "{text}");
    }
    for text in [".italic()", ".buttonStyle(.bordered)", ".shadow(radius: 1)"] {
        assert_eq!(eval(&format!("Text(\"a\"){text}")).1, ["OI2002"], "{text}");
    }
}

#[test]
fn evaluates_colors_with_opacity() {
    let half = |color: Color| EnvValue::Foreground(color.faded(0.5).into());
    for text in [
        ".foregroundStyle(.red.opacity(0.5))",
        ".foregroundColor(Color.red.opacity(0.5))",
    ] {
        assert_eq!(environment(text), half(red()), "{text}");
    }
    assert_eq!(
        environment(".foregroundStyle(Color(red: 0, green: 0, blue: 0).opacity(0.5))"),
        half(Color::BLACK)
    );
    assert_eq!(
        environment(".tint(Color(red: 0, green: 0, blue: 0, opacity: 0.5))"),
        EnvValue::Tint(Color::BLACK.faded(0.5).into())
    );
    assert_eq!(
        environment(".foregroundStyle(.accentColor)"),
        EnvValue::Foreground(ColorValue::Accent { opacity: 1.0 })
    );
    for body in [
        "Color.red.opacity(0.5)",
        "Color(red: 1, green: 0, blue: 0).opacity(0.5)",
    ] {
        let (node, diags) = eval(body);
        assert!(diags.is_empty(), "{body}: {diags:?}");
        let NodeKind::Color(color) = node.kind else {
            panic!("{body}: {node:?}");
        };
        assert!(
            matches!(color, ColorValue::Fixed(c) if c.a == 128),
            "{body}"
        );
    }
    let Modifier::Background(decoration) = modifier("Text(\"a\").background(.blue.opacity(0.2))")
    else {
        panic!("expected a background");
    };
    assert!(decoration.bleeds);
}

#[test]
fn evaluates_effects() {
    let rounded = Modifier::Clip(ShapeKind::RoundedRectangle { radius: 9.0 });
    for text in [
        ".cornerRadius(9)",
        ".clipShape(RoundedRectangle(cornerRadius: 9))",
        ".clipShape(.rect(cornerRadius: 9))",
    ] {
        assert_eq!(modifier(&format!("Text(\"a\"){text}")), rounded, "{text}");
    }
    for (text, shape) in [
        (".clipShape(Circle())", ShapeKind::Circle),
        (".clipShape(.circle)", ShapeKind::Circle),
        (".clipShape(Capsule())", ShapeKind::Capsule),
        (".clipShape(Rectangle())", ShapeKind::Rectangle),
    ] {
        assert_eq!(
            modifier(&format!("Text(\"a\"){text}")),
            Modifier::Clip(shape),
            "{text}"
        );
    }
    assert_eq!(modifier("Text(\"a\").opacity(7)"), Modifier::Opacity(1.0));
    assert_eq!(modifier("Circle().opacity(0.25)"), Modifier::Opacity(0.25));
    assert_eq!(
        modifier("Circle().offset(y: -3)"),
        Modifier::Offset { x: 0.0, y: -3.0 }
    );
    assert_eq!(
        modifier("Circle().offset(x: 1, y: 2)"),
        Modifier::Offset { x: 1.0, y: 2.0 }
    );
}

/// The label of a button.
#[track_caller]
fn label(node: Node) -> NodeKind {
    let NodeKind::Button { label } = node.kind else {
        panic!("expected a button: {node:?}");
    };
    label.kind
}

#[test]
fn evaluates_every_button_form_without_running_actions() {
    let go = NodeKind::Text {
        content: "Go".to_string(),
    };
    for body in [
        "Button(\"Go\") { }",
        "Button(\"Go\") { model.save(); count += 1 }",
        "Button(\"Go\", action: save)",
        "Button(action: save) { Text(\"Go\") }",
        "Button(action: { x = 1 }, label: { Text(\"Go\") })",
        "Button { save() } label: { Text(\"Go\") }",
        "Button {\n save()\n} label: {\n Text(\"Go\")\n}",
    ] {
        let (node, diags) = eval(body);
        assert!(diags.is_empty(), "{body}: {diags:?}");
        assert_eq!(label(node), go, "{body}");
    }
    let (node, diags) = eval("Button { } label: { Circle()\n Text(\"a\") }");
    assert!(diags.is_empty());
    assert!(matches!(
        label(node),
        NodeKind::Stack {
            axis: Axis::Horizontal,
            ..
        }
    ));
}

#[test]
fn unsupported_buttons_are_diagnosed() {
    // A destructive role is drawn (red), not diagnosed.
    let (node, diags) = eval("Button(\"Delete\", role: .destructive) { }");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(node.kind, NodeKind::Button { .. }));
    for body in [
        "Button(\"a\")",
        "Button(title) { }",
        "Button(\"a\", systemImage: \"star\") { }",
        "Button { }",
        "Button { } label: { }",
        "Button(action: save)",
        "Button(\"a\") { } label: { Text(\"b\") }",
    ] {
        let (node, diags) = eval(body);
        assert_eq!(diags, ["OI2003"], "{body}");
        assert!(matches!(node.kind, NodeKind::Placeholder { .. }), "{body}");
    }
    assert_eq!(eval("Button(\"a \\(b)\") { }").1, ["OI2004"]);
    // Labeled trailing closures are not silently dropped elsewhere.
    assert_eq!(eval("VStack { } footer: { }").1, ["OI2003"]);
}

#[test]
fn evaluates_dividers() {
    assert_eq!(eval("Divider()").0.kind, NodeKind::Divider);
    assert_eq!(eval("Divider(1)").1, ["OI2003"]);
}

#[test]
fn state_literals_are_constants() {
    let members = "@State private var name = \"Ada\"\n@State var gap: CGFloat = -4\n\
                   @State var shade = Color.red\n@State var bold = false";
    let (node, diags) = eval_struct(members, "Text(name)");
    assert!(diags.is_empty(), "{diags:?}");
    assert_eq!(
        node.kind,
        NodeKind::Text {
            content: "Ada".to_string()
        }
    );
    let (node, diags) = eval_struct(members, "Circle().offset(x: gap).foregroundStyle(shade)");
    assert!(diags.is_empty(), "{diags:?}");
    let NodeKind::Modified { modifier, child } = node.kind else {
        panic!("expected a modifier");
    };
    assert_eq!(
        modifier,
        Modifier::Environment(EnvValue::Foreground(red().into()))
    );
    assert!(matches!(
        child.kind,
        NodeKind::Modified {
            modifier: Modifier::Offset { x, .. },
            ..
        } if x == -4.0
    ));
    let (_, diags) = eval_struct(members, "Text(\"a\").bold(bold).opacity(shade.opacity(1))");
    assert_eq!(diags.len(), 1, "{diags:?}");
    let (node, diags) = eval_struct(members, "Button(name) { }");
    assert!(diags.is_empty(), "{diags:?}");
    assert!(matches!(node.kind, NodeKind::Button { .. }));
}

#[test]
fn other_state_and_properties_are_diagnosed_where_used() {
    for members in [
        "@State var name = makeName()",
        "@State var name: String",
        "var name = \"a\"",
        "let name = \"a\"",
        "@State var name = name",
        "@State var name = other\n@State var other = name",
        "@State var name = -name",
        "@State var name = name.opacity(1)",
    ] {
        let (node, diags) = eval_struct(members, "Text(name)");
        assert_eq!(diags.len(), 1, "{members}: {diags:?}");
        assert!(
            matches!(node.kind, NodeKind::Placeholder { .. }),
            "{members}"
        );
        // Cycles must not recurse.
        eval_struct(members, "Text(\"a\").padding(name).foregroundStyle(name)");
    }
}

#[test]
fn animation_is_reported_not_dropped_silently() {
    // The interpreter draws the end state: each animation modifier says so.
    for text in [
        ".animation(.easeIn, value: x)",
        ".transition(.opacity)",
        ".matchedGeometryEffect(id: 1, in: ns)",
    ] {
        let (node, diags) = eval(&format!("Text(\"a\"){text}"));
        assert_eq!(diags, ["OI3070"], "{text}");
        assert!(matches!(node.kind, NodeKind::Text { .. }), "{text}");
    }
    // `withAnimation` sits in an action the preview never runs; it is still found.
    let (_, diags) = eval_struct(
        "@State var on = false",
        "Button(\"Go\") { withAnimation(.spring()) { on.toggle() } }",
    );
    assert_eq!(
        diags.iter().map(|d| d.0).collect::<Vec<_>>(),
        ["OI3070"],
        "{diags:?}"
    );
    assert!(diags[0].1.contains("withAnimation"), "{diags:?}");
}
