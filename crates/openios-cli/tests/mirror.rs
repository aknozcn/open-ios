//! `openios mirror` against a fake agent on localhost (no phone needed).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

fn message(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn mirror(state: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openios"))
        .arg("mirror")
        .args(args)
        .env("OPENIOS_STATE_DIR", state)
        .output()
        .expect("run openios")
}

#[test]
fn headless_mirror_writes_the_screen_and_the_status() {
    let dir = scratch("mirror-fake-agent");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port().to_string();
    let agent = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().expect("accept");
        let mut seen = Vec::new();
        let mut buf = [0u8; 256];
        while !seen.ends_with(b"scale 3\n") {
            let n = conn.read(&mut buf).expect("read");
            seen.extend_from_slice(&buf[..n]);
        }
        let status = br#"{"appState":"background","app":"Demo","fps":7,"renderMs":3.5,"width":10,"height":20}"#;
        conn.write_all(&message(b'S', status)).expect("status");
        let frame = [0, 10, 0, 20, 3, b'P', b'N', b'G'];
        conn.write_all(&message(b'F', &frame)).expect("frame");
        // Keep the link up until the client leaves.
        let _ = conn.read(&mut buf);
        String::from_utf8(seen).expect("utf8")
    });
    let out = dir.join("out");
    let state = dir.join("state");
    let result = mirror(
        &state,
        &[
            "com.test.fake",
            "--host",
            "127.0.0.1",
            "--port",
            &port,
            "--token",
            "secret",
            "--scale",
            "3",
            "--fps",
            "12",
            "--no-window",
            "--out",
            out.to_str().expect("utf8 path"),
            "--seconds",
            "3",
        ],
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        std::fs::read(out.join("screen.png")).expect("screen"),
        b"PNG"
    );
    let status: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("status.json")).expect("status"))
            .expect("json");
    assert_eq!(status["appState"], "background");
    assert_eq!(status["connected"], true);
    assert_eq!(status["framesReceived"], 1);
    assert_eq!(status["bundleId"], "com.test.fake");
    assert_eq!(
        agent.join().expect("agent"),
        "hello secret 1\nfps 12\nscale 3\n"
    );
}

#[test]
fn a_refused_token_is_reported_with_its_code() {
    let dir = scratch("mirror-wrong-token");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port().to_string();
    let agent = std::thread::spawn(move || {
        // The client retries every second; answer each try the same way.
        for _ in 0..2 {
            let Ok((mut conn, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 64];
            let _ = conn.read(&mut buf);
            let _ = conn.write_all(&message(b'E', b"auth: wrong token"));
        }
    });
    let result = mirror(
        &dir.join("state"),
        &[
            "com.test.fake",
            "--host",
            "127.0.0.1",
            "--port",
            &port,
            "--token",
            "bad",
            "--no-window",
            "--out",
            dir.join("out").to_str().expect("utf8 path"),
            "--seconds",
            "3",
        ],
    );
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("error[OI7041]"), "{text}");
    drop(agent);
}

#[test]
fn nothing_listening_is_reported_and_a_missing_token_too() {
    let dir = scratch("mirror-nothing");
    let state = dir.join("state");
    let out = dir.join("out");
    let out = out.to_str().expect("utf8 path");
    let result = mirror(
        &state,
        &[
            "com.test.none",
            "--host",
            "127.0.0.1",
            "--port",
            "1",
            "--token",
            "t",
            "--no-window",
            "--out",
            out,
            "--seconds",
            "2",
        ],
    );
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(text.contains("error[OI7040]"), "{text}");
    let result = mirror(
        &state,
        &[
            "com.test.none",
            "--host",
            "127.0.0.1",
            "--port",
            "1",
            "--no-window",
            "--out",
            out,
            "--seconds",
            "2",
        ],
    );
    let text = String::from_utf8_lossy(&result.stderr);
    assert!(
        text.contains("error[OI7044]") && text.contains("--mirror"),
        "{text}"
    );
}

#[test]
fn mirror_needs_an_app_output() {
    let out = Command::new(env!("CARGO_BIN_EXE_openios"))
        .args(["build", "A.swift", "--mirror"])
        .output()
        .expect("run openios");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("--mirror applies only when -o names a .app or .ipa"),
        "{text}"
    );
}
