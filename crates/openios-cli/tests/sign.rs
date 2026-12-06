//! `openios sign` and `openios signing setup` refusals. No test reaches the
//! network: every case stops before the first request.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-sign-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn openios(cwd: &Path, state: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openios"))
        .current_dir(cwd)
        .env("OPENIOS_STATE_DIR", state)
        .env_remove("OPENIOS_ASC_KEY_ID")
        .env_remove("OPENIOS_ASC_ISSUER_ID")
        .env_remove("OPENIOS_ASC_KEY_PATH")
        .args(args)
        .output()
        .expect("failed to run openios")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn setup_refuses_a_key_inside_the_project() {
    let project = scratch("project");
    let state = scratch("state");
    let key = project.join("AuthKey_K1.p8");
    std::fs::write(&key, "SECRET-BYTES").expect("key");
    let out = openios(
        &project,
        &state,
        &[
            "signing",
            "setup",
            "--key-id",
            "K1",
            "--issuer-id",
            "I1",
            "--key-path",
            "AuthKey_K1.p8",
        ],
    );
    assert_ne!(out.status.code(), Some(0));
    assert!(
        stderr(&out).contains("inside the project directory"),
        "{}",
        stderr(&out)
    );
    assert!(!state.join("K1").join("account.json").exists());
}

#[test]
fn setup_saves_ids_and_path_but_not_the_key() {
    let project = scratch("project2");
    let outside = scratch("outside2");
    let state = outside.join("state");
    let key = outside.join("AuthKey_K2.p8");
    std::fs::write(&key, "SECRET-BYTES").expect("key");
    let out = openios(
        &project,
        &state,
        &[
            "signing",
            "setup",
            "--key-id",
            "K2",
            "--issuer-id",
            "I2",
            "--key-path",
            key.to_str().expect("utf8"),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text =
        std::fs::read_to_string(state.join("K2").join("account.json")).expect("account.json");
    assert!(text.contains("I2") && !text.contains("SECRET"));
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(shown.contains("K2") && !shown.contains("SECRET"));
}

#[test]
fn sign_without_an_account_says_how_to_set_one_up() {
    let project = scratch("project3");
    let state = scratch("state3");
    let out = openios(
        &project,
        &state,
        &["sign", "X.app", "--bundle-id", "a.b", "--udid", "U"],
    );
    assert_ne!(out.status.code(), Some(0));
    assert!(stderr(&out).contains("signing setup"), "{}", stderr(&out));
}

#[test]
fn sign_refuses_a_state_dir_inside_the_project() {
    let project = scratch("project4");
    let outside = scratch("outside4");
    let key = outside.join("AuthKey_K4.p8");
    std::fs::write(&key, "x").expect("key");
    let out = Command::new(env!("CARGO_BIN_EXE_openios"))
        .current_dir(&project)
        .env("OPENIOS_STATE_DIR", project.join("state"))
        .env("OPENIOS_ASC_KEY_ID", "K4")
        .env("OPENIOS_ASC_ISSUER_ID", "I4")
        .env("OPENIOS_ASC_KEY_PATH", &key)
        .args(["sign", "X.app", "--bundle-id", "a.b", "--udid", "U"])
        .output()
        .expect("run");
    assert_ne!(out.status.code(), Some(0));
    assert!(
        stderr(&out).contains("inside the project directory"),
        "{}",
        stderr(&out)
    );
    assert!(!project.join("state").exists());
}
