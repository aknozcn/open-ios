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

#[test]
fn counter_app_renders_and_reacts_to_a_tap() {
    if !swiftc_available() {
        eprintln!("skipped: swiftc not found");
        return;
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let profile = profile_dir(&root);
    let release = !cfg!(debug_assertions);

    let mut cargo = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cargo.args(["build", "-q", "-p", "openios-sim-host"]);
    if release {
        cargo.arg("--release");
    }
    assert!(
        cargo.status().expect("cargo").success(),
        "host build failed"
    );

    let out = profile.parent().expect("target").join("sim-e2e");
    let build = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(root.join("runtime/build.ps1"))
        .arg("-App")
        .arg(root.join("fixtures/sim/01-counter/App.swift"))
        .arg("-Out")
        .arg(&out)
        .arg("-HostDir")
        .arg(&profile)
        .output()
        .expect("powershell");
    let log = String::from_utf8_lossy(&build.stdout);
    assert!(
        build.status.success(),
        "swift build failed:\n{log}\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    println!("{}", log.trim());

    let f0 = out.join("frame0.png");
    let f1 = out.join("frame1.png");
    let run = Command::new(out.join("app.exe"))
        .env("OPENIOS_SIM_HEADLESS", "1")
        .env(
            "OPENIOS_SIM_SCRIPT",
            format!("shot:{};tapbutton:0;shot:{}", f0.display(), f1.display()),
        )
        .output()
        .expect("run app");
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    assert!(run.status.success(), "app failed:\n{stdout}");
    println!("{stdout}");

    let shots = shots(&stdout);
    assert_eq!(shots.len(), 2, "two frames expected:\n{stdout}");
    let (first, second) = (&shots[0].1, &shots[1].1);
    let texts = |frames: &[Frame]| -> Vec<String> {
        frames
            .iter()
            .filter(|f| f.kind == "text")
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
