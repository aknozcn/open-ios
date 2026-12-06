//! P8 end-to-end test: one app with camera, speech, purchase, photo and
//! notification screens runs under different `openios.scenario.json` files.
//! The runtime's stub frameworks answer from the scenario, every fake says it
//! is simulated, and a bad file is reported instead of silently defaulted.
//! Skipped when no Swift toolchain (or not on Windows).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const FIXTURE: &str = "fixtures/sim/05-scenarios";
const ALL_SCREENS: &str = "tapbutton:0;tapbutton:1;tapbutton:2;tapbutton:3;tapbutton:4";

fn swiftc_available() -> bool {
    Command::new("swiftc")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Builds the host and the app once, however many tests ask. `None` when
/// there is no Swift toolchain.
fn built() -> Option<&'static Path> {
    static OUT: OnceLock<Option<PathBuf>> = OnceLock::new();
    OUT.get_or_init(|| {
        if !swiftc_available() {
            eprintln!("skipped: swiftc not found");
            return None;
        }
        let root = root();
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("target"));
        let release = !cfg!(debug_assertions);
        let profile = target.join(if release { "release" } else { "debug" });

        let mut cargo = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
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

        let out = target.join("sim-e2e-scenarios");
        let build = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(root.join("runtime/build.ps1"))
            .arg("-App")
            .arg(root.join(FIXTURE).join("App.swift"))
            .arg("-Out")
            .arg(&out)
            .arg("-HostDir")
            .arg(&profile)
            .output()
            .expect("powershell");
        assert!(
            build.status.success(),
            "swift build failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        Some(out)
    })
    .as_deref()
}

struct Run {
    /// Every `text` frame of the last screenshot, in tree order.
    texts: Vec<String>,
    stderr: String,
}

impl Run {
    fn lines_with(&self, prefix: &str) -> Vec<&str> {
        self.texts
            .iter()
            .map(String::as_str)
            .filter(|t| t.starts_with(prefix))
            .collect()
    }

    fn has(&self, line: &str) -> bool {
        self.texts.iter().any(|t| t == line)
    }
}

/// Runs the built app headless from `out` (so the working directory holds no
/// scenario file) with the given scenario, tapping every screen's button.
fn run(out: &Path, scenario: Option<&Path>, fakes_file: Option<&Path>) -> Run {
    // Tests run in parallel: each run writes its own screenshot.
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    let shot = out.join(format!(
        "scenario-{}.png",
        RUNS.fetch_add(1, Ordering::SeqCst)
    ));
    let mut cmd = Command::new(out.join("app.exe"));
    cmd.current_dir(out)
        .env_remove("OPENIOS_SCENARIO")
        .env("OPENIOS_SIM_HEADLESS", "1")
        .env(
            "OPENIOS_SIM_SCRIPT",
            format!("{ALL_SCREENS};shot:{}", shot.display()),
        );
    if let Some(path) = scenario {
        cmd.env("OPENIOS_SCENARIO", path);
    }
    if let Some(path) = fakes_file {
        cmd.env("OPENIOS_SIM_FAKES_FILE", path);
    }
    let output = cmd.output().expect("run app");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(output.status.success(), "app failed:\n{stdout}");
    let texts = stdout
        .lines()
        .filter_map(|l| l.strip_prefix("FRAME|text|"))
        .map(|rest| rest.splitn(5, '|').nth(4).expect("text column").to_string())
        .collect();
    Run {
        texts,
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

fn scenario(name: &str) -> PathBuf {
    root()
        .join(FIXTURE)
        .join(format!("{name}.scenario.json"))
        .canonicalize()
        .expect("scenario file")
}

#[test]
fn granted_scenario_shows_scripted_camera_speech_purchase_photos_and_notifications() {
    let Some(out) = built() else { return };
    let fakes = out.join("granted-fakes.json");
    let _ = std::fs::remove_file(&fakes);
    let r = run(out, Some(&scenario("granted")), Some(&fakes));

    for expected in [
        "camera permission: authorized",
        "camera access: granted",
        // Three frames of the 160x120 test pattern; the first pixel is the white bar.
        "camera frames: 3 of 160x120",
        "camera pixel: 255,255,255",
        // SIMULATED is burnt into the picture: the label box is black over the white bar.
        "camera label pixel: 0,0,0",
        "speech permission: authorized",
        "speech results: 2",
        "speech final: set a timer for ten minutes",
        // The unknown product id is simply absent, as in the real store.
        "store products: pro.monthly $4.99, pro.yearly $39.99",
        "store purchase: success",
        "store entitled: pro.monthly",
        "photos permission: authorized",
        "photos: 1 images, 1 videos",
        // notDetermined, then the scenario's answer to the prompt.
        "notifications: allowed",
    ] {
        assert!(r.has(expected), "missing {expected:?} in {:#?}", r.texts);
    }

    // Every simulated service the app used is labelled on the screen.
    assert!(
        r.has("SIMULATED (preview approximation, not iOS): scenario granted"),
        "{:#?}",
        r.texts
    );
    for fake in ["Camera:", "Speech:", "Store:", "Photos:", "Notifications:"] {
        assert!(
            r.texts.iter().any(|t| t.starts_with(&format!("- {fake}"))),
            "no banner line for {fake}: {:#?}",
            r.texts
        );
    }
    assert!(r.lines_with("!").is_empty(), "no diagnostics expected");

    // The same list is written out for a window outside the device screen.
    let json = std::fs::read_to_string(&fakes).expect("fakes file");
    assert!(json.contains("\"preview_approximation\":true"));
    for id in ["camera", "speech", "store", "photos", "notifications"] {
        assert!(
            json.contains(&format!("\"id\":\"{id}\"")),
            "{id} not in {json}"
        );
    }
}

#[test]
fn denied_scenario_refuses_the_same_screens() {
    let Some(out) = built() else { return };
    let r = run(out, Some(&scenario("denied")), None);

    for expected in [
        "camera permission: denied",
        "camera access: refused",
        "camera input: refused",
        "speech permission: denied",
        "speech: refused",
        "speech results: 0",
        "speech final: none",
        // Products still load; the buyer backs out.
        "store products: pro.monthly $4.99",
        "store purchase: cancelled",
        "photos permission: denied",
        "photos: 0 images, 0 videos",
        "notifications: refused",
    ] {
        assert!(r.has(expected), "missing {expected:?} in {:#?}", r.texts);
    }
    assert!(!r.texts.iter().any(|t| t.starts_with("camera frames")));
    assert!(r.texts.iter().any(|t| t.starts_with("SIMULATED")));
}

#[test]
fn no_scenario_file_keeps_the_safe_defaults_without_a_banner() {
    let Some(out) = built() else { return };
    let r = run(out, None, None);

    for expected in [
        "camera permission: denied",
        "camera: no device",
        "speech permission: denied",
        "speech: no recognizer",
        "store products: ",
        "photos permission: denied",
        "photos: 0 images, 0 videos",
        "notifications: refused",
    ] {
        assert!(r.has(expected), "missing {expected:?} in {:#?}", r.texts);
    }
    // Not a scenario run: the tree is the app's own, with no label and no diagnostics.
    assert!(!r.texts.iter().any(|t| t.starts_with("SIMULATED")));
    assert!(!r.stderr.contains("scenario"), "{}", r.stderr);
}

#[test]
fn bad_scenario_reports_every_problem_and_never_defaults_silently() {
    let Some(out) = built() else { return };
    let r = run(out, Some(&scenario("bad")), None);

    let shown = r.lines_with("!");
    let expect = [
        "$.permisions: unknown key",
        "$.permissions.camera: \"maybe\" is not valid",
        "$.permissions.photos: expected a status string or an object",
        "$.camera.source: \"hologram\" is not valid",
        "$.camera.frames: 0 is outside 1...600",
        "$.store.products[0].price: \"free\" is not a decimal amount",
    ];
    assert_eq!(shown.len(), expect.len(), "{shown:#?}");
    for needle in expect {
        assert!(
            shown.iter().any(|l| l.contains(needle)),
            "no on-screen diagnostic for {needle}: {shown:#?}"
        );
        assert!(
            r.stderr.contains(needle),
            "no stderr diagnostic for {needle}:\n{}",
            r.stderr
        );
    }
    // The bad values fell back to the safe answers, and said so.
    assert!(r.has("camera permission: denied"));
    assert!(r.has("store products: "));
}

#[test]
fn camera_can_play_an_image_file_and_unusable_files_are_reported() {
    let Some(out) = built() else { return };

    // A 64x16 24-bit BMP, bottom-up; every pixel is r=10 g=200 b=30.
    let (w, h) = (64usize, 16usize);
    let row = (w * 3).div_ceil(4) * 4;
    let mut bmp = vec![0u8; 54 + row * h];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&((54 + row * h) as u32).to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&(w as u32).to_le_bytes());
    bmp[22..26].copy_from_slice(&(h as u32).to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    for y in 0..h {
        for x in 0..w {
            let o = 54 + y * row + x * 3;
            bmp[o..o + 3].copy_from_slice(&[30, 200, 10]);
        }
    }
    std::fs::write(out.join("cam.bmp"), &bmp).expect("bmp");
    let file = out.join("image.scenario.json");
    std::fs::write(
        &file,
        r#"{"permissions":{"camera":"authorized"},
            "camera":{"source":"image","image":"cam.bmp","frames":2}}"#,
    )
    .expect("scenario");
    let r = run(out, Some(&file), None);
    assert!(r.has("camera frames: 2 of 64x16"), "{:#?}", r.texts);
    assert!(r.has("camera pixel: 10,200,30"), "{:#?}", r.texts);

    // A PNG cannot be decoded: the test pattern plays and the reason is shown.
    std::fs::write(out.join("cam.png"), b"\x89PNG\r\n\x1a\n").expect("png");
    let file = out.join("png.scenario.json");
    std::fs::write(
        &file,
        r#"{"permissions":{"camera":"authorized"},
            "camera":{"source":"image","image":"cam.png","frames":1}}"#,
    )
    .expect("scenario");
    let r = run(out, Some(&file), None);
    assert!(r.has("camera pixel: 255,255,255"), "{:#?}", r.texts);
    assert!(
        r.lines_with("!")
            .iter()
            .any(|l| l.contains("PNG is not supported")),
        "{:#?}",
        r.texts
    );
}

#[test]
fn malformed_json_names_the_line_and_column() {
    let Some(out) = built() else { return };
    let file = out.join("broken.scenario.json");
    std::fs::write(&file, "{\n  \"version\": 1,\n  \"permissions\": {,}\n}\n").expect("scenario");
    let r = run(out, Some(&file), None);
    assert!(
        r.lines_with("!")
            .iter()
            .any(|l| l.contains("line 3, column 19")),
        "{:#?}",
        r.texts
    );
    // The file could not be read at all: safe defaults, still labelled.
    assert!(r.has("camera permission: denied"));
}
