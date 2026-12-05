//! Fixture snapshot tests (spec §10). `OPENIOS_BLESS=1` rewrites the goldens.

use std::path::{Path, PathBuf};

use openios_preview::{render_file, Options};
use tiny_skia::{ColorU8, Pixmap};

const MAX_CHANNEL_DELTA: u8 = 2;
const MAX_MISMATCH_RATIO: f64 = 0.001;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// Counts pixels with a channel further apart than the tolerance and marks them
/// red in the returned diff image. Both images must have the same size.
fn compare(expected: &Pixmap, actual: &Pixmap) -> (usize, Pixmap) {
    let mut diff = actual.clone();
    let mut mismatches = 0;
    for ((e, a), d) in expected
        .pixels()
        .iter()
        .zip(actual.pixels())
        .zip(diff.pixels_mut())
    {
        let channels = [
            (e.red(), a.red()),
            (e.green(), a.green()),
            (e.blue(), a.blue()),
            (e.alpha(), a.alpha()),
        ];
        if channels
            .iter()
            .any(|&(x, y)| x.abs_diff(y) > MAX_CHANNEL_DELTA)
        {
            mismatches += 1;
            *d = ColorU8::from_rgba(255, 0, 0, 255).premultiply();
        }
    }
    (mismatches, diff)
}

fn check_golden(golden: &Path, png: &[u8], bless: bool) -> Result<(), String> {
    if bless {
        return std::fs::write(golden, png).map_err(|e| e.to_string());
    }
    let bytes = std::fs::read(golden).map_err(|e| {
        format!(
            "cannot read golden {} ({e}); create it with OPENIOS_BLESS=1",
            golden.display()
        )
    })?;
    let expected = Pixmap::decode_png(&bytes).map_err(|e| e.to_string())?;
    let actual = Pixmap::decode_png(png).map_err(|e| e.to_string())?;
    let out = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let name = golden.file_stem().unwrap_or_default().to_string_lossy();
    let actual_path = out.join(format!("{name}.actual.png"));
    if (expected.width(), expected.height()) != (actual.width(), actual.height()) {
        std::fs::write(&actual_path, png).map_err(|e| e.to_string())?;
        return Err(format!("size differs; see {}", actual_path.display()));
    }
    let (mismatches, diff) = compare(&expected, &actual);
    if mismatches as f64 <= expected.pixels().len() as f64 * MAX_MISMATCH_RATIO {
        return Ok(());
    }
    let diff_path = out.join(format!("{name}.diff.png"));
    std::fs::write(&actual_path, png).map_err(|e| e.to_string())?;
    diff.save_png(&diff_path).map_err(|e| e.to_string())?;
    Err(format!(
        "{mismatches} pixels differ; see {}",
        diff_path.display()
    ))
}

fn snapshot(name: &str) {
    let source = fixtures().join(format!("{name}.swift"));
    let out = render_file(&source, &Options::default()).expect("render failed");
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    let bless = std::env::var_os("OPENIOS_BLESS").is_some_and(|v| v == "1");
    let golden = fixtures().join(format!("{name}.png"));
    if let Err(message) = check_golden(&golden, &out.png, bless) {
        panic!("{name}: {message}");
    }
}

#[test]
fn hello() {
    snapshot("01-hello");
}

/// A 100x100 white image whose first `black` pixels are black.
fn dotted(black: usize) -> Pixmap {
    let mut pixmap = Pixmap::new(100, 100).expect("pixmap");
    pixmap.fill(tiny_skia::Color::WHITE);
    for p in &mut pixmap.pixels_mut()[..black] {
        *p = ColorU8::from_rgba(0, 0, 0, 255).premultiply();
    }
    pixmap
}

#[test]
fn tolerance_allows_a_tenth_of_a_percent() {
    let golden = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tolerance.png");
    dotted(0).save_png(&golden).expect("save");
    let encode = |n| dotted(n).encode_png().expect("encode");
    assert!(check_golden(&golden, &encode(10), false).is_ok());
    assert!(check_golden(&golden, &encode(11), false).is_err());
}

#[test]
fn missing_golden_fails_without_creating_it() {
    let golden = Path::new(env!("CARGO_TARGET_TMPDIR")).join("never-created.png");
    let png = dotted(0).encode_png().expect("encode");
    assert!(check_golden(&golden, &png, false).is_err());
    assert!(!golden.exists());
}
