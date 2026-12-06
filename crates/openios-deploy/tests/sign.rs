//! Offline signing end to end on a tiny hand-made app: sign with a throwaway
//! self-signed identity, then run our own checker. Needs no SDK.

use openios_deploy::test_only::{test_identity, test_macho, test_profile, TestIdentity};
use openios_deploy::{check_app, sign_app, SignError, SigningInput};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const BUNDLE_ID: &str = "dev.openios.signtest";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("deploy-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn make_app(dir: &Path) -> PathBuf {
    let app = dir.join("Probe.app");
    std::fs::create_dir_all(app.join("assets")).expect("mkdir");
    std::fs::write(app.join("Probe"), test_macho()).expect("exe");
    let info = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
         <key>CFBundleExecutable</key><string>Probe</string>\
         <key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>\
         <key>CFBundleName</key><string>Probe</string>\
         <key>CFBundlePackageType</key><string>APPL</string>\
         </dict></plist>"
    );
    std::fs::write(app.join("Info.plist"), info).expect("info");
    std::fs::write(app.join("assets").join("hello.txt"), b"hello resource").expect("res");
    app
}

fn future() -> SystemTime {
    SystemTime::now() + Duration::from_secs(86_400)
}

fn sign(app: &Path, id: &TestIdentity, profile: &[u8]) -> Result<(), SignError> {
    sign_app(
        app,
        &SigningInput {
            key: &id.key,
            certificate: &id.certificate,
            team_id: &id.team_id,
            bundle_id: BUNDLE_ID,
            profile,
        },
    )
}

fn signed(name: &str) -> PathBuf {
    let id = test_identity().expect("identity");
    let profile = test_profile(&id, BUNDLE_ID, future()).expect("profile");
    let app = make_app(&scratch(name));
    sign(&app, &id, &profile).expect("sign");
    app
}

fn problems(app: &Path) -> String {
    match check_app(app) {
        Ok(report) => panic!("checker passed:\n{report}"),
        Err(list) => list
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

/// Changes one byte at the first occurrence of `needle` (or at `at` for 0-length).
fn flip(path: &Path, needle: &[u8]) {
    let mut bytes = std::fs::read(path).expect("read");
    let at = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("needle present");
    bytes[at] ^= 1;
    std::fs::write(path, bytes).expect("write");
}

#[test]
fn a_signed_app_passes_the_checker() {
    let app = signed("ok");
    let report = check_app(&app).unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(report.identifier, BUNDLE_ID);
    assert_eq!(report.team_id, "OPENIOS000");
    assert!(report.code_pages >= 1);
    // The resource and the profile.
    assert_eq!(report.sealed_files, 2);
    assert_eq!(
        report.entitlement_keys,
        [
            "application-identifier",
            "com.apple.developer.team-identifier",
            "get-task-allow",
            "keychain-access-groups"
        ]
    );
    assert!(app.join("_CodeSignature").join("CodeResources").is_file());
}

#[test]
fn an_unsigned_app_fails_the_checker() {
    let app = make_app(&scratch("unsigned"));
    assert!(problems(&app).contains("LC_CODE_SIGNATURE"));
}

#[test]
fn one_flipped_byte_in_the_executable_is_caught() {
    let app = signed("t-exe");
    // The `ret` instruction sits at file offset 0x1000 (page 1 of 4 KiB pages).
    flip(&app.join("Probe"), &[0xc0, 0x03, 0x5f, 0xd6]);
    assert!(problems(&app).contains("code page 1"));
}

#[test]
fn one_flipped_byte_in_info_plist_is_caught() {
    let app = signed("t-info");
    flip(&app.join("Info.plist"), b"APPL");
    assert!(problems(&app).contains("special slot for Info.plist"));
}

#[test]
fn one_flipped_byte_in_a_resource_is_caught() {
    let app = signed("t-res");
    flip(&app.join("assets").join("hello.txt"), b"hello");
    assert!(problems(&app).contains("assets/hello.txt does not match"));
}

#[test]
fn one_flipped_byte_in_the_profile_is_caught() {
    let app = signed("t-profile");
    flip(&app.join("embedded.mobileprovision"), b"test profile");
    assert!(problems(&app).contains("embedded.mobileprovision does not match"));
}

#[test]
fn a_file_added_after_signing_is_caught() {
    let app = signed("t-extra");
    std::fs::write(app.join("late.txt"), b"x").expect("write");
    assert!(problems(&app).contains("late.txt is not sealed"));
}

#[test]
fn a_fat_executable_gets_a_diagnostic() {
    let app = make_app(&scratch("fat"));
    std::fs::write(app.join("Probe"), [0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 0]).expect("write");
    assert!(problems(&app).contains("fat"));
}

#[test]
fn an_app_extension_is_refused() {
    let id = test_identity().expect("identity");
    let profile = test_profile(&id, BUNDLE_ID, future()).expect("profile");
    let app = make_app(&scratch("appex"));
    std::fs::create_dir_all(app.join("PlugIns").join("Share.appex")).expect("mkdir");
    let error = sign(&app, &id, &profile).unwrap_err();
    assert!(matches!(error, SignError::Extension(_)), "{error}");
    assert!(!app.join("embedded.mobileprovision").exists());
}

#[test]
fn an_expired_profile_is_refused() {
    let id = test_identity().expect("identity");
    let past = SystemTime::now() - Duration::from_secs(86_400);
    let profile = test_profile(&id, BUNDLE_ID, past).expect("profile");
    let app = make_app(&scratch("expired"));
    let error = sign(&app, &id, &profile).unwrap_err();
    assert!(error.to_string().contains("expired"), "{error}");
}

#[test]
fn a_profile_for_another_app_or_certificate_is_refused() {
    let id = test_identity().expect("identity");
    let other = test_identity().expect("identity");
    let app = make_app(&scratch("mismatch"));
    let profile = test_profile(&id, "dev.other.app", future()).expect("profile");
    let error = sign(&app, &id, &profile).unwrap_err();
    assert!(error.to_string().contains("dev.other.app"), "{error}");
    let profile = test_profile(&other, BUNDLE_ID, future()).expect("profile");
    let error = sign(&app, &id, &profile).unwrap_err();
    assert!(error.to_string().contains("certificate"), "{error}");
}
