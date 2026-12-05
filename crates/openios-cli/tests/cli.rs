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

#[test]
fn preview_is_not_implemented() {
    let out = openios(&[
        "preview",
        "ContentView.swift",
        "-o",
        "out.png",
        "--device",
        "iphone-se",
        "--view",
        "ContentView",
        "--json",
        "--dump-layout",
        "layout.json",
        "--watch",
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not implemented"));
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
