//! P3b: the Swift runtime keeps a persistent view graph and sends scene
//! changes to the engine. Each test compiles a fixture against the simulator's
//! `SwiftUI` module and runs it headless with `OPENIOS_SIM_TRACE`, which prints
//! one `FRAME a|b|c` line (the texts) and one `COMMIT ops=.. bytes=..` line per
//! update. Skipped when there is no Swift toolchain (or not on Windows).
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

    let base = profile.parent().expect("target").join("sim-scene-graph");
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

/// The texts of every update, in order.
fn frames(stdout: &str) -> Vec<Vec<String>> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix("FRAME "))
        .map(|l| l.split('|').map(str::to_string).collect())
        .collect()
}

/// The `ops=` value of every update, in order.
fn ops(stdout: &str) -> Vec<usize> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix("COMMIT ops="))
        .filter_map(|l| l.split(' ').next()?.parse().ok())
        .collect()
}

fn last(stdout: &str) -> Vec<String> {
    frames(stdout).pop().expect("at least one frame")
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|t| t == wanted)
}

#[test]
fn t1_counter_tap_updates_the_text() {
    let Some(out) = run("counter", "tapbutton:0;tapbutton:0") else {
        return;
    };
    assert!(has(&frames(&out)[0], "Count: 0"));
    assert!(has(&last(&out), "Count: 2"), "{out}");
}

#[test]
fn t3_tap_changes_the_text_and_the_stack_stays_centred() {
    let Some(out) = run("tapcenter", "shot:{shot};tapbutton:0;shot:{shot}") else {
        return;
    };
    let stacks: Vec<Vec<f32>> = out
        .lines()
        .filter_map(|l| l.strip_prefix("FRAME|vstack|"))
        .map(|l| {
            l.split('|')
                .take(4)
                .map(|v| v.parse().expect("number"))
                .collect()
        })
        .collect();
    assert!(has(&last(&out), "Tall") && has(&last(&out), "Extra line"));
    // The first vstack of each shot is the root: x, y, w, h.
    let (a, b) = (&stacks[0], &stacks[stacks.len() / 2]);
    assert!(b[3] > a[3], "the stack grows: {a:?} -> {b:?}");
    assert!(
        ((a[1] + a[3] / 2.0) - (b[1] + b[3] / 2.0)).abs() < 1.0,
        "the stack stays centred: {a:?} -> {b:?}"
    );
}

#[test]
fn t4_task_and_async_after_update_without_a_trap() {
    let Some(out) = run("asynctask", "wait:400") else {
        return;
    };
    assert!(has(&last(&out), "later"), "{out}");
}

#[test]
fn t5_observable_model_in_state() {
    let Some(out) = run("observable", "tapbutton:0;tapbutton:0;tapbutton:0") else {
        return;
    };
    assert!(has(&last(&out), "Model: 3"), "{out}");
}

#[test]
fn t6_if_else_arms_reset_their_state() {
    // Button 0 is the arm's counter, button 1 flips the condition.
    let Some(out) = run(
        "ifelse",
        "tapbutton:0;tapbutton:0;tapbutton:1;tapbutton:0;tapbutton:1;shot:{shot}",
    ) else {
        return;
    };
    let all = frames(&out);
    let seen = |s: &str| all.iter().any(|f| has(f, s));
    assert!(seen("A 2"), "{out}");
    assert!(seen("B 0"), "the other arm starts fresh: {out}");
    assert!(seen("B 1"), "{out}");
    assert!(has(&last(&out), "A 0"), "A is rebuilt from scratch: {out}");
}

#[test]
fn child_state_survives_a_parent_update() {
    let Some(out) = run("nested", "tapbutton:0;tapbutton:1") else {
        return;
    };
    let end = last(&out);
    assert!(has(&end, "Parent 1") && has(&end, "Child 1"), "{out}");
}

#[test]
fn foreach_keeps_state_per_id_across_reorder_and_drops_removed() {
    // Buttons: rows 1..3, Reverse, Drop first.
    let Some(out) = run("foreach", "tapbutton:0;tapbutton:3;tapbutton:4") else {
        return;
    };
    let all = frames(&out);
    let reversed = all
        .iter()
        .find(|f| f.first().map(String::as_str) == Some("Row 3 taps 0"))
        .expect("the rows are reversed");
    assert_eq!(
        &reversed[..3],
        ["Row 3 taps 0", "Row 2 taps 0", "Row 1 taps 1"],
        "state follows the id after the reorder"
    );
    let end = last(&out);
    assert!(!end.iter().any(|t| t.starts_with("Row 3")), "{end:?}");
    assert!(has(&end, "Row 1 taps 1") && has(&end, "Row 2 taps 0"));
}

#[test]
fn an_update_without_changes_sends_nothing() {
    // `Same` writes the value it already has; the update diffs to no ops.
    let Some(out) = run("noop", "tapbutton:0;tapbutton:1;wait:100") else {
        return;
    };
    let ops = ops(&out);
    assert!(ops[0] > 0, "the first update creates the scene: {ops:?}");
    assert!(ops.contains(&0), "{ops:?}");
    assert_eq!(ops.iter().filter(|n| **n > 0).count(), 2, "{ops:?}");
}

#[test]
fn large_view_update_cost_is_reported() {
    let Some(out) = run("big", "tapbutton:0;tapbutton:0;wait:100") else {
        return;
    };
    for line in out.lines().filter(|l| l.starts_with("COMMIT ")) {
        println!("MEASURED {line}");
    }
    let all = ops(&out);
    assert!(all[0] > 1000, "a large first scene: {all:?}");
    assert!(all[1] < 20, "a tap changes only a few nodes: {all:?}");
}

/// The `OFFSET|n|x|y` lines of the `offset:n` script step, in order.
fn offsets(stdout: &str) -> Vec<(f32, f32)> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix("OFFSET|0|"))
        .map(|l| {
            let mut parts = l.split('|').map(|v| v.parse::<f32>().expect("number"));
            (parts.next().expect("x"), parts.next().expect("y"))
        })
        .collect()
}

#[test]
fn scroll_offset_is_engine_state_that_survives_updates() {
    // Wheel down 200 pt, tap the button (a state update), wheel far past the
    // end, then tap where the button was: it is scrolled out of the view.
    let Some(out) = run(
        "scroll",
        "wheel:100,300,0,200;offset:0;tapbutton:0;offset:0;wheel:100,300,0,100000;offset:0;tapbutton:0;wait:50",
    ) else {
        return;
    };
    let seen = offsets(&out);
    assert_eq!(seen.len(), 3, "{out}");
    assert_eq!(seen[0], (0.0, 200.0), "{out}");
    assert_eq!(
        seen[1],
        (0.0, 200.0),
        "the offset survives a state update: {out}"
    );
    assert!(
        seen[2].1 > 1500.0 && seen[2].1 < 2400.0,
        "clamped to the content: {out}"
    );
    assert!(
        has(&last(&out), "Count: 1"),
        "the second tap hit nothing: {out}"
    );
}

/// One `FRAME|kind|x|y|w|h|text` line of a `shot:` step.
#[derive(Debug, Clone)]
struct Placed {
    kind: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// The placed nodes of every `shot:` step, in tree order.
fn shots(stdout: &str) -> Vec<Vec<Placed>> {
    let mut out: Vec<Vec<Placed>> = Vec::new();
    for line in stdout.lines() {
        if line.starts_with("SHOT ") {
            out.push(Vec::new());
        } else if let (Some(rest), Some(shot)) = (line.strip_prefix("FRAME|"), out.last_mut()) {
            let part: Vec<&str> = rest.split('|').collect();
            if part.len() >= 5 {
                let n = |i: usize| part[i].parse::<f32>().expect("number");
                shot.push(Placed {
                    kind: part[0].to_string(),
                    x: n(1),
                    y: n(2),
                    w: n(3),
                    h: n(4),
                });
            }
        }
    }
    out
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.4
}

#[test]
fn geometry_reader_settles_in_two_rounds_and_follows_a_resize() {
    // Build (zero proxy), then the engine reports 200 x 100 and the content is
    // rebuilt: two updates. The tap widens the frame: the content is built for
    // the old size first, then for the new one.
    let Some(out) = run("geometry", "tapbutton:0;wait:50") else {
        return;
    };
    let all = frames(&out);
    let size = |frame: &Vec<String>| frame.first().cloned().unwrap_or_default();
    assert_eq!(size(&all[0]), "W 0 H 0", "{out}");
    assert_eq!(size(&all[1]), "W 200 H 100", "settled in two rounds: {out}");
    assert!(has(&all[1], "S 0 0"), "inside the safe area: {out}");
    let sizes: Vec<String> = all.iter().map(size).collect();
    let widest = sizes.iter().position(|s| s == "W 300 H 100");
    assert!(
        widest.is_some_and(|i| i >= 2),
        "follows the resize: {sizes:?}"
    );
    assert!(
        sizes.len() <= 8,
        "no runaway rebuilding (cap is 8 rounds per update): {sizes:?}"
    );
}

#[test]
fn custom_layout_runs_in_swift_and_follows_its_own_properties() {
    let Some(out) = run("layout", "shot:{shot};tapbutton:0;shot:{shot}") else {
        return;
    };
    let both = shots(&out);
    assert_eq!(both.len(), 2, "{out}");
    let row = |shot: &Vec<Placed>| shot.iter().find(|p| p.kind == "customlayout").cloned();
    let first = row(&both[0]).expect("a custom layout");
    // 40 + 10 + 60 + 10 + (10 + 4 + 10) wide, 30 high.
    assert!(near(first.w, 144.0) && near(first.h, 30.0), "{first:?}");
    // The three subviews: the two colors and the inner row, in a line.
    let fills: Vec<&Placed> = both[0]
        .iter()
        .filter(|p| p.kind == "fill" && p.y >= first.y - 1.0 && p.y <= first.y + 31.0)
        .collect();
    assert!(near(fills[0].x, first.x), "{fills:?}");
    assert!(near(fills[1].x, first.x + 50.0), "{fills:?}");
    // Left-center anchored: a 20 high color sits in the middle of the 30.
    assert!(near(fills[0].y, first.y + 5.0), "{fills:?}");
    // The inner custom layout nests (Rust -> Swift -> Rust -> Swift).
    let inner: Vec<&Placed> = both[0]
        .iter()
        .filter(|p| p.kind == "customlayout")
        .collect();
    assert_eq!(inner.len(), 2, "{out}");
    assert!(near(inner[1].x, first.x + 120.0), "{inner:?}");
    assert!(near(inner[1].w, 24.0), "{inner:?}");
    // A changed property of the layout value lays out again.
    let second = row(&both[1]).expect("a custom layout");
    assert!(near(second.w, 184.0), "{second:?}");
}
