use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

fn openios(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openios"))
        .args(args)
        .output()
        .expect("failed to run openios")
}

#[test]
fn version_prints_package_version() {
    let out = openios(&["--version"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("openios {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn doctor_json_has_expected_shape() {
    let out = openios(&["doctor", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("invalid JSON");
    assert_eq!(report["ok"], true);
    assert_eq!(report["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(report["os"], std::env::consts::OS);
    assert_eq!(report["arch"], std::env::consts::ARCH);
    assert_eq!(report.as_object().map(|o| o.len()), Some(5));
    let fonts = report["fonts"].as_array().expect("fonts array");
    assert_eq!(fonts.len(), 4);
    for font in fonts {
        assert!(font["name"].is_string());
        assert_eq!(font["present"], true);
        assert!(font["bytes"].as_u64().is_some_and(|b| b > 0));
        assert_eq!(font.as_object().map(|o| o.len()), Some(3));
    }
}

#[test]
fn doctor_human_output_lists_fonts() {
    let out = openios(&["doctor"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("font Inter-Regular: ok"));
    assert!(text.contains("status: ok"));
}

/// A fresh directory for one test's files.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

/// Writes `source` and runs `openios preview` on it with extra arguments.
fn preview(name: &str, source: &str, extra: &[&str]) -> (Output, PathBuf) {
    let dir = scratch(name);
    let input = dir.join("ContentView.swift");
    let output = dir.join("out.png");
    std::fs::write(&input, source).expect("write source");
    let mut args = vec![
        "preview",
        input.to_str().expect("utf-8 path"),
        "-o",
        output.to_str().expect("utf-8 path"),
    ];
    args.extend(extra);
    (openios(&args), output)
}

const HELLO: &str = "struct ContentView: View {
    var body: some View {
        Text(\"Merhaba\")
    }
}
";

#[test]
fn preview_writes_a_png() {
    let extra = ["--device", "iphone-se", "--view", "ContentView"];
    let (out, png) = preview("ok", HELLO, &extra);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let bytes = std::fs::read(png).expect("png written");
    assert!(bytes.starts_with(b"\x89PNG"));
    // Width and height in the PNG header: 375 x 667 points at @2x.
    assert_eq!(bytes[16..20], 750u32.to_be_bytes());
    assert_eq!(bytes[20..24], 1334u32.to_be_bytes());
}

#[test]
fn dump_layout_uses_the_chosen_device_without_a_status_bar() {
    let layout = scratch("dump-se-layout").join("layout.json");
    let path = layout.to_str().expect("utf-8 path");
    let extra = ["--device", "iphone-se", "--dump-layout", path];
    let (out, _) = preview("dump-se", HELLO, &extra);
    assert_eq!(out.status.code(), Some(0));
    let json = read_json(&layout);
    assert_eq!(json["device"]["name"], "iphone-se");
    // The root is still the view itself, below the 20 pt status bar.
    assert_eq!(json["root"]["kind"], "Text");
    assert_eq!(json["root"]["children"], serde_json::json!([]));
    assert!(json["root"]["frame"]["y"]
        .as_f64()
        .is_some_and(|y| y > 20.0));
}

#[test]
fn preview_warnings_still_render() {
    let source = HELLO.replace("\")\n", "\").shadow(radius: 2)\n");
    let (out, png) = preview("warn", &source, &[]);
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("warning[OI2002]: unsupported modifier '.shadow' (ignored)\n  --> "));
    assert!(stderr.contains("ContentView.swift:3:24"), "{stderr}");
    assert!(png.exists());
}

#[test]
fn preview_errors_write_nothing() {
    for (name, source, view, code) in [
        (
            "syntax",
            "struct ContentView: View {",
            "ContentView",
            "OI1001",
        ),
        ("noview", HELLO, "Other", "OI1002"),
    ] {
        let (out, png) = preview(name, source, &["--view", view]);
        assert_eq!(out.status.code(), Some(1), "{name}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(&format!("error[{code}]")), "{stderr}");
        assert!(!png.exists(), "{name}");
    }
}

#[test]
fn preview_missing_file_fails() {
    let out = openios(&["preview", "does-not-exist.swift"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("error[OI1005]: cannot read does-not-exist.swift: "));
    assert!(
        stderr.ends_with("\n  --> does-not-exist.swift:1:1\n"),
        "{stderr}"
    );
}

#[test]
fn human_diagnostics_are_rustc_style_on_stderr() {
    let source = HELLO.replace("\")\n", "\").shadow(radius: 2)\n");
    let (out, png) = preview("rustc-style", &source, &[]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    let input = png.with_file_name("ContentView.swift");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "warning[OI2002]: unsupported modifier '.shadow' (ignored)\n  --> {}:3:24\n",
            input.display()
        )
    );
}

/// The keys of a JSON object, sorted.
fn keys(value: &Value) -> Vec<&str> {
    let object = value.as_object().expect("JSON object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

fn assert_device(value: &Value) {
    assert_eq!(keys(value), ["height_pt", "name", "scale", "width_pt"]);
    assert!(value["name"].is_string());
    for key in ["width_pt", "height_pt", "scale"] {
        assert!(value[key].is_u64(), "{key}");
    }
}

/// Checks that stdout is exactly one `--json` object with exactly the
/// contract's keys, and that nothing went to stderr.
fn report(out: &Output) -> Value {
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = std::str::from_utf8(&out.stdout).expect("utf-8 stdout");
    assert_eq!(stdout.matches('\n').count(), 1, "{stdout}");
    assert!(stdout.ends_with('\n'));
    let json: Value = serde_json::from_str(stdout).expect("invalid JSON");
    assert_eq!(
        keys(&json),
        [
            "device",
            "diagnostics",
            "duration_ms",
            "ok",
            "output",
            "view"
        ]
    );
    assert!(json["ok"].is_boolean());
    assert!(json["duration_ms"].is_u64());
    assert_device(&json["device"]);
    for diagnostic in json["diagnostics"].as_array().expect("diagnostics array") {
        assert_eq!(
            keys(diagnostic),
            ["code", "col", "file", "line", "message", "severity"]
        );
        assert!(["error", "warning", "info"]
            .iter()
            .any(|s| diagnostic["severity"] == *s));
        for key in ["code", "message", "file"] {
            assert!(diagnostic[key].is_string(), "{key}");
        }
        for key in ["line", "col"] {
            assert!(diagnostic[key].as_u64().is_some_and(|n| n >= 1), "{key}");
        }
    }
    json
}

#[test]
fn json_reports_a_successful_render() {
    let source = HELLO.replace("\")\n", "\").shadow(radius: 2)\n");
    let (out, png) = preview("json-ok", &source, &["--json", "--device", "iphone-se"]);
    assert_eq!(out.status.code(), Some(0));
    let json = report(&out);
    assert_eq!(json["ok"], true);
    assert_eq!(json["output"], png.to_str().expect("utf-8 path"));
    assert_eq!(json["view"], "ContentView");
    assert_eq!(json["device"]["name"], "iphone-se");
    assert_eq!(json["diagnostics"][0]["severity"], "warning");
    assert_eq!(json["diagnostics"][0]["code"], "OI2002");
    assert_eq!(json["diagnostics"][0]["line"], 3);
    assert_eq!(json["diagnostics"][0]["col"], 24);
    assert!(png.exists());
}

#[test]
fn json_reports_source_errors() {
    for (name, source, view, code) in [
        (
            "json-syntax",
            "struct ContentView: View {",
            "ContentView",
            "OI1001",
        ),
        ("json-noview", HELLO, "Other", "OI1002"),
    ] {
        let (out, png) = preview(name, source, &["--json", "--view", view]);
        assert_eq!(out.status.code(), Some(1), "{name}");
        let json = report(&out);
        assert_eq!(json["ok"], false);
        assert_eq!(json["output"], Value::Null);
        assert_eq!(json["view"], Value::Null);
        assert_eq!(json["diagnostics"][0]["severity"], "error");
        assert_eq!(json["diagnostics"][0]["code"], code);
        assert!(!png.exists(), "{name}");
    }
}

#[test]
fn json_reports_a_missing_file() {
    let out = openios(&["preview", "does-not-exist.swift", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let json = report(&out);
    assert_eq!(json["ok"], false);
    assert_eq!(json["output"], Value::Null);
    assert_eq!(json["view"], Value::Null);
    assert_eq!(json["diagnostics"][0]["code"], "OI1005");
    assert_eq!(json["diagnostics"][0]["file"], "does-not-exist.swift");
}

#[test]
fn json_reports_an_unwritable_output() {
    let dir = scratch("json-unwritable");
    let input = dir.join("ContentView.swift");
    std::fs::write(&input, HELLO).expect("write source");
    let input = input.to_str().expect("utf-8 path");
    // A missing directory, and a directory where the file should go.
    for target in [dir.join("missing/out.png"), dir.clone()] {
        let target = target.to_str().expect("utf-8 path");
        let out = openios(&["preview", input, "-o", target, "--json"]);
        assert_eq!(out.status.code(), Some(1), "{target}");
        let json = report(&out);
        assert_eq!(json["ok"], false);
        assert_eq!(json["output"], Value::Null);
        assert_eq!(json["view"], "ContentView");
        assert_eq!(json["diagnostics"][0]["code"], "OI9002");
        assert_eq!(json["diagnostics"][0]["file"], target);
    }
}

#[test]
fn json_reports_a_failed_layout_dump_after_the_png() {
    let extra = ["--json", "--dump-layout", "no-such-dir/layout.json"];
    let (out, png) = preview("json-dump-error", HELLO, &extra);
    assert_eq!(out.status.code(), Some(1));
    let json = report(&out);
    assert_eq!(json["ok"], false);
    assert_eq!(json["output"], png.to_str().expect("utf-8 path"));
    assert_eq!(json["diagnostics"][0]["code"], "OI9002");
    assert!(png.exists());
}

#[test]
fn json_with_watch_reports_an_unwatchable_path() {
    let out = openios(&["preview", "no-such-dir/a.swift", "--json", "--watch"]);
    assert_eq!(out.status.code(), Some(1));
    let json = report(&out);
    assert_eq!(json["ok"], false);
    assert_eq!(json["diagnostics"][0]["code"], "OI9003");
}

/// Runs openios in `dir` and fails, rather than hangs, if it keeps running.
fn openios_exits(dir: &Path, args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_openios"))
        .args(args)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to run openios");
    let end = Instant::now() + Duration::from_secs(60);
    while child.try_wait().expect("wait").is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            panic!("openios did not exit: {args:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().expect("output")
}

#[test]
fn outputs_never_overwrite_the_input_or_each_other() {
    let dir = scratch("path-conflict");
    std::fs::create_dir(dir.join("sub")).expect("create dir");
    let input = dir.join("ContentView.swift");
    std::fs::write(&input, HELLO).expect("write source");
    let absolute = input.to_str().expect("utf-8 path");
    let png = dir.join("same.out");
    let png = png.to_str().expect("utf-8 path");

    let mut cases: Vec<Vec<&str>> = vec![
        vec!["-o", "ContentView.swift"],
        vec!["-o", absolute],
        vec!["-o", "sub/../ContentView.swift"],
        vec!["-o", "ok.png", "--dump-layout", absolute],
        vec!["-o", "same.out", "--dump-layout", png],
        vec!["--dump-layout", "preview.png"],
    ];
    if cfg!(windows) {
        cases.push(vec!["-o", "CONTENTVIEW.SWIFT"]);
        cases.push(vec!["-o", "ok.png", "--dump-layout", "contentview.Swift"]);
    }
    for case in &cases {
        for mode in [&[][..], &["--json"], &["--watch"], &["--json", "--watch"]] {
            let mut args = vec!["preview", "ContentView.swift"];
            args.extend(case);
            args.extend(mode);
            let out = openios_exits(&dir, &args);
            assert_eq!(out.status.code(), Some(1), "{args:?}");
            if mode.contains(&"--json") {
                let json = report(&out);
                assert_eq!(json["ok"], false);
                assert_eq!(json["output"], Value::Null);
                assert_eq!(json["view"], Value::Null);
                assert_eq!(json["diagnostics"][0]["code"], "OI9004");
            } else {
                assert!(out.stdout.is_empty(), "{args:?}");
                let stderr = String::from_utf8_lossy(&out.stderr);
                assert!(stderr.starts_with("error[OI9004]: "), "{stderr}");
            }
            assert_eq!(
                std::fs::read(&input).expect("input"),
                HELLO.as_bytes(),
                "{args:?}"
            );
            // Nothing else was written either.
            let count = std::fs::read_dir(&dir).expect("read dir").count();
            assert_eq!(count, 2, "{args:?}");
        }
    }
}

#[test]
fn login_fixture_output_matches_both_schemas() {
    let dir = scratch("schema-login");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/18-login.swift");
    let (png, layout) = (dir.join("o.png"), dir.join("o.json"));
    let out = openios(&[
        "preview",
        source.to_str().expect("utf-8 path"),
        "--json",
        "-o",
        png.to_str().expect("utf-8 path"),
        "--dump-layout",
        layout.to_str().expect("utf-8 path"),
    ]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(report(&out)["ok"], true);
    let dump = read_json(&layout);
    assert_eq!(keys(&dump), ["device", "root"]);
    assert_device(&dump["device"]);
    let mut nodes = vec![&dump["root"]];
    let mut count = 0;
    while let Some(node) = nodes.pop() {
        count += 1;
        assert_eq!(keys(node), ["children", "frame", "kind", "line"]);
        assert!(node["kind"].is_string());
        assert!(node["line"].is_u64());
        assert_eq!(keys(&node["frame"]), ["h", "w", "x", "y"]);
        for key in ["x", "y", "w", "h"] {
            assert!(node["frame"][key].is_number(), "{key}");
        }
        nodes.extend(node["children"].as_array().expect("children array"));
    }
    assert!(count > 1);
}

#[test]
fn dump_layout_writes_the_spec_shape() {
    let dir = scratch("dump-shape");
    let layout = dir.join("layout.json");
    let extra = ["--dump-layout", layout.to_str().expect("utf-8 path")];
    let (out, png) = preview("dump", HELLO, &extra);
    assert_eq!(out.status.code(), Some(0));
    assert!(png.exists());
    let json = read_json(&layout);
    assert_eq!(
        json["device"],
        serde_json::json!({ "name": "iphone-16", "width_pt": 393, "height_pt": 852, "scale": 3 })
    );
    let root = &json["root"];
    assert_eq!(root.as_object().map(|o| o.len()), Some(4));
    assert_eq!(root["kind"], "Text");
    assert_eq!(root["line"], 3);
    assert_eq!(root["children"], serde_json::json!([]));
    assert_eq!(root["frame"].as_object().map(|o| o.len()), Some(4));
    for key in ["x", "y", "w", "h"] {
        assert!(root["frame"][key].is_number(), "{key}");
    }
}

#[test]
fn dump_layout_into_a_missing_directory_fails() {
    let extra = ["--dump-layout", "no-such-dir/layout.json"];
    let (out, _) = preview("dump-error", HELLO, &extra);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot write"));
}

fn read_json(path: &Path) -> serde_json::Value {
    let bytes = std::fs::read(path).expect("read JSON");
    serde_json::from_slice(&bytes).expect("invalid JSON")
}

/// Layout snapshots (spec §10). `OPENIOS_BLESS=1` rewrites them.
#[test]
fn fixture_layouts_match() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for name in [
        "02-vstack-colors",
        "03-hstack-spacer",
        "08-background-overlay",
        "11-card",
        "16-dividers",
    ] {
        let dir = scratch(&format!("layout-{name}"));
        let source = fixtures.join(format!("{name}.swift"));
        let (png, actual) = (dir.join("out.png"), dir.join("layout.json"));
        let out = openios(&[
            "preview",
            source.to_str().expect("utf-8 path"),
            "-o",
            png.to_str().expect("utf-8 path"),
            "--dump-layout",
            actual.to_str().expect("utf-8 path"),
        ]);
        assert_eq!(out.status.code(), Some(0), "{name}");
        let expected = fixtures.join(format!("{name}.layout.json"));
        if std::env::var_os("OPENIOS_BLESS").is_some_and(|v| v == "1") {
            std::fs::copy(&actual, &expected).expect("bless");
        }
        assert_eq!(
            read_json(&actual),
            read_json(&expected),
            "{name}: see {}",
            actual.display()
        );
    }
}

#[test]
fn debug_ast_prints_s_expression_and_is_hidden() {
    let input = scratch("ast").join("a.swift");
    std::fs::write(&input, HELLO).expect("write source");
    let out = openios(&["debug", "ast", input.to_str().expect("utf-8 path")]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("(source_file"));
    let help = openios(&["--help"]);
    assert!(!String::from_utf8_lossy(&help.stdout).contains("debug"));
}

#[test]
fn usage_errors_exit_2() {
    let cases: [&[&str]; 5] = [
        &[],
        &["preview"],
        &["preview", "a.swift", "--device", "ipad"],
        &["doctor", "--bogus"],
        &["preview", "--json", "--watch"],
    ];
    for args in cases {
        let out = openios(args);
        assert_eq!(out.status.code(), Some(2), "args: {args:?}");
        assert!(out.stdout.is_empty(), "args: {args:?}");
    }
}

#[test]
fn sign_test_signs_a_copy_and_leaves_the_input_alone() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-sign-test");
    let _ = std::fs::remove_dir_all(&dir);
    let app = dir.join("Probe.app");
    std::fs::create_dir_all(&app).expect("mkdir");
    std::fs::write(app.join("Probe"), openios_deploy::test_only::test_macho()).expect("exe");
    let info = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\
        <key>CFBundleExecutable</key><string>Probe</string>\
        <key>CFBundleIdentifier</key><string>dev.openios.cli</string>\
        <key>CFBundlePackageType</key><string>APPL</string></dict></plist>";
    std::fs::write(app.join("Info.plist"), info).expect("info");
    let before = std::fs::read(app.join("Probe")).expect("read");

    let out = dir.join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_openios"))
        .args(["debug", "sign-test"])
        .arg(&app)
        .args(["--bundle-id", "dev.openios.cli", "--out"])
        .arg(&out)
        .output()
        .expect("run openios");
    let text = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(text.contains("No iPhone will accept"), "{text}");
    assert!(text.contains("Structural check passed"), "{text}");
    assert!(out.join("Probe.app/_CodeSignature/CodeResources").is_file());
    assert_eq!(std::fs::read(app.join("Probe")).expect("read"), before);
    assert!(!app.join("embedded.mobileprovision").exists());

    // A second run into the same folder is refused, not overwritten.
    let again = Command::new(env!("CARGO_BIN_EXE_openios"))
        .args(["debug", "sign-test"])
        .arg(&app)
        .args(["--bundle-id", "dev.openios.cli", "--out"])
        .arg(&out)
        .output()
        .expect("run openios");
    assert!(!again.status.success());
}
