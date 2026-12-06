//! Rendering of views written as Swift source (the engine's own tests build
//! scene nodes directly).

use openios_engine::diag::Diagnostics;
use openios_engine::layout::layout_root;
use openios_engine::render::render;
use openios_engine::text::TextSystem;
use openios_engine::Device;
use tiny_skia::Pixmap;

fn pixel(pixmap: &Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let p = pixmap.pixel(x, y).unwrap();
    (p.red(), p.green(), p.blue())
}

/// Renders a view body on an iPhone SE, without the status bar.
fn body(source: &str) -> Pixmap {
    let source = format!("struct V: View {{\nvar body: some View {{\n{source}\n}}\n}}\n");
    let tree = crate::parse::parse(&source).unwrap();
    let mut diags = Diagnostics::new("t.swift");
    let view = crate::eval::eval_file(&tree, &source, None, &mut diags).unwrap();
    let device = Device::IphoneSe.info();
    let mut text = TextSystem::new().unwrap();
    let scene = view.root.to_scene().unwrap();
    let layout = layout_root(&scene, &device, &mut text, &mut diags).unwrap();
    assert_eq!(diags.into_vec(), [], "{source}");
    render(&layout, &device, &mut text).unwrap()
}

/// The center of an iPhone SE safe area, in pixels.
const MIDDLE: (u32, u32) = (375, 687);

#[test]
fn opacity_composites_the_whole_group() {
    let pixmap = body(
        "ZStack { Color.black.frame(width: 100, height: 100)\n\
         Color.black.frame(width: 100, height: 100) }.opacity(0.5)",
    );
    // Applied per primitive, the overlap would be 75% black.
    let (value, ..) = pixel(&pixmap, MIDDLE.0, MIDDLE.1);
    assert!(value.abs_diff(127) <= 1, "{value}");
    let nested = body("Color.black.padding().opacity(0.5).opacity(0.5)");
    let (value, ..) = pixel(&nested, MIDDLE.0, MIDDLE.1);
    assert!(value.abs_diff(191) <= 1, "{value}");
    let hidden = body("Color.black.padding().opacity(0)");
    assert_eq!(pixel(&hidden, MIDDLE.0, MIDDLE.1), (255, 255, 255));
}

#[test]
fn clipping_removes_what_is_outside_the_shape() {
    for modifier in [".cornerRadius(40)", ".clipShape(Circle())"] {
        let pixmap = body(&format!(
            "Color.black.frame(width: 100, height: 100){modifier}"
        ));
        assert_eq!(pixel(&pixmap, MIDDLE.0, MIDDLE.1), (0, 0, 0), "{modifier}");
        // The top-left corner of the 200 px square.
        assert_eq!(pixel(&pixmap, 277, 589), (255, 255, 255), "{modifier}");
    }
    // Content larger than the clipped frame is cut.
    let pixmap = body(
        "Color.black.frame(width: 300, height: 300).frame(width: 100, height: 100)\
         .clipShape(Rectangle())",
    );
    assert_eq!(pixel(&pixmap, 270, 687), (255, 255, 255));
    assert_eq!(pixel(&pixmap, 280, 687), (0, 0, 0));
    let empty = body("Color.black.frame(width: 0, height: 0).cornerRadius(3)");
    assert!(empty.pixels().iter().all(|p| p.red() == 255));
}

#[test]
fn offset_moves_only_the_drawing() {
    let pixmap = body("Color.black.frame(width: 10, height: 10).offset(x: 50, y: -20)");
    assert_eq!(pixel(&pixmap, MIDDLE.0, MIDDLE.1), (255, 255, 255));
    assert_eq!(pixel(&pixmap, MIDDLE.0 + 100, MIDDLE.1 - 40), (0, 0, 0));
}
