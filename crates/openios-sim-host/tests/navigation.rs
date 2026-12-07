//! P7c: navigation and presentation chrome in the Swift runtime. Each test
//! compiles a fixture against the simulator's `SwiftUI` module and drives it
//! headless with a script, asserting the layout dump (`shot:`) after every
//! step: push and pop through `NavigationStack`, a `NavigationPath` binding,
//! `TabView` switching, and a sheet and an alert presented and dismissed.
//! Skipped when there is no Swift toolchain (or not on Windows).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// Serializes the runtime build; the module libraries are then copied per test.
static RUNTIME: Mutex<Option<PathBuf>> = Mutex::new(None);

fn swiftc_available() -> bool {
    Command::new("swiftc")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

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

fn build_script(root: &Path, app: &Path, out: &Path, profile: &Path, skip_runtime: bool) -> String {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(root.join("runtime/build.ps1"))
        .arg("-App")
        .arg(app)
        .arg("-Out")
        .arg(out)
        .arg("-HostDir")
        .arg(profile);
    if skip_runtime {
        cmd.arg("-SkipRuntime");
    }
    let build = cmd.output().expect("powershell");
    let log = String::from_utf8_lossy(&build.stdout).to_string();
    assert!(
        build.status.success(),
        "swift build failed:\n{log}\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    log
}

/// Builds `fixtures/sim/07-graph/<name>` and runs it with `script`.
/// Returns the stdout, or `None` without a Swift toolchain.
fn run(name: &str, script: &str) -> Option<String> {
    if !swiftc_available() {
        eprintln!("skipped: swiftc not found");
        return None;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let profile = profile_dir(&root);
    let mut cargo = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cargo.args([
        "build",
        "-q",
        "-p",
        "openios-sim-host",
        "-p",
        "openios-macros",
    ]);
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    assert!(
        cargo.status().expect("cargo").success(),
        "host build failed"
    );

    let base = profile.parent().expect("target").join("sim-navigation");
    let shared = base.join("runtime");
    let app = root.join(format!("fixtures/sim/07-graph/{name}/App.swift"));
    {
        let mut built = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
        if built.is_none() {
            std::fs::create_dir_all(&shared).expect("dir");
            build_script(&root, &app, &shared, &profile, false);
            *built = Some(shared.clone());
        }
    }
    let out = base.join(name);
    std::fs::create_dir_all(&out).expect("dir");
    for entry in std::fs::read_dir(&shared).expect("runtime dir").flatten() {
        let path = entry.path();
        let keep = matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("lib" | "swiftmodule" | "swiftdoc" | "swiftsourceinfo")
        );
        if keep {
            std::fs::copy(&path, out.join(entry.file_name())).expect("copy");
        }
    }
    build_script(&root, &app, &out, &profile, true);
    let shot = |n: &str| out.join(n).display().to_string();
    let script = script.replace("{shot}", &shot("shot.png"));
    let result = Command::new(out.join("app.exe"))
        .env("OPENIOS_SIM_HEADLESS", "1")
        .env("OPENIOS_SIM_TRACE", "1")
        .env("OPENIOS_SIM_SCRIPT", &script)
        .output()
        .expect("run app");
    let stdout = String::from_utf8_lossy(&result.stdout).to_string();
    assert!(
        result.status.success(),
        "app failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    println!("{stdout}");
    Some(stdout)
}

/// One node of a `shot:` dump: its kind, frame and text.
struct Node {
    kind: String,
    frame: [f32; 4],
    text: String,
}

/// The dumps of every `shot:` step, in order.
fn shots(stdout: &str) -> Vec<Vec<Node>> {
    let mut all: Vec<Vec<Node>> = Vec::new();
    for line in stdout.lines() {
        if line.starts_with("SHOT ") {
            all.push(Vec::new());
        } else if let Some(rest) = line.strip_prefix("FRAME|") {
            let parts: Vec<&str> = rest.splitn(6, '|').collect();
            if let (Some(dump), 6) = (all.last_mut(), parts.len()) {
                let number = |i: usize| parts[i].parse::<f32>().expect("number");
                dump.push(Node {
                    kind: parts[0].to_string(),
                    frame: [number(1), number(2), number(3), number(4)],
                    text: parts[5].to_string(),
                });
            }
        }
    }
    all
}

fn texts(dump: &[Node]) -> Vec<&str> {
    dump.iter()
        .filter(|n| n.kind == "text")
        .map(|n| n.text.as_str())
        .collect()
}

fn text_of<'a>(dump: &'a [Node], kind: &str) -> Option<&'a str> {
    dump.iter()
        .find(|n| n.kind == kind)
        .map(|n| n.text.as_str())
}

fn has_text(dump: &[Node], wanted: &str) -> bool {
    texts(dump).contains(&wanted)
}

/// Where the back button of a pushed page is: the middle of the bar's left end.
const BACK: &str = "tap:30,81";

#[test]
fn push_and_pop_through_navigation_links() {
    let step = "shot:{shot}";
    let script = [
        step,
        "tapbutton:0",
        step,
        "tapbutton:0",
        step,
        BACK,
        step,
        BACK,
        step,
    ]
    .join(";");
    let Some(out) = run("navstack", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 5, "{out}");

    // The root page: a bar with its title and no back button.
    assert!(has_text(&dumps[0], "Home body"), "{out}");
    assert_eq!(text_of(&dumps[0], "navpage"), Some("Home"));
    assert_eq!(text_of(&dumps[0], "navback"), None);

    // After the first link: the detail page, the back button names the root.
    assert!(has_text(&dumps[1], "Detail body") && !has_text(&dumps[1], "Home body"));
    assert_eq!(text_of(&dumps[1], "navpage"), Some("Details"));
    assert_eq!(text_of(&dumps[1], "navback"), Some("Home"));

    // Two levels deep: the back button names the page below.
    assert!(has_text(&dumps[2], "Deep body"));
    assert_eq!(text_of(&dumps[2], "navpage"), Some("Deep"));
    assert_eq!(text_of(&dumps[2], "navback"), Some("Details"));

    // The back button pops one level at a time.
    assert!(has_text(&dumps[3], "Detail body"));
    assert_eq!(text_of(&dumps[3], "navback"), Some("Home"));
    assert!(has_text(&dumps[4], "Home body"));
    assert_eq!(text_of(&dumps[4], "navback"), None);
}

#[test]
fn navigation_path_and_destinations() {
    // Button 0 pushes 7 through the path, button 1 is the value link.
    let step = "shot:{shot}";
    let script = [
        step,
        "tapbutton:0",
        step,
        BACK,
        step,
        "tapbutton:1",
        step,
        "tapbutton:0",
        step,
    ]
    .join(";");
    let Some(out) = run("navpath", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 5, "{out}");
    assert!(has_text(&dumps[0], "Depth 0"));
    assert!(has_text(&dumps[1], "Value 7"), "{out}");
    assert_eq!(text_of(&dumps[1], "navpage"), Some("Item 7"));
    assert_eq!(text_of(&dumps[1], "navback"), Some("Root"));
    assert!(has_text(&dumps[2], "Depth 0"), "back pops the path: {out}");
    assert!(has_text(&dumps[3], "Value 9"), "{out}");
    assert_eq!(text_of(&dumps[3], "navpage"), Some("Item 9"));
    // "Pop to root" empties the path from inside the destination.
    assert!(has_text(&dumps[4], "Depth 0"), "{out}");
    assert_eq!(text_of(&dumps[4], "navback"), None);
}

#[test]
fn tab_view_switches_on_tap() {
    // The tab bar is the bottom 49 pt of the content: tap each half of it.
    let step = "shot:{shot}";
    let script = [step, "tap:300,790", step, "tap:98,790", step].join(";");
    let Some(out) = run("tabs", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 3, "{out}");
    assert!(has_text(&dumps[0], "First screen"));
    assert_eq!(text_of(&dumps[0], "tabview"), Some("0"));
    let items: Vec<&str> = dumps[0]
        .iter()
        .filter(|n| n.kind == "tabitem")
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(items, ["One", "Two"]);
    assert!(has_text(&dumps[1], "Second screen") && !has_text(&dumps[1], "First screen"));
    assert_eq!(text_of(&dumps[1], "tabview"), Some("1"));
    assert!(has_text(&dumps[2], "First screen"));
    assert_eq!(text_of(&dumps[2], "tabview"), Some("0"));
}

#[test]
fn sheet_presents_and_dismisses() {
    // Button 0 opens the sheet; with the sheet up, button 1 is its Close button
    // (`tapbutton` taps the button's own spot in tree order). A tap outside the
    // sheet card (the dimmed top) dismisses it as well.
    let step = "shot:{shot}";
    let script = [
        step,
        "tapbutton:0",
        step,
        "tapbutton:1",
        step,
        "tapbutton:0",
        "tap:196,30",
        step,
    ]
    .join(";");
    let Some(out) = run("sheet", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 4, "{out}");
    assert!(has_text(&dumps[0], "Sheet closed"));
    assert_eq!(text_of(&dumps[0], "modal"), None);
    assert!(has_text(&dumps[1], "Sheet open") && has_text(&dumps[1], "Sheet body"));
    assert_eq!(text_of(&dumps[1], "modal"), Some("sheet"), "{out}");
    assert!(has_text(&dumps[2], "Sheet closed") && !has_text(&dumps[2], "Sheet body"));
    assert_eq!(text_of(&dumps[2], "modal"), None);
    assert!(has_text(&dumps[3], "Sheet closed"), "{out}");
}

#[test]
fn alert_presents_and_runs_the_chosen_action() {
    // In tree order: 0 is the page's Delete, then the alert's Cancel and Delete.
    let step = "shot:{shot}";
    let script = [
        step,
        "tapbutton:0",
        step,
        "tapbutton:1",
        step,
        "tapbutton:0",
        "tapbutton:2",
        step,
    ]
    .join(";");
    let Some(out) = run("alert", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 4, "{out}");
    assert!(has_text(&dumps[0], "Kept"));
    assert_eq!(text_of(&dumps[0], "dialog"), None);

    // Presented: a dim modal layer and a card with the title, message, buttons.
    assert_eq!(text_of(&dumps[1], "modal"), Some("alert"), "{out}");
    assert!(dumps[1].iter().any(|n| n.kind == "dialog"));
    for wanted in ["Delete it?", "This cannot be undone.", "Cancel", "Delete"] {
        assert!(has_text(&dumps[1], wanted), "{wanted}: {out}");
    }
    let card = dumps[1].iter().find(|n| n.kind == "dialog").expect("card");
    assert!((card.frame[2] - 270.0).abs() < 0.5, "alert width: {out}");

    // Cancel dismisses without running the destructive action.
    assert_eq!(text_of(&dumps[2], "modal"), None);
    assert!(has_text(&dumps[2], "Kept"));

    // Open again and choose Delete: the action runs and the alert closes.
    assert_eq!(text_of(&dumps[3], "modal"), None, "{out}");
    assert!(has_text(&dumps[3], "Deleted"), "{out}");
}

/// Counts pixels of `png` in rows `rows` that satisfy `test`.
fn count_pixels(
    png: &Path,
    rows: std::ops::Range<f32>,
    test: impl Fn(u8, u8, u8) -> bool,
) -> usize {
    let pixmap = tiny_skia::Pixmap::load_png(png).expect("png");
    let (w, h) = (pixmap.width() as usize, pixmap.height() as f32);
    let (from, to) = ((rows.start * h) as usize, (rows.end * h) as usize);
    pixmap
        .pixels()
        .chunks(w)
        .skip(from)
        .take(to - from)
        .flat_map(|row| row.iter())
        .filter(|p| test(p.red(), p.green(), p.blue()))
        .count()
}

#[test]
fn tint_reaches_the_tab_bar_and_the_back_button() {
    // After the link is tapped the page has a back button, and the tab bar
    // shows the selected tab: both take the `.tint` set on the TabView.
    let script = "tapbutton:0;wait:100;shot:{shot}";
    let Some(out) = run("tabtint", script) else {
        return;
    };
    let path = out
        .lines()
        .find_map(|l| l.strip_prefix("SHOT "))
        .expect("shot path");
    let png = Path::new(path.trim());
    let green = |r: u8, g: u8, b: u8| g > 140 && r < 90 && b < 110;
    let system_blue = |r: u8, g: u8, b: u8| r < 30 && (100..140).contains(&g) && b > 230;
    assert!(
        count_pixels(png, 0.0..0.18, green) > 50,
        "back button is green: {out}"
    );
    assert!(
        count_pixels(png, 0.88..1.0, green) > 50,
        "selected tab is green: {out}"
    );
    assert_eq!(
        count_pixels(png, 0.0..0.18, system_blue),
        0,
        "no system blue in the bar"
    );
    assert_eq!(
        count_pixels(png, 0.88..1.0, system_blue),
        0,
        "no system blue in the tab bar"
    );
}
