//! Regenerates the scene wire code from `schema/scene.schema`:
//! `cargo run -p openios-engine --example gen_scene_wire`.

#[path = "../src/wire/schema_gen.rs"]
#[allow(dead_code)]
mod schema_gen;

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema = schema_gen::parse(&std::fs::read_to_string(root.join("schema/scene.schema"))?)?;
    let rust = root.join("src/wire/generated.rs");
    let swift = root.join("../../runtime/Sources/SwiftUI/Generated/SceneWire.swift");
    std::fs::write(&rust, schema_gen::rust(&schema))?;
    std::fs::write(&swift, schema_gen::swift(&schema))?;
    println!("wrote {}\nwrote {}", rust.display(), swift.display());
    Ok(())
}
