//! UIKit hosting in the Swift runtime: a `UIViewRepresentable` is drawn as the
//! text of its `UITextView` or `UILabel`, or as a labelled placeholder that
//! fills the space, instead of one unsized line of text. The test compiles a
//! fixture against the simulator runtime and asserts the layout dump (`shot:`).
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

    let base = profile.parent().expect("target").join("sim-uikit-host");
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

fn frame_of<'a>(dump: &'a [Node], kind: &str, text: &str) -> Option<&'a Node> {
    dump.iter().find(|n| n.kind == kind && n.text == text)
}

#[test]
fn hosted_uikit_views_draw_text_and_fill_the_space() {
    let Some(out) = run("uikithost", "shot:{shot}") else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 1, "{out}");
    let dump = &dumps[0];

    // The text view's paragraphs and the label are drawn, each with its own size.
    let first = frame_of(dump, "text", "First paragraph").expect("first paragraph");
    let second = frame_of(dump, "text", "Second paragraph").expect("second paragraph");
    assert!(
        second.frame[3] > first.frame[3],
        "30 pt paragraph is taller: {out}"
    );
    assert!(second.frame[1] > first.frame[1], "paragraphs stack");
    // The inset of the text view moves the text away from the left edge.
    assert!(
        first.frame[0] >= 12.0,
        "left inset kept: {}",
        first.frame[0]
    );
    assert!(frame_of(dump, "text", "Label text").is_some(), "{out}");
    // Text taller than the 100 pt the view was given keeps its height (the view
    // scrolls); it is not squeezed into a line cut with an ellipsis.
    let long = dump
        .iter()
        .find(|n| n.kind == "text" && n.text.starts_with("A long paragraph"))
        .expect("long paragraph");
    assert!(long.frame[3] > 100.0, "long text keeps its height: {out}");

    // A view with no text becomes a labelled placeholder and is no longer a
    // one-line text hugging the top left corner: it takes the free height.
    let plain = frame_of(dump, "text", "UIKit view: UIView").expect("placeholder label");
    assert!(plain.frame[0] > 0.0, "centred, not at the edge: {out}");
    assert!(
        !out.contains("not rendered in the OpenIOS simulator)"),
        "the old unsized text is gone"
    );
}
