//! `openios devices`: read-only list of connected iPhones.

use std::io::Write;
use std::process::ExitCode;

use openios_deploy::devices::{list_devices, DeviceError, DeviceInfo};
use serde::Serialize;

#[derive(Serialize)]
struct JsonDevice<'a> {
    name: &'a str,
    ios_version: &'a str,
    udid: &'a str,
    connection: &'static str,
    developer_mode: Option<bool>,
}

#[derive(Serialize)]
struct JsonError<'a> {
    code: &'static str,
    message: &'a str,
}

#[derive(Serialize)]
struct JsonReport<'a> {
    ok: bool,
    devices: Vec<JsonDevice<'a>>,
    error: Option<JsonError<'a>>,
}

fn developer_mode_text(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "on",
        Some(false) => "off",
        None => "unknown",
    }
}

fn human_line(device: &DeviceInfo) -> String {
    let mut line = format!(
        "{}  iOS {}  {}  Developer Mode: {}",
        device.name,
        device.ios_version,
        device.udid,
        developer_mode_text(device.developer_mode)
    );
    if device.connection.as_str() == "network" {
        line.push_str("  (network only)");
    }
    line
}

fn to_json(result: &Result<Vec<DeviceInfo>, DeviceError>) -> serde_json::Result<String> {
    let message;
    let report = match result {
        Ok(devices) => JsonReport {
            ok: true,
            devices: devices
                .iter()
                .map(|d| JsonDevice {
                    name: &d.name,
                    ios_version: &d.ios_version,
                    udid: &d.udid,
                    connection: d.connection.as_str(),
                    developer_mode: d.developer_mode,
                })
                .collect(),
            error: None,
        },
        Err(e) => {
            message = e.to_string();
            JsonReport {
                ok: false,
                devices: Vec::new(),
                error: Some(JsonError {
                    code: e.code(),
                    message: &message,
                }),
            }
        }
    };
    serde_json::to_string(&report)
}

fn write_report(
    out: &mut impl Write,
    err: &mut impl Write,
    result: &Result<Vec<DeviceInfo>, DeviceError>,
    json: bool,
) -> anyhow::Result<ExitCode> {
    if json {
        writeln!(out, "{}", to_json(result)?)?;
    }
    match result {
        Ok(devices) => {
            if !json {
                for device in devices {
                    writeln!(out, "{}", human_line(device))?;
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => {
            if !json {
                writeln!(err, "error[{}]: {e}", e.code())?;
            }
            Ok(ExitCode::from(1))
        }
    }
}

pub fn run(json: bool) -> anyhow::Result<ExitCode> {
    let result = list_devices();
    write_report(
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
        &result,
        json,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use openios_deploy::devices::ConnectionKind;

    fn device(connection: ConnectionKind, dev: Option<bool>) -> DeviceInfo {
        DeviceInfo {
            name: "Test Phone".into(),
            ios_version: "17.4".into(),
            udid: "00008110-000A".into(),
            connection,
            developer_mode: dev,
        }
    }

    #[test]
    fn human_line_shows_developer_mode_and_network() {
        let on = human_line(&device(ConnectionKind::Usb, Some(true)));
        assert_eq!(
            on,
            "Test Phone  iOS 17.4  00008110-000A  Developer Mode: on"
        );
        assert!(human_line(&device(ConnectionKind::Usb, Some(false))).ends_with("off"));
        assert!(human_line(&device(ConnectionKind::Usb, None)).ends_with("unknown"));
        assert!(human_line(&device(ConnectionKind::Network, None)).ends_with("(network only)"));
    }

    #[test]
    fn json_shape_is_stable() {
        let ok = Ok(vec![device(ConnectionKind::Network, None)]);
        assert_eq!(
            to_json(&ok).expect("json"),
            r#"{"ok":true,"devices":[{"name":"Test Phone","ios_version":"17.4","udid":"00008110-000A","connection":"network","developer_mode":null}],"error":null}"#
        );
        let err = Err(DeviceError::Locked);
        let text = to_json(&err).expect("json");
        assert!(text.starts_with(r#"{"ok":false,"devices":[],"error":{"code":"OI7004","message":"#));
    }

    #[test]
    fn exit_codes_and_streams() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code =
            write_report(&mut out, &mut err, &Err(DeviceError::NoDevices), false).expect("write");
        assert_eq!(code, ExitCode::from(1));
        assert!(out.is_empty());
        assert!(String::from_utf8_lossy(&err).starts_with("error[OI7002]: "));

        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ok = Ok(vec![device(ConnectionKind::Usb, Some(true))]);
        let code = write_report(&mut out, &mut err, &ok, false).expect("write");
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(err.is_empty());
        assert_eq!(String::from_utf8_lossy(&out).lines().count(), 1);
    }
}
