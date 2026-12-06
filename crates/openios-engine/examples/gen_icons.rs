//! Offline converter: Phosphor SVG files → `src/icons/icons.bin`.
//!
//! ```text
//! cargo run -p openios-engine --example gen_icons -- \
//!     <phosphor-core>/assets <upstream-commit> crates/openios-engine/src/icons/icons.bin
//! ```
//!
//! `<phosphor-core>/assets` is the `assets` folder of a checkout of
//! <https://github.com/phosphor-icons/core> (it holds `regular/`, `fill/`
//! and `bold/`). Only the icons named on the right-hand side of
//! `icons::MAPPING` are converted, in those three weights. Each file must
//! be a single `<path d="…"/>` in a `0 0 256 256` view box; anything else
//! is an error, so an upstream change cannot slip through silently.
//!
//! The upstream files are treated as untrusted text: they are only read
//! and parsed, never executed.

use openios_engine::icons::blob::{encode_icon, encode_library};
use openios_engine::icons::svg::{parse_path_data, PathCmd};
use openios_engine::icons::MAPPING;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [assets, commit, out] = args.as_slice() else {
        eprintln!("usage: gen_icons <phosphor assets dir> <upstream commit> <output icons.bin>");
        return ExitCode::from(2);
    };
    match run(Path::new(assets), commit, Path::new(out)) {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("gen_icons: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Pulls the `d` attribute out of a single-path icon file.
fn path_data(svg: &str) -> Result<&str, String> {
    let svg = svg.trim();
    if !svg.contains("viewBox=\"0 0 256 256\"") {
        return Err("view box is not 0 0 256 256".into());
    }
    if svg.matches("<path").count() != 1 {
        return Err("expected exactly one <path>".into());
    }
    // Everything else inside the <svg> element is unsupported.
    for tag in [
        "<circle",
        "<rect",
        "<g",
        "<polygon",
        "<polyline",
        "<line",
        "<ellipse",
    ] {
        if svg.contains(tag) {
            return Err(format!("unsupported element {tag}"));
        }
    }
    let start = svg.find(" d=\"").ok_or("no d attribute")? + 4;
    let len = svg[start..].find('"').ok_or("unterminated d attribute")?;
    Ok(&svg[start..start + len])
}

fn convert(file: &Path) -> Result<Vec<PathCmd>, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let d = path_data(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let cmds = parse_path_data(d).map_err(|e| format!("{}: {e}", file.display()))?;
    if !cmds
        .iter()
        .any(|c| matches!(c, PathCmd::Line(..) | PathCmd::Cubic(..)))
    {
        return Err(format!("{}: no drawing commands", file.display()));
    }
    Ok(cmds)
}

fn run(assets: &Path, commit: &str, out: &Path) -> Result<String, String> {
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("`{commit}` is not a full 40-digit commit hash"));
    }
    let names: BTreeSet<&str> = MAPPING.iter().map(|(_, ph)| *ph).collect();
    let header = format!(
        "Phosphor icon data, generated, do not edit. Written by crates/openios-engine/examples/gen_icons.rs \
         from https://github.com/phosphor-icons/core at commit {commit} \
         (assets/regular, assets/fill, assets/bold). MIT License, \
         Copyright (c) 2023 Phosphor Icons; full text in THIRD_PARTY_NOTICES. \
         Paths are normalized to move, line, cubic and close commands only in the upstream \
         0 0 256 256 box."
    );
    let mut icons = Vec::new();
    for name in &names {
        let mut data: [Vec<u8>; 3] = Default::default();
        for (slot, dir, suffix) in [
            (0, "regular", ""),
            (1, "fill", "-fill"),
            (2, "bold", "-bold"),
        ] {
            let file = assets.join(dir).join(format!("{name}{suffix}.svg"));
            data[slot] = encode_icon(&convert(&file)?);
        }
        icons.push((*name, data));
    }
    let bytes = encode_library(&header, &icons);
    std::fs::write(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(format!(
        "wrote {} icons x 3 weights, {} bytes, to {}",
        icons.len(),
        bytes.len(),
        out.display()
    ))
}
