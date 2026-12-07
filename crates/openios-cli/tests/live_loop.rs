//! `openios live --run`, driven through its control channel.
//!
//! The real thing: the app is compiled with swiftc against the simulator
//! runtime, runs as its own process and talks to `openios live` over the
//! pipe. No window is opened (`--no-window`); every step goes through the
//! JSON-line commands on stdin/stdout. The test needs Windows and a Swift
//! toolchain and is skipped without them. A pointer event on a real window is
//! not covered here (a script cannot click a window).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Generous: the first build compiles the whole runtime.
const FIRST_BUILD: Duration = Duration::from_secs(420);
const STEP: Duration = Duration::from_secs(120);

const SOURCE: &str = r#"import SwiftUI

struct Counter: View {
    @State private var count = 0
    @State private var rows: [String] = []
    var body: some View {
        VStack {
            Text("count \(count)")
            Button("inc") { count += 1; rows.append("r\(count)") }
            Text("rows \(rows.count)")
        }
    }
}

@main struct LiveApp: App {
    var body: some Scene { WindowGroup { Counter() } }
}
"#;

/// A running `openios live`, killed when dropped.
struct Live {
    child: Child,
    lines: Receiver<String>,
    next: u64,
    /// What `openios live` wrote to stderr (build and start problems), so a
    /// failed step can say why.
    log: PathBuf,
}

impl Live {
    fn start(project: &Path, state: &Path) -> Self {
        let log = state.with_extension("stderr.txt");
        let stderr = std::fs::File::create(&log).expect("create the stderr log");
        let mut child = Command::new(env!("CARGO_BIN_EXE_openios"))
            .args(["live"])
            .arg(project)
            .args(["--run", "--no-window", "--control", "--state-dir"])
            .arg(state)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .expect("start openios live");
        let stdout = child.stdout.take().expect("stdout");
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            next: 0,
            log,
        }
    }

    /// The tail of what `openios live` printed to stderr.
    fn stderr_tail(&self) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let from = text.len().saturating_sub(3000);
        text[text.ceil_char_boundary(from)..].to_string()
    }

    /// Sends one command and returns its answer.
    fn ask(&mut self, mut command: Value, timeout: Duration) -> Value {
        self.next += 1;
        command["id"] = json!(self.next);
        let stdin = self.child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{command}").expect("write the command");
        stdin.flush().expect("flush");
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.lines.recv_timeout(left).unwrap_or_else(|_| {
                panic!(
                    "no answer to {command}; stderr:
{}",
                    self.stderr_tail()
                )
            });
            let answer: Value = serde_json::from_str(&line).expect("an answer is JSON");
            if answer["id"] == command["id"] {
                return answer;
            }
        }
    }

    fn ok(&mut self, command: Value, timeout: Duration) -> Value {
        let answer = self.ask(command.clone(), timeout);
        assert_eq!(
            answer["ok"],
            true,
            "{command} -> {answer}; stderr:
{}",
            self.stderr_tail()
        );
        answer
    }

    fn state(&mut self) -> Value {
        self.ok(json!({"cmd": "state"}), STEP)["state"].clone()
    }

    fn wait(&mut self, phase: &str, after_seq: u64, timeout: Duration) -> Value {
        self.ok(
            json!({"cmd": "wait", "phase": phase, "after_seq": after_seq,
                   "timeout_ms": timeout.as_millis() as u64}),
            timeout + Duration::from_secs(10),
        )
    }

    /// What the newest app reported about its state: (kept, lost). The report
    /// follows the first frame, so this waits for it.
    fn restored(&mut self) -> (u64, u64) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let state = self.state();
            let report = &state["run"]["state"];
            if let (Some(kept), Some(lost)) = (
                report["restored_kept"].as_u64(),
                report["restored_lost"].as_u64(),
            ) {
                return (kept, lost);
            }
            assert!(
                Instant::now() < end,
                "the app never reported its state: {state}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn screenshot(&mut self, path: &Path) -> Vec<u8> {
        self.ok(
            json!({"cmd": "screenshot", "path": path.display().to_string()}),
            STEP,
        );
        std::fs::read(path).expect("the screenshot file")
    }

    /// The center of the first button of the frame on screen.
    fn button(&mut self) -> (f64, f64) {
        let dump = self.ok(json!({"cmd": "dump"}), STEP);
        assert_eq!(dump["source"], "app", "{dump}");
        let frame = first_button(&dump["layout"]).expect("a button in the layout");
        (
            frame["x"].as_f64().unwrap() + frame["w"].as_f64().unwrap() / 2.0,
            frame["y"].as_f64().unwrap() + frame["h"].as_f64().unwrap() / 2.0,
        )
    }

    fn tap(&mut self, (x, y): (f64, f64)) {
        self.ok(json!({"cmd": "tap", "x": x, "y": y}), STEP);
    }

    fn quit(mut self) {
        let _ = self.ask(json!({"cmd": "quit"}), STEP);
        let _ = self.child.wait();
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn first_button(node: &Value) -> Option<Value> {
    if node["kind"] == "Button" {
        return Some(node["frame"].clone());
    }
    if let Some(found) = node["children"]
        .as_array()
        .and_then(|children| children.iter().find_map(first_button))
    {
        return Some(found);
    }
    if node["root"].is_object() {
        return first_button(&node["root"]);
    }
    None
}

fn swiftc_available() -> bool {
    Command::new("swiftc")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// `openios live` finds the simulator host beside the executable.
fn ensure_host() {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_openios"));
    let dir = exe.parent().expect("exe dir");
    if dir.join("openios_sim_host.dll.lib").is_file() {
        return;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "-q", "-p", "openios-sim-host"])
        .status()
        .expect("run cargo");
    assert!(built.success(), "cannot build the simulator host");
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("live-loop-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

#[test]
fn rebuilds_keep_state_and_a_failed_build_keeps_the_old_app() {
    if !cfg!(windows) || !swiftc_available() {
        eprintln!("skipped: needs Windows and swiftc");
        return;
    }
    ensure_host();
    let root = temp_dir("all");
    let project = root.join("project");
    let state_dir = root.join("state");
    std::fs::create_dir_all(&project).unwrap();
    let file = project.join("App.swift");
    std::fs::write(&file, SOURCE).unwrap();
    let shot = |n: &str| root.join(format!("{n}.png"));

    let mut live = Live::start(&project, &state_dir);

    // The real app comes up and answers for itself.
    let first = live.wait("running", 0, FIRST_BUILD);
    let mut seq = first["seq"].as_u64().unwrap();
    let initial = live.screenshot(&shot("initial"));
    let button = live.button();

    // Two taps: the state of the app changes and the picture follows.
    live.tap(button);
    live.tap(button);
    let tapped = live.screenshot(&shot("tapped"));
    assert_ne!(tapped, initial, "tapping changed nothing");

    // An edit that does not change the picture: the state comes back.
    std::fs::write(&file, SOURCE.replace("rows.append(", "_ = 0; rows.append(")).unwrap();
    let saved = Instant::now();
    let edited = live.wait("running", seq, STEP);
    println!("save -> new app pixels: {:?}", saved.elapsed());
    seq = edited["seq"].as_u64().unwrap();
    assert_eq!(live.state()["mode"], "run");
    let (kept, lost) = live.restored();
    assert!(kept >= 2 && lost == 0, "kept {kept}, lost {lost}");
    // The banner that reports the restore covers the bottom for a few
    // seconds; once it is gone the picture is the one from before the restart.
    let end = Instant::now() + Duration::from_secs(15);
    while live.screenshot(&shot("restored")) != tapped {
        assert!(
            Instant::now() < end,
            "the new app does not show the old state"
        );
        std::thread::sleep(Duration::from_millis(250));
    }

    // A half-written file: the old app stays, takes input and shows errors.
    std::fs::write(&file, SOURCE.replace("Button(", "Buttonx(")).unwrap();
    let failed = live.wait("failed", seq, STEP);
    seq = failed["seq"].as_u64().unwrap();
    let state = live.state();
    assert_eq!(state["run"]["app_running"], true, "{state}");
    let errors = state["diagnostics"].as_array().unwrap();
    assert!(
        errors.iter().any(|d| d["source"] == "swiftc"
            && d["severity"] == "error"
            && d["file"].as_str().is_some_and(|f| f.ends_with("App.swift"))
            && d["line"].as_u64().unwrap_or(0) > 0),
        "{state}"
    );
    live.tap(button);
    assert_ne!(live.screenshot(&shot("failed")), tapped);

    // Fixed: the state of the old app (three taps by now) is still there.
    std::fs::write(&file, SOURCE).unwrap();
    let fixed = live.wait("running", seq, STEP);
    seq = fixed["seq"].as_u64().unwrap();
    let (kept, lost) = live.restored();
    assert!(kept >= 2 && lost == 0, "kept {kept}, lost {lost}");

    // A renamed view cannot get its state back, and the run says so.
    std::fs::write(&file, SOURCE.replace("Counter", "CounterRenamed")).unwrap();
    live.wait("running", seq, STEP);
    let (kept, lost) = live.restored();
    assert!(kept == 0 && lost >= 2, "kept {kept}, lost {lost}");
    let fresh = live.screenshot(&shot("renamed"));
    // The same view with its state gone: the count is back at zero (the
    // banner covers the bottom only).
    assert_ne!(fresh, tapped);

    live.quit();
    let _ = std::fs::remove_dir_all(&root);
}

const LONG_LIST: &str = r#"import SwiftUI

struct Rows: View {
    @State private var taps = 0
    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                ForEach(0..<60, id: \.self) { i in
                    Text("row \(i)").frame(height: 50)
                }
                Button("tap \(taps)") { taps += 1 }
            }
        }
    }
}

@main struct ListApp: App {
    var body: some Scene { WindowGroup { Rows() } }
}
"#;

/// The offset of the first scroll region in the answer of a `wheel`/`swipe`.
fn scrolled_to(answer: &Value) -> f64 {
    answer["scroll"][0]["y"].as_f64().expect("a scroll region")
}

/// How many frames the app on screen has sent.
fn app_frames(live: &mut Live) -> u64 {
    live.state()["run"]["app"]["frames"]
        .as_u64()
        .expect("frames")
}

#[test]
fn scrolling_a_long_list_needs_no_frame_from_the_app() {
    if !cfg!(windows) || !swiftc_available() {
        eprintln!("skipped: needs Windows and swiftc");
        return;
    }
    ensure_host();
    let root = temp_dir("scroll");
    let project = root.join("project");
    let state_dir = root.join("state");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("App.swift"), LONG_LIST).unwrap();
    let shot = |n: &str| root.join(format!("{n}.png"));

    let mut live = Live::start(&project, &state_dir);
    live.wait("running", 0, FIRST_BUILD);
    let initial = live.screenshot(&shot("initial"));
    let frames = app_frames(&mut live);

    // The wheel: 5 notches (300 pt) ease in the window process.
    let answer = live.ok(json!({"cmd": "wheel", "x": 200, "y": 400, "dy": 300}), STEP);
    assert_eq!(scrolled_to(&answer), 300.0, "{answer}");
    assert_ne!(live.screenshot(&shot("wheel")), initial);

    // A swipe up that lets go while still moving flings further than the drag.
    let answer = live.ok(
        json!({"cmd": "swipe", "x0": 200, "y0": 700, "x1": 200, "y1": 500, "ms": 100}),
        STEP,
    );
    let flung = scrolled_to(&answer);
    assert!(flung > 300.0 + 200.0 + 100.0, "{answer}");

    // None of it needed the app: it sent no frame, and a sideways swipe (no
    // scroll to claim it) is the app's and sends one.
    assert_eq!(app_frames(&mut live), frames, "scrolling made the app draw");
    live.ok(
        json!({"cmd": "swipe", "x0": 100, "y0": 500, "x1": 300, "y1": 505, "ms": 100}),
        STEP,
    );

    // The app was told where the list is: its layout (the dump) has the button
    // where it is on screen, and a tap there reaches it.
    live.ok(
        json!({"cmd": "wheel", "x": 200, "y": 400, "dy": 100000, "pixels": true}),
        STEP,
    );
    let button = live.button();
    assert!(button.1 > 0.0 && button.1 < 900.0, "{button:?}");
    let before = app_frames(&mut live);
    live.tap(button);
    assert!(app_frames(&mut live) > before, "the tap reached the button");

    live.quit();
    let _ = std::fs::remove_dir_all(&root);
}
