use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot read"));
}

#[test]
fn unimplemented_flags_are_rejected() {
    for (name, extra) in [("json", &["--json"][..]), ("watch", &["--watch"][..])] {
        let (out, png) = preview(name, HELLO, extra);
        assert_eq!(out.status.code(), Some(1), "{name}");
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(&format!("{} is not implemented yet", extra[0])));
        assert!(!png.exists(), "{name}");
    }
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
    let cases: [&[&str]; 4] = [
        &[],
        &["preview"],
        &["preview", "a.swift", "--device", "ipad"],
        &["doctor", "--bogus"],
    ];
    for args in cases {
        assert_eq!(openios(args).status.code(), Some(2), "args: {args:?}");
    }
}
