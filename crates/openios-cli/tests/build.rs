//! `openios build`. Only the end-to-end tests need Swift and an Apple SDK; they
//! run when `OPENIOS_SDK` is set.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/build/Counter.swift"
);

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn openios() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_openios"));
    command.arg("build");
    command
}

fn run(command: &mut Command) -> (Output, String) {
    let out = command.output().expect("run openios");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    (out, stderr)
}

#[test]
fn without_an_sdk_the_error_says_how_to_supply_one() {
    let (out, text) = run(openios().arg(SAMPLE).env_remove("OPENIOS_SDK"));
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("error[OI9006]"), "{text}");
    assert!(text.contains("--sdk") && text.contains("ships no Apple files"));
}

#[test]
fn a_folder_that_is_no_sdk_is_refused() {
    let dir = scratch("build-bad-sdk");
    let (out, text) = run(openios().arg(SAMPLE).arg("--sdk").arg(&dir));
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("not a usable Developer folder"), "{text}");
}

#[test]
fn an_input_is_never_overwritten() {
    let dir = scratch("build-overwrite");
    let input = dir.join("A.swift");
    std::fs::write(&input, "// source\n").expect("write");
    let same = dir.join(".").join("A.swift");
    let (out, text) = run(openios().arg(&input).arg("-o").arg(same));
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("error[OI9004]"), "{text}");
    assert_eq!(
        std::fs::read_to_string(&input).expect("read"),
        "// source\n"
    );
}

#[test]
fn bad_arguments_are_usage_errors() {
    for args in [&[][..], &["a.swift", "--min-ios", "new"]] {
        let (out, _) = run(openios().args(args));
        assert_eq!(out.status.code(), Some(2), "{args:?}");
    }
}

/// Whether the end-to-end tests can run here.
fn have_sdk() -> bool {
    let set = std::env::var_os("OPENIOS_SDK").is_some_and(|v| !v.is_empty());
    if !set {
        eprintln!("skipped: OPENIOS_SDK is not set");
    }
    set
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

/// The platform of the `LC_BUILD_VERSION` load command of a 64-bit Mach-O.
fn platform(bytes: &[u8]) -> Option<u32> {
    let mut at = 32;
    for _ in 0..word(bytes, 16) {
        if word(bytes, at) == 0x32 {
            return Some(word(bytes, at + 8));
        }
        at += word(bytes, at + 4) as usize;
    }
    None
}

#[test]
fn builds_the_sample_into_an_ios_executable() {
    if !have_sdk() {
        return;
    }
    let output = scratch("build-sample").join("Counter");
    let (out, text) = run(openios().arg(SAMPLE).arg("-o").arg(&output));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("info[OI2007]") && text.contains("info[OI2008]"));
    assert!(String::from_utf8_lossy(&out.stdout).contains("not an installable app"));
    let bytes = std::fs::read(&output).expect("read executable");
    assert_eq!(word(&bytes, 0), 0xfeed_facf, "64-bit Mach-O");
    assert_eq!(word(&bytes, 4), 0x0100_000c, "arm64");
    assert_eq!(word(&bytes, 12), 2, "executable");
    assert_eq!(platform(&bytes), Some(2), "iOS");
}

#[test]
fn compiler_errors_point_at_the_original_file_and_line() {
    if !have_sdk() {
        return;
    }
    let dir = scratch("build error");
    let input = dir.join("Broken.swift");
    let source = "import SwiftUI\n\n#Preview {\n    Text(\"a\")\n}\nlet number: Int = \"no\"\n";
    std::fs::write(&input, source).expect("write");
    let output = dir.join("out");
    let (out, text) = run(openios().arg(&input).arg("-o").arg(&output));
    assert_eq!(out.status.code(), Some(1), "{text}");
    let location = format!("{}:6:19: error:", input.display()).replace('\\', "/");
    assert!(text.replace('\\', "/").contains(&location), "{text}");
    assert!(text.contains("error[OI9007]: swiftc failed"), "{text}");
    assert!(!output.exists());
}
