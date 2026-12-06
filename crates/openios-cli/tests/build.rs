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

const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/build/NotesPackage"
);

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create dir");
    for entry in std::fs::read_dir(from).expect("list") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_name() == ".build" {
            continue;
        } else if entry.file_type().expect("type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("copy");
        }
    }
}

#[test]
fn options_that_do_not_apply_are_refused() {
    let manifest = Path::new(PACKAGE).join("Package.swift");
    let cases: [(&Path, &[&str]); 5] = [
        (Path::new(PACKAGE), &["--min-ios", "17.0"]),
        (&manifest, &["--module-name", "X"]),
        (Path::new(PACKAGE), &[SAMPLE]),
        (Path::new(SAMPLE), &["--release"]),
        (Path::new(SAMPLE), &["--product", "X"]),
    ];
    for (input, more) in cases {
        let (out, text) = run(openios().arg(input).args(more));
        assert_eq!(out.status.code(), Some(1), "{text}");
        assert!(text.contains("error[OI9008]"), "{more:?}: {text}");
    }
}

#[test]
fn a_folder_without_a_manifest_is_refused() {
    let dir = scratch("build-no-manifest");
    let (out, text) = run(openios().arg(&dir));
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("no Package.swift"), "{text}");
}

#[test]
fn a_manifest_is_never_overwritten() {
    let dir = scratch("build-manifest-output");
    copy_tree(Path::new(PACKAGE), &dir);
    let manifest = dir.join("Package.swift");
    let (out, text) = run(openios().arg(&dir).arg("-o").arg(&manifest));
    assert_eq!(out.status.code(), Some(1));
    assert!(text.contains("error[OI9004]"), "{text}");
    assert!(!dir.join(".build").exists());
}

#[test]
fn app_flags_are_checked_before_building() {
    let dir = scratch("build-app-flags");
    let ipa = dir.join("A.ipa");
    let (out, text) = run(openios().arg(SAMPLE).arg("-o").arg(&ipa));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text.contains("error[OI9009]") && text.contains("--bundle-id"),
        "{text}"
    );
    for flag in ["--bundle-id", "--app-version", "--build-number"] {
        let (out, text) = run(openios().arg(SAMPLE).args([flag, "1"]));
        assert_eq!(out.status.code(), Some(1), "{flag}");
        assert!(text.contains("error[OI9009]"), "{text}");
    }
    for bad in [["--bundle-id", "a..b"], ["--app-version", "v1"]] {
        let (out, _) = run(openios().arg(SAMPLE).arg("-o").arg(&ipa).args(bad));
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
    }
    assert!(!ipa.exists());
}

#[test]
fn a_foreign_app_folder_is_never_replaced() {
    let dir = scratch("build-foreign-app");
    let app = dir.join("A.app");
    std::fs::create_dir(&app).expect("create dir");
    std::fs::write(app.join("theirs"), "keep").expect("write");
    for input in [SAMPLE, PACKAGE] {
        let (out, text) = run(openios()
            .arg(input)
            .arg("-o")
            .arg(&app)
            .args(["--bundle-id", "com.example.a"]));
        assert_eq!(out.status.code(), Some(1), "{text}");
        assert!(text.contains("error[OI9004]"), "{text}");
        assert_eq!(std::fs::read(app.join("theirs")).expect("read"), b"keep");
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

/// The platform, minimum OS and SDK version of the `LC_BUILD_VERSION` load
/// command of a 64-bit Mach-O; versions are `major << 16 | minor << 8`.
fn build_version(bytes: &[u8]) -> Option<(u32, u32, u32)> {
    let mut at = 32;
    for _ in 0..word(bytes, 16) {
        if word(bytes, at) == 0x32 {
            return Some((
                word(bytes, at + 8),
                word(bytes, at + 12),
                word(bytes, at + 16),
            ));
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
    assert_eq!(build_version(&bytes).map(|v| v.0), Some(2), "iOS");
    for host in host_paths(Path::new(env!("CARGO_TARGET_TMPDIR"))) {
        assert!(!contains_path(&bytes, &host), "{host}");
    }
}

#[test]
fn builds_the_package_twice_without_touching_its_sources() {
    if !have_sdk() {
        return;
    }
    let dir = scratch("build-package");
    let package = dir.join("NotesPackage");
    copy_tree(Path::new(PACKAGE), &package);
    let source = package.join("Sources/NotesCore/Greeting.swift");
    let before = std::fs::read(&source).expect("read source");
    let output = dir.join("out").join("Notes");
    std::fs::create_dir(dir.join("out")).expect("create dir");
    for round in 0..2 {
        let (out, text) = run(openios().arg(&package).arg("-o").arg(&output));
        assert_eq!(out.status.code(), Some(0), "round {round}: {text}");
        assert_eq!(text.matches("info[OI2007]").count(), 2, "{text}");
        assert!(text.contains("info[OI2008]"), "{text}");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(said.contains("not an installable app") && said.contains("resource bundle"));
        let bytes = std::fs::read(&output).expect("read executable");
        assert_eq!(word(&bytes, 0), 0xfeed_facf, "64-bit Mach-O");
        assert_eq!(word(&bytes, 4), 0x0100_000c, "arm64");
        let (platform, min, sdk) = build_version(&bytes).expect("build version");
        assert_eq!((platform, min), (2, 17 << 16), "iOS 17.0");
        assert!(sdk > min, "stamped with the SDK's version");
        let resource = dir.join("out/Notes_NotesCore.bundle/greeting.txt");
        assert!(resource.is_file(), "round {round}");
    }
    assert_eq!(std::fs::read(&source).expect("read source"), before);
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

/// The home folder and the package folder of this build.
fn host_paths(package: &Path) -> Vec<String> {
    let home = ["USERPROFILE", "HOME"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .filter(|value| value.len() > 1);
    let package = package.display().to_string();
    home.chain([package]).collect()
}

/// Whether the path occurs, in either slash style and, on Windows, any case.
fn contains_path(bytes: &[u8], path: &str) -> bool {
    let normal = |b: u8| match b {
        b'\\' => b'/',
        b if cfg!(windows) => b.to_ascii_lowercase(),
        b => b,
    };
    let path: Vec<u8> = path.bytes().map(normal).collect();
    let bytes: Vec<u8> = bytes.iter().copied().map(normal).collect();
    bytes.windows(path.len()).any(|w| w == path)
}

fn contains(bytes: &[u8], part: &str) -> bool {
    bytes.windows(part.len()).any(|w| w == part.as_bytes())
}

#[test]
fn builds_the_package_into_an_unsigned_ipa() {
    if !have_sdk() {
        return;
    }
    let dir = scratch("build-ipa");
    let package = dir.join("NotesPackage");
    copy_tree(Path::new(PACKAGE), &package);
    // Inside the package, so that the second round replaces our own archive.
    let output = package.join("Notes.ipa");
    for round in 0..2 {
        let (out, text) = run(openios()
            .arg(&package)
            .arg("-o")
            .arg(&output)
            .args(["--bundle-id", "com.example.notes"]));
        assert_eq!(out.status.code(), Some(0), "round {round}: {text}");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(
            said.contains("will not install on an iPhone until signed"),
            "{said}"
        );
        let bytes = std::fs::read(&output).expect("read archive");
        assert!(bytes.starts_with(b"PK\x03\x04"));
        // Stored, so this covers the names and contents of all entries.
        for host in host_paths(&package) {
            assert!(!contains_path(&bytes, &host), "round {round}: {host}");
        }
        assert!(text.contains("info[OI2013]"), "{text}");
        assert!(!text.contains("OI2014"), "{text}");
        // The archive is stored, so names and contents can be found as they are.
        for part in [
            "Payload/Notes.app/Notes",
            "Payload/Notes.app/PkgInfo",
            "Payload/Notes.app/Notes_NotesCore.bundle/greeting.txt",
            "Hello from a resource",
            "<string>com.example.notes</string>",
            "<key>MinimumOSVersion</key>\n\t<string>17.0</string>",
        ] {
            assert!(contains(&bytes, part), "{part}");
        }
    }
}

const XCODEPROJ: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/xcodeproj");

#[test]
fn an_xcode_project_needs_a_bundle_id_only_if_it_has_none_and_refuses_package_flags() {
    let (out, text) = run(openios()
        .arg(XCODEPROJ)
        .arg("--release")
        .env_remove("OPENIOS_SDK"));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text.contains("error[OI9008]") && text.contains("--release"),
        "{text}"
    );
    let (out, text) = run(openios()
        .arg(XCODEPROJ)
        .args(["--target", "Nope"])
        .env_remove("OPENIOS_SDK"));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text.contains("error[OI2101]") && text.contains("no target 'Nope'"),
        "{text}"
    );
    let (out, text) = run(openios().arg(XCODEPROJ).env_remove("OPENIOS_SDK"));
    assert_eq!(out.status.code(), Some(1));
    assert!(
        text.contains("warning[OI2102]") && text.contains("Assets.xcassets"),
        "{text}"
    );
    assert!(text.contains("error[OI9006]"), "{text}");
}

#[test]
fn builds_an_xcode_project_into_an_app() {
    if !have_sdk() {
        return;
    }
    let dir = scratch("build-xcodeproj");
    let app = dir.join("Demo.app");
    let (out, text) = run(openios().arg(XCODEPROJ).arg("-o").arg(&app));
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(text.contains("warning[OI2102]"), "{text}");
    let bytes = std::fs::read(app.join("Demo App")).expect("read executable");
    assert_eq!(word(&bytes, 4), 0x0100_000c, "arm64");
    let info = std::fs::read_to_string(app.join("Info.plist")).expect("read plist");
    assert!(info.contains("com.example.Demo-App") && info.contains("<string>2.1</string>"));
    assert!(info.contains("iPhoneOS") && !info.contains("$("), "{info}");
    assert!(app.join("data.json").is_file() && app.join("PrivacyInfo.xcprivacy").is_file());
    assert!(!app.join("Assets.xcassets").exists());
}

#[test]
fn builds_a_swiftdata_app_with_models_queries_and_predicates() {
    if !have_sdk() {
        return;
    }
    let sample = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/build/Notes.swift"
    );
    let output = scratch("build-swiftdata").join("Notes");
    let (out, text) = run(openios().arg(sample).arg("-o").arg(&output));
    assert_eq!(out.status.code(), Some(0), "{text}");
    let bytes = std::fs::read(&output).expect("read executable");
    assert_eq!(word(&bytes, 4), 0x0100_000c, "arm64");
    assert!(
        contains(&bytes, "_SwiftDataNoType"),
        "the @Model expansion is compiled in"
    );
}
