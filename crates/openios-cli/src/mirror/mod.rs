//! `openios mirror`: the app runs on the real iPhone (also in the
//! background); its screen is shown on this PC, and mouse and keyboard drive
//! it. See `agent` for the phone side.

pub mod agent;
mod dns;
mod script;
pub mod session;
pub mod state;
mod view;
mod wire;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::Args;
use session::{Event, Session, Target};
use tiny_skia::Pixmap;

use crate::output::write_atomic;

#[derive(Args, Clone)]
pub struct MirrorArgs {
    /// Bundle identifier of the app [default: the app last built with --mirror]
    #[arg(value_name = "BUNDLE_ID", value_parser = crate::build::bundle_id_parser)]
    bundle_id: Option<String>,
    /// The iPhone's IP address, to skip the search on the network
    #[arg(long, value_name = "IP")]
    host: Option<String>,
    /// TCP port of the agent, with --host
    #[arg(long, default_value_t = 47011)]
    port: u16,
    /// Pixels per point of the frames the phone sends (1 to 3)
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(1..=3))]
    scale: u8,
    /// Frames per second the phone may send (1 to 30)
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=30))]
    fps: u32,
    /// Open no window; with --out, write the screen to files
    #[arg(long)]
    no_window: bool,
    /// Write screen.png and status.json here on every frame
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// The token of the app (default: the one `openios build --mirror` saved)
    #[arg(long, hide = true)]
    token: Option<String>,
    /// Run input commands from a file (for tests)
    #[arg(long, hide = true, value_name = "FILE")]
    script: Option<PathBuf>,
    /// Stop after this many seconds (for tests)
    #[arg(long, hide = true, value_name = "SECONDS")]
    seconds: Option<u64>,
}

const WINDOWS_ONLY: &str = "OI7046";

pub fn run(args: &MirrorArgs) -> anyhow::Result<ExitCode> {
    let Some(bundle_id) = args.bundle_id.clone().or_else(state::newest_app) else {
        eprintln!(
            "error[{}]: no app given and none was built with --mirror: run `openios run <project> --mirror` first, or pass the bundle id",
            session::NO_TOKEN
        );
        return Ok(ExitCode::FAILURE);
    };
    if args.no_window && args.out.is_none() && args.script.is_none() {
        eprintln!("warning: --no-window without --out shows nothing; pass --out <dir>");
    }
    if let Some(out) = &args.out {
        std::fs::create_dir_all(out)?;
    }
    let target = Target {
        bundle_id: bundle_id.clone(),
        host: args.host.clone(),
        port: args.port,
        token: args.token.clone(),
        fps: args.fps,
        scale: args.scale,
    };
    let session = Session::start(target);
    let stop = Arc::new(AtomicBool::new(false));
    let commands = session.sender.clone();
    if let Some(file) = &args.script {
        let lines = std::fs::read_to_string(file)
            .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", file.display()))?;
        script::start(&lines, commands.clone(), args.out.clone(), stop.clone())
            .map_err(anyhow::Error::msg)?;
    }
    eprintln!(
        "mirroring {bundle_id}: this is the real app on the real phone, but frames are \
         software-rendered, so blur/material and some animations are missing"
    );
    let mut shown = Shown::new(args, &bundle_id, stop.clone());
    let deadline = args
        .seconds
        .map(|s| Instant::now() + Duration::from_secs(s));
    let mut exit = ExitCode::SUCCESS;
    loop {
        if deadline.is_some_and(|d| Instant::now() >= d) || stop.load(Ordering::SeqCst) {
            break;
        }
        if shown.closed() {
            break;
        }
        match session.events.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => {
                if let Err(why) = shown.handle(event, &commands) {
                    eprintln!("error[{WINDOWS_ONLY}]: {why}");
                    exit = ExitCode::FAILURE;
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    stop.store(true, Ordering::SeqCst);
    session.stop();
    Ok(exit)
}

/// What is on show, in a window and/or in files.
struct Shown {
    window: bool,
    out: Option<PathBuf>,
    bundle_id: String,
    app: String,
    view: Option<view::View>,
    stop: Arc<AtomicBool>,
    status: serde_json::Value,
    frames: u64,
    connected: bool,
    last_hash: String,
    last_frame_ms: u128,
    started: Instant,
}

impl Shown {
    fn new(args: &MirrorArgs, bundle_id: &str, stop: Arc<AtomicBool>) -> Self {
        Self {
            window: !args.no_window,
            out: args.out.clone(),
            bundle_id: bundle_id.to_string(),
            app: bundle_id.to_string(),
            view: None,
            stop,
            status: serde_json::Value::Null,
            frames: 0,
            connected: false,
            last_hash: String::new(),
            last_frame_ms: 0,
            started: Instant::now(),
        }
    }

    fn closed(&self) -> bool {
        self.view.as_ref().is_some_and(view::View::is_closed)
    }

    fn handle(&mut self, event: Event, commands: &session::Commands) -> Result<(), String> {
        match event {
            Event::Connected(addr) => {
                self.connected = true;
                eprintln!("connected to {addr}");
                self.write_status();
            }
            Event::Status(status, raw) => {
                if !status.app.is_empty() {
                    self.app = status.app.clone();
                }
                self.status = raw;
                self.write_status();
            }
            Event::Debug(text) => eprintln!("debug:\n{text}"),
            Event::Problem { code, text } => {
                eprintln!("error[{code}]: {text}");
                if matches!(code, session::LOST | session::NOT_FOUND) {
                    self.connected = false;
                    if let Some(view) = &mut self.view {
                        view.show_lost(vec![
                            "Connection lost, reconnecting...".to_string(),
                            text.clone(),
                        ]);
                    }
                }
                self.write_status();
            }
            Event::Frame { header, png } => {
                self.frames += 1;
                self.last_frame_ms = self.started.elapsed().as_millis();
                self.last_hash = fnv(&png);
                if let Some(dir) = &self.out {
                    let _ = write_atomic(&dir.join("screen.png"), &png);
                }
                if self.window {
                    let pixmap = Pixmap::decode_png(&png)
                        .map_err(|e| format!("the phone sent a damaged frame: {e}"));
                    match pixmap {
                        Ok(pixmap) => {
                            self.show(pixmap, (header.width_pt, header.height_pt), commands)?
                        }
                        Err(why) => eprintln!("warning: {why}"),
                    }
                }
                self.write_status();
            }
        }
        Ok(())
    }

    fn show(
        &mut self,
        pixmap: Pixmap,
        size_pt: (u16, u16),
        commands: &session::Commands,
    ) -> Result<(), String> {
        let stale = self.view.as_ref().is_some_and(|v| v.size_pt() != size_pt);
        if stale {
            // The phone turned or resized: the window cannot, so open a new one.
            self.view = None;
        }
        if self.view.is_none() {
            let opened = view::View::open(&self.app, size_pt, commands.clone(), self.stop.clone())
                .map_err(|e| format!("cannot open the window: {e} (use --no-window --out <dir> without a display)"))?;
            self.view = Some(opened);
        }
        if let Some(view) = &mut self.view {
            view.show(pixmap);
        }
        Ok(())
    }

    fn write_status(&self) {
        let Some(dir) = &self.out else {
            return;
        };
        let mut json = match &self.status {
            serde_json::Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        json.insert("connected".into(), self.connected.into());
        json.insert("bundleId".into(), self.bundle_id.clone().into());
        json.insert("framesReceived".into(), self.frames.into());
        json.insert("frameHash".into(), self.last_hash.clone().into());
        json.insert(
            "lastFrameAgoMs".into(),
            (self
                .started
                .elapsed()
                .as_millis()
                .saturating_sub(self.last_frame_ms) as u64)
                .into(),
        );
        if let Ok(text) = serde_json::to_vec_pretty(&json) {
            let _ = write_atomic(&dir.join("status.json"), &text);
        }
    }
}

fn fnv(data: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Keeps the token of a `--mirror` build where the PC side finds it: next to
/// the build output, and in the state folder by bundle id.
pub fn remember_build(bundle_id: &str, token: &str, output: &Path, log: &mut dyn Write) {
    let beside = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join("mirror-token");
    let saved = std::fs::write(&beside, token)
        .map_err(|e| format!("cannot write {}: {e}", beside.display()))
        .and_then(|()| state::save_token(bundle_id, token).map(|_| ()));
    let _ = match saved {
        Ok(()) => writeln!(
            log,
            "mirror agent added; token saved for {bundle_id} (also in {}). Run `openios mirror {bundle_id}` once the app runs on the phone.",
            beside.display()
        ),
        Err(why) => writeln!(log, "warning: the mirror token was not saved: {why}"),
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Wrapper {
        #[command(flatten)]
        args: MirrorArgs,
    }

    #[test]
    fn defaults_and_limits() {
        let args = Wrapper::try_parse_from(["mirror"]).unwrap().args;
        assert_eq!((args.port, args.scale, args.fps), (47011, 2, 10));
        assert!(args.bundle_id.is_none());
        for bad in [
            ["--scale", "4"],
            ["--scale", "0"],
            ["--fps", "31"],
            ["--fps", "0"],
        ] {
            assert!(Wrapper::try_parse_from(["mirror", bad[0], bad[1]]).is_err());
        }
        let args = Wrapper::try_parse_from([
            "mirror",
            "com.a.b",
            "--host",
            "10.0.0.2",
            "--no-window",
            "--out",
            "x",
            "--fps",
            "30",
        ])
        .unwrap()
        .args;
        assert_eq!(args.bundle_id.as_deref(), Some("com.a.b"));
        assert!(args.no_window && args.fps == 30);
    }

    #[test]
    fn hashes_differ_for_different_frames() {
        assert_ne!(fnv(b"a"), fnv(b"b"));
        assert_eq!(fnv(b"a").len(), 16);
    }
}
