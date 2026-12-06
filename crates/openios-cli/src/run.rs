//! `openios run`: build, sign, install and start an app on a USB-connected
//! iPhone with one command. Each step is the same code as the matching
//! command (`build`, `sign`, `install`); only the start is new.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;
use openios_deploy::{connected_udid, install_ipa, launch_app, launch_app_following, Ended};
use serde::Serialize;

use crate::build::{self, BuildArgs};
use crate::sign::{self, SignArgs};

/// Folder (under `--out`) for the unsigned app; removed and rebuilt each run.
const UNSIGNED: &str = "unsigned";
/// Folder (under `--out`) for the signed .app and .ipa; same.
const SIGNED: &str = "signed";
/// Name of the unsigned .app folder (the bundle's own name is in Info.plist).
const APP_FOLDER: &str = "OpenIOSApp.app";

#[derive(Args, Clone)]
pub struct RunArgs {
    #[command(flatten)]
    build: BuildArgs,
    /// The iPhone's UDID (needed only when several are connected)
    #[arg(long)]
    udid: Option<String>,
    /// Register the device in your Apple account when Apple does not know it
    #[arg(long)]
    register_device: bool,
    /// Build, sign and install, but do not start the app
    #[arg(long)]
    no_launch: bool,
    /// After starting, print the app's output until it stops or Ctrl+C
    #[arg(long, conflicts_with = "no_launch")]
    follow: bool,
    /// Where the build and signing results go (default: ./openios-run)
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Print one JSON report on stdout (progress goes to stderr)
    #[arg(long)]
    json: bool,
}

/// The step that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Setup,
    Device,
    Build,
    Sign,
    Install,
    Launch,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct Failure {
    stage: Stage,
    code: String,
    message: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct Report {
    ok: bool,
    udid: Option<String>,
    bundle_id: Option<String>,
    ipa: Option<String>,
    installed: bool,
    launched: bool,
    pid: Option<u32>,
    /// With --follow: "app_stopped" or "interrupted".
    ended: Option<&'static str>,
    error: Option<Failure>,
}

impl Report {
    fn new() -> Self {
        Self {
            ok: false,
            udid: None,
            bundle_id: None,
            ipa: None,
            installed: false,
            launched: false,
            pid: None,
            ended: None,
            error: None,
        }
    }

    fn fail(mut self, stage: Stage, code: &str, message: impl ToString) -> Self {
        self.ok = false;
        self.error = Some(Failure {
            stage,
            code: code.to_owned(),
            message: message.to_string(),
        });
        self
    }
}

/// Checks the arguments before anything is built or sent to the phone.
fn check(args: &RunArgs) -> Result<(), String> {
    if args.build.output.is_some() {
        return Err("-o does not apply to `openios run`; use --out for the work folder".into());
    }
    Ok(())
}

/// `CFBundleIdentifier` of the .app folder at `app`.
fn bundle_id_of(app: &Path) -> Result<String, String> {
    let info = app.join("Info.plist");
    let value = plist::Value::from_file(&info)
        .map_err(|e| format!("cannot read {}: {e}", info.display()))?;
    value
        .as_dictionary()
        .and_then(|d| d.get("CFBundleIdentifier"))
        .and_then(plist::Value::as_string)
        .map(str::to_owned)
        .ok_or_else(|| format!("{} has no CFBundleIdentifier", info.display()))
}

/// Removes a folder this command owns, so that old results never mix in.
fn fresh(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn run(args: &RunArgs) -> anyhow::Result<ExitCode> {
    // With --json, stdout carries only the report.
    let mut log: Box<dyn Write> = if args.json {
        Box::new(std::io::stderr())
    } else {
        Box::new(std::io::stdout())
    };
    let report = execute(args, &mut *log);
    if args.json {
        println!("{}", serde_json::to_string(&report)?);
    } else if let Some(error) = &report.error {
        let stage = serde_json::to_value(error.stage)?;
        eprintln!(
            "error[{}] ({} step): {}",
            error.code,
            stage.as_str().unwrap_or("run"),
            error.message
        );
    }
    Ok(if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn execute(args: &RunArgs, log: &mut dyn Write) -> Report {
    let report = Report::new();
    if let Err(message) = check(args) {
        return report.fail(Stage::Setup, "OI7030", message);
    }
    let mut report = report;
    // Find the phone first: signing needs its UDID, and a missing phone
    // should not cost a whole build.
    let udid = match connected_udid(args.udid.as_deref()) {
        Ok(udid) => udid,
        Err(e) => return report.fail(Stage::Device, e.code(), e),
    };
    report.udid = Some(udid.clone());
    let _ = writeln!(log, "Found iPhone {udid}.");

    let work = args
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from("openios-run"));
    let (unsigned, signed) = (work.join(UNSIGNED), work.join(SIGNED));
    for dir in [&unsigned, &signed] {
        if let Err(e) = fresh(dir).and_then(|()| std::fs::create_dir_all(dir)) {
            let message = format!("cannot prepare {}: {e}", dir.display());
            return report.fail(Stage::Setup, "OI7031", message);
        }
    }

    let _ = writeln!(log, "Building...");
    let mut build_args = args.build.clone();
    build_args.output = Some(unsigned.join(APP_FOLDER));
    let built = match build::produce(&build_args) {
        Ok(built) => built,
        Err(d) => return report.fail(Stage::Build, d.code, d),
    };
    let bundle_id = match args
        .build
        .bundle_id
        .clone()
        .map_or_else(|| bundle_id_of(&built.output), Ok)
    {
        Ok(id) => id,
        Err(message) => return report.fail(Stage::Build, "OI7032", message),
    };
    report.bundle_id = Some(bundle_id.clone());

    let _ = writeln!(log, "Signing...");
    let sign_args = SignArgs {
        input: built.output,
        bundle_id: bundle_id.clone(),
        udid: udid.clone(),
        register_device: args.register_device,
        out: Some(signed),
    };
    let signed = match sign::sign(&sign_args, log) {
        Ok(Some(signed)) => signed,
        Ok(None) => {
            return report.fail(
                Stage::Sign,
                "OI7033",
                "the signed app failed its structural check",
            )
        }
        Err(e) => return report.fail(Stage::Sign, "OI7034", format!("{e:#}")),
    };
    report.ipa = Some(signed.ipa.display().to_string());

    if let Err(e) = install_ipa(&signed.ipa, Some(&udid), |p| {
        let _ = writeln!(log, "{p}");
    }) {
        return report.fail(Stage::Install, e.code(), e);
    }
    report.installed = true;

    if args.no_launch {
        report.ok = true;
        return report;
    }
    let mut said = |p: openios_deploy::Progress| {
        let _ = writeln!(log, "{p}");
    };
    let result = if args.follow {
        let mut out: Box<dyn Write> = if args.json {
            Box::new(std::io::stderr())
        } else {
            Box::new(std::io::stdout())
        };
        launch_app_following(&bundle_id, Some(&udid), true, &mut said, |bytes| {
            let _ = out.write_all(bytes);
            let _ = out.flush();
        })
    } else {
        launch_app(&bundle_id, Some(&udid), true, &mut said)
    };
    match result {
        Ok(launched) => {
            report.launched = true;
            report.pid = Some(launched.pid);
            report.ended = launched.ended.map(|e| match e {
                Ended::AppStopped => "app_stopped",
                Ended::Interrupted => "interrupted",
            });
            report.ok = true;
            report
        }
        Err(e) => report.fail(Stage::Launch, e.code(), e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Wrapper {
        #[command(flatten)]
        args: RunArgs,
    }

    fn parse(extra: &[&str]) -> RunArgs {
        let mut argv = vec!["run", "App.swift", "--bundle-id", "com.example.app"];
        argv.extend_from_slice(extra);
        Wrapper::try_parse_from(argv).expect("parses").args
    }

    #[test]
    fn flags_are_read() {
        let args = parse(&[
            "--udid",
            "ABC",
            "--no-launch",
            "--json",
            "--register-device",
        ]);
        assert_eq!(args.udid.as_deref(), Some("ABC"));
        assert!(args.no_launch && args.json && args.register_device);
        assert_eq!(args.build.bundle_id.as_deref(), Some("com.example.app"));
        assert!(check(&args).is_ok());
    }

    #[test]
    fn output_flag_is_refused() {
        let args = parse(&["-o", "x.app"]);
        let err = check(&args).expect_err("-o refused");
        assert!(err.contains("--out"));
    }

    #[test]
    fn failures_serialize_with_stage_and_code() {
        let report = Report::new().fail(Stage::Launch, "OI7023", "Developer Mode is off");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["ok"], false);
        assert_eq!(json["error"]["stage"], "launch");
        assert_eq!(json["error"]["code"], "OI7023");
        assert_eq!(json["launched"], false);
        assert!(json["pid"].is_null());
    }

    #[test]
    fn reads_the_bundle_id_of_an_app() {
        let dir = std::env::temp_dir().join(format!("openios-run-{}", std::process::id()));
        let app = dir.join("A.app");
        std::fs::create_dir_all(&app).unwrap();
        let mut info = plist::Dictionary::new();
        info.insert("CFBundleIdentifier".into(), "com.example.x".into());
        plist::Value::Dictionary(info)
            .to_file_xml(app.join("Info.plist"))
            .unwrap();
        assert_eq!(bundle_id_of(&app).unwrap(), "com.example.x");
        assert!(bundle_id_of(&dir.join("missing.app")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_source_fails_before_touching_the_phone_or_disk() {
        // No usbmuxd/phone is needed to see the setup error order: -o is checked first.
        let args = parse(&["-o", "x.app"]);
        let report = execute(&args, &mut Vec::new());
        assert_eq!(report.error.as_ref().map(|e| e.stage), Some(Stage::Setup));
        assert_eq!(
            report.error.as_ref().map(|e| e.code.as_str()),
            Some("OI7030")
        );
    }
}
