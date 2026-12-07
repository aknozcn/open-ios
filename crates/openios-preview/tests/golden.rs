//! Fixture snapshot tests (spec §10). `OPENIOS_BLESS=1` rewrites the goldens.

use std::path::{Path, PathBuf};

use openios_preview::{render_file, Device, Options};
use tiny_skia::{ColorU8, Pixmap};

const MAX_CHANNEL_DELTA: u8 = 2;
/// Mismatching pixels allowed, as a share of all pixels.
const MAX_MISMATCH_RATIO: f64 = 0.001;
/// ... and as a share of the golden's non-white pixels, so that sparse images
/// are held to a tighter limit.
const MAX_MISMATCH_OF_CONTENT: f64 = 0.02;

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

fn allowed_mismatches(golden: &Pixmap) -> f64 {
    let white = ColorU8::from_rgba(255, 255, 255, 255).premultiply();
    let content = golden.pixels().iter().filter(|&&p| p != white).count();
    (golden.pixels().len() as f64 * MAX_MISMATCH_RATIO)
        .min(content as f64 * MAX_MISMATCH_OF_CONTENT)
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
    if mismatches as f64 <= allowed_mismatches(&expected) {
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

fn blessing() -> bool {
    std::env::var_os("OPENIOS_BLESS").is_some_and(|v| v == "1")
}

fn snapshot(name: &str) {
    snapshot_with(name, &[]);
}

/// Like [`snapshot`], for a fixture that produces the given diagnostic codes.
fn snapshot_with(name: &str, codes: &[&str]) {
    snapshot_on(Device::Iphone16, name, codes);
}

/// Renders `name.swift` on `device`. The golden is `name.png`, or
/// `name.<device>.png` for devices other than the default one.
fn snapshot_on(device: Device, name: &str, codes: &[&str]) {
    let source = fixtures().join(format!("{name}.swift"));
    let options = Options {
        device,
        ..Options::default()
    };
    let out = render_file(&source, &options).expect("render failed");
    let found: Vec<_> = out.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(found, codes, "{:?}", out.diagnostics);
    let golden = if device == Device::default() {
        format!("{name}.png")
    } else {
        format!("{name}.{}.png", device.info().name)
    };
    if let Err(message) = check_golden(&fixtures().join(golden), &out.png, blessing()) {
        panic!("{name}: {message}");
    }
}

#[test]
fn hello() {
    snapshot("01-hello");
}

#[test]
fn vstack_colors() {
    snapshot("02-vstack-colors");
}

#[test]
fn hstack_spacer() {
    snapshot("03-hstack-spacer");
}

#[test]
fn zstack_alignment() {
    snapshot("04-zstack-alignment");
}

#[test]
fn shapes() {
    snapshot("05-shapes");
}

#[test]
fn padding() {
    snapshot("06-padding");
}

#[test]
fn flexible_frames() {
    snapshot("07-frames");
}

#[test]
fn background_and_overlay() {
    snapshot("08-background-overlay");
}

#[test]
fn safe_area_bleed() {
    snapshot("09-safe-area-bleed");
}

#[test]
fn colors_and_foreground() {
    snapshot("10-colors");
}

#[test]
fn card() {
    snapshot("11-card");
}

#[test]
fn unsupported_content_stays_visible() {
    snapshot_with("12-unsupported", &["OI2002"]);
}

#[test]
fn text_styles() {
    snapshot("13-text-styles");
}

#[test]
fn text_wrapping_and_truncation() {
    snapshot("14-text-wrapping");
}

#[test]
fn buttons_tint_and_state() {
    snapshot("15-buttons");
}

#[test]
fn dividers() {
    snapshot("16-dividers");
}

#[test]
fn color_clip_opacity_and_offset() {
    snapshot("17-effects");
}

#[test]
fn login_screen() {
    snapshot("18-login");
}

#[test]
fn login_screen_on_iphone_se() {
    snapshot_on(Device::IphoneSe, "18-login", &[]);
}

#[test]
fn unsupported_controls_stay_visible() {
    snapshot_with(
        "19-unsupported-controls",
        &["OI2001", "OI2001", "OI2002", "OI2002", "OI2003", "OI2003"],
    );
}

#[test]
fn every_fixture_has_a_golden() {
    if blessing() {
        return; // goldens are being written concurrently
    }
    let sources = std::fs::read_dir(fixtures())
        .expect("fixtures")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "swift"));
    for source in sources {
        assert!(
            source.with_extension("png").exists(),
            "{}",
            source.display()
        );
    }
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

/// Checks `dotted(black + changed)` against a golden of `dotted(black)`.
fn passes(name: &str, black: usize, changed: usize) -> bool {
    let golden = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
    dotted(black).save_png(&golden).expect("save");
    let png = dotted(black + changed).encode_png().expect("encode");
    check_golden(&golden, &png, false).is_ok()
}

#[test]
fn tolerance_allows_a_tenth_of_a_percent() {
    assert!(passes("dense", 5000, 10));
    assert!(!passes("dense", 5000, 11));
}

#[test]
fn small_change_to_a_sparse_image_fails() {
    // 100 content pixels allow 2, although 0.1% of the image would be 10.
    assert!(passes("sparse", 100, 2));
    assert!(!passes("sparse", 100, 3));
    assert!(!passes("blank", 0, 1));
}

#[test]
fn missing_golden_fails_without_creating_it() {
    let golden = Path::new(env!("CARGO_TARGET_TMPDIR")).join("never-created.png");
    let png = dotted(0).encode_png().expect("encode");
    assert!(check_golden(&golden, &png, false).is_err());
    assert!(!golden.exists());
}

#[test]
fn layout_priority() {
    snapshot("20-layout-priority");
}

#[test]
fn fixed_size() {
    snapshot("21-fixed-size");
}

#[test]
fn text_truncation() {
    snapshot("22-text-truncation");
}

#[test]
fn view_that_fits() {
    snapshot("23-view-that-fits");
}

#[test]
fn ignores_safe_area() {
    snapshot("24-ignores-safe-area");
}

#[test]
fn scroll_view() {
    snapshot("40-scroll-view");
}

#[test]
fn scroll_horizontal() {
    snapshot("41-scroll-horizontal");
}

#[test]
fn lazy_stacks() {
    snapshot("42-lazy-stacks");
}

#[test]
fn lazy_grids() {
    snapshot("43-lazy-grid");
}

#[test]
fn scroll_options() {
    snapshot("44-scroll-options");
}

#[test]
fn baseline_alignment() {
    snapshot("25-baseline-alignment");
}

#[test]
fn alignment_guides() {
    snapshot("26-alignment-guide");
}

#[test]
fn system_images() {
    // The unknown symbol is drawn as a visible placeholder and reported.
    snapshot_with("50-system-image", &["OI3060"]);
}

#[test]
fn labels() {
    snapshot_with("51-label", &["OI3060"]);
}

#[test]
fn toggles() {
    snapshot("52-toggle");
}

#[test]
fn sliders_and_progress() {
    snapshot("53-slider-progress");
}

#[test]
fn steppers() {
    snapshot("54-stepper");
}

#[test]
fn navigation_large_title() {
    snapshot_with("60-navigation", &["OI3064"]);
}

#[test]
fn navigation_inline_title() {
    snapshot("61-navigation-inline");
}

#[test]
fn tab_view() {
    snapshot("62-tabview");
}

#[test]
fn sheet() {
    snapshot("63-sheet");
}

#[test]
fn alert() {
    snapshot("64-alert");
}

#[test]
fn confirmation_dialog() {
    snapshot("65-confirmation-dialog");
}

#[test]
fn tabs_with_navigation() {
    snapshot_with("66-tabs-navigation", &["OI3064"]);
}

#[test]
fn list_sections() {
    snapshot("70-list");
}

#[test]
fn list_plain() {
    snapshot("71-list-plain");
}

#[test]
fn form_fields() {
    snapshot("72-form-fields");
}

#[test]
fn picker_styles() {
    snapshot("73-picker-styles");
}

#[test]
fn text_field_bordered() {
    snapshot("74-text-field-bordered");
}

#[test]
fn animation_shows_the_end_state_and_says_so() {
    // `withAnimation`, `.animation` and `.transition` are not played here.
    snapshot_with("80-animation", &["OI3070", "OI3070", "OI3070"]);
}
