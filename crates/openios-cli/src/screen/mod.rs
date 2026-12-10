//! `openios screen`: the real iPhone's screen (iOS 27 and newer) in a window
//! on this PC, over USB, with mouse and keyboard going back. Apple's own
//! display service does the streaming; this side decodes and shows it.

pub mod decoder;
pub mod geometry;
#[cfg(windows)]
pub mod keys;
pub mod nv12;
pub mod script;
pub mod status;
#[cfg(windows)]
pub mod window;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::Args;
use openios_deploy::screen::{AccessUnit, Input};
use openios_deploy::wifi::{self, WifiTarget};
use openios_deploy::{ScreenError, ScreenInfo, ScreenSession, Target};

use crate::output::write_atomic;
use decoder::{DecodeError, Decoder};
use nv12::Nv12;
use status::{Counters, Status};

/// Diagnostic codes of the decoder side (the device side has its own, see
/// `ScreenError::code`).
const DECODER_UNSUPPORTED: &str = "OI7053";
const DECODER_MISSING: &str = "OI7054";
const DECODER_FAILED: &str = "OI7055";

fn decode_code(e: &DecodeError) -> &'static str {
    match e {
        DecodeError::Unsupported => DECODER_UNSUPPORTED,
        DecodeError::NoDecoder => DECODER_MISSING,
        DecodeError::Failed(_) => DECODER_FAILED,
    }
}

#[derive(Args, Clone)]
#[command(after_help = "Keys in the window (US layout):\n  \
    left mouse button   touch (drag to swipe)\n  \
    right mouse button  Home\n  \
    F1 Home, F2 Lock, F3 Volume up, F4 Volume down\n  \
    Ctrl+A/C/V/X/Z      Cmd+A/C/V/X/Z on the phone\n\
\n\
This is a preview of the real phone's screen over USB, for development. It needs \
iOS 27 or newer, Developer Mode, and the developer disk image mounted.")]
pub struct ScreenArgs {
    /// Which iPhone, when more than one is connected
    #[arg(long, value_name = "UDID")]
    udid: Option<String>,
    /// Use the Wi-Fi link (the phone must have been set up once over USB)
    #[arg(long, conflicts_with = "usb")]
    wifi: bool,
    /// Use the USB cable even if Wi-Fi would work
    #[arg(long)]
    usb: bool,
    /// Window size as a fraction of the phone's pixels, 0.1 to 1.0 [default: fit the screen]
    #[arg(long, value_name = "FACTOR")]
    scale: Option<f32>,
    /// Open no window; with --out, write the screen to files
    #[arg(long, hide = true)]
    no_window: bool,
    /// Write screen.png and status.json here
    #[arg(long, hide = true, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Stop after this many seconds
    #[arg(long, hide = true, value_name = "SECONDS")]
    seconds: Option<u64>,
    /// Run input steps from a file (see script.rs)
    #[arg(long, hide = true, value_name = "FILE")]
    script: Option<PathBuf>,
}

/// How the phone is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Usb,
    Wifi,
}

/// USB when it is plugged in, else Wi-Fi; a flag forces one.
pub fn choose_transport(force_wifi: bool, force_usb: bool, usb_present: bool) -> Transport {
    if force_wifi {
        Transport::Wifi
    } else if force_usb || usb_present {
        Transport::Usb
    } else {
        Transport::Wifi
    }
}

/// How long to listen for the phone on the network.
const WIFI_SEARCH: std::time::Duration = std::time::Duration::from_secs(10);

/// Finds a paired phone on the network (mDNS `_remotepairing._tcp`; the
/// advertisement's authTag must match a saved record).
fn find_wifi(udid: Option<&str>) -> Result<WifiTarget, ScreenError> {
    let mut records = wifi::saved_records();
    if let Some(udid) = udid {
        records.retain(|r| r.udid.eq_ignore_ascii_case(udid));
    }
    if records.is_empty() {
        return Err(ScreenError::NotPaired);
    }
    eprintln!("Looking for the iPhone on the Wi-Fi network...");
    let found = crate::dns::discover_service(
        wifi::SERVICE,
        |s| wifi::match_record(&records, &s.txt).is_some(),
        WIFI_SEARCH,
    )
    .map_err(|_| ScreenError::NotOnNetwork)?;
    for service in found {
        let (Some(record), Some(ip)) = (
            wifi::match_record(&records, &service.txt),
            service.addrs.first(),
        ) else {
            continue;
        };
        if service.port != 0 {
            return Ok(WifiTarget {
                record: record.clone(),
                addr: wifi::addr_of((*ip).into(), service.port),
            });
        }
    }
    Err(ScreenError::NotOnNetwork)
}

/// Sets Wi-Fi up for the USB phone the first time. A failure is only a
/// warning: the USB stream still works.
fn set_up_wifi(udid: &str) {
    if wifi::saved_record(udid).is_some() {
        return;
    }
    eprintln!("Setting up Wi-Fi for this iPhone (once)...");
    match wifi::pair_over_usb(Some(udid), |_| {}) {
        Ok(_) => eprintln!("Wi-Fi is set up: next time the cable is not needed."),
        Err(e) => eprintln!("warning[{}]: Wi-Fi setup failed: {e}", e.code()),
    }
}

fn fail(code: &str, message: &str) -> anyhow::Result<ExitCode> {
    eprintln!("error[{code}]: {message}");
    Ok(ExitCode::FAILURE)
}

pub fn run(args: &ScreenArgs) -> anyhow::Result<ExitCode> {
    if let Some(s) = args.scale {
        if !(0.1..=1.0).contains(&s) {
            return fail("OI7056", "--scale must be between 0.1 and 1.0");
        }
    }
    let steps = match &args.script {
        Some(path) => match script::parse(&std::fs::read_to_string(path)?) {
            Ok(steps) => steps,
            Err(e) => return fail("OI7056", &e),
        },
        None => Vec::new(),
    };
    if let Some(out) = &args.out {
        std::fs::create_dir_all(out)?;
    }
    let windowed = !args.no_window;
    if windowed && !cfg!(windows) {
        return fail(
            DECODER_UNSUPPORTED,
            "screen decoding is only implemented on Windows",
        );
    }
    // Fail early (before the phone is touched) when there is no decoder; the
    // pump thread makes its own, as a Media Foundation transform stays on
    // the thread that made it.
    if let Err(e) = Decoder::new() {
        return fail(decode_code(&e), &e.to_string());
    }
    let usb_present = openios_deploy::connected_udid(args.udid.as_deref()).ok();
    let transport = choose_transport(args.wifi, args.usb, usb_present.is_some());
    let target = match transport {
        Transport::Usb => {
            if let Some(udid) = &usb_present {
                set_up_wifi(udid);
            }
            Target::Usb(args.udid.clone())
        }
        Transport::Wifi => match find_wifi(args.udid.as_deref()) {
            Ok(t) => Target::Wifi(Box::new(t)),
            Err(e) => return fail(e.code(), &e.to_string()),
        },
    };
    let transport_name = target.name();
    eprintln!(
        "Connecting to the iPhone ({})...",
        if transport == Transport::Usb {
            "USB"
        } else {
            "Wi-Fi"
        }
    );
    let session = match ScreenSession::start(target, |p| eprintln!("{p}")) {
        Ok(s) => s,
        Err(e) => return fail(e.code(), &e.to_string()),
    };
    eprintln!(
        "Streaming iOS {} ({}).",
        session.info.ios,
        session
            .info
            .screen
            .map_or("size unknown".to_owned(), |(w, h)| format!("{w}x{h}"))
    );

    let stop = Arc::new(AtomicBool::new(false));
    let latest: Arc<Mutex<Option<Nv12>>> = Arc::new(Mutex::new(None));
    let started = Instant::now();
    let deadline = args.seconds.map(|s| started + Duration::from_secs(s));

    // Input steps of a script run beside the stream.
    let script_thread = (!steps.is_empty()).then(|| {
        let control = session.control.clone();
        let (stop, latest, out) = (stop.clone(), latest.clone(), args.out.clone());
        std::thread::spawn(move || run_script(steps, control, &stop, &latest, out.as_deref()))
    });

    let (shown_tx, shown_rx) = std::sync::mpsc::channel::<Nv12>();
    let mut session = session;
    let frames = session.take_frames();
    let info = session.info.clone();
    let pump = Pump {
        frames,
        info: info.clone(),
        stop: stop.clone(),
        deadline,
        latest: latest.clone(),
        windowed,
        out: args.out.clone(),
        shown: shown_tx,
        started,
    };

    let counters = if windowed {
        let worker = std::thread::spawn(move || pump.run());
        let result = open_window(args, &session, shown_rx, &stop);
        stop.store(true, Ordering::SeqCst);
        let counters = worker.join().unwrap_or_default();
        if let Err(e) = result {
            session.stop();
            return fail("OI7057", &format!("could not open the window: {e}"));
        }
        counters
    } else {
        pump.run()
    };

    stop.store(true, Ordering::SeqCst);
    if let Some(t) = script_thread {
        let _ = t.join();
    }
    let reason = session.end_reason();
    session.stop();
    if let Some(dir) = &args.out {
        let frame = latest.lock().ok().and_then(|g| g.clone());
        let (width, height) = frame.as_ref().map_or((0, 0), |f| (f.width, f.height));
        let status = Status {
            fps: counters.fps(),
            frames: counters.frames,
            keyframes: counters.keyframes,
            decode_errors: counters.decode_errors,
            decoder: pump_decoder_name(),
            width,
            height,
            ios: info.ios.clone(),
            transport: transport_name.to_owned(),
            seconds: started.elapsed().as_secs_f64(),
        };
        write_atomic(&dir.join("status.json"), status.to_json().as_bytes())?;
        if let Some(frame) = &frame {
            write_png(&dir.join("screen.png"), frame)?;
        }
    }
    if let Some(reason) = reason {
        eprintln!("The stream ended: {reason}");
        if counters.frames == 0 {
            return Ok(ExitCode::FAILURE);
        }
    }
    if counters.frames == 0 {
        return fail(
            "OI7051",
            "no picture arrived from the phone (is it unlocked and awake?)",
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn pump_decoder_name() -> String {
    "Media Foundation HEVC".to_owned()
}

#[cfg(windows)]
fn open_window(
    args: &ScreenArgs,
    session: &ScreenSession,
    frames: Receiver<Nv12>,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    let picture = session.info.screen.unwrap_or((1206, 2622));
    let size = window::window_size(picture, args.scale);
    window::run(
        "iPhone (preview mirror)",
        size,
        frames,
        session.control.clone(),
        stop.clone(),
    )
}

#[cfg(not(windows))]
fn open_window(
    _: &ScreenArgs,
    _: &ScreenSession,
    _: Receiver<Nv12>,
    _: &Arc<AtomicBool>,
) -> Result<(), String> {
    Err("screen decoding is only implemented on Windows".to_owned())
}

/// Decodes the phone's frames and hands the pictures on.
struct Pump {
    frames: Receiver<AccessUnit>,
    info: ScreenInfo,
    stop: Arc<AtomicBool>,
    deadline: Option<Instant>,
    latest: Arc<Mutex<Option<Nv12>>>,
    windowed: bool,
    out: Option<PathBuf>,
    shown: Sender<Nv12>,
    started: Instant,
}

impl Pump {
    fn run(mut self) -> Counters {
        let mut counters = Counters::default();
        let mut decoder = match Decoder::new() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("error[{}]: {e}", decode_code(&e));
                self.stop.store(true, Ordering::SeqCst);
                return counters;
            }
        };
        let mut last_png = Instant::now();
        loop {
            if self.stop.load(Ordering::SeqCst)
                || self.deadline.is_some_and(|d| Instant::now() >= d)
            {
                break;
            }
            let au = match self.frames.recv_timeout(Duration::from_millis(100)) {
                Ok(au) => au,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            // Every frame is decoded: later ones refer to earlier ones.
            for unit in std::iter::once(au) {
                if unit.is_key {
                    counters.keyframes += 1;
                }
                match decoder.decode(&unit.data) {
                    Ok(pictures) => {
                        for mut picture in pictures {
                            let crop = geometry::crop_size(
                                (picture.width, picture.height),
                                self.info.screen,
                            );
                            picture.width = crop.0;
                            picture.height = crop.1;
                            counters.picture(self.started.elapsed().as_millis() as u64);
                            self.on_picture(picture, &mut last_png);
                        }
                    }
                    Err(e) => {
                        counters.decode_errors += 1;
                        eprintln!("warning[{}]: {e}", decode_code(&e));
                        decoder.reset();
                    }
                }
            }
        }
        counters
    }

    fn on_picture(&mut self, picture: Nv12, last_png: &mut Instant) {
        if self.windowed {
            let _ = self.shown.send(picture.clone());
        }
        if !self.windowed && last_png.elapsed() >= Duration::from_secs(1) {
            *last_png = Instant::now();
            if let Some(dir) = &self.out {
                let _ = write_png(&dir.join("screen.png"), &picture);
            }
        }
        if let Ok(mut slot) = self.latest.lock() {
            *slot = Some(picture);
        }
    }
}

fn run_script(
    steps: Vec<script::Step>,
    control: Sender<Input>,
    stop: &AtomicBool,
    latest: &Mutex<Option<Nv12>>,
    out: Option<&Path>,
) {
    // Give the phone its quiet start before any input.
    std::thread::sleep(Duration::from_millis(3500));
    for step in steps {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match step {
            script::Step::Wait(ms) => std::thread::sleep(Duration::from_millis(ms)),
            script::Step::Send(inputs) => {
                for input in inputs {
                    let _ = control.send(input);
                }
            }
            script::Step::Snapshot(name) => {
                let frame = latest.lock().ok().and_then(|g| g.clone());
                if let (Some(frame), Some(dir)) = (frame, out) {
                    let _ = write_png(&dir.join(format!("{name}.png")), &frame);
                }
            }
        }
    }
}

/// Writes a decoded picture as a PNG file.
pub fn write_png(path: &Path, frame: &Nv12) -> anyhow::Result<()> {
    let size = tiny_skia::IntSize::from_wh(frame.width, frame.height)
        .ok_or_else(|| anyhow::anyhow!("empty picture"))?;
    let pixmap = tiny_skia::Pixmap::from_vec(frame.to_rgba(), size)
        .ok_or_else(|| anyhow::anyhow!("bad picture size"))?;
    write_atomic(path, &pixmap.encode_png()?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_wins_when_plugged_in_unless_wifi_is_forced() {
        assert_eq!(choose_transport(false, false, true), Transport::Usb);
        assert_eq!(choose_transport(false, false, false), Transport::Wifi);
        assert_eq!(choose_transport(true, false, true), Transport::Wifi);
        assert_eq!(choose_transport(false, true, false), Transport::Usb);
    }
}
