//! `openios live`: a window that follows a project folder.
//!
//! The folder is watched; whenever a SwiftUI file changes it is rendered
//! again and the window shows the new frame. A half-written file never
//! blanks the window: the last good frame stays, with a banner that says
//! what is wrong. Every update also writes `screen.png`, `layout.json` and
//! `state.json` into a state folder, so an agent can read what is on screen
//! without looking at the window. Output is a preview approximation, not
//! real iOS.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Args;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use openios_preview::{render_file, Device, Diagnostic, Options, Severity};
use openios_sim_host::{Banner, BannerKind, LiveWindow};
use serde_json::json;
use tiny_skia::{Color, Pixmap};

use crate::output::write_atomic;
use crate::preview::DeviceArg;

/// A render starts once the files have been left alone this long.
const QUIET: Duration = Duration::from_millis(60);
/// A burst of saves never delays a render longer than this.
const LIMIT: Duration = Duration::from_millis(400);
/// How often the loop looks at the window and the stop flag.
const TICK: Duration = Duration::from_millis(100);
/// The engine recurses deeply; a stack overflow cannot be caught.
const STACK_BYTES: usize = 64 << 20;
/// Folder next to the project that receives the state files.
const STATE_DIR: &str = ".openios-live";
/// Diagnostics listed in the banner before "+N more".
const BANNER_ITEMS: usize = 3;

#[derive(Args)]
pub struct LiveArgs {
    /// Project folder to watch, or one .swift file to pin
    pub path: PathBuf,
    /// Device to emulate
    #[arg(long, value_enum, default_value = "iphone-16")]
    device: DeviceArg,
    /// View to render (default: first `struct X: View` in the file)
    #[arg(long, value_name = "NAME")]
    view: Option<String>,
    /// Pixels per point (1 to 3); the window is as large as the frame
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=3))]
    scale: u32,
    /// Where screen.png, layout.json and state.json go
    /// (default: <project>/.openios-live)
    #[arg(long, value_name = "DIR")]
    state_dir: Option<PathBuf>,
    /// Do not open a window; only write the state files
    #[arg(long)]
    no_window: bool,
}

pub fn run(args: LiveArgs) -> anyhow::Result<ExitCode> {
    let stop = Arc::new(AtomicBool::new(false));
    let worker = {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("openios-live".into())
            .stack_size(STACK_BYTES)
            .spawn(move || run_loop(&args, &stop))?
    };
    match worker.join() {
        Ok(Ok(())) => Ok(ExitCode::SUCCESS),
        Ok(Err(error)) => {
            eprintln!("error: {error}");
            Ok(ExitCode::FAILURE)
        }
        Err(_) => anyhow::bail!("the live preview thread panicked"),
    }
}

/// What the watcher found.
type Changes = Receiver<Vec<PathBuf>>;

fn run_loop(args: &LiveArgs, stop: &AtomicBool) -> anyhow::Result<()> {
    let pinned = args.path.is_file();
    let root = if pinned {
        args.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    } else {
        args.path.clone()
    };
    let root = if root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        root
    };
    anyhow::ensure!(root.is_dir(), "{} is not a folder", root.display());
    let state_dir = args
        .state_dir
        .clone()
        .unwrap_or_else(|| root.join(STATE_DIR));
    std::fs::create_dir_all(&state_dir)?;
    let state_dir = state_dir.canonicalize().unwrap_or(state_dir);

    // Watching starts before the first render so no save is missed.
    let (sender, changes) = mpsc::channel();
    let _watcher = watch(&root, &state_dir, sender)?;

    let mut session = Session::new(args, &root, pinned.then(|| args.path.clone()));
    let info = args.device_info();
    let (width, height) = (info.0 * args.scale, info.1 * args.scale);
    let window = if args.no_window {
        None
    } else {
        Some(
            LiveWindow::open(
                "OpenIOS live preview (approximation, not iOS)",
                width,
                height,
            )
            .map_err(|e| anyhow::anyhow!("cannot open the window: {e}"))?,
        )
    };
    eprintln!(
        "watching {} (state files in {}); close the window or press Ctrl+C to stop",
        root.display(),
        state_dir.display()
    );

    let mut pending: Vec<PathBuf> = Vec::new();
    let mut detected = Instant::now();
    let mut first = true;
    loop {
        if stop.load(Ordering::SeqCst) || window.as_ref().is_some_and(LiveWindow::is_closed) {
            return Ok(());
        }
        if !first {
            match wait_for_changes(&changes, &mut pending, &mut detected) {
                Wait::Changes => {}
                Wait::Idle => continue,
                Wait::Stopped => anyhow::bail!("the file watcher stopped"),
            }
        }
        first = false;
        let update = session.update(&pending, detected);
        pending.clear();
        if let Some(window) = &window {
            window.present(update.screen.clone());
        }
        if let Err(error) = write_state(&state_dir, &update) {
            eprintln!("warning: cannot write state files: {error}");
        }
        eprintln!("{}", update.summary);
    }
}

impl LiveArgs {
    /// Window size in points.
    fn device_info(&self) -> (u32, u32) {
        let info = Device::from(self.device).info();
        (info.width_pt, info.height_pt)
    }
}

enum Wait {
    Changes,
    Idle,
    Stopped,
}

/// Collects one burst of changed paths into `pending`. Returns `Idle` when
/// nothing happened within a tick, so the caller can look at the window.
fn wait_for_changes(changes: &Changes, pending: &mut Vec<PathBuf>, detected: &mut Instant) -> Wait {
    match changes.recv_timeout(TICK) {
        Ok(paths) => {
            *detected = Instant::now();
            pending.extend(paths);
        }
        Err(RecvTimeoutError::Timeout) => return Wait::Idle,
        Err(RecvTimeoutError::Disconnected) => return Wait::Stopped,
    }
    let end = *detected + LIMIT;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Wait::Changes;
        }
        match changes.recv_timeout(QUIET.min(left)) {
            Ok(paths) => pending.extend(paths),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Wait::Changes
            }
        }
    }
}

fn watch(
    root: &Path,
    state_dir: &Path,
    sender: Sender<Vec<PathBuf>>,
) -> anyhow::Result<RecommendedWatcher> {
    let state_dir = state_dir.to_path_buf();
    let handler = move |event: notify::Result<Event>| match event {
        Ok(event) => {
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let paths: Vec<PathBuf> = if event.need_rescan() {
                // Events were lost: look at everything.
                vec![PathBuf::new()]
            } else {
                event
                    .paths
                    .into_iter()
                    .filter(|p| is_swift(p) && !p.starts_with(&state_dir) && !hidden(p))
                    .collect()
            };
            if !paths.is_empty() {
                let _ = sender.send(paths);
            }
        }
        Err(error) => eprintln!("warning: file watcher: {error}"),
    };
    let mut watcher = notify::recommended_watcher(handler)?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

fn is_swift(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("swift"))
}

/// Anything under a dot folder (`.git`, `.build`, ...) is not source.
fn hidden(path: &Path) -> bool {
    path.components().any(|c| {
        let name = c.as_os_str().to_string_lossy();
        name.starts_with('.') && name.len() > 1 && name != ".."
    }) || path
        .components()
        .any(|c| matches!(c.as_os_str().to_str(), Some("DerivedData" | "node_modules")))
}

/// True when the text declares a SwiftUI view.
fn declares_view(source: &str) -> bool {
    source.lines().any(|line| {
        let line = line.trim_start();
        line.contains("struct ")
            && (line.contains(": View") || line.contains(":View") || line.contains("SwiftUI.View"))
    })
}

fn swift_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || matches!(&*name, "DerivedData" | "node_modules" | "Pods") {
            continue;
        }
        if path.is_dir() {
            swift_files(&path, out);
        } else if is_swift(&path) {
            out.push(path);
        }
    }
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(UNIX_EPOCH)
}

/// The most recently saved file that declares a view.
fn newest_view_file(root: &Path) -> Option<PathBuf> {
    let mut files = Vec::new();
    swift_files(root, &mut files);
    files
        .into_iter()
        .filter(|f| std::fs::read_to_string(f).is_ok_and(|s| declares_view(&s)))
        .max_by_key(|f| modified(f))
}

/// What the window and the state files show after one update.
pub struct Update {
    /// The pixels the window shows (frame plus banner).
    pub screen: Pixmap,
    pub state: serde_json::Value,
    /// Layout JSON of the last good render.
    pub layout: Option<String>,
    pub summary: String,
}

/// The state behind the window. No threads, no window: testable on its own.
pub struct Session {
    root: PathBuf,
    pinned: Option<PathBuf>,
    focus: Option<PathBuf>,
    options: Options,
    device: &'static str,
    scale: u32,
    seq: u64,
    last_good: Option<Good>,
    text: openios_sim_host::TextEngine,
}

struct Good {
    frame: Pixmap,
    layout: String,
    file: PathBuf,
    view: String,
    seq: u64,
}

impl Session {
    pub fn new(args: &LiveArgs, root: &Path, pinned: Option<PathBuf>) -> Self {
        Self {
            root: root.to_path_buf(),
            focus: pinned.clone(),
            pinned,
            options: Options {
                device: args.device.into(),
                view: args.view.clone(),
                scale: Some(args.scale),
            },
            device: match args.device {
                DeviceArg::Iphone16 => "iphone-16",
                DeviceArg::IphoneSe => "iphone-se",
            },
            scale: args.scale,
            seq: 0,
            last_good: None,
            text: openios_sim_host::TextEngine::new(),
        }
    }

    /// Chooses what to render: the file being edited if it declares a view,
    /// else the one already shown, else the newest view file.
    fn choose(&mut self, changed: &[PathBuf]) {
        if self.pinned.is_some() {
            return;
        }
        let rescan = changed.iter().any(|p| p.as_os_str().is_empty());
        let mut best: Option<(&PathBuf, SystemTime)> = None;
        for path in changed.iter().filter(|p| !p.as_os_str().is_empty()) {
            if Some(path) == self.focus.as_ref() {
                return;
            }
            let is_view = std::fs::read_to_string(path).is_ok_and(|s| declares_view(&s));
            let time = modified(path);
            if is_view && best.is_none_or(|(_, t)| time >= t) {
                best = Some((path, time));
            }
        }
        if let Some((path, _)) = best {
            self.focus = Some(path.clone());
        } else if rescan || self.focus.as_ref().is_none_or(|f| !f.is_file()) {
            self.focus = newest_view_file(&self.root);
        }
    }

    /// Renders after `changed` was saved (empty = first render). `detected` is
    /// when the change was noticed, for the latency figure.
    pub fn update(&mut self, changed: &[PathBuf], detected: Instant) -> Update {
        self.seq += 1;
        self.choose(changed);
        let started = Instant::now();
        let mut diagnostics: Vec<Diagnostic> = Vec::new();
        let mut fresh = false;
        match &self.focus {
            None => {}
            Some(file) => match render_file(file, &self.options) {
                Ok(out) => {
                    diagnostics = out.diagnostics.clone();
                    match Pixmap::decode_png(&out.png) {
                        Ok(frame) => {
                            let info = self.options.device.info();
                            let layout = crate::dump::to_json(info, &out.layout)
                                .unwrap_or_else(|_| "{}".into());
                            self.last_good = Some(Good {
                                frame,
                                layout,
                                file: file.clone(),
                                view: out.view,
                                seq: self.seq,
                            });
                            fresh = true;
                        }
                        Err(e) => diagnostics.push(Diagnostic::file_error(
                            openios_preview::INTERNAL_ERROR,
                            &file.display().to_string(),
                            format!("cannot decode the rendered frame: {e}"),
                        )),
                    }
                }
                Err(error) => diagnostics = error.into_diagnostics(&file.display().to_string()),
            },
        }
        let render_ms = started.elapsed().as_millis() as u64;
        let has_error = diagnostics.iter().any(|d| d.severity == Severity::Error);
        let banner = self.banner(fresh, has_error, &diagnostics);
        let screen = self.compose(banner.as_ref());
        let latency_ms = detected.elapsed().as_millis() as u64;
        let status = if self.focus.is_none() {
            "waiting"
        } else if fresh {
            "ok"
        } else {
            "error"
        };
        let good = self.last_good.as_ref();
        let state = json!({
            "preview_approximation": true,
            "note": "Approximate SwiftUI preview, not real iOS.",
            "seq": self.seq,
            "status": status,
            "device": self.device,
            "scale": self.scale,
            "file": self.focus.as_ref().map(|f| f.display().to_string()),
            "shown": good.map(|g| json!({
                "file": g.file.display().to_string(),
                "view": g.view,
                "seq": g.seq,
            })),
            "frame_stale": !fresh && good.is_some(),
            "render_ms": render_ms,
            "latency_ms": latency_ms,
            "updated_unix_ms": SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            "diagnostics": diagnostics.iter().map(diagnostic_json).collect::<Vec<_>>(),
            "files": {"screen": "screen.png", "layout": "layout.json"},
        });
        let summary = match status {
            "ok" => format!(
                "#{} rendered {} in {render_ms} ms ({latency_ms} ms after the save)",
                self.seq,
                self.focus
                    .as_ref()
                    .map_or(String::new(), |f| f.display().to_string()),
            ),
            "waiting" => format!("#{} waiting for a SwiftUI file", self.seq),
            _ => format!(
                "#{} cannot render; keeping the last good frame ({} problem(s))",
                self.seq,
                diagnostics.len()
            ),
        };
        Update {
            screen,
            state,
            layout: good.map(|g| g.layout.clone()),
            summary,
        }
    }

    fn banner(&self, fresh: bool, has_error: bool, diagnostics: &[Diagnostic]) -> Option<Banner> {
        if self.focus.is_none() {
            return Some(Banner {
                kind: BannerKind::Info,
                lines: vec![
                    "Waiting for a SwiftUI file".into(),
                    format!(
                        "Save a .swift file with a 'struct X: View' under {}",
                        self.root.display()
                    ),
                ],
            });
        }
        if diagnostics.is_empty() {
            return None;
        }
        let shown: Vec<String> = diagnostics
            .iter()
            .filter(|d| !has_error || d.severity == Severity::Error)
            .take(BANNER_ITEMS)
            .map(|d| {
                let name = Path::new(&d.file)
                    .file_name()
                    .map_or(d.file.clone(), |n| n.to_string_lossy().into_owned());
                format!("{name}:{}:{} {}", d.line, d.col, d.message)
            })
            .collect();
        let total = diagnostics
            .iter()
            .filter(|d| !has_error || d.severity == Severity::Error)
            .count();
        let mut lines = vec![if fresh {
            format!("{total} approximation warning(s): preview is not iOS")
        } else if self.last_good.is_some() {
            "Cannot render: showing the last good frame".to_string()
        } else {
            "Cannot render yet".to_string()
        }];
        lines.extend(shown.iter().cloned());
        if total > BANNER_ITEMS {
            lines.push(format!("+{} more", total - BANNER_ITEMS));
        }
        Some(Banner {
            kind: if fresh {
                BannerKind::Warning
            } else {
                BannerKind::Error
            },
            lines,
        })
    }

    fn compose(&mut self, banner: Option<&Banner>) -> Pixmap {
        let info = self.options.device.info();
        let size = (info.width_pt * self.scale, info.height_pt * self.scale);
        let base = match &self.last_good {
            Some(good) => good.frame.clone(),
            None => {
                let mut blank = Pixmap::new(size.0, size.1).expect("device size is non-zero");
                blank.fill(Color::from_rgba8(242, 242, 247, 255));
                blank
            }
        };
        match banner {
            Some(banner) => openios_sim_host::live::with_banner(
                &base,
                self.scale as f32,
                banner,
                &mut self.text,
            ),
            None => base,
        }
    }
}

fn diagnostic_json(d: &Diagnostic) -> serde_json::Value {
    json!({
        "severity": d.severity.to_string(),
        "code": d.code,
        "message": d.message,
        "file": d.file,
        "line": d.line,
        "col": d.col,
    })
}

/// Writes the files an agent reads. `state.json` goes last, so whoever sees
/// a new state also sees the files it names.
fn write_state(dir: &Path, update: &Update) -> std::io::Result<()> {
    let png = update
        .screen
        .encode_png()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    write_atomic(&dir.join("screen.png"), &png)?;
    if let Some(layout) = &update.layout {
        write_atomic(&dir.join("layout.json"), layout.as_bytes())?;
    }
    let state = serde_json::to_vec_pretty(&update.state).map_err(std::io::Error::other)?;
    write_atomic(&dir.join("state.json"), &state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    const GOOD: &str =
        "struct ContentView: View {\n  var body: some View {\n    Text(\"One\")\n  }\n}\n";
    const GOOD2: &str = "struct ContentView: View {\n  var body: some View {\n    VStack { Text(\"Two\"); Text(\"Three\") }\n  }\n}\n";
    const BROKEN: &str = "struct ContentView: View {\n";

    fn temp_project() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "openios-live-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(path: &Path) -> LiveArgs {
        LiveArgs {
            path: path.to_path_buf(),
            device: DeviceArg::Iphone16,
            view: None,
            scale: 1,
            state_dir: None,
            no_window: true,
        }
    }

    #[test]
    fn detects_view_declarations() {
        assert!(declares_view(GOOD));
        assert!(declares_view("public struct A : SwiftUI.View {"));
        assert!(!declares_view("struct Model { var x: Int }"));
    }

    #[test]
    fn dot_folders_and_state_files_are_not_source() {
        assert!(hidden(Path::new("app/.git/x.swift")));
        assert!(hidden(Path::new("app/.build/x.swift")));
        assert!(!hidden(Path::new("app/Sources/x.swift")));
        assert!(!hidden(Path::new("../app/Sources/x.swift")));
    }

    #[test]
    fn empty_project_waits_with_a_banner() {
        let dir = temp_project();
        let mut session = Session::new(&args(&dir), &dir, None);
        let update = session.update(&[], Instant::now());
        assert_eq!(update.state["status"], "waiting");
        assert!(update.layout.is_none());
        assert_eq!((update.screen.width(), update.screen.height()), (393, 852));
    }

    #[test]
    fn broken_edit_keeps_the_last_good_frame_and_recovers() {
        let dir = temp_project();
        let file = dir.join("ContentView.swift");
        std::fs::write(&file, GOOD).unwrap();
        let mut session = Session::new(&args(&dir), &dir, None);

        let first = session.update(&[], Instant::now());
        assert_eq!(first.state["status"], "ok", "{}", first.state);
        assert_eq!(first.state["frame_stale"], false);

        // The AI is mid-edit: the file is incomplete.
        std::fs::write(&file, BROKEN).unwrap();
        let broken = session.update(std::slice::from_ref(&file), Instant::now());
        assert_eq!(broken.state["status"], "error", "{}", broken.state);
        assert_eq!(broken.state["frame_stale"], true);
        assert!(!broken.state["diagnostics"].as_array().unwrap().is_empty());
        assert_eq!(broken.state["shown"]["seq"], 1);
        // The last good layout stays available.
        assert_eq!(broken.layout, first.layout);
        // Same size, but the banner changed the bottom of the picture.
        assert_ne!(broken.screen.data(), first.screen.data());
        let (x, y) = (5, 5);
        assert_eq!(broken.screen.pixel(x, y), first.screen.pixel(x, y));

        // The edit is finished.
        std::fs::write(&file, GOOD2).unwrap();
        let fixed = session.update(std::slice::from_ref(&file), Instant::now());
        assert_eq!(fixed.state["status"], "ok", "{}", fixed.state);
        assert_eq!(fixed.state["frame_stale"], false);
        assert_ne!(fixed.layout, first.layout);
    }

    #[test]
    fn the_file_being_edited_becomes_the_shown_one() {
        let dir = temp_project();
        let a = dir.join("A.swift");
        let b = dir.join("B.swift");
        std::fs::write(&a, GOOD).unwrap();
        let mut session = Session::new(&args(&dir), &dir, None);
        session.update(&[], Instant::now());
        std::fs::write(&b, GOOD2.replace("ContentView", "Other")).unwrap();
        let update = session.update(std::slice::from_ref(&b), Instant::now());
        assert_eq!(update.state["shown"]["view"], "Other");
        // A model file without a view does not steal the window.
        let model = dir.join("Model.swift");
        std::fs::write(&model, "struct M { var x = 1 }\n").unwrap();
        let update = session.update(&[model], Instant::now());
        assert_eq!(update.state["shown"]["view"], "Other");
    }

    #[test]
    fn saving_a_file_updates_the_state_files_within_two_seconds() {
        let dir = temp_project();
        let file = dir.join("ContentView.swift");
        std::fs::write(&file, GOOD).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let (args, stop) = (args(&dir), stop.clone());
            std::thread::Builder::new()
                .stack_size(STACK_BYTES)
                .spawn(move || run_loop(&args, &stop))
                .unwrap()
        };
        let state_path = dir.join(STATE_DIR).join("state.json");
        let read = || -> Option<serde_json::Value> {
            serde_json::from_slice(&std::fs::read(&state_path).ok()?).ok()
        };
        let wait = |want: &dyn Fn(&serde_json::Value) -> bool| {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(state) = read().filter(want) {
                    return state;
                }
                assert!(
                    Instant::now() < end,
                    "state.json never reached the wanted state"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let first = wait(&|s| s["status"] == "ok");
        std::fs::write(&file, GOOD2).unwrap();
        let saved = Instant::now();
        let second = wait(&|s| s["seq"].as_u64() > first["seq"].as_u64() && s["status"] == "ok");
        let seen = saved.elapsed();
        assert!(seen < Duration::from_secs(2), "took {seen:?}");
        assert!(dir.join(STATE_DIR).join("screen.png").is_file());
        assert!(dir.join(STATE_DIR).join("layout.json").is_file());
        assert_eq!(second["preview_approximation"], true);
        stop.store(true, Ordering::SeqCst);
        worker.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
