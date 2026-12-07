//! `openios live --run`: the real simulator follows the project.
//!
//! On every save the app is compiled (in a worker thread) against the
//! simulator runtime. The window process (`openios live`) owns the window, the
//! banners and the rasterizer. The compiled app is a separate process: it sends
//! the engine's display lists to the window process over a loopback pipe
//! (`openios_engine::pipe`) and gets pointer input back. When a build works,
//! the running app writes a state snapshot, the new app starts and restores it,
//! and the old one ends only after the new one has sent its first frame. When a
//! build fails, the old app keeps running and the compiler errors go to the
//! banner and to `state.json`. The app is a simulator build, not an iOS app.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use openios_sim_host::pipe::{AppMsg, HostMsg, PointerPhase, Request, ScrollPhase, StatePhase};
use openios_sim_host::{Banner, BannerKind, HostLink, LinkEvent, Listener, StateCounts, Surface};
use serde_json::json;
use tiny_skia::Pixmap;

use crate::sim_build::{
    BuildMode, BuildReport, Builder, CompilerDiagnostic, SimBuildError, Toolchain,
};

/// A new app has this long to connect and send its first frame.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// The running app has this long to write its state snapshot.
const SAVE_TIMEOUT: Duration = Duration::from_secs(3);
/// Compiler errors listed in the banner before "+N more".
const BANNER_ITEMS: usize = 3;
/// How long the "state restored" banner stays.
pub const RESTORE_BANNER: Duration = Duration::from_secs(5);
/// App notes kept for `state.json`.
const MAX_NOTES: usize = 32;

/// The window process's clock, in microseconds since it was first read. Every
/// timestamp on the pipe comes from here; the app only echoes them.
pub fn window_time_us() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

/// Where a run-mode update stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// `--run` was not given.
    Off,
    Building,
    /// An app built from the latest sources is on screen.
    Running,
    /// The latest build failed; the last running app stays.
    Failed,
    /// Nothing to build (no `@main` app in the folder).
    Skipped,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Building => "building",
            Self::Running => "running",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// What the session knows about the real app.
pub struct RunState {
    pub phase: Phase,
    pub build_ms: Option<u64>,
    pub runtime_ms: Option<u64>,
    pub runtime_rebuilt: Vec<String>,
    pub build_mode: Option<&'static str>,
    pub compiler: Vec<CompilerDiagnostic>,
    /// The last frame the app sent, as the window process keeps it, and the
    /// scroll state of its regions: the window draws it again by itself, at
    /// other offsets, with no call into the app (see `Session::redraw_app`).
    pub surface: Surface,
    /// The last frame of the app, rasterized in this process.
    pub app_frame: Option<Pixmap>,
    /// Microseconds the last rasterization of the app's list took.
    pub raster_us: Option<u64>,
    pub app_running: bool,
    /// Save to new app pixels.
    pub app_latency_ms: Option<u64>,
    pub note: Option<String>,
    pub app_pid: Option<u32>,
    /// Frames received from the app on screen.
    pub frames: u64,
    /// Runtime notes of the app (approximations, unsupported APIs).
    pub app_notes: Vec<String>,
    /// (kept, lost, skipped) the newest app reported when it restored state.
    pub restored: Option<(u32, u32, u32)>,
    pub restored_at: Option<Instant>,
    /// What the old app saved before it was replaced.
    pub saved: Option<StateCounts>,
    /// What the banner says when the failure is not a compiler error.
    pub failure_title: Option<String>,
    /// Source lines the build adapted (see `adapt`).
    pub adapted: usize,
}

impl RunState {
    pub fn new(enabled: bool) -> Self {
        Self {
            phase: if enabled { Phase::Building } else { Phase::Off },
            build_ms: None,
            runtime_ms: None,
            runtime_rebuilt: Vec::new(),
            build_mode: None,
            compiler: Vec::new(),
            surface: Surface::new(1.0),
            app_frame: None,
            raster_us: None,
            app_running: false,
            app_latency_ms: None,
            note: None,
            app_pid: None,
            frames: 0,
            app_notes: Vec::new(),
            restored: None,
            restored_at: None,
            saved: None,
            failure_title: None,
            adapted: 0,
        }
    }

    /// A save arrived: the last verdict no longer applies.
    pub fn begin(&mut self) {
        self.phase = Phase::Building;
        self.compiler.clear();
        self.note = None;
        self.failure_title = None;
    }

    pub fn enabled(&self) -> bool {
        self.phase != Phase::Off
    }

    /// `run` while the pixels come from an app built from the latest sources.
    pub fn mode(&self) -> &'static str {
        if self.phase == Phase::Running {
            "run"
        } else {
            "preview"
        }
    }

    /// True when the app's own pixels, not the preview's, should be the base.
    pub fn prefers_app_frame(&self) -> bool {
        matches!(self.phase, Phase::Running | Phase::Failed) && self.app_frame.is_some()
    }

    /// Adds notes of the app, newest last, without repeats.
    pub fn add_notes(&mut self, lines: Vec<String>) {
        for line in lines {
            if !self.app_notes.contains(&line) {
                self.app_notes.push(line);
            }
        }
        let extra = self.app_notes.len().saturating_sub(MAX_NOTES);
        self.app_notes.drain(..extra);
    }

    pub fn json(&self) -> Option<serde_json::Value> {
        self.enabled().then(|| {
            json!({
                "phase": self.phase.name(),
                "build_ms": self.build_ms,
                "runtime_ms": self.runtime_ms,
                "runtime_rebuilt": self.runtime_rebuilt,
                "build_mode": self.build_mode,
                "app_running": self.app_running,
                "app_latency_ms": self.app_latency_ms,
                "note": self.note,
                "adapted_lines": self.adapted,
                "app": {
                    "pid": self.app_pid,
                    "frames": self.frames,
                    "raster_us": self.raster_us,
                    "notes": self.app_notes,
                },
                "state": {
                    "restored_kept": self.restored.map(|r| r.0),
                    "restored_lost": self.restored.map(|r| r.1),
                    "saved": self.saved.map(|s| s.0),
                    "not_storable": self.saved.map(|s| s.2),
                },
            })
        })
    }

    /// The banner this state asks for, if any.
    pub fn banner(&self) -> Option<Banner> {
        match self.phase {
            Phase::Failed => {
                let errors: Vec<&CompilerDiagnostic> =
                    self.compiler.iter().filter(|d| d.is_error()).collect();
                let title = match (&self.failure_title, self.app_frame.is_some()) {
                    (Some(title), _) => title.as_str(),
                    (None, true) => "Build failed: the last running app stays",
                    (None, false) => "Build failed",
                };
                let mut lines = vec![title.to_string()];
                lines.extend(errors.iter().take(BANNER_ITEMS).map(|d| diagnostic_line(d)));
                if errors.len() > BANNER_ITEMS {
                    lines.push(format!("+{} more", errors.len() - BANNER_ITEMS));
                }
                if errors.is_empty() {
                    lines.push(self.note.clone().unwrap_or_else(|| "see the log".into()));
                }
                Some(Banner {
                    kind: BannerKind::Error,
                    lines,
                })
            }
            _ => None,
        }
    }

    /// For a few seconds after a restart: how much state came back.
    pub fn restore_banner(&self) -> Option<Banner> {
        let (kept, lost, _) = self.restored?;
        if self.restored_at?.elapsed() > RESTORE_BANNER || kept + lost == 0 {
            return None;
        }
        Some(if lost > 0 {
            Banner {
                kind: BannerKind::Warning,
                lines: vec![format!(
                    "State: {kept} kept, {lost} could not be kept (the view changed or moved)"
                )],
            }
        } else {
            Banner {
                kind: BannerKind::Info,
                lines: vec![format!("State: {kept} value(s) kept")],
            }
        })
    }

    pub fn building_banner() -> Banner {
        Banner {
            kind: BannerKind::Info,
            lines: vec!["Compiling the app (preview is approximate, not iOS)".into()],
        }
    }
}

fn diagnostic_line(d: &CompilerDiagnostic) -> String {
    if d.file.is_empty() {
        return d.message.clone();
    }
    // swiftc prints Windows paths even when this runs elsewhere (tests, logs).
    let name = d.file.rsplit(['/', '\\']).next().unwrap_or(&d.file);
    format!("{name}:{}:{} {}", d.line, d.col, d.message)
}

pub fn compiler_json(d: &CompilerDiagnostic) -> serde_json::Value {
    json!({
        "severity": d.severity,
        "code": "swiftc",
        "message": d.message,
        "file": d.file,
        "line": d.line,
        "col": d.col,
        "source": "swiftc",
    })
}

/// What a build job came to.
pub enum Outcome {
    Built(BuildReport),
    /// No source declares `@main`: nothing to run.
    NoApp,
    Failed {
        diagnostics: Vec<CompilerDiagnostic>,
        log: String,
    },
    Setup(String),
}

pub enum Msg {
    Built {
        seq: u64,
        /// Source lines the staging pass adapted for the simulator.
        adapted: usize,
        outcome: Outcome,
    },
    /// Something from the app process `gen`.
    App { gen: u64, event: LinkEvent },
}

struct Job {
    seq: u64,
    files: Vec<PathBuf>,
}

/// Where the toolchain pieces live.
pub struct RunConfig {
    pub runtime_dir: PathBuf,
    pub host_dir: PathBuf,
    pub build_dir: PathBuf,
    pub mode: BuildMode,
    pub scale: u32,
}

/// `runtime/` of the checkout: `--runtime-dir`, else searched upward from the
/// current folder and the executable, else where this binary was built.
pub fn find_runtime_dir(flag: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(dir) = flag {
        return if dir.join("modules.txt").is_file() {
            Ok(dir.to_path_buf())
        } else {
            Err(format!("{} has no modules.txt", dir.display()))
        };
    }
    let starts = [
        std::env::current_dir().ok(),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf)),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
    ];
    for start in starts.into_iter().flatten() {
        for dir in start.ancestors() {
            let candidate = dir.join("runtime");
            if candidate.join("modules.txt").is_file() {
                return Ok(candidate);
            }
        }
    }
    Err("the simulator runtime folder was not found (pass --runtime-dir)".into())
}

/// The folder with `openios_sim_host.dll`: `--host-dir`, else beside this
/// executable (or one level up, for test binaries in `deps/`).
pub fn find_host_dir(flag: Option<&Path>) -> Result<PathBuf, String> {
    let has = |dir: &Path| dir.join("openios_sim_host.dll.lib").is_file();
    if let Some(dir) = flag {
        return if has(dir) {
            Ok(dir.to_path_buf())
        } else {
            Err(format!("{} has no openios_sim_host.dll.lib", dir.display()))
        };
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for dir in exe.ancestors().skip(1).take(6) {
        if has(dir) {
            return Ok(dir.to_path_buf());
        }
    }
    Err("openios_sim_host.dll was not found beside openios (run 'cargo build -p openios-sim-host', or pass --host-dir)".into())
}

/// App sources of a project: every .swift file except tests and manifests.
pub fn app_sources(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    crate::live::swift_files(root, &mut files);
    files.retain(|f| {
        f.file_name().is_none_or(|n| n != "Package.swift")
            && !f
                .strip_prefix(root)
                .unwrap_or(f)
                .components()
                .any(|c| matches!(c.as_os_str().to_str(), Some("Tests" | "Build" | ".build")))
    });
    files.sort();
    files
}

fn declares_main(files: &[PathBuf]) -> bool {
    files.iter().any(|f| {
        std::fs::read_to_string(f)
            .is_ok_and(|s| s.lines().any(|l| l.trim_start().starts_with("@main")))
    })
}

/// The build worker and the app processes of one live session.
pub struct Runner {
    jobs: Sender<Job>,
    results: Receiver<Msg>,
    launcher: Launcher,
    root: PathBuf,
    /// The newest job given to the worker.
    submitted: u64,
}

impl Runner {
    pub fn start(config: RunConfig, root: &Path, state_dir: &Path) -> Result<Self, String> {
        let toolchain = Toolchain::find().map_err(|e| e.to_string())?;
        let builder = Builder::new(
            toolchain,
            config.runtime_dir,
            config.host_dir,
            config.build_dir.clone(),
            config.mode,
        );
        std::fs::create_dir_all(&config.build_dir).map_err(|e| e.to_string())?;
        let (jobs, job_rx) = mpsc::channel::<Job>();
        let (msg_tx, results) = mpsc::channel();
        let staging = config.build_dir.join("staged");
        let worker_root = root.to_path_buf();
        let worker_tx = msg_tx.clone();
        std::thread::Builder::new()
            .name("openios-build".into())
            .spawn(move || worker(&builder, &worker_root, &staging, &job_rx, &worker_tx))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            jobs,
            results,
            launcher: Launcher::new(state_dir, config.scale, &config.build_dir, msg_tx)?,
            root: root.to_path_buf(),
            submitted: 0,
        })
    }

    /// Asks for a build of the current sources.
    pub fn submit(&mut self, seq: u64) {
        self.submitted = seq;
        let _ = self.jobs.send(Job {
            seq,
            files: app_sources(&self.root),
        });
    }

    pub fn try_recv(&self) -> Option<Msg> {
        self.results.try_recv().ok()
    }

    pub fn is_stale(&self, seq: u64) -> bool {
        seq < self.submitted
    }

    pub fn launcher(&mut self) -> &mut Launcher {
        &mut self.launcher
    }
}

fn worker(builder: &Builder, root: &Path, staging: &Path, jobs: &Receiver<Job>, out: &Sender<Msg>) {
    while let Ok(mut job) = jobs.recv() {
        // Only the newest request matters.
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        let seq = job.seq;
        let send = |adapted: usize, outcome: Outcome| {
            out.send(Msg::Built {
                seq,
                adapted,
                outcome,
            })
        };
        if !declares_main(&job.files) {
            if send(0, Outcome::NoApp).is_err() {
                return;
            }
            continue;
        }
        let staged = match crate::adapt::stage(root, &job.files, staging) {
            Ok(staged) => staged,
            Err(why) => {
                if send(0, Outcome::Setup(why)).is_err() {
                    return;
                }
                continue;
            }
        };
        let adapted = staged.adaptations.len();
        let name = format!("app-{seq}");
        let outcome = match builder.build(&staged.files, &name) {
            Ok(mut report) => {
                point_back(&mut report.diagnostics, staging, root);
                Outcome::Built(report)
            }
            Err(SimBuildError::Failed {
                mut diagnostics,
                log,
            }) => {
                point_back(&mut diagnostics, staging, root);
                Outcome::Failed { diagnostics, log }
            }
            Err(SimBuildError::Setup(m)) => Outcome::Setup(m),
        };
        if send(adapted, outcome).is_err() {
            return;
        }
    }
}

/// Compiler messages name staged copies: show the files the user edits.
fn point_back(diagnostics: &mut [CompilerDiagnostic], staging: &Path, root: &Path) {
    for d in diagnostics {
        d.file = crate::adapt::original_path(&d.file, staging, root);
    }
}

/// What the app processes did.
#[derive(Debug)]
pub enum LaunchEvent {
    /// The new app sent its first frame; the old one is gone.
    Ready {
        pid: u32,
    },
    /// A frame from the app on screen: the display list (scrolled content in
    /// content coordinates) and the `SCRL` section that describes its regions.
    Frame {
        list: Vec<u8>,
        scroll: Option<Vec<u8>>,
        /// The scene animates: the window sends ticks (see [`Ticker`]).
        wants_ticks: bool,
    },
    Notes(Vec<String>),
    /// The new app restored state: kept, lost, skipped.
    Restored(StateCounts),
    Reply {
        id: u32,
        ok: bool,
        text: String,
    },
    /// A new app did not start (or never sent a frame).
    StartFailed(String),
    /// The app on screen ended by itself.
    Exited(String),
}

/// Decides when the window asks the app for the next animation step: while
/// the last frame wanted ticks, one [`HostMsg::Tick`] goes out at most every
/// 16 ms, the next only after the frame it caused arrived (or after 100 ms, in
/// case the app dropped it). Pure: the caller passes the clock.
#[derive(Debug, Default)]
pub struct Ticker {
    wants: bool,
    waiting: bool,
    sent_us: Option<u64>,
}

impl Ticker {
    /// The shortest time between two ticks.
    pub const EVERY_US: u64 = 16_000;
    /// How long a tick is waited for before the next one goes out.
    pub const GIVE_UP_US: u64 = 100_000;

    /// A frame of the app arrived.
    pub fn frame(&mut self, wants_ticks: bool) {
        self.wants = wants_ticks;
        self.waiting = false;
    }

    /// A new app is on screen, or none.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The window clock to send now, if a tick is due at `now_us`.
    pub fn due(&mut self, now_us: u64) -> Option<u64> {
        if !self.wants {
            return None;
        }
        let since = self
            .sent_us
            .map_or(u64::MAX, |sent| now_us.saturating_sub(sent));
        let limit = if self.waiting {
            Self::GIVE_UP_US
        } else {
            Self::EVERY_US
        };
        if since < limit {
            return None;
        }
        self.sent_us = Some(now_us);
        self.waiting = true;
        Some(now_us)
    }
}

/// Input for the app that is on screen. Shared with the window's input
/// callback and the control channel.
pub struct Input {
    link: Mutex<Option<Arc<HostLink>>>,
    /// False while the pixels are not the app's (a preview, a build).
    open: AtomicBool,
    sent: AtomicU32,
    handled: AtomicU32,
    /// Pointer events sent to the app on screen, from 1 (the `seq` of the next
    /// one is this plus 1).
    pointer_seq: AtomicU64,
}

impl Input {
    fn new() -> Self {
        Self {
            link: Mutex::new(None),
            open: AtomicBool::new(false),
            sent: AtomicU32::new(0),
            handled: AtomicU32::new(0),
            pointer_seq: AtomicU64::new(0),
        }
    }

    fn set_link(&self, link: Option<Arc<HostLink>>) {
        if let Ok(mut slot) = self.link.lock() {
            *slot = link;
        }
        self.sent.store(0, Ordering::SeqCst);
        self.handled.store(0, Ordering::SeqCst);
        self.pointer_seq.store(0, Ordering::SeqCst);
    }

    /// Lets input through (the app's own pixels are on screen) or not.
    pub fn set_open(&self, open: bool) {
        self.open.store(open, Ordering::SeqCst);
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }

    fn send(&self, msg: &HostMsg) -> bool {
        self.send_counted(msg, true)
    }

    /// `counted`: the app acknowledges the message (`Handled`), so `sent`
    /// includes it. A scroll report is not acknowledged: the app only mirrors
    /// it on its reader thread.
    fn send_counted(&self, msg: &HostMsg, counted: bool) -> bool {
        if !self.is_open() {
            return false;
        }
        let Ok(slot) = self.link.lock() else {
            return false;
        };
        match slot.as_ref() {
            Some(link) if link.send(msg) => {
                if counted {
                    self.sent.fetch_add(1, Ordering::SeqCst);
                }
                true
            }
            _ => false,
        }
    }

    /// A raw pointer event in device points, stamped with the window clock and
    /// a sequence number. The window process forwards what the pointer does;
    /// what counts as a tap is the app's call.
    pub fn pointer(&self, phase: PointerPhase, x: f32, y: f32) -> bool {
        let seq = self.pointer_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(&HostMsg::Pointer {
            phase,
            x,
            y,
            seq,
            time_us: window_time_us(),
        })
    }

    pub fn text(&self, text: &str) -> bool {
        self.send(&HostMsg::Text(text.to_string()))
    }

    /// Asks the app to paint its animation at window time `time_us`. Not
    /// acknowledged (the frame is the answer).
    pub fn tick(&self, time_us: u64) -> bool {
        self.send_counted(&HostMsg::Tick { time_us }, false)
    }

    /// Tells the app where a scroll region is (the window scrolls by itself;
    /// the app mirrors the offset for hit tests).
    pub fn scroll_changed(&self, report: &openios_sim_host::ScrollReport, settled: bool) -> bool {
        self.send_counted(
            &HostMsg::ScrollChanged {
                region: report.region,
                key_hash: report.key_hash,
                x: report.offset.0,
                y: report.offset.1,
                phase: if settled {
                    ScrollPhase::Settled
                } else {
                    ScrollPhase::Moving
                },
            },
            false,
        )
    }

    /// Input messages sent to the app on screen.
    pub fn sent(&self) -> u32 {
        self.sent.load(Ordering::SeqCst)
    }

    /// True once the app has handled `target` input messages.
    pub fn handled_at_least(&self, target: u32) -> bool {
        self.handled.load(Ordering::SeqCst) >= target
    }

    fn acknowledged(&self, count: u32) {
        self.handled.fetch_max(count, Ordering::SeqCst);
    }
}

struct App {
    gen: u64,
    child: Child,
    link: Arc<HostLink>,
    since: Instant,
    pid: Option<u32>,
}

impl App {
    /// Tells the app to leave and makes sure it does. Its state is saved
    /// already when this is a replacement.
    fn retire(mut self) {
        let _ = self.link.send(&HostMsg::Close);
        self.link.close();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The app processes: the one on screen and one still starting.
pub struct Launcher {
    scale: u32,
    build_dir: PathBuf,
    app_state: PathBuf,
    log: PathBuf,
    tx: Sender<Msg>,
    next_gen: u64,
    next_request: u32,
    current: Option<App>,
    starting: Option<App>,
    input: Arc<Input>,
}

impl Launcher {
    fn new(
        state_dir: &Path,
        scale: u32,
        build_dir: &Path,
        tx: Sender<Msg>,
    ) -> Result<Self, String> {
        // A live session starts without the state of an earlier one.
        let app_state = state_dir.join("app-state");
        let _ = std::fs::remove_dir_all(&app_state);
        std::fs::create_dir_all(&app_state)
            .map_err(|e| format!("cannot create {}: {e}", app_state.display()))?;
        let log = state_dir.join("app.log");
        let _ = std::fs::remove_file(&log);
        Ok(Self {
            scale,
            build_dir: build_dir.to_path_buf(),
            app_state,
            log,
            tx,
            next_gen: 1,
            next_request: 1,
            current: None,
            starting: None,
            input: Arc::new(Input::new()),
        })
    }

    pub fn input(&self) -> Arc<Input> {
        self.input.clone()
    }

    /// True while an app is on screen.
    pub fn app_running(&self) -> bool {
        self.current.is_some()
    }

    /// Starts `exe`. The app on screen first writes its state snapshot (and
    /// keeps running); the new app restores it and replaces the old one when
    /// it sends its first frame. Returns what the old app saved, if there was
    /// one.
    pub fn start(&mut self, exe: &Path) -> Result<Option<StateCounts>, String> {
        if let Some(old) = self.starting.take() {
            old.retire();
        }
        let snapshot = self.app_state.join("snapshot.json");
        let _ = std::fs::remove_file(&snapshot);
        let saved = self
            .current
            .as_ref()
            .and_then(|app| app.link.request_save(SAVE_TIMEOUT));
        if saved.is_none() && self.current.is_some() {
            // Never hand the new app an older snapshot than the screen shows.
            let _ = std::fs::remove_file(&snapshot);
        }

        let listener = Listener::bind().map_err(|e| format!("cannot open the pipe: {e}"))?;
        let env = listener.env();
        let gen = self.next_gen;
        self.next_gen += 1;
        let tx = self.tx.clone();
        let link = Arc::new(HostLink::start(listener, START_TIMEOUT, move |event| {
            let _ = tx.send(Msg::App { gen, event });
        }));
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .map_err(|e| format!("cannot open {}: {e}", self.log.display()))?;
        let errors = log
            .try_clone()
            .map_err(|e| format!("cannot open {}: {e}", self.log.display()))?;
        let child = Command::new(exe)
            .envs(env)
            .env("OPENIOS_SIM_SCALE", self.scale.to_string())
            .env("OPENIOS_SIM_STATE_DIR", &self.app_state)
            .env_remove("OPENIOS_SIM_HEADLESS")
            .env_remove("OPENIOS_SIM_SCRIPT")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(errors)
            .spawn()
            .map_err(|e| format!("cannot start the app: {e}"))?;
        self.starting = Some(App {
            gen,
            child,
            link,
            since: Instant::now(),
            pid: None,
        });
        Ok(saved)
    }

    /// Handles one message from app `gen`.
    pub fn on_event(&mut self, gen: u64, event: LinkEvent) -> Vec<LaunchEvent> {
        let starting = self.starting.as_ref().is_some_and(|a| a.gen == gen);
        let current = self.current.as_ref().is_some_and(|a| a.gen == gen);
        if !starting && !current {
            // An app that was retired.
            return Vec::new();
        }
        match event {
            LinkEvent::Connected { pid } => {
                let app = if starting {
                    self.starting.as_mut()
                } else {
                    self.current.as_mut()
                };
                if let Some(app) = app {
                    app.pid = Some(pid);
                }
                Vec::new()
            }
            LinkEvent::Msg(msg) => match msg {
                AppMsg::Frame(frame) => {
                    let mut out = Vec::new();
                    if starting {
                        let pid = self.promote();
                        out.push(LaunchEvent::Ready { pid });
                    }
                    // Sections the window does not know are skipped, not
                    // refused: only the display list is drawn today.
                    match frame.section(openios_sim_host::pipe::TAG_DLST) {
                        Some(list) => out.push(LaunchEvent::Frame {
                            list: list.to_vec(),
                            scroll: frame.scroll().map(<[u8]>::to_vec),
                            wants_ticks: frame.wants_ticks(),
                        }),
                        None => out.push(LaunchEvent::Notes(vec![
                            "the app sent a frame without a display list".to_string(),
                        ])),
                    }
                    out
                }
                AppMsg::Notes { lines } => vec![LaunchEvent::Notes(lines)],
                AppMsg::State {
                    phase: StatePhase::Restore,
                    kept,
                    lost,
                    skipped,
                } => vec![LaunchEvent::Restored((kept, lost, skipped))],
                AppMsg::Reply { id, ok, text } => vec![LaunchEvent::Reply { id, ok, text }],
                AppMsg::Handled { count } => {
                    if current {
                        self.input.acknowledged(count);
                    }
                    Vec::new()
                }
                AppMsg::State { .. } | AppMsg::Hello(_) | AppMsg::Bye => Vec::new(),
            },
            LinkEvent::Closed(why) => {
                if starting {
                    if let Some(dead) = self.starting.take() {
                        dead.retire();
                    }
                    vec![LaunchEvent::StartFailed(self.with_log(if why.is_empty() {
                        "the app ended before its first frame".to_string()
                    } else {
                        why
                    }))]
                } else {
                    self.drop_current(&why)
                }
            }
        }
    }

    /// The new app is the app on screen; the old one ends.
    fn promote(&mut self) -> u32 {
        let Some(new) = self.starting.take() else {
            return 0;
        };
        let pid = new.pid.unwrap_or(0);
        self.input.set_link(Some(new.link.clone()));
        if let Some(old) = self.current.replace(new) {
            old.retire();
        }
        self.clean_old_exes();
        pid
    }

    fn drop_current(&mut self, why: &str) -> Vec<LaunchEvent> {
        let Some(app) = self.current.take() else {
            return Vec::new();
        };
        self.input.set_open(false);
        self.input.set_link(None);
        app.retire();
        let why = if why.is_empty() {
            "the app ended".to_string()
        } else {
            why.to_string()
        };
        vec![LaunchEvent::Exited(self.with_log(why))]
    }

    /// Looks at the processes: a start that took too long, an app that ended.
    pub fn poll(&mut self) -> Vec<LaunchEvent> {
        let mut out = Vec::new();
        if let Some(starting) = &mut self.starting {
            let failure = match starting.child.try_wait() {
                Ok(Some(status)) => Some(format!("the app exited at launch ({status})")),
                _ if starting.since.elapsed() > START_TIMEOUT => {
                    Some("the app did not send a frame in time".to_string())
                }
                _ => None,
            };
            if let Some(why) = failure {
                if let Some(dead) = self.starting.take() {
                    dead.retire();
                }
                out.push(LaunchEvent::StartFailed(self.with_log(why)));
            }
        }
        let ended = match &mut self.current {
            Some(app) => app.child.try_wait().ok().flatten(),
            None => None,
        };
        if let Some(status) = ended {
            out.extend(self.drop_current(&format!("the app exited ({status})")));
        }
        out
    }

    /// Asks the app on screen for its layout JSON. Returns the request id.
    pub fn request_dump(&mut self) -> Option<u32> {
        let app = self.current.as_ref()?;
        let id = self.next_request;
        self.next_request += 1;
        app.link
            .send(&HostMsg::Request {
                id,
                what: Request::Dump,
            })
            .then_some(id)
    }

    /// `why`, then the last lines the app printed.
    fn with_log(&self, why: String) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let tail: Vec<&str> = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .rev()
            .take(2)
            .collect();
        if tail.is_empty() {
            why
        } else {
            let tail: Vec<&str> = tail.into_iter().rev().collect();
            format!("{why}: {}", tail.join(" | "))
        }
    }

    /// Builds are named `app-<seq>.exe`; only the newest two can be in use.
    fn clean_old_exes(&self) {
        let Ok(entries) = std::fs::read_dir(&self.build_dir) else {
            return;
        };
        let mut exes: Vec<(u64, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let n = name
                    .strip_prefix("app-")?
                    .strip_suffix(".exe")?
                    .parse()
                    .ok()?;
                Some((n, e.path()))
            })
            .collect();
        exes.sort();
        let keep = exes.len().saturating_sub(2);
        for (_, path) in exes.into_iter().take(keep) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Ends every app process.
    pub fn kill_all(&mut self) {
        self.input.set_open(false);
        self.input.set_link(None);
        if let Some(app) = self.starting.take() {
            app.retire();
        }
        if let Some(app) = self.current.take() {
            app.retire();
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        self.kill_all();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ticks_follow_the_frames_and_never_pile_up() {
        let mut t = super::Ticker::default();
        // Nothing animates: no ticks.
        assert_eq!(t.due(1_000_000), None);
        t.frame(true);
        assert_eq!(t.due(1_000_000), Some(1_000_000));
        // Waiting for the frame: nothing more goes out.
        assert_eq!(t.due(1_020_000), None);
        assert_eq!(t.due(1_099_000), None);
        // The app did not answer: another one after 100 ms.
        assert_eq!(t.due(1_100_000), Some(1_100_000));
        // The frame arrived too early for the next step: it waits for 16 ms.
        t.frame(true);
        assert_eq!(t.due(1_110_000), None);
        assert_eq!(t.due(1_116_000), Some(1_116_000));
        // A frame without the flag ends it.
        t.frame(false);
        assert_eq!(t.due(2_000_000), None);
        // A new app starts fresh.
        t.frame(true);
        t.reset();
        assert_eq!(t.due(3_000_000), None);
    }

    use super::*;

    #[test]
    fn failed_banner_lists_errors_and_mentions_the_running_app() {
        let mut state = RunState::new(true);
        state.phase = Phase::Failed;
        state.compiler = (0..5)
            .map(|i| CompilerDiagnostic {
                severity: "error".into(),
                file: format!("C:\\p\\F{i}.swift"),
                line: i + 1,
                col: 2,
                message: "oops".into(),
            })
            .collect();
        let banner = state.banner().unwrap();
        assert_eq!(banner.kind, BannerKind::Error);
        assert_eq!(banner.lines[0], "Build failed");
        assert_eq!(banner.lines[1], "F0.swift:1:2 oops");
        assert_eq!(banner.lines.last().unwrap(), "+2 more");
        state.app_frame = Pixmap::new(2, 2);
        assert!(state.banner().unwrap().lines[0].contains("last running app"));
        assert!(state.prefers_app_frame());
    }

    #[test]
    fn modes_follow_the_phase() {
        let mut state = RunState::new(false);
        assert!(!state.enabled());
        assert_eq!(state.mode(), "preview");
        assert!(state.json().is_none());
        state = RunState::new(true);
        assert_eq!(state.mode(), "preview");
        state.phase = Phase::Running;
        assert_eq!(state.mode(), "run");
        assert_eq!(state.json().unwrap()["phase"], "running");
    }

    #[test]
    fn app_sources_skip_tests_and_manifests() {
        let dir = std::env::temp_dir().join(format!("openios-appsrc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Tests")).unwrap();
        std::fs::create_dir_all(dir.join(".openios-live")).unwrap();
        for f in [
            "App.swift",
            "Package.swift",
            "Tests/T.swift",
            ".openios-live/x.swift",
        ] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let files = app_sources(&dir);
        assert_eq!(files, vec![dir.join("App.swift")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn main_detection() {
        let dir = std::env::temp_dir().join(format!("openios-main-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("A.swift"), dir.join("B.swift"));
        std::fs::write(&a, "struct V: View {}\n").unwrap();
        std::fs::write(&b, "  @main\nstruct A: App {}\n").unwrap();
        assert!(!declares_main(std::slice::from_ref(&a)));
        assert!(declares_main(&[a, b]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_banner_says_how_much_state_came_back() {
        let mut state = RunState::new(true);
        assert!(state.restore_banner().is_none());
        state.restored = Some((3, 0, 0));
        state.restored_at = Some(Instant::now());
        let banner = state.restore_banner().unwrap();
        assert_eq!(banner.kind, BannerKind::Info);
        assert!(banner.lines[0].contains("3 value(s) kept"));
        state.restored = Some((2, 1, 0));
        let banner = state.restore_banner().unwrap();
        assert_eq!(banner.kind, BannerKind::Warning);
        assert!(banner.lines[0].contains("2 kept, 1 could not be kept"));
        // Nothing was saved: nothing to say.
        state.restored = Some((0, 0, 0));
        assert!(state.restore_banner().is_none());
        // The banner goes away on its own.
        state.restored = Some((2, 1, 0));
        state.restored_at = Instant::now().checked_sub(RESTORE_BANNER + Duration::from_secs(1));
        assert!(state.restore_banner().is_none());
    }

    #[test]
    fn app_notes_are_kept_once_and_bounded() {
        let mut state = RunState::new(true);
        state.add_notes(vec!["a".into(), "b".into(), "a".into()]);
        assert_eq!(state.app_notes, ["a", "b"]);
        state.add_notes((0..100).map(|i| format!("n{i}")).collect());
        assert_eq!(state.app_notes.len(), MAX_NOTES);
        assert_eq!(state.app_notes.last().unwrap(), "n99");
        let json = state.json().unwrap();
        assert_eq!(json["app"]["notes"].as_array().unwrap().len(), MAX_NOTES);
    }

    #[test]
    fn an_app_that_stopped_says_so_in_the_banner() {
        let mut state = RunState::new(true);
        state.phase = Phase::Failed;
        state.failure_title = Some("The app stopped".into());
        state.compiler = vec![CompilerDiagnostic::message_only("the app exited (code 1)")];
        let banner = state.banner().unwrap();
        assert_eq!(banner.lines[0], "The app stopped");
        assert!(banner.lines[1].contains("code 1"));
        state.begin();
        assert!(state.failure_title.is_none());
    }

    #[test]
    fn input_is_refused_until_it_is_opened() {
        let input = Input::new();
        assert!(!input.pointer(PointerPhase::Down, 1.0, 2.0));
        input.set_open(true);
        // Open, but nothing is connected.
        assert!(!input.pointer(PointerPhase::Down, 1.0, 2.0));
        assert_eq!(input.sent(), 0);
        assert!(input.handled_at_least(0));
        assert!(!input.handled_at_least(1));
        input.acknowledged(2);
        assert!(input.handled_at_least(2));
    }
}
