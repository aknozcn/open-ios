//! `openios live --run`: the real simulator follows the project.
//!
//! On every save the app is compiled (in a worker thread) against the
//! simulator runtime. The preview-engine frame is shown at once; when the
//! build succeeds a new app process opens its window at the position of the
//! old one, and only then is the old process killed. When the build fails the
//! old app keeps running and the compiler errors go to the banner and to
//! `state.json`. State inside the app is lost on every relaunch. The app is a
//! simulator build, not an iOS app.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use openios_sim_host::{Banner, BannerKind};
use serde_json::json;
use tiny_skia::Pixmap;

use crate::sim_build::{
    BuildMode, BuildReport, Builder, CompilerDiagnostic, SimBuildError, Toolchain,
};

/// A new window has this long to show its first frame.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// The headless screenshot run has this long.
const SHOT_TIMEOUT: Duration = Duration::from_secs(20);
/// Compiler errors listed in the banner before "+N more".
const BANNER_ITEMS: usize = 3;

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
    fn name(self) -> &'static str {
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
    /// Pixels of the last app that ran (a headless screenshot of it).
    pub app_frame: Option<Pixmap>,
    pub app_running: bool,
    /// Save to new app pixels.
    pub app_latency_ms: Option<u64>,
    pub note: Option<String>,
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
            app_frame: None,
            app_running: false,
            app_latency_ms: None,
            note: None,
        }
    }

    /// A save arrived: the last verdict no longer applies.
    pub fn begin(&mut self) {
        self.phase = Phase::Building;
        self.compiler.clear();
        self.note = None;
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
            })
        })
    }

    /// The banner this state asks for, if any.
    pub fn banner(&self) -> Option<Banner> {
        match self.phase {
            Phase::Failed => {
                let errors: Vec<&CompilerDiagnostic> =
                    self.compiler.iter().filter(|d| d.is_error()).collect();
                let title = if self.app_frame.is_some() {
                    "Build failed: the last running app stays"
                } else {
                    "Build failed"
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
        outcome: Outcome,
    },
    /// The headless screenshot of the freshly built app.
    Shot {
        seq: u64,
        frame: Result<Pixmap, String>,
    },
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
    pub fn start(
        config: RunConfig,
        root: &Path,
        state_dir: &Path,
        windowed: bool,
    ) -> Result<Self, String> {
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
        let shot = state_dir.join("app.png");
        let scale = config.scale;
        std::thread::Builder::new()
            .name("openios-build".into())
            .spawn(move || worker(&builder, &job_rx, &msg_tx, &shot, scale))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            jobs,
            results,
            launcher: Launcher::new(state_dir, config.scale, windowed, &config.build_dir),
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

fn worker(builder: &Builder, jobs: &Receiver<Job>, out: &Sender<Msg>, shot: &Path, scale: u32) {
    while let Ok(mut job) = jobs.recv() {
        // Only the newest request matters.
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        let seq = job.seq;
        if !declares_main(&job.files) {
            let _ = out.send(Msg::Built {
                seq,
                outcome: Outcome::NoApp,
            });
            continue;
        }
        let name = format!("app-{seq}");
        let outcome = match builder.build(&job.files, &name) {
            Ok(report) => Outcome::Built(report),
            Err(SimBuildError::Failed { diagnostics, log }) => Outcome::Failed { diagnostics, log },
            Err(SimBuildError::Setup(m)) => Outcome::Setup(m),
        };
        let exe = match &outcome {
            Outcome::Built(report) => Some(report.exe.clone()),
            _ => None,
        };
        if out.send(Msg::Built { seq, outcome }).is_err() {
            return;
        }
        if let Some(exe) = exe {
            let frame = screenshot(&exe, shot, scale);
            if out.send(Msg::Shot { seq, frame }).is_err() {
                return;
            }
        }
    }
}

/// Runs the app headless for one screenshot: the app's real pixels.
fn screenshot(exe: &Path, png: &Path, scale: u32) -> Result<Pixmap, String> {
    let _ = std::fs::remove_file(png);
    let mut child = Command::new(exe)
        .env("OPENIOS_SIM_HEADLESS", "1")
        .env("OPENIOS_SIM_SCALE", scale.to_string())
        .env("OPENIOS_SIM_SCRIPT", format!("shot:{}", png.display()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start the app: {e}"))?;
    let end = Instant::now() + SHOT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => return Err(format!("the app exited with {status}")),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the app did not finish its first frame".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Pixmap::load_png(png).map_err(|e| format!("cannot read the app screenshot: {e}"))
}

/// What the app processes did since the last look.
pub enum LaunchEvent {
    Nothing,
    /// The new window shows its first frame; the old process is gone.
    Ready,
    StartFailed(String),
    /// The running app ended by itself (its window was closed).
    Exited,
}

/// The windowed app processes: the one on screen and one still starting.
pub struct Launcher {
    windowed: bool,
    scale: u32,
    dir: PathBuf,
    pos_file: PathBuf,
    current: Option<Child>,
    starting: Option<Starting>,
}

struct Starting {
    child: Child,
    ready: PathBuf,
    since: Instant,
}

impl Launcher {
    fn new(state_dir: &Path, scale: u32, windowed: bool, build_dir: &Path) -> Self {
        Self {
            windowed,
            scale,
            dir: build_dir.to_path_buf(),
            pos_file: state_dir.join("window-pos.txt"),
            current: None,
            starting: None,
        }
    }

    /// The file that keeps the window position; the live window shares it.
    pub fn pos_file(&self) -> &Path {
        &self.pos_file
    }

    pub fn windowed(&self) -> bool {
        self.windowed
    }

    pub fn app_running(&self) -> bool {
        self.current.is_some()
    }

    /// Starts `exe` in a new window; the old app keeps running until the new
    /// window has a frame.
    pub fn start(&mut self, exe: &Path, seq: u64) -> Result<(), String> {
        if !self.windowed {
            return Ok(());
        }
        if let Some(mut old) = self.starting.take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
        let ready = self.dir.join(format!("ready-{seq}"));
        let _ = std::fs::remove_file(&ready);
        let child = Command::new(exe)
            .env("OPENIOS_SIM_SCALE", self.scale.to_string())
            .env("OPENIOS_SIM_WINDOW_POS_FILE", &self.pos_file)
            .env("OPENIOS_SIM_READY_FILE", &ready)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start the app: {e}"))?;
        self.starting = Some(Starting {
            child,
            ready,
            since: Instant::now(),
        });
        Ok(())
    }

    pub fn poll(&mut self) -> LaunchEvent {
        if let Some(starting) = &mut self.starting {
            if starting.ready.is_file() {
                if let Some(done) = self.starting.take() {
                    if let Some(mut old) = self.current.replace(done.child) {
                        let _ = old.kill();
                        let _ = old.wait();
                    }
                    let _ = std::fs::remove_file(&done.ready);
                }
                self.clean_old_exes();
                return LaunchEvent::Ready;
            }
            let failure = match starting.child.try_wait() {
                Ok(Some(status)) => Some(format!("the app exited at launch ({status})")),
                Ok(None) if starting.since.elapsed() > START_TIMEOUT => {
                    Some("the app did not open its window in time".to_string())
                }
                _ => None,
            };
            if let Some(why) = failure {
                if let Some(mut dead) = self.starting.take() {
                    let _ = dead.child.kill();
                    let _ = dead.child.wait();
                }
                return LaunchEvent::StartFailed(why);
            }
        }
        if let Some(current) = &mut self.current {
            if matches!(current.try_wait(), Ok(Some(_))) {
                self.current = None;
                return LaunchEvent::Exited;
            }
        }
        LaunchEvent::Nothing
    }

    /// Builds are named `app-<seq>.exe`; only the newest two can be in use.
    fn clean_old_exes(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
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
        if let Some(mut s) = self.starting.take() {
            let _ = s.child.kill();
            let _ = s.child.wait();
        }
        if let Some(mut c) = self.current.take() {
            let _ = c.kill();
            let _ = c.wait();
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
}
