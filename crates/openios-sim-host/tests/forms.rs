//! P7d: lists, pickers and text input in the Swift runtime. Each test compiles
//! a fixture against the simulator's `SwiftUI` module and drives it headless
//! with a script, asserting the layout dump (`shot:`) after every step: typing
//! into a `TextField` and a `SecureField` (the `type:`, `key:` and `tapkey:`
//! script steps stand in for the host keyboard, which a test cannot press),
//! a segmented and a menu `Picker`, and scrolling a long `List`.
//! Skipped when there is no Swift toolchain (or not on Windows).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// Serializes the runtime build; the module libraries are then copied per test.
static RUNTIME: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Tests that run the same fixture share its build folder, so they take turns.
static TURN: Mutex<()> = Mutex::new(());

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
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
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

    let base = profile.parent().expect("target").join("sim-forms");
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

/// The value after `OFFSET|n|x|` of every `offset:` step, in order.
fn offsets(stdout: &str) -> Vec<f32> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix("OFFSET|"))
        .filter_map(|rest| rest.rsplit('|').next()?.parse().ok())
        .collect()
}

fn count(dump: &[Node], kind: &str) -> usize {
    dump.iter().filter(|n| n.kind == kind).count()
}

fn input_texts(dump: &[Node]) -> Vec<&str> {
    dump.iter()
        .filter(|n| n.kind == "textinput")
        .map(|n| n.text.as_str())
        .collect()
}

#[test]
fn typing_edits_a_text_field_and_shows_the_keyboard() {
    let step = "shot:{shot}";
    // Tap the name field, type, use the keys of the stand-in, move the caret and edit.
    let script = [
        step,
        "tapbutton:0",
        "type:ada lovelace",
        step,
        "tapkey:space",
        "tapkey:x",
        "key:delete",
        "key:left",
        "type:Q",
        step,
        "tapkey:done",
        step,
    ]
    .join(";");
    let Some(out) = run("forms", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 4, "{out}");

    // Before: no keyboard, both fields empty (the placeholder is drawn by the engine).
    assert_eq!(count(&dumps[0], "keyboard"), 0);
    assert_eq!(input_texts(&dumps[0]), ["", ""]);
    // Focused and typed: the keyboard stand-in is up (31 keys) and the binding follows.
    assert_eq!(count(&dumps[1], "keyboard"), 1, "{out}");
    assert_eq!(count(&dumps[1], "keycap"), 31, "{out}");
    assert_eq!(input_texts(&dumps[1])[0], "ada lovelace");
    assert!(has_text(&dumps[1], "Hello ada lovelace"), "{out}");
    // Space, x, delete leave "ada lovelace "; the caret went one left of the space: "Q" goes there.
    assert_eq!(input_texts(&dumps[2])[0], "ada lovelaceQ ", "{out}");
    assert!(has_text(&dumps[2], "Hello ada lovelaceQ "), "{out}");
    // The done key submits the field and puts the keyboard away.
    assert_eq!(count(&dumps[3], "keyboard"), 0, "{out}");
    assert_eq!(input_texts(&dumps[3])[0], "ada lovelaceQ ");
}

#[test]
fn a_secure_field_never_shows_what_was_typed() {
    let step = "shot:{shot}";
    let script = ["tapbutton:1", "type:pw1", step].join(";");
    let Some(out) = run("forms", &script) else {
        return;
    };
    let dump = &shots(&out)[0];
    let fields = input_texts(dump);
    assert_eq!(fields[0], "");
    // The dump masks the text like the screen does.
    assert_eq!(fields[1], "\u{2022}\u{2022}\u{2022}", "{out}");
    assert!(!out.contains("pw1"), "{out}");
}

#[test]
fn a_menu_picker_opens_a_popup_and_choosing_closes_it() {
    let step = "shot:{shot}";
    // Button 5 is the Size picker (the name and password fields, three segments, then it).
    // The popup's items are the buttons after it; the third is "L".
    let script = [
        step,
        "tapbutton:5",
        step,
        "tapbutton:8",
        step,
        "tapbutton:5",
        "tap:50,700",
        step,
    ]
    .join(";");
    let Some(out) = run("forms", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(dumps.len(), 4, "{out}");
    assert_eq!(count(&dumps[0], "menupopup"), 0);
    assert!(has_text(&dumps[0], "Color red size M"), "{out}");
    // Open: the popup layer is there with the three options, near the picker row.
    assert_eq!(count(&dumps[1], "menupopup"), 1, "{out}");
    let options: Vec<&str> = ["S", "M", "L"]
        .into_iter()
        .filter(|o| has_text(&dumps[1], o))
        .collect();
    assert_eq!(options, ["S", "M", "L"], "{out}");
    // Chosen: the binding changed and the popup is gone.
    assert_eq!(count(&dumps[2], "menupopup"), 0, "{out}");
    assert!(has_text(&dumps[2], "Color red size L"), "{out}");
    // Opened again and dismissed by a tap outside: nothing changed.
    assert_eq!(count(&dumps[3], "menupopup"), 0, "{out}");
    assert!(has_text(&dumps[3], "Color red size L"), "{out}");
}

#[test]
fn a_segmented_picker_selects_on_tap() {
    let step = "shot:{shot}";
    let script = [step, "tapbutton:3", step, "tapbutton:4", step].join(";");
    let Some(out) = run("forms", &script) else {
        return;
    };
    let dumps = shots(&out);
    assert_eq!(text_of(&dumps[0], "segmented"), Some("0"));
    assert_eq!(text_of(&dumps[1], "segmented"), Some("1"), "{out}");
    assert!(has_text(&dumps[1], "Color green size M"), "{out}");
    assert_eq!(text_of(&dumps[2], "segmented"), Some("2"), "{out}");
    assert!(has_text(&dumps[2], "Color blue size M"), "{out}");
}

#[test]
fn a_long_list_scrolls_and_stops_at_its_end() {
    let step = "shot:{shot}";
    let script = [
        "offset:0",
        "wheel:200,400,0,300",
        "offset:0",
        step,
        "wheel:200,400,0,50000",
        "offset:0",
    ]
    .join(";");
    let Some(out) = run("longlist", &script) else {
        return;
    };
    let seen = offsets(&out);
    assert_eq!(seen.len(), 3, "{out}");
    assert_eq!(seen[0], 0.0);
    assert_eq!(seen[1], 300.0);
    // The end of the content: 40 rows of 44 points in a card plus the margins, minus the screen
    // below the status bar (about 1041 on the default device).
    assert!(seen[2] > 900.0 && seen[2] < 1200.0, "{seen:?}");
    // After 300 points the first rows have left the screen and the later ones are in it.
    let dump = &shots(&out)[0];
    assert!(has_text(dump, "Row 10"), "{out}");
    let first = dump.iter().find(|n| n.text == "Row 0").expect("row 0");
    assert!(first.frame[1] + first.frame[3] < 0.0, "{:?}", first.frame);
}
