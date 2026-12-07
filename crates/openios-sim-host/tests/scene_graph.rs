//! P3b: the Swift runtime keeps a persistent view graph and sends scene
//! changes to the engine. Each test compiles a fixture against the simulator's
//! `SwiftUI` module and runs it headless with `OPENIOS_SIM_TRACE`, which prints
//! one `FRAME a|b|c` line (the texts) and one `COMMIT ops=.. bytes=..` line per
//! update. Skipped when there is no Swift toolchain (or not on Windows).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// Tests of the `scroll` fixture share its output folder: one at a time.
static SCROLL: Mutex<()> = Mutex::new(());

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
    let _only = SCROLL.lock().unwrap_or_else(|e| e.into_inner());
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

/// The `SHOT <path>` sections of the output: the path and its `FRAME|kind|x|y|w|h|text` rows.
fn shot_frames(stdout: &str) -> Vec<(String, Vec<Vec<String>>)> {
    let mut shots: Vec<(String, Vec<Vec<String>>)> = Vec::new();
    for line in stdout.lines() {
        if let Some(path) = line.strip_prefix("SHOT ") {
            shots.push((path.trim().to_string(), Vec::new()));
        } else if let Some(row) = line.strip_prefix("FRAME|") {
            if let Some(last) = shots.last_mut() {
                last.1.push(row.split('|').map(str::to_string).collect());
            }
        }
    }
    shots
}

/// The first row of `kind`: `[kind, x, y, w, h, text]`.
fn first_of<'a>(rows: &'a [Vec<String>], kind: &str) -> &'a Vec<String> {
    rows.iter()
        .find(|row| row[0] == kind)
        .unwrap_or_else(|| panic!("no {kind} in {rows:?}"))
}

fn number(text: &str) -> f32 {
    text.parse().expect("number")
}

/// The pixel at (x, y) points of a headless shot (3 pixels per point).
fn pixel_at(path: &str, x: f32, y: f32) -> (u8, u8, u8) {
    let bytes = std::fs::read(path).expect("shot");
    let pixmap = tiny_skia::Pixmap::decode_png(&bytes).expect("png");
    let p = pixmap
        .pixel((x * 3.0) as u32, (y * 3.0) as u32)
        .expect("inside");
    (p.red(), p.green(), p.blue())
}

#[test]
fn controls_react_to_taps_and_drags_and_the_engine_draws_them() {
    let script = "shot:{shot}.0.png;dump:{shot}.a.json;tapbutton:0;shot:{shot}.1.png;\
                  dump:{shot}.b.json;dragbutton:1,0.2,0.5;shot:{shot}.2.png;\
                  tapbutton:3;tapbutton:3;tapbutton:2;wait:50;shot:{shot}.3.png";
    let Some(out) = run("controls", script) else {
        return;
    };
    let shots = shot_frames(&out);
    assert_eq!(shots.len(), 4, "{out}");
    // The Toggle: its switch is off, then on after the tap, and the text and the
    // dump (the text got shorter) change with it.
    let switch = |n: usize| first_of(&shots[n].1, "switch").clone();
    assert_eq!(switch(0)[5], "off");
    assert_eq!(switch(1)[5], "on");
    let (x, y, w, h) = (
        number(&switch(1)[1]),
        number(&switch(1)[2]),
        number(&switch(1)[3]),
        number(&switch(1)[4]),
    );
    assert_eq!((w, h), (51.0, 31.0));
    // Left of the knob: grey when off, system green when on.
    let track = |n: usize| pixel_at(&shots[n].0, x + 8.0, y + h / 2.0);
    assert_ne!(track(0), (0x34, 0xC7, 0x59), "off is not green");
    let on = track(1);
    assert!(
        on.1 > 180 && on.0 < 90,
        "the on switch is green, got {on:?}"
    );
    let base = shots[0].0.trim_end_matches(".0.png").to_string();
    let dump = |name: &str| std::fs::read_to_string(format!("{base}.{name}.json")).unwrap();
    assert_ne!(dump("a"), dump("b"), "the dump changes after the tap");
    assert!(
        dump("b").contains("\"kind\": \"Switch\""),
        "the engine placed a Switch"
    );
    assert!(
        has(&frames(&out)[0], "State: off") && frames(&out).iter().any(|f| has(f, "State: on"))
    );
    // The Slider: a drag to the middle sets the binding through the engine's frame.
    let level = frames(&out)
        .iter()
        .flat_map(|f| f.iter())
        .find_map(|t| {
            t.strip_prefix("Level ")?
                .parse::<i32>()
                .ok()
                .filter(|v| *v > 0)
        })
        .unwrap_or_else(|| panic!("no level after the drag:\n{out}"));
    assert!((48..=51).contains(&level), "level {level}");
    assert_eq!(first_of(&shots[2].1, "slider")[0], "slider");
    // The Stepper: + twice, - once.
    assert!(has(&last(&out), "Count 1"), "{:?}", last(&out));
    // A Label is a symbol and a text; a name without a stand-in is reported.
    assert!(shots[0]
        .1
        .iter()
        .any(|row| row[0] == "symbol" && row[5] == "house"));
    assert!(out.contains("NOTE|layout|warning[OI3060]"), "{out}");
}

/// The `TICK|clock_ms|active` lines of the `tick:ms` script step, in order.
fn ticks(stdout: &str) -> Vec<(u64, u32)> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix("TICK|"))
        .map(|l| {
            let (clock, active) = l.split_once('|').expect("two fields");
            (clock.parse().expect("ms"), active.parse().expect("flag"))
        })
        .collect()
}

fn close(seen: f32, want: f32, eps: f32) {
    assert!(
        (seen - want).abs() <= eps,
        "{seen} is not within {eps} of {want}"
    );
}

#[test]
fn scroll_inertia_runs_on_the_script_clock_without_the_app() {
    let _only = SCROLL.lock().unwrap_or_else(|e| e.into_inner());
    // Press at y 600, move up 100 pt in 100 ms (1 pt/ms) and let go: the content
    // follows (offset 84 at the release: the drag claims after 16 pt and tracks
    // from there), then a fling: 84 + 90.63 at +100 ms, 84 + 315.93 at +500 ms,
    // at rest (on a device pixel) after 2.3 s. The ticks move a clock the script
    // owns; the button under the press is not tapped.
    let Some(out) = run(
        "scroll",
        "swipe:200,600,200,500,100;offset:0;tick:100;offset:0;tick:400;offset:0;tick:3000;offset:0;wait:50",
    ) else {
        return;
    };
    let seen = offsets(&out);
    assert_eq!(seen.len(), 4, "{out}");
    close(seen[0].1, 84.0, 0.01);
    close(seen[1].1, 84.0 + 90.63, 0.05);
    close(seen[2].1, 84.0 + 315.93, 0.05);
    close(seen[3].1, 84.0 + 494.5, 0.2);
    assert!(seen.iter().all(|o| o.0 == 0.0));
    assert_eq!(
        ticks(&out),
        vec![(200, 1), (600, 1), (3600, 0)],
        "motion is active until it settles: {out}"
    );
    // No Swift call per frame: the swipe causes the one update that follows a
    // pointer event, the ticks cause none, and nothing was committed again.
    assert_eq!(frames(&out).len(), 2, "{out}");
    assert!(has(&last(&out), "Count: 0"), "the press was no tap: {out}");
    assert_eq!(ops(&out).iter().filter(|n| **n > 0).count(), 1, "{out}");
}

#[test]
fn dragging_past_the_top_rubber_bands_and_springs_back() {
    let _only = SCROLL.lock().unwrap_or_else(|e| e.into_inner());
    // Press at y 300, pull down 200 pt in 100 ms, hold 300 ms (no fling), let go.
    // The view shows 168 pt of pull (from the claim) as a rubber band (a
    // negative offset, -82.37 for a 759 pt view) and returns to 0 by itself.
    let Some(out) = run(
        "scroll",
        "swipe:200,300,200,500,100,300;offset:0;tick:100;offset:0;tick:2000;offset:0;wait:50",
    ) else {
        return;
    };
    let seen = offsets(&out);
    assert_eq!(seen.len(), 3, "{out}");
    close(seen[0].1, -82.37, 0.05);
    assert!(seen[1].1 > seen[0].1 && seen[1].1 < 0.0, "{seen:?}");
    assert_eq!(seen[2], (0.0, 0.0), "{out}");
    assert_eq!(ticks(&out), vec![(500, 1), (2500, 0)], "{out}");
}

#[test]
fn the_picture_at_a_fixed_tick_is_the_same_every_run() {
    let _only = SCROLL.lock().unwrap_or_else(|e| e.into_inner());
    // Fixed ticks give fixed pixels, and a fling in progress differs from the
    // picture at rest.
    let script = |tick: u32| format!("swipe:200,600,200,500,100;tick:{tick};shot:{{shot}};wait:50");
    let shot_path = |name: &str| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        profile_dir(&root)
            .parent()
            .expect("target")
            .join("sim-scene-graph")
            .join(name)
            .join("shot.png")
    };
    let mut pictures = Vec::new();
    for tick in [150, 150, 3000] {
        let Some(_) = run("scroll", &script(tick)) else {
            return;
        };
        pictures.push(std::fs::read(shot_path("scroll")).expect("shot.png"));
    }
    assert_eq!(pictures[0], pictures[1], "same tick, same pixels");
    assert_ne!(
        pictures[0], pictures[2],
        "a fling in progress is not at rest"
    );
}

/// Left and right edge (points) of the red pixels on the row at `y` points of a
/// headless shot, and the colour of the middle one.
fn red_run(path: &str, y: f32) -> Option<(f32, f32, (u8, u8, u8))> {
    let bytes = std::fs::read(path).expect("shot");
    let pixmap = tiny_skia::Pixmap::decode_png(&bytes).expect("png");
    let row = (y * 3.0) as u32;
    let red: Vec<u32> = (0..pixmap.width())
        .filter(|&x| {
            let p = pixmap.pixel(x, row).expect("inside");
            p.red() >= 200
                && p.red().saturating_sub(p.green()) > 50
                && p.red().saturating_sub(p.blue()) > 50
        })
        .collect();
    let (first, last) = (*red.first()?, *red.last()?);
    let mid = pixmap.pixel((first + last) / 2, row).expect("inside");
    Some((
        first as f32 / 3.0,
        (last + 1) as f32 / 3.0,
        (mid.red(), mid.green(), mid.blue()),
    ))
}

#[test]
fn a_tap_in_with_animation_moves_the_square_between_the_two_states() {
    // The button toggles `moved` in `withAnimation(.linear(duration: 1))`: the
    // square goes 200 pt right, fades to 0.4 and shrinks to half. Nothing shows
    // of it before the first tick (the headless clock starts at the commit),
    // the ticks move the clock, and the end is the end state.
    let script = "shot:{shot}.0.png;tapbutton:0;shot:{shot}.1.png;tick:500;shot:{shot}.2.png;\
                  tick:600;shot:{shot}.3.png;wait:50";
    let Some(out) = run("anim", script) else {
        return;
    };
    let shots = shot_frames(&out);
    assert_eq!(shots.len(), 4, "{out}");
    assert_eq!(
        ticks(&out),
        vec![(500, 1), (1100, 0)],
        "animating, then idle: {out}"
    );
    let square = |n: usize| {
        let row = shots[n]
            .1
            .iter()
            .find(|row| row[0] == "fill" && (number(&row[3]) - 80.0).abs() < 0.1)
            .unwrap_or_else(|| panic!("no square in {:?}", shots[n].1));
        (number(&row[1]), number(&row[2]), number(&row[4]))
    };
    // The layout is the committed state: at the start, then the end, for good.
    let (x0, y0, h0) = square(0);
    let (x1, _, _) = square(1);
    assert!((x1 - x0 - 200.0).abs() < 0.5, "{x0} -> {x1}");
    let y = y0 + h0 / 2.0;
    let run_of = |n: usize| red_run(&shots[n].0, y).unwrap_or_else(|| panic!("no red in shot {n}"));
    let (l0, r0, c0) = run_of(0);
    let (l1, r1, c1) = run_of(1);
    let (l2, r2, c2) = run_of(2);
    let (l3, r3, c3) = run_of(3);
    // Start: 80 wide, solid. End (and before the first tick): 40 wide at 200 more, 0.4 opaque.
    assert!(
        (r0 - l0 - 80.0).abs() < 1.0 && c0 == (255, 59, 48),
        "{l0} {r0} {c0:?}"
    );
    for (l, r, c) in [(l1, r1, c1), (l3, r3, c3)] {
        assert!((r - l - 40.0).abs() < 1.0, "{l} {r}");
        assert!(
            ((l + r) / 2.0 - ((l0 + r0) / 2.0 + 200.0)).abs() < 1.0,
            "{l} {r}"
        );
        assert!(c.1 > 130, "faded to 0.4: {c:?}");
    }
    assert_eq!((l1, r1), (l3, r3), "the end state is the same picture");
    // Half way (linear, 500 ms): 100 pt on, 60 wide, 0.7 opaque.
    let centre = |l: f32, r: f32| (l + r) / 2.0;
    assert!(
        (centre(l2, r2) - centre(l0, r0) - 100.0).abs() < 1.5,
        "{l2} {r2}"
    );
    assert!((r2 - l2 - 60.0).abs() < 1.5, "{l2} {r2}");
    assert!((i32::from(c2.1) - 118).abs() < 8, "0.7 opaque, got {c2:?}");
}

#[test]
fn transitions_and_animation_with_a_value_play_by_tick() {
    // A view that is inserted moves in from the leading edge and fades in; the
    // same view going away reverses it. `.animation(_, value:)` fades the green
    // square when its value changes, with no `withAnimation`.
    let script = "tapbutton:0;tick:200;shot:{shot}.0.png;tick:900;shot:{shot}.1.png;\
                  tapbutton:0;tick:300;shot:{shot}.2.png;tick:800;shot:{shot}.3.png;\
                  tapbutton:1;tick:500;shot:{shot}.4.png;tick:600;shot:{shot}.5.png;wait:50";
    let Some(out) = run("animtransition", script) else {
        return;
    };
    let shots = shot_frames(&out);
    assert_eq!(shots.len(), 6, "{out}");
    let blue = |n: usize| {
        let (l, r, c) = blue_run(&shots[n].0)?;
        Some((l, r, c))
    };
    // 200 ms into a 1 s ease-in-out: barely started, mostly transparent.
    let early = blue(0).expect("blue 0");
    let done = blue(1).expect("blue 1");
    assert!(
        early.0 < done.0 - 60.0,
        "still off to the left: {early:?} {done:?}"
    );
    assert!(early.2 .0 > 200, "faint: {:?}", early.2);
    assert!(
        done.2 .2 > 240 && done.2 .0 < 20,
        "solid blue: {:?}",
        done.2
    );
    // On the way out, the view is still there (a ghost) and then gone.
    assert!(blue(2).is_some(), "removal in progress");
    assert!(blue(3).is_none(), "removed");
    // `.animation(value:)`: half faded at 500 ms of a linear second, then 0.2.
    let green_at = |n: usize| green_run(&shots[n].0).expect("green").2;
    let (half, end) = (green_at(4), green_at(5));
    assert!(
        (half.1 as i32 - 215).abs() < 12,
        "0.6 opaque green, got {half:?}"
    );
    assert!(end.0 > 180, "0.2 opaque green, got {end:?}");
}

/// The blue square: left edge, right edge and middle pixel on the row of its centre.
fn blue_run(path: &str) -> Option<(f32, f32, (u8, u8, u8))> {
    colour_run(path, |p| {
        p.blue() > 200 && p.blue().saturating_sub(p.red()) > 8
    })
}

fn green_run(path: &str) -> Option<(f32, f32, (u8, u8, u8))> {
    colour_run(path, |p| {
        let (r, g, b) = (
            i32::from(p.red()),
            i32::from(p.green()),
            i32::from(p.blue()),
        );
        g > r + 20 && g > b + 20 && g > 100
    })
}

/// The widest run of pixels matching `is` over every row of the shot (points); runs
/// narrower than 20 points are text, not the square.
fn colour_run(
    path: &str,
    is: impl Fn(tiny_skia::PremultipliedColorU8) -> bool,
) -> Option<(f32, f32, (u8, u8, u8))> {
    let bytes = std::fs::read(path).expect("shot");
    let pixmap = tiny_skia::Pixmap::decode_png(&bytes).expect("png");
    let (w, h) = (pixmap.width(), pixmap.height());
    let mut best: Option<(u32, u32, u32)> = None;
    for y in (0..h).step_by(3) {
        let mut x = 0;
        while x < w {
            if is(pixmap.pixel(x, y).expect("inside")) {
                let start = x;
                while x < w && is(pixmap.pixel(x, y).expect("inside")) {
                    x += 1;
                }
                if x - start >= 60 && best.is_none_or(|b| x - start > b.1 - b.0) {
                    best = Some((start, x, y));
                }
            } else {
                x += 1;
            }
        }
    }
    let (l, r, y) = best?;
    let mid = pixmap.pixel((l + r) / 2, y).expect("inside");
    Some((
        l as f32 / 3.0,
        r as f32 / 3.0,
        (mid.red(), mid.green(), mid.blue()),
    ))
}
