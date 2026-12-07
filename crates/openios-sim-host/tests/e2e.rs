//! S0 end-to-end test: compile the unmodified Counter app against the
//! simulator's own `SwiftUI` module, run it headless, tap the Button.
//! Skipped when no Swift toolchain (or not on Windows).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

fn swiftc_available() -> bool {
    Command::new("swiftc")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// `<target dir>/<profile>`, where cargo put the host DLL.
fn profile_dir(root: &Path) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    target.join(if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    })
}

struct Frame {
    kind: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    text: String,
}

/// Parses the `SHOT`/`FRAME` lines the runtime prints for each screenshot.
fn shots(stdout: &str) -> Vec<(String, Vec<Frame>)> {
    let mut out: Vec<(String, Vec<Frame>)> = Vec::new();
    for line in stdout.lines() {
        if let Some(path) = line.strip_prefix("SHOT ") {
            out.push((path.trim().to_string(), Vec::new()));
        } else if let Some(rest) = line.strip_prefix("FRAME|") {
            let f: Vec<&str> = rest.splitn(6, '|').collect();
            if let (Some((_, frames)), [kind, x, y, w, h, text]) = (out.last_mut(), f.as_slice()) {
                frames.push(Frame {
                    kind: kind.to_string(),
                    x: x.parse().expect("x"),
                    y: y.parse().expect("y"),
                    w: w.parse().expect("w"),
                    h: h.parse().expect("h"),
                    text: text.to_string(),
                });
            }
        }
    }
    out
}

fn find<'a>(frames: &'a [Frame], kind: &str) -> &'a Frame {
    frames.iter().find(|f| f.kind == kind).expect(kind)
}

/// Builds the host and `fixture`, runs it headless with `script` (each
/// `{}` is replaced by a frame path) and returns stdout and the output dir.
/// `None` when there is no Swift toolchain.
fn build_and_run(
    fixture: &str,
    out_name: &str,
    script: &dyn Fn(&Path) -> String,
) -> Option<(String, PathBuf)> {
    if !swiftc_available() {
        eprintln!("skipped: swiftc not found");
        return None;
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let profile = profile_dir(&root);
    let release = !cfg!(debug_assertions);

    let mut cargo = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    // The macro plugin lands next to the host DLL; build.ps1 loads it for @Model.
    cargo.args([
        "build",
        "-q",
        "-p",
        "openios-sim-host",
        "-p",
        "openios-macros",
    ]);
    if release {
        cargo.arg("--release");
    }
    assert!(
        cargo.status().expect("cargo").success(),
        "host build failed"
    );

    let out = profile.parent().expect("target").join(out_name);
    let build = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(root.join("runtime/build.ps1"))
        .arg("-App")
        .arg(root.join(fixture))
        .arg("-Out")
        .arg(&out)
        .arg("-HostDir")
        .arg(&profile)
        .output()
        .expect("powershell");
    let log = String::from_utf8_lossy(&build.stdout);
    assert!(
        build.status.success(),
        "swift build failed:
{log}
{}",
        String::from_utf8_lossy(&build.stderr)
    );
    println!("{}", log.trim());

    let run = Command::new(out.join("app.exe"))
        .env("OPENIOS_SIM_HEADLESS", "1")
        .env("OPENIOS_SIM_SCRIPT", script(&out))
        .output()
        .expect("run app");
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(
        run.status.success(),
        "app failed:
{stdout}"
    );
    println!("{stdout}");
    Some((stdout, out))
}

#[test]
fn counter_app_renders_and_reacts_to_a_tap() {
    let Some((stdout, out)) =
        build_and_run("fixtures/sim/01-counter/App.swift", "sim-e2e", &|out| {
            format!(
                "shot:{};tapbutton:0;shot:{}",
                out.join("frame0.png").display(),
                out.join("frame1.png").display()
            )
        })
    else {
        return;
    };
    let (f0, f1) = (out.join("frame0.png"), out.join("frame1.png"));
    let shots = shots(&stdout);
    assert_eq!(shots.len(), 2, "two frames expected:\n{stdout}");
    let (first, second) = (&shots[0].1, &shots[1].1);
    let texts = |frames: &[Frame]| -> Vec<String> {
        frames
            .iter()
            // A navigation title is drawn by the engine's bar, not as a Text node.
            .filter(|f| f.kind == "text" || f.kind == "navpage")
            .map(|f| f.text.clone())
            .collect()
    };
    assert_eq!(texts(first), ["Count: 0", "Increment"]);
    assert_eq!(texts(second), ["Count: 1", "Increment"]);

    // Layout: VStack centered in the safe area (iPhone 16: 393 x 852, insets
    // 59/34), default spacing 8; the Text is re-measured after the tap.
    let stack = find(first, "vstack");
    assert!((stack.x + stack.w / 2.0 - 196.5).abs() < 0.5);
    assert!((stack.y + stack.h / 2.0 - (59.0 + (852.0 - 59.0 - 34.0) / 2.0)).abs() < 0.5);
    let (t0, b0) = (find(first, "text"), find(first, "button"));
    assert!((b0.y - (t0.y + t0.h + 8.0)).abs() < 0.5);
    let t1 = find(second, "text");
    assert!(t1.w < t0.w, "Count: 1 is narrower than Count: 0");

    let (a, b) = (
        std::fs::read(&f0).expect("frame0"),
        std::fs::read(&f1).expect("frame1"),
    );
    assert_eq!(&a[..8], b"\x89PNG\r\n\x1a\n");
    assert_ne!(a, b, "the tap must change the picture");
}

fn texts_of(frames: &[Frame]) -> Vec<String> {
    frames
        .iter()
        // A navigation title is drawn by the engine's bar, not as a Text node.
        .filter(|f| f.kind == "text" || f.kind == "navpage")
        .map(|f| f.text.clone())
        .collect()
}

#[test]
fn cards_app_draws_backgrounds_shapes_and_clipped_corners() {
    let Some((stdout, out)) =
        build_and_run("fixtures/sim/02-cards/App.swift", "sim-e2e-cards", &|out| {
            format!(
                "shot:{};tapbutton:0;shot:{}",
                out.join("cards0.png").display(),
                out.join("cards1.png").display()
            )
        })
    else {
        return;
    };
    let shots = shots(&stdout);
    assert_eq!(
        shots.len(),
        2,
        "two frames expected:
{stdout}"
    );
    let (first, second) = (&shots[0].1, &shots[1].1);
    assert_eq!(texts_of(first), ["Row 0", "Row 1", "Row 2", "Taps: 0"]);
    assert_eq!(texts_of(second), ["Row 0", "Row 1", "Row 2", "Taps: 1"]);

    // The Divider is a thin full-width line; the Button fills the width.
    // P3b: the engine draws a hairline of one device pixel (1/3 pt at 3x), as
    // `openios preview` does; the old Swift layout used a fixed 0.5 pt.
    let fills: Vec<&Frame> = first.iter().filter(|f| f.kind == "fill").collect();
    assert!(fills
        .iter()
        .any(|f| (f.h - 1.0 / 3.0).abs() < 0.01 && f.w > 300.0));
    let button = first
        .iter()
        .find(|f| f.kind == "frame" && f.w > 300.0 && f.h > 30.0)
        .expect("frame(maxWidth: .infinity) must widen the button");
    // The three circles are 12 x 12.
    assert_eq!(
        fills
            .iter()
            .filter(|f| (f.w - 12.0).abs() < 0.01 && (f.h - 12.0).abs() < 0.01)
            .count(),
        3
    );

    // Pixels (the headless frame is @3x): page, card, corner, button.
    let png = tiny_skia::Pixmap::load_png(out.join("cards1.png")).expect("png");
    let at = |x: f32, y: f32| {
        let p = png
            .pixel((x * 3.0) as u32, (y * 3.0) as u32)
            .expect("pixel");
        (p.red(), p.green(), p.blue())
    };
    let page = at(5.0, 300.0);
    assert!(
        (215..245).contains(&page.0),
        "light gray page, got {page:?}"
    );
    let card = find(first, "clip");
    let inside = at(card.x + 6.0, card.y + card.h / 2.0);
    assert!(
        inside.0 > 245 && inside.1 > 245 && inside.2 > 245,
        "white card, got {inside:?}"
    );
    let corner = png
        .pixel((card.x * 3.0) as u32 + 1, (card.y * 3.0) as u32 + 1)
        .expect("corner");
    assert!(
        corner.red() < 245,
        "cornerRadius must round the card, got {corner:?}"
    );
    let blue = at(button.x + 8.0, button.y + button.h / 2.0);
    assert!(blue.0 < 80 && blue.2 > 200, "blue button, got {blue:?}");
}

#[test]
fn ui_app_renders_controls_keeps_state_and_draws_symbols() {
    let Some((stdout, _out)) =
        build_and_run("fixtures/sim/05-ui/App.swift", "sim-e2e-ui", &|out| {
            format!(
                "shot:{};tapbutton:2;shot:{}",
                out.join("ui0.png").display(),
                out.join("ui1.png").display()
            )
        })
    else {
        return;
    };
    let shots = shots(&stdout);
    assert_eq!(shots.len(), 2, "two frames expected:\n{stdout}");
    let (first, second) = (texts_of(&shots[0].1), texts_of(&shots[1].1));
    for expected in [
        "Settings",
        "PROMPTER",
        "Focus line",
        "Speed",
        "Normal",
        "Row: 0",
    ] {
        assert!(
            first.iter().any(|t| t == expected),
            "{expected} in {first:?}"
        );
    }
    // @State survives the rebuild after the tap.
    assert!(second.iter().any(|t| t == "Row: 1"), "{second:?}");
    // Symbols are drawn by the engine (stand-in icons): no placeholder note.
    assert!(
        !stdout.contains("unsupported-symbol"),
        "symbols are drawn now:\n{stdout}"
    );
    assert!(
        stdout.contains("FRAME|symbol|") && stdout.contains("|play.fill"),
        "the play.fill symbol is a node:\n{stdout}"
    );
}

#[test]
fn framework_stubs_compile_compute_and_declare_themselves_stubs() {
    let Some((stdout, _)) = build_and_run(
        "fixtures/sim/04-frameworks/App.swift",
        "sim-e2e-frameworks",
        &|out| format!("shot:{}", out.join("frameworks.png").display()),
    ) else {
        return;
    };
    let shots = shots(&stdout);
    assert_eq!(shots.len(), 1, "one frame expected:\n{stdout}");
    assert_eq!(
        texts_of(&shots[0].1),
        [
            // Pure computation works for real.
            "cg: 12,23",
            "cmtime: 1.5",
            "uttype: true true",
            "cv: true 16",
            // Hardware and services are absent and say so.
            "av-camera: none",
            "av-auth: denied",
            "av-writer: fails as stub",
            "av-stub: true",
            "speech: none",
            "store: true photos: true",
            "nl: unknown",
            // UIKit values and view tree.
            "uikit: 0.5 17.0 1 20.0",
            "localized: Count 3",
        ]
    );
}

#[test]
fn swiftdata_app_fetches_filters_sorts_inserts_and_cascades() {
    let Some((stdout, _)) = build_and_run(
        "fixtures/sim/03-swiftdata/App.swift",
        "sim-e2e-swiftdata",
        &|out| {
            let shot = |n: u8| format!("shot:{}", out.join(format!("sd{n}.png")).display());
            format!(
                "{};tapbutton:0;{};tapbutton:1;{};tapbutton:2;{}",
                shot(0),
                shot(1),
                shot(2),
                shot(3)
            )
        },
    ) else {
        return;
    };
    let shots = shots(&stdout);
    assert_eq!(
        shots.len(),
        4,
        "four frames expected:
{stdout}"
    );
    let rows = |i: usize| texts_of(&shots[i].1);
    let buttons = ["Add", "Finish first", "Delete project"];
    let with = |head: &[&str]| -> Vec<String> {
        head.iter()
            .chain(buttons.iter())
            .map(|s| s.to_string())
            .collect()
    };
    // @Query: the open todos, highest priority first; the inverse of
    // Todo.project filled Project.tasks.
    assert_eq!(
        rows(0),
        with(&[
            "Projects: 1, linked: 2",
            "Taxes (3)",
            "Gym (2)",
            "Dishes (1)"
        ])
    );
    // insert + save shows up in the next frame, sorted in.
    assert_eq!(
        rows(1),
        with(&[
            "Projects: 1, linked: 2",
            "Extra (9)",
            "Taxes (3)",
            "Gym (2)",
            "Dishes (1)"
        ])
    );
    // Changing a property makes the predicate stop matching it.
    assert_eq!(
        rows(2),
        with(&[
            "Projects: 1, linked: 2",
            "Taxes (3)",
            "Gym (2)",
            "Dishes (1)"
        ])
    );
    // Deleting the project cascades to its todos; the unlinked one stays.
    assert_eq!(rows(3), with(&["Projects: 0, linked: 0", "Gym (2)"]));
}

#[test]
fn adapted_app_directory_builds_and_runs() {
    let Some((stdout, _)) = build_and_run("fixtures/sim/06-adapt", "sim-e2e-adapt", &|out| {
        format!("shot:{}", out.join("adapt.png").display())
    }) else {
        return;
    };
    let shots = shots(&stdout);
    assert_eq!(shots.len(), 1, "one frame expected:\n{stdout}");
    let texts = texts_of(&shots[0].1);
    for want in [
        "attributed: 0",
        "relative: 5 min. ago",
        "identifiable: Note",
        "context: false",
    ] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
}

#[test]
fn adapt_script_reports_every_rewrite_and_keeps_line_numbers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let staging = root.join("target/sim-adapt-staging");
    let run = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(root.join("runtime/adapt.ps1"))
        .arg("-Sources")
        .arg(root.join("fixtures/sim/06-adapt"))
        .arg("-Staging")
        .arg(&staging)
        .output()
        .expect("powershell");
    let log = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success(), "adapt failed:\n{log}");
    for want in [
        "adapted: Legacy.swift:8: #selector",
        "adapted: Legacy.swift:12: @objc",
        "adapted: Legacy.swift:15: Windows Foundation cannot subclass Bundle",
        "adapted: Legacy.swift:24: Windows Foundation has no empty NSAttributedString",
    ] {
        assert!(log.contains(want), "{want} in:\n{log}");
    }
    let original =
        std::fs::read_to_string(root.join("fixtures/sim/06-adapt/Legacy.swift")).expect("original");
    let staged = std::fs::read_to_string(staging.join("Legacy.swift")).expect("staged");
    assert_eq!(original.lines().count(), staged.lines().count());
    assert!(staged.contains(r#"selector: Selector("changed(_:)")"#));
    assert!(staged.contains("final class LocalizedBundle: OpenIOSBundleShim"));
    assert!(staged.contains(r#"NSAttributedString(string: "")"#));
    assert!(!staged.contains("@objc"));
    // The app's own sources are left alone.
    assert!(original.contains("#selector(changed(_:))"));
}
