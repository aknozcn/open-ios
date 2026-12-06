//! `openios install` without a phone: every case stops before a device.

use std::process::Command;

#[test]
fn closed_usbmuxd_port_says_service_not_running() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let ipa = dir.join("cli-install-dummy.ipa");
    std::fs::write(&ipa, b"not a real ipa").expect("write");
    let out = Command::new(env!("CARGO_BIN_EXE_openios"))
        .env("USBMUXD_SOCKET_ADDRESS", "127.0.0.1:1")
        .arg("install")
        .arg(&ipa)
        .output()
        .expect("run openios");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("OI7010"), "{err}");
    assert!(err.contains("not running"), "{err}");
}

#[test]
fn missing_ipa_is_reported() {
    let out = Command::new(env!("CARGO_BIN_EXE_openios"))
        .env("USBMUXD_SOCKET_ADDRESS", "127.0.0.1:1")
        .args(["install", "no-such-file.ipa"])
        .output()
        .expect("run openios");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("OI7018"), "{err}");
}
