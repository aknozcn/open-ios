//! The scene wire format against real views: every fixture goes through
//! encode, decode and commit and must lay out exactly like the direct path.

use openios_engine::diag::Diagnostics;
use openios_engine::dump::layout_json;
use openios_engine::layout::layout_root;
use openios_engine::scene::Scene;
use openios_engine::text::TextSystem;
use openios_engine::{wire, Device};
use std::path::Path;

#[test]
fn every_fixture_lays_out_the_same_through_the_wire() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let device = Device::Iphone16.info();
    let mut text = TextSystem::new().unwrap();
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "swift") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let tree = crate::parse::parse(&source).unwrap();
        let mut diags = Diagnostics::new("f.swift");
        let Some(view) = crate::eval::eval_file(&tree, &source, None, &mut diags) else {
            continue;
        };
        let name = path.display();

        let direct_scene = view.root.to_scene().unwrap();
        let direct = layout_root(&direct_scene, &device, &mut text, &mut diags).unwrap();

        let bytes = wire::encode(&view.root.to_transaction()).unwrap();
        let mut scene = Scene::new();
        scene.commit(wire::decode(&bytes).unwrap()).unwrap();
        let mut wire_diags = Diagnostics::new("f.swift");
        let through = layout_root(&scene, &device, &mut text, &mut wire_diags).unwrap();

        assert_eq!(
            layout_json(&device, &through),
            layout_json(&device, &direct),
            "{name}"
        );
        // Re-encoding the decoded transaction gives the same bytes.
        assert_eq!(
            wire::encode(&wire::decode(&bytes).unwrap()).unwrap(),
            bytes,
            "{name}"
        );
        checked += 1;
    }
    assert!(checked > 10, "only {checked} fixtures were checked");
}
