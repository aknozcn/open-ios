//! `openios preview --watch --json`, driven through a real process.
//!
//! A save may be observed in the middle (a truncated or momentarily missing
//! file), so each step waits for the report it expects and skips others.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Generous, so that a loaded machine does not fail the test.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A running watcher, killed when dropped.
struct Watcher {
    child: Child,
    lines: Receiver<String>,
}

impl Watcher {
    /// Watches `ContentView.swift` in `dir`, named relative to it.
    fn start(dir: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_openios"))
            .args([
                "preview",
                "ContentView.swift",
                "-o",
                "out.png",
                "--device",
                "iphone-se",
                "--watch",
                "--json",
            ])
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn openios");
        let stdout = child.stdout.take().expect("piped stdout");
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, lines }
    }

    /// The next report that matches; every line must be a JSON object.
    fn wait_for(&self, what: &str, matches: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + TIMEOUT;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("waiting for {what}: {e}"));
            let report: Value = serde_json::from_str(&line).expect("a JSON object per line");
            assert_eq!(report.as_object().map(|o| o.len()), Some(6), "{line}");
            if matches(&report) {
                return report;
            }
        }
    }

    fn wait_for_view(&self, view: &str) {
        let report = self.wait_for(view, |r| r["view"] == view);
        assert_eq!(report["ok"], true);
        assert_eq!(report["output"], "out.png");
    }

    fn wait_for_error(&self, code: &str) {
        let report = self.wait_for(code, |r| r["diagnostics"][0]["code"] == code);
        assert_eq!(report["ok"], false);
        assert_eq!(report["output"], Value::Null);
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // The process may already be gone.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn view(name: &str) -> String {
    format!("struct {name}: View {{\n    var body: some View {{\n        Text(\"{name}\")\n    }}\n}}\n")
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn renders_again_after_every_kind_of_save() {
    let dir = scratch("watch-saves");
    let input = dir.join("ContentView.swift");
    let png = dir.join("out.png");
    std::fs::write(&input, view("First")).expect("write");
    let watcher = Watcher::start(&dir);
    watcher.wait_for_view("First");

    // Saved in place.
    std::fs::write(&input, view("InPlace")).expect("write");
    watcher.wait_for_view("InPlace");

    // Saved by moving the original aside and a new file into its place.
    let (new, backup) = (dir.join("new.tmp"), dir.join("backup.tmp"));
    std::fs::write(&new, view("MovedAside")).expect("write");
    std::fs::rename(&input, &backup).expect("rename to backup");
    std::fs::rename(&new, &input).expect("rename into place");
    std::fs::remove_file(&backup).expect("remove backup");
    watcher.wait_for_view("MovedAside");

    // Saved by renaming a new file over the original; twice, so the watch
    // is known to survive the replacement.
    for name in ["Replaced", "ReplacedAgain"] {
        std::fs::write(&new, view(name)).expect("write");
        std::fs::rename(&new, &input).expect("replace");
        watcher.wait_for_view(name);
    }
    let good = std::fs::read(&png).expect("png written");
    assert!(good.starts_with(b"\x89PNG"));

    // A broken file is reported and the previous image stays.
    std::fs::write(&input, "struct Broken: View {").expect("write");
    watcher.wait_for_error("OI1001");
    assert_eq!(std::fs::read(&png).expect("png kept"), good);

    std::fs::write(&input, view("Fixed")).expect("write");
    watcher.wait_for_view("Fixed");
    assert_ne!(std::fs::read(&png).expect("png updated"), good);

    drop(watcher);
    assert_eq!(files(&dir), ["ContentView.swift", "out.png"]);
}

#[test]
fn waits_for_a_file_that_does_not_exist_yet() {
    let dir = scratch("watch-missing");
    let watcher = Watcher::start(&dir);
    watcher.wait_for_error("OI1005");
    std::fs::write(dir.join("ContentView.swift"), view("Created")).expect("write");
    watcher.wait_for_view("Created");
}
