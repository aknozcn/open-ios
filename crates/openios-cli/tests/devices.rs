//! `openios devices` without a phone or Apple's service.

use std::process::Command;

fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().expect("addr").port()
}

fn run(json: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_openios"));
    command.arg("devices");
    if json {
        command.arg("--json");
    }
    command
        .env(
            "USBMUXD_SOCKET_ADDRESS",
            format!("127.0.0.1:{}", closed_port()),
        )
        .output()
        .expect("run openios")
}

#[test]
fn service_not_running_is_one_plain_message() {
    let out = run(false);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("error[OI7001]"), "{text}");
    assert!(text.contains("Apple Devices"), "{text}");
}

#[test]
fn json_error_shape() {
    let out = run(true);
    assert_eq!(out.status.code(), Some(1));
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(value["ok"], false);
    assert_eq!(value["devices"], serde_json::json!([]));
    assert_eq!(value["error"]["code"], "OI7001");
    assert!(value["error"]["message"].is_string());
}
