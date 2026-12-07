//! `openios live`: a window that follows a project folder.
//!
//! The folder is watched; whenever a SwiftUI file changes it is rendered
//! again and the window shows the new frame. A half-written file never
//! blanks the window: the last good frame stays, with a banner that says
//! what is wrong. Every update also writes `screen.png`, `layout.json` and
//! `state.json` into a state folder, so an agent can read what is on screen
//! without looking at the window. Output is a preview approximation, not
//! real iOS.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Args;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use openios_preview::{render_file, Device, Diagnostic, Options, Severity};
use openios_sim_host::pipe::PointerPhase;
use openios_sim_host::{Banner, BannerKind, LiveWindow, Routed, ScrollInput};
use serde_json::json;
use tiny_skia::{Color, Pixmap};

use crate::live_run::{self, LaunchEvent, Msg, Outcome, Phase, RunConfig, RunState, Runner};
use crate::output::write_atomic;
use crate::preview::DeviceArg;
use crate::sim_build::{BuildMode, CompilerDiagnostic};

/// A render starts once the files have been left alone this long.
const QUIET: Duration = Duration::from_millis(60);
/// A burst of saves never delays a render longer than this.
const LIMIT: Duration = Duration::from_millis(400);
/// How often the loop looks at the window and the stop flag.
const TICK: Duration = Duration::from_millis(100);
/// The same while an app or a control channel needs quick answers.
const FAST_TICK: Duration = Duration::from_millis(8);
/// State files follow frames from the app at most this often.
const WRITE_EVERY: Duration = Duration::from_millis(250);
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
    /// Compile and run the real app on every save (needs a Swift toolchain
    /// and the simulator runtime); the preview is the instant first paint
    #[arg(long)]
    run: bool,
    /// How the app is compiled with --run
    #[arg(long, value_enum, default_value = "auto")]
    build_mode: BuildMode,
    /// The simulator runtime folder (default: found from the checkout)
    #[arg(long, value_name = "DIR", requires = "run")]
    runtime_dir: Option<PathBuf>,
    /// Folder with openios_sim_host.dll (default: beside openios)
    #[arg(long, value_name = "DIR", requires = "run")]
    host_dir: Option<PathBuf>,
    /// Where runtime and app builds are cached (default: <state-dir>/build)
    #[arg(long, value_name = "DIR", requires = "run")]
    build_dir: Option<PathBuf>,
    /// Read JSON-line commands (tap, type, dump, screenshot, state, wait,
    /// quit) from stdin and answer on stdout; the session ends when stdin
    /// closes
    #[arg(long)]
    control: bool,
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

    let session = Session::new(args, &root, pinned.then(|| args.path.clone()));
    let runner = if args.run {
        Some(start_runner(args, &root, &state_dir)?)
    } else {
        None
    };
    let info = args.device_info();
    let (width, height) = (info.0 * args.scale, info.1 * args.scale);
    let (raw_tx, raw_rx) = mpsc::channel::<RawInput>();
    let window = if args.no_window {
        None
    } else {
        let opts = openios_sim_host::WindowOptions {
            pos_file: Some(state_dir.join("window-pos.txt")),
            ready_file: None,
        };
        let window = LiveWindow::open_scaled(
            "OpenIOS live preview (approximation, not iOS)",
            width,
            height,
            args.scale as f32,
            opts,
        )
        .map_err(|e| anyhow::anyhow!("cannot open the window: {e}"))?;
        if runner.is_some() {
            // The window process owns the pointer and the wheel: events are
            // stamped with the window clock here, and the loop routes them
            // (a scroll stays in this process, the rest goes to the app).
            let sender = raw_tx.clone();
            window.set_input(Box::new(move |kind, x, y| {
                if is_input_event(kind) {
                    let _ = sender.send(RawInput {
                        kind,
                        x,
                        y,
                        t_us: live_run::window_time_us(),
                    });
                }
            }));
        }
        Some(window)
    };
    eprintln!(
        "watching {} (state files in {}); close the window or press Ctrl+C to stop",
        root.display(),
        state_dir.display()
    );

    let mut live = Live {
        state_dir,
        session,
        runner,
        window,
        last: None,
        unwritten: false,
        written: Instant::now(),
        replies: HashMap::new(),
        restore_banner_due: false,
        control: args.control.then(Control::start),
        quit: false,
        raw: raw_rx,
        pointer: (0.0, 0.0),
        ticker: live_run::Ticker::default(),
    };
    let mut pending: Vec<PathBuf> = Vec::new();
    let mut detected = Instant::now();
    let mut first = true;
    let result = loop {
        if stop.load(Ordering::SeqCst)
            || live.quit
            || live.window.as_ref().is_some_and(LiveWindow::is_closed)
        {
            break Ok(());
        }
        live.pump();
        live.control_step();
        live.flush(false);
        if !first {
            let tick = if live.runner.is_some() || live.control.is_some() {
                FAST_TICK
            } else {
                TICK
            };
            match wait_for_changes(&changes, &mut pending, &mut detected, tick) {
                Wait::Changes => {}
                Wait::Idle => continue,
                Wait::Stopped => break Err(anyhow::anyhow!("the file watcher stopped")),
            }
        }
        first = false;
        if live.runner.is_some() {
            live.session.run.begin();
            live.sync_input();
        }
        let update = live.session.update(&pending, detected);
        pending.clear();
        if let Some(runner) = &mut live.runner {
            runner.submit(live.session.seq());
        }
        live.emit(update, false);
    };
    live.flush(true);
    result
}

fn start_runner(args: &LiveArgs, root: &Path, state_dir: &Path) -> anyhow::Result<Runner> {
    let config = RunConfig {
        runtime_dir: live_run::find_runtime_dir(args.runtime_dir.as_deref())
            .map_err(anyhow::Error::msg)?,
        host_dir: live_run::find_host_dir(args.host_dir.as_deref()).map_err(anyhow::Error::msg)?,
        build_dir: args
            .build_dir
            .clone()
            .unwrap_or_else(|| state_dir.join("build")),
        mode: args.build_mode,
        scale: args.scale,
    };
    Runner::start(config, root, state_dir).map_err(anyhow::Error::msg)
}

/// The loop's working state: what is shown, what the app processes did, and
/// the control channel.
struct Live {
    state_dir: PathBuf,
    session: Session,
    runner: Option<Runner>,
    window: Option<LiveWindow>,
    /// What the window shows (and `screenshot` returns).
    last: Option<Update>,
    /// The state files are behind `last`.
    unwritten: bool,
    written: Instant,
    /// Answers of the app to requests, by id.
    replies: HashMap<u32, (bool, String)>,
    /// The "state restored" banner has to be taken down.
    restore_banner_due: bool,
    control: Option<Control>,
    quit: bool,
    /// Pointer and wheel events of the window, in order, stamped with the
    /// window clock.
    raw: Receiver<RawInput>,
    /// Where the pointer was last (a wheel turn has no position of its own).
    pointer: (f32, f32),
    /// When the app is asked for the next step of an animation.
    ticker: live_run::Ticker,
}

/// One pointer or wheel event of the window thread (`EVENT_*` kinds; for the
/// wheel `x` and `y` are the distance, not a position).
struct RawInput {
    kind: u32,
    x: f32,
    y: f32,
    t_us: u64,
}

fn is_input_event(kind: u32) -> bool {
    matches!(
        kind,
        openios_sim_host::EVENT_DOWN
            | openios_sim_host::EVENT_MOVE
            | openios_sim_host::EVENT_UP
            | openios_sim_host::EVENT_SCROLL
            | openios_sim_host::EVENT_SCROLL_PIXELS
            | openios_sim_host::EVENT_KEY
    )
}

impl Live {
    /// Routes the pointer and wheel events that came in (R2): the compositor
    /// of the window process takes what scrolls, the app gets the rest. The
    /// app is told the offsets before a pointer event it gets (so it
    /// hit-tests what is on screen), never per frame.
    fn route_input(&mut self) {
        let events: Vec<RawInput> = self.raw.try_iter().collect();
        for ev in events {
            let Some(runner) = &mut self.runner else {
                return;
            };
            let input = runner.launcher().input();
            if !input.is_open() {
                continue;
            }
            match ev.kind {
                openios_sim_host::EVENT_SCROLL | openios_sim_host::EVENT_SCROLL_PIXELS => {
                    self.session.run.surface.wheel(
                        self.pointer,
                        (ev.x, ev.y),
                        ev.kind == openios_sim_host::EVENT_SCROLL_PIXELS,
                        ev.t_us,
                    );
                }
                // A typed key goes to the app as text (it decides what the focused field does).
                openios_sim_host::EVENT_KEY => {
                    if let Some(c) = char::from_u32(ev.x as u32) {
                        input.text(&c.to_string());
                    }
                }
                kind => {
                    let phase = match kind {
                        openios_sim_host::EVENT_DOWN => PointerPhase::Down,
                        openios_sim_host::EVENT_UP => PointerPhase::Up,
                        _ => PointerPhase::Move,
                    };
                    self.pointer = (ev.x, ev.y);
                    self.route_pointer(&input, phase, (ev.x, ev.y), ev.t_us);
                }
            }
        }
    }

    /// One pointer event through the compositor; true if it was taken (by the
    /// window or the app).
    fn route_pointer(
        &mut self,
        input: &live_run::Input,
        phase: PointerPhase,
        (x, y): (f32, f32),
        t_us: u64,
    ) -> bool {
        let scroll_phase = match phase {
            PointerPhase::Down => ScrollInput::Down,
            PointerPhase::Move => ScrollInput::Move,
            PointerPhase::Up => ScrollInput::Up,
            PointerPhase::Cancel => ScrollInput::Cancel,
        };
        match self.session.run.surface.pointer(scroll_phase, x, y, t_us) {
            Routed::Pass => {
                self.tell_app(input, true);
                input.pointer(phase, x, y)
            }
            // The scroll takes the press back: the app must not see a tap.
            Routed::Claim => {
                input.pointer(PointerPhase::Cancel, x, y);
                true
            }
            Routed::Swallow => true,
        }
    }

    /// Reports scroll offsets to the app: settled regions always, regions
    /// that still move only when `force` (a pointer event follows).
    fn tell_app(&mut self, input: &live_run::Input, force: bool) {
        if !input.is_open() {
            return;
        }
        for report in self.session.run.surface.reports(force) {
            input.scroll_changed(&report, !force);
        }
    }

    /// Shows an update in the window and writes the state files. A frame the
    /// app sent on its own (`quiet`) is not logged, and the files follow at
    /// most every [`WRITE_EVERY`].
    fn emit(&mut self, update: Update, quiet: bool) {
        if let Some(window) = &self.window {
            window.present(update.screen.clone());
        }
        if !quiet {
            eprintln!("{}", update.summary);
        }
        self.last = Some(update);
        self.unwritten = true;
        self.flush(!quiet);
    }

    fn flush(&mut self, force: bool) {
        if !self.unwritten || (!force && self.written.elapsed() < WRITE_EVERY) {
            return;
        }
        if let Some(update) = &self.last {
            if let Err(error) = write_state(&self.state_dir, update) {
                eprintln!("warning: cannot write state files: {error}");
            }
        }
        self.unwritten = false;
        self.written = Instant::now();
    }

    /// Input reaches the app only while its own pixels are on screen.
    fn sync_input(&mut self) {
        if let Some(runner) = &mut self.runner {
            let live = matches!(self.session.run.phase, Phase::Running | Phase::Failed)
                && runner.launcher().app_running();
            runner.launcher().input().set_open(live);
        }
    }

    /// Handles what the build worker and the app processes have to say.
    fn pump(&mut self) {
        self.route_input();
        let Some(runner) = &mut self.runner else {
            return;
        };
        let mut events: Vec<LaunchEvent> = Vec::new();
        let mut changed = false;
        while let Some(msg) = runner.try_recv() {
            match msg {
                Msg::Built {
                    seq,
                    adapted,
                    outcome,
                } => {
                    if runner.is_stale(seq) {
                        continue;
                    }
                    self.session.run.adapted = adapted;
                    match self.session.apply_build(outcome) {
                        Some(exe) => match runner.launcher().start(&exe) {
                            Ok(saved) => {
                                self.session.run.saved = saved;
                                self.session.run.restored = None;
                                if saved.is_none() && runner.launcher().app_running() {
                                    self.session.run.add_notes(vec![
                                        "the app did not save its state in time; the new app starts fresh".into(),
                                    ]);
                                }
                            }
                            Err(why) => {
                                self.session.app_failed("The new app did not start", why);
                                changed = true;
                            }
                        },
                        // A failed build keeps the old app; its errors go on top.
                        None => changed = true,
                    }
                }
                Msg::App { gen, event } => events.extend(runner.launcher().on_event(gen, event)),
            }
        }
        events.extend(runner.launcher().poll());
        let mut frame: Option<(Vec<u8>, Option<Vec<u8>>, bool)> = None;
        for event in events {
            match event {
                LaunchEvent::Ready { pid } => {
                    self.session.app_ready(pid);
                    self.session.run.surface.new_app();
                    self.ticker.reset();
                    changed = true;
                }
                LaunchEvent::Frame {
                    list,
                    scroll,
                    wants_ticks,
                } => frame = Some((list, scroll, wants_ticks)),
                LaunchEvent::Notes(lines) => self.session.run.add_notes(lines),
                LaunchEvent::Restored(counts) => {
                    self.session.run.restored = Some(counts);
                    self.session.run.restored_at = Some(Instant::now());
                    self.restore_banner_due = true;
                    changed = true;
                    eprintln!(
                        "state: {} kept, {} could not be kept, {} not storable",
                        counts.0, counts.1, counts.2
                    );
                }
                LaunchEvent::Reply { id, ok, text } => {
                    self.replies.insert(id, (ok, text));
                }
                LaunchEvent::StartFailed(why) => {
                    self.session.app_failed("The new app did not start", why);
                    changed = true;
                }
                LaunchEvent::Exited(why) => {
                    self.session.app_exited(why);
                    changed = true;
                }
            }
        }
        // Only the newest frame is drawn: the others are already out of date.
        let mut frame_shown = false;
        if let Some((list, scroll, wants_ticks)) = frame {
            self.ticker.frame(wants_ticks);
            match self.session.apply_frame(&list, scroll.as_deref()) {
                Ok(()) => frame_shown = self.session.run.prefers_app_frame(),
                Err(why) => self.session.run.add_notes(vec![why]),
            }
        }
        // An animating app is asked for its next step; the answer is a frame.
        if let Some(runner) = &mut self.runner {
            if let Some(time) = self.ticker.due(live_run::window_time_us()) {
                runner.launcher().input().tick(time);
            }
        }
        // The window's own redraw timer: the app's frame moves between two of
        // its frames (a scroll, a fling, a spring back) without the app.
        let now = live_run::window_time_us();
        if self.session.wants_redraw(now) {
            match self.session.redraw_app(now) {
                Ok(()) => frame_shown = self.session.run.prefers_app_frame(),
                Err(why) => self.session.run.add_notes(vec![why]),
            }
        }
        if self.restore_banner_due
            && self
                .session
                .run
                .restored_at
                .is_some_and(|at| at.elapsed() > live_run::RESTORE_BANNER)
        {
            self.restore_banner_due = false;
            changed = true;
        }
        self.sync_input();
        // Regions that came to rest: the app hears the offset now.
        if let Some(runner) = &mut self.runner {
            let input = runner.launcher().input();
            self.tell_app(&input, false);
        }
        if changed {
            let update = self.session.publish();
            self.emit(update, false);
        } else if frame_shown {
            let update = self.session.publish();
            self.emit(update, true);
        }
    }
}

// MARK: control channel

/// Commands on stdin, one JSON object per line; answers on stdout, one JSON
/// object per line (`{"id": <echoed>, "ok": true, ...}`).
///
/// - `{"cmd":"tap","x":100,"y":200}`: press and release at that point (in
///   device points), then wait until the app has drawn the result
/// - `{"cmd":"wheel","x":200,"y":400,"dy":120}`: a wheel turn at that point
///   (`dx`/`dy` in points, `"pixels":true` for a touchpad), answered when the
///   scrolling has come to rest, with the offsets of the scroll regions
/// - `{"cmd":"swipe","x0":200,"y0":600,"x1":200,"y1":400,"ms":100,"hold_ms":0}`:
///   a drag from the first point to the second over `ms`, let go after
///   `hold_ms`; the window process decides whether it scrolls (and flings) or
///   the app gets it; answered like `wheel`
/// - `{"cmd":"type","text":"hello"}`: keyboard text for the app
/// - `{"cmd":"dump"}`: the layout JSON of the frame on screen
/// - `{"cmd":"screenshot","path":"shot.png"}`: the window's pixels as a PNG
/// - `{"cmd":"state"}`: the content of `state.json`
/// - `{"cmd":"wait","phase":"running","after_seq":3,"timeout_ms":60000}`
/// - `{"cmd":"quit"}`
///
/// The session ends when stdin closes and the last command is answered.
struct Control {
    lines: Receiver<Option<String>>,
    waiting: Option<Waiting>,
}

/// A command that is waiting for the app.
struct Waiting {
    id: serde_json::Value,
    what: Await,
    deadline: Instant,
}

enum Await {
    /// The app has handled this many input messages.
    Settled(u32),
    /// The run reached `phase` after render number `after`.
    Phase { want: String, after: u64 },
    /// The app answered request `id`.
    Reply(u32),
    /// Every scroll region came to rest.
    ScrollRest,
}

impl Control {
    fn start() -> Self {
        let (tx, lines) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("openios-control".into())
            .spawn(move || {
                let stdin = std::io::stdin();
                for line in stdin.lock().lines() {
                    match line {
                        Ok(line) => {
                            if tx.send(Some(line)).is_err() {
                                return;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let _ = tx.send(None);
            });
        Self {
            lines,
            waiting: None,
        }
    }
}

/// How long a `tap`, `type`, `dump` or `wait` may take.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

fn answer(id: &serde_json::Value, ok: bool, mut fields: serde_json::Value) {
    fields["ok"] = json!(ok);
    if !id.is_null() {
        fields["id"] = id.clone();
    }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{fields}");
    let _ = out.flush();
}

fn failure(id: &serde_json::Value, why: &str) {
    answer(id, false, json!({ "error": why }));
}

impl Live {
    /// Finishes a waiting command, or starts the next one.
    fn control_step(&mut self) {
        let Some(control) = &mut self.control else {
            return;
        };
        if let Some(waiting) = control.waiting.take() {
            match self.finished(&waiting) {
                Some(fields) => answer(&waiting.id, true, fields),
                None if Instant::now() >= waiting.deadline => {
                    failure(&waiting.id, "timeout");
                }
                None => {
                    if let Some(control) = &mut self.control {
                        control.waiting = Some(waiting);
                    }
                    return;
                }
            }
        }
        let Some(control) = &mut self.control else {
            return;
        };
        match control.lines.try_recv() {
            Ok(Some(line)) => {
                if !line.trim().is_empty() {
                    self.command(&line);
                }
            }
            Ok(None) | Err(mpsc::TryRecvError::Disconnected) => self.quit = true,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    /// The answer fields when the awaited thing has happened.
    fn finished(&mut self, waiting: &Waiting) -> Option<serde_json::Value> {
        match &waiting.what {
            Await::Settled(target) => {
                let runner = self.runner.as_mut()?;
                runner
                    .launcher()
                    .input()
                    .handled_at_least(*target)
                    .then(|| json!({ "handled": target }))
            }
            Await::Phase { want, after } => {
                let run = &self.session.run;
                (run.phase.name() == want && self.session.seq() > *after).then(|| {
                    json!({
                        "phase": run.phase.name(),
                        "seq": self.session.seq(),
                        "latency_ms": run.app_latency_ms,
                    })
                })
            }
            Await::ScrollRest => {
                let surface = &self.session.run.surface;
                (!surface.is_active()).then(|| {
                    let regions: Vec<serde_json::Value> = surface
                        .region_list()
                        .iter()
                        .map(|r| {
                            let (x, y) = surface.offset(r.id);
                            json!({ "id": r.id, "key_hash": r.key_hash, "x": x, "y": y })
                        })
                        .collect();
                    json!({ "scroll": regions })
                })
            }
            Await::Reply(id) => {
                let (ok, text) = self.replies.remove(id)?;
                Some(if ok {
                    json!({
                        "source": "app",
                        "layout": serde_json::from_str::<serde_json::Value>(&text)
                            .unwrap_or(serde_json::Value::String(text)),
                    })
                } else {
                    json!({ "source": "app", "error": text })
                })
            }
        }
    }

    fn wait_for(&mut self, id: serde_json::Value, what: Await, timeout: Duration) {
        if let Some(control) = &mut self.control {
            control.waiting = Some(Waiting {
                id,
                what,
                deadline: Instant::now() + timeout,
            });
        }
    }

    fn command(&mut self, line: &str) {
        let Ok(request) = serde_json::from_str::<serde_json::Value>(line) else {
            failure(&serde_json::Value::Null, "not a JSON object");
            return;
        };
        let id = request.get("id").cloned().unwrap_or_default();
        let number = |key: &str| request.get(key).and_then(serde_json::Value::as_f64);
        let timeout = request
            .get("timeout_ms")
            .and_then(serde_json::Value::as_u64)
            .map_or(CONTROL_TIMEOUT, Duration::from_millis);
        match request.get("cmd").and_then(serde_json::Value::as_str) {
            Some("tap") => {
                let (Some(x), Some(y)) = (number("x"), number("y")) else {
                    return failure(&id, "tap needs numbers x and y");
                };
                let Some(input) = self.input_for_control(&id) else {
                    return;
                };
                let (x, y) = (x as f32, y as f32);
                // The same path as a real click: a press that stops a fling
                // is no tap.
                let t = live_run::window_time_us();
                let down = self.route_pointer(&input, PointerPhase::Down, (x, y), t);
                let up = self.route_pointer(&input, PointerPhase::Up, (x, y), t);
                if down && up {
                    self.wait_for(id, Await::Settled(input.sent()), timeout);
                } else {
                    failure(&id, "the app did not take the input");
                }
            }
            Some("wheel") => {
                let (Some(x), Some(y)) = (number("x"), number("y")) else {
                    return failure(&id, "wheel needs numbers x and y");
                };
                let by = (
                    number("dx").unwrap_or(0.0) as f32,
                    number("dy").unwrap_or(0.0) as f32,
                );
                let pixels = request
                    .get("pixels")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                if self.input_for_control(&id).is_none() {
                    return;
                }
                let t = live_run::window_time_us();
                self.session
                    .run
                    .surface
                    .wheel((x as f32, y as f32), by, pixels, t);
                self.wait_for(id, Await::ScrollRest, timeout);
            }
            Some("swipe") => {
                let (Some(x0), Some(y0), Some(x1), Some(y1)) =
                    (number("x0"), number("y0"), number("x1"), number("y1"))
                else {
                    return failure(&id, "swipe needs numbers x0, y0, x1 and y1");
                };
                let ms = number("ms").unwrap_or(100.0).clamp(1.0, 10_000.0) as u64;
                let hold = number("hold_ms").unwrap_or(0.0).clamp(0.0, 10_000.0) as u64;
                let Some(input) = self.input_for_control(&id) else {
                    return;
                };
                // The gesture is played on the window clock from now on, in
                // 16 ms steps, without waiting for it: the times are what the
                // compositor sees.
                let (from, to) = ((x0 as f32, y0 as f32), (x1 as f32, y1 as f32));
                let start = live_run::window_time_us();
                let at = |ms: u64| start + ms * 1000;
                self.route_pointer(&input, PointerPhase::Down, from, at(0));
                let mut spent = 0;
                while spent < ms {
                    spent = (spent + 16).min(ms);
                    let f = spent as f32 / ms as f32;
                    let point = (from.0 + (to.0 - from.0) * f, from.1 + (to.1 - from.1) * f);
                    self.route_pointer(&input, PointerPhase::Move, point, at(spent));
                }
                self.route_pointer(&input, PointerPhase::Up, to, at(ms + hold));
                self.wait_for(id, Await::ScrollRest, timeout);
            }
            Some("type") => {
                let Some(text) = request.get("text").and_then(serde_json::Value::as_str) else {
                    return failure(&id, "type needs a string text");
                };
                let Some(input) = self.input_for_control(&id) else {
                    return;
                };
                if input.text(text) {
                    self.wait_for(id, Await::Settled(input.sent()), timeout);
                } else {
                    failure(&id, "the app did not take the input");
                }
            }
            Some("dump") => {
                let app = if self.session.run.phase == Phase::Running {
                    self.runner
                        .as_mut()
                        .and_then(|runner| runner.launcher().request_dump())
                } else {
                    None
                };
                match app {
                    Some(request_id) => self.wait_for(id, Await::Reply(request_id), timeout),
                    None => match self.last.as_ref().and_then(|u| u.layout.as_deref()) {
                        Some(layout) => answer(
                            &id,
                            true,
                            json!({
                                "source": "preview",
                                "layout": serde_json::from_str::<serde_json::Value>(layout)
                                    .unwrap_or_default(),
                            }),
                        ),
                        None => failure(&id, "nothing has been rendered yet"),
                    },
                }
            }
            Some("screenshot") => {
                let path = request
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .map_or_else(|| self.state_dir.join("screenshot.png"), PathBuf::from);
                let Some(update) = &self.last else {
                    return failure(&id, "nothing is on screen yet");
                };
                let written = update
                    .screen
                    .encode_png()
                    .map_err(|e| e.to_string())
                    .and_then(|png| write_atomic(&path, &png).map_err(|e| e.to_string()));
                match written {
                    Ok(()) => answer(
                        &id,
                        true,
                        json!({
                            "path": path.display().to_string(),
                            "width": update.screen.width(),
                            "height": update.screen.height(),
                        }),
                    ),
                    Err(why) => failure(&id, &format!("cannot write the screenshot: {why}")),
                }
            }
            Some("state") => match &self.last {
                Some(update) => answer(&id, true, json!({ "state": update.state })),
                None => failure(&id, "nothing is on screen yet"),
            },
            Some("wait") => {
                let want = request
                    .get("phase")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("running")
                    .to_string();
                let after = request
                    .get("after_seq")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let timeout = request
                    .get("timeout_ms")
                    .and_then(serde_json::Value::as_u64)
                    .map_or(Duration::from_secs(120), Duration::from_millis);
                self.wait_for(id, Await::Phase { want, after }, timeout);
            }
            Some("quit") => {
                answer(&id, true, json!({}));
                self.quit = true;
            }
            _ => failure(
                &id,
                "unknown cmd (tap, wheel, swipe, type, dump, screenshot, state, wait, quit)",
            ),
        }
    }

    /// The app's input, if an app is on screen to take it.
    fn input_for_control(&mut self, id: &serde_json::Value) -> Option<Arc<live_run::Input>> {
        let phase = self.session.run.phase.name();
        let input = self.runner.as_mut().map(|r| r.launcher().input());
        match input {
            Some(input) if input.is_open() => Some(input),
            Some(_) => {
                failure(
                    id,
                    &format!("no app is on screen to take input (phase: {phase})"),
                );
                None
            }
            None => {
                failure(id, "input needs --run");
                None
            }
        }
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
fn wait_for_changes(
    changes: &Changes,
    pending: &mut Vec<PathBuf>,
    detected: &mut Instant,
    tick: Duration,
) -> Wait {
    match changes.recv_timeout(tick) {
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
    // Events carry absolute paths; only what is below the watched folder says whether a file
    // is hidden (the folder itself may live under a dot folder such as `.claude`).
    let roots = [
        root.to_path_buf(),
        root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
    ];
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
                    .filter(|p| {
                        is_swift(p) && !p.starts_with(&state_dir) && !hidden(below_root(&roots, p))
                    })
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

/// The part of `path` under the watched folder (any spelling of it); the whole path if it is
/// not under it.
fn below_root<'p>(roots: &[PathBuf], path: &'p Path) -> &'p Path {
    roots
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
        .unwrap_or(path)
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

pub(crate) fn swift_files(root: &Path, out: &mut Vec<PathBuf>) {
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
    /// What the real app is doing (`--run`).
    pub run: RunState,
    cur: Cur,
    detected: Instant,
    rev: u64,
}

/// The newest preview render.
#[derive(Default)]
struct Cur {
    diagnostics: Vec<Diagnostic>,
    fresh: bool,
    render_ms: u64,
    latency_ms: u64,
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
            run: RunState::new(args.run),
            cur: Cur::default(),
            detected: Instant::now(),
            rev: 0,
        }
    }

    /// Number of the newest render.
    pub fn seq(&self) -> u64 {
        self.seq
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
        self.detected = detected;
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
        self.cur = Cur {
            diagnostics,
            fresh,
            render_ms: started.elapsed().as_millis() as u64,
            latency_ms: 0,
        };
        self.run.app_latency_ms = None;
        self.cur.latency_ms = self.detected.elapsed().as_millis() as u64;
        self.publish()
    }

    /// Records a finished build. Returns the program to start when it worked.
    pub fn apply_build(&mut self, outcome: Outcome) -> Option<PathBuf> {
        match outcome {
            Outcome::Built(report) => {
                self.run.build_ms = Some(report.runtime_ms + report.app_ms);
                self.run.runtime_ms = Some(report.runtime_ms);
                self.run.runtime_rebuilt = report.runtime_rebuilt.clone();
                self.run.build_mode = Some(match report.mode {
                    BuildMode::Incremental => "incremental",
                    _ => "wmo",
                });
                self.run.compiler = report.diagnostics.clone();
                self.run.note = None;
                eprintln!(
                    "built in {} ms (runtime {} ms, app {} ms, {})",
                    report.runtime_ms + report.app_ms,
                    report.runtime_ms,
                    report.app_ms,
                    self.run.build_mode.unwrap_or("")
                );
                Some(report.exe)
            }
            Outcome::NoApp => {
                self.run.phase = Phase::Skipped;
                self.run.note = Some("no @main App found; showing the preview only".into());
                None
            }
            Outcome::Failed { diagnostics, log } => {
                self.run.phase = Phase::Failed;
                self.run.compiler = if diagnostics.iter().any(CompilerDiagnostic::is_error) {
                    diagnostics
                } else {
                    let last = log
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("build failed");
                    vec![CompilerDiagnostic::message_only(last.trim())]
                };
                eprintln!("build failed ({} message(s))", self.run.compiler.len());
                None
            }
            Outcome::Setup(message) => {
                self.app_failed("Build failed", message);
                None
            }
        }
    }

    /// The new app sent its first frame.
    pub fn app_ready(&mut self, pid: u32) {
        self.run.phase = Phase::Running;
        self.run.app_running = true;
        self.run.app_pid = Some(pid);
        self.run.frames = 0;
        self.run.failure_title = None;
        self.run.app_latency_ms = Some(self.detected.elapsed().as_millis() as u64);
    }

    /// The build or the start of the new app failed for a reason that is not
    /// in the source. `title` heads the banner.
    pub fn app_failed(&mut self, title: &str, why: String) {
        self.run.phase = Phase::Failed;
        self.run.failure_title = Some(title.to_string());
        self.run.compiler = vec![CompilerDiagnostic::message_only(&why)];
        self.run.note = Some(why);
    }

    /// The app on screen ended by itself. Its last frame stays.
    pub fn app_exited(&mut self, why: String) {
        self.run.app_running = false;
        self.run.app_pid = None;
        self.app_failed("The app stopped (save a file to start it again)", why);
    }

    /// Draws a display list the app sent. The picture replaces the app's last
    /// frame; what the window shows follows from the phase.
    pub fn apply_frame(&mut self, list: &[u8], scroll: Option<&[u8]>) -> Result<(), String> {
        self.run.surface.set_frame(list, scroll)?;
        self.run.frames += 1;
        self.redraw_app(live_run::window_time_us())
    }

    /// compose -> rasterize: redraws the app from the frame the window process
    /// keeps, at the scroll offsets of window time `now_us` (the compositor
    /// flattens it; see `Surface::compose`). A new frame, a scroll event and the
    /// redraw timer all come through here; the banner is the last step
    /// (`compose`). Leaves the old pixels when drawing fails.
    pub fn redraw_app(&mut self, now_us: u64) -> Result<(), String> {
        let scale = self.scale as f32;
        let Some(list) = self.run.surface.compose(now_us) else {
            return Ok(());
        };
        let started = Instant::now();
        let frame = openios_sim_host::rasterize(&list, scale, self.text.system())
            .map_err(|e| format!("cannot draw the app's frame: {e}"))?;
        self.run.raster_us = Some(started.elapsed().as_micros() as u64);
        self.run.app_frame = Some(frame);
        Ok(())
    }

    /// True when the window should redraw the app's frame by itself at
    /// `now_us` (the redraw timer's question): an offset changed, or a region
    /// moves and the picture is a frame old.
    pub fn wants_redraw(&self, now_us: u64) -> bool {
        self.run.surface.wants_draw(now_us)
    }

    /// The window and state files for what is known now.
    pub fn publish(&mut self) -> Update {
        self.rev += 1;
        let diagnostics = self.cur.diagnostics.clone();
        let (fresh, render_ms) = (self.cur.fresh, self.cur.render_ms);
        let has_error = diagnostics.iter().any(|d| d.severity == Severity::Error);
        let banner = self.banner_for(fresh, has_error, &diagnostics);
        let screen = self.compose(banner.as_ref());
        let latency_ms = self.detected.elapsed().as_millis() as u64;
        let running = self.run.phase == Phase::Running;
        let status = if self.focus.is_none() && !running {
            "waiting"
        } else if fresh || running {
            "ok"
        } else {
            "error"
        };
        let mode = self.run.mode();
        let good = self.last_good.as_ref();
        let compiler = self.run.compiler.iter().map(live_run::compiler_json);
        let preview = diagnostics.iter().map(|d| {
            let mut value = diagnostic_json(d);
            value["source"] = json!("preview");
            value
        });
        let mut state = json!({
            "preview_approximation": mode == "preview",
            "note": if mode == "run" {
                "A real app on the OpenIOS simulator runtime, not iOS."
            } else {
                "Approximate SwiftUI preview, not real iOS."
            },
            "seq": self.seq,
            "rev": self.rev,
            "status": status,
            "mode": mode,
            "build_ms": self.run.build_ms,
            "device": self.device,
            "scale": self.scale,
            "file": self.focus.as_ref().map(|f| f.display().to_string()),
            "shown": good.map(|g| json!({
                "file": g.file.display().to_string(),
                "view": g.view,
                "seq": g.seq,
            })),
            "frame_stale": !fresh && good.is_some() && !self.run.prefers_app_frame(),
            "render_ms": render_ms,
            "latency_ms": latency_ms,
            "preview_latency_ms": self.cur.latency_ms,
            "updated_unix_ms": SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            "diagnostics": compiler.chain(preview).collect::<Vec<_>>(),
            "files": {"screen": "screen.png", "layout": "layout.json"},
        });
        if let Some(run) = self.run.json() {
            state["run"] = run;
        }
        let summary = match status {
            "ok" if mode == "run" => format!(
                "#{} running the app (built in {} ms, {} ms after the save)",
                self.seq,
                self.run.build_ms.unwrap_or(0),
                self.run.app_latency_ms.unwrap_or(latency_ms),
            ),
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
                diagnostics.len() + self.run.compiler.len()
            ),
        };
        Update {
            screen,
            state,
            layout: good.map(|g| g.layout.clone()),
            summary,
        }
    }

    fn banner_for(
        &self,
        fresh: bool,
        has_error: bool,
        diagnostics: &[Diagnostic],
    ) -> Option<Banner> {
        if self.run.enabled() {
            if let Some(banner) = self.run.banner() {
                return Some(banner);
            }
            match self.run.phase {
                // The real app is what counts; preview approximations are
                // listed in state.json only.
                Phase::Running => return self.run.restore_banner(),
                Phase::Building if !has_error => return Some(RunState::building_banner()),
                _ => {}
            }
        }
        self.banner(fresh, has_error, diagnostics)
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
        let app = self
            .run
            .prefers_app_frame()
            .then_some(self.run.app_frame.as_ref())
            .flatten();
        let base = match app.or(self.last_good.as_ref().map(|g| &g.frame)) {
            Some(frame) => frame.clone(),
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
            run: false,
            build_mode: BuildMode::Auto,
            runtime_dir: None,
            host_dir: None,
            build_dir: None,
            control: false,
        }
    }

    fn run_args(path: &Path) -> LiveArgs {
        LiveArgs {
            run: true,
            ..args(path)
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
    fn a_watched_folder_under_a_dot_folder_is_not_hidden() {
        let roots = [PathBuf::from("/repo/.claude/worktrees/w/app")];
        let file = Path::new("/repo/.claude/worktrees/w/app/Sources/x.swift");
        assert!(!hidden(below_root(&roots, file)));
        // A dot folder inside the watched one still hides its files.
        let inner = Path::new("/repo/.claude/worktrees/w/app/.build/x.swift");
        assert!(hidden(below_root(&roots, inner)));
        // A path outside the folder keeps the old, whole-path check.
        assert!(hidden(below_root(&roots, Path::new("/repo/.git/x.swift"))));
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

    fn built_report() -> crate::sim_build::BuildReport {
        crate::sim_build::BuildReport {
            exe: PathBuf::from("app-1.exe"),
            runtime_ms: 5,
            app_ms: 700,
            runtime_rebuilt: Vec::new(),
            mode: BuildMode::Wmo,
            diagnostics: Vec::new(),
        }
    }

    #[test]
    fn failed_build_keeps_the_old_app_and_reports_compiler_errors() {
        let dir = temp_project();
        std::fs::write(dir.join("ContentView.swift"), GOOD).unwrap();
        let mut session = Session::new(&run_args(&dir), &dir, None);
        let first = session.update(&[], Instant::now());
        assert_eq!(first.state["mode"], "preview");
        assert_eq!(first.state["run"]["phase"], "building");

        // A first app is built and shown: its pixels replace the preview.
        let app = Pixmap::new(393, 852).unwrap();
        assert!(session
            .apply_build(Outcome::Built(built_report()))
            .is_some());
        session.run.app_frame = Some(app);
        session.app_ready(1234);
        let running = session.publish();
        assert_eq!(running.state["mode"], "run");
        assert_eq!(running.state["build_ms"], 705);
        assert_eq!(running.state["preview_approximation"], false);
        assert_eq!(
            running.screen.pixel(5, 5).unwrap().alpha(),
            0,
            "the app frame"
        );

        // The next save does not compile.
        session.run.begin();
        session.update(&[], Instant::now());
        let error = crate::sim_build::CompilerDiagnostic {
            severity: "error".into(),
            file: "C:\\p\\ContentView.swift".into(),
            line: 4,
            col: 9,
            message: "cannot find 'x' in scope".into(),
        };
        let failed = session.apply_build(Outcome::Failed {
            diagnostics: vec![error],
            log: String::new(),
        });
        assert!(failed.is_none());
        let update = session.publish();
        assert_eq!(update.state["mode"], "preview");
        assert_eq!(update.state["run"]["phase"], "failed");
        let diagnostics = update.state["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics[0]["source"], "swiftc");
        assert_eq!(diagnostics[0]["line"], 4);
        assert_eq!(diagnostics[0]["message"], "cannot find 'x' in scope");
        // The last running app is still the base, with the banner over it.
        assert_eq!(update.screen.pixel(5, 5).unwrap().alpha(), 0);
        let bottom = update.screen.pixel(2, 850).unwrap();
        assert!(bottom.alpha() > 200 && bottom.red() > 150, "red banner");
    }

    #[test]
    fn folder_without_a_main_app_stays_in_preview_mode() {
        let dir = temp_project();
        std::fs::write(dir.join("ContentView.swift"), GOOD).unwrap();
        let mut session = Session::new(&run_args(&dir), &dir, None);
        session.update(&[], Instant::now());
        assert!(session.apply_build(Outcome::NoApp).is_none());
        let update = session.publish();
        assert_eq!(update.state["mode"], "preview");
        assert_eq!(update.state["run"]["phase"], "skipped");
        assert_eq!(update.state["status"], "ok");
    }

    /// Where the time of one preview update goes.
    /// `cargo test -p openios-cli --release -- --ignored --nocapture bench_preview`
    #[test]
    #[ignore = "benchmark"]
    fn bench_preview_update_pipeline() {
        let rows: String = (0..14)
            .map(|i| format!("      HStack {{ Text(\"Row {i}\").bold(); Spacer(); Circle().fill(Color.green).frame(width: 12, height: 12) }}
"))
            .collect();
        let source = format!(
            "import SwiftUI
struct ContentView: View {{
  var body: some View {{
    VStack(spacing: 8) {{
{rows}    }}
  }}
}}
"
        );
        let dir = temp_project();
        let file = dir.join("ContentView.swift");
        std::fs::write(&file, &source).unwrap();
        let median = |mut v: Vec<Duration>| {
            v.sort();
            v[v.len() / 2]
        };
        let options = Options {
            device: Device::default(),
            view: None,
            scale: Some(1),
        };
        let mut render = Vec::new();
        let mut out = None;
        for _ in 0..11 {
            let started = Instant::now();
            out = Some(render_file(&file, &options).unwrap());
            render.push(started.elapsed());
        }
        let first = render[0];
        let out = out.unwrap();
        let decode: Vec<_> = (0..11)
            .map(|_| {
                let started = Instant::now();
                Pixmap::decode_png(&out.png).unwrap();
                started.elapsed()
            })
            .collect();
        let frame = Pixmap::decode_png(&out.png).unwrap();
        let encode: Vec<_> = (0..11)
            .map(|_| {
                let started = Instant::now();
                frame.encode_png().unwrap();
                started.elapsed()
            })
            .collect();
        let mut session = Session::new(&args(&dir), &dir, None);
        let update: Vec<_> = (0..11)
            .map(|_| {
                let started = Instant::now();
                session.update(std::slice::from_ref(&file), Instant::now());
                started.elapsed()
            })
            .collect();
        println!(
            "preview: render_file first {first:?} median {:?}; decode_png {:?}; encode_png {:?}; Session::update median {:?}",
            median(render),
            median(decode),
            median(encode),
            median(update),
        );
    }
}
