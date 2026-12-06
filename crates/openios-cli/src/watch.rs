//! `openios preview --watch`.
//!
//! The parent directory is watched, not the file itself: editors that save by
//! renaming or replacing the file would otherwise detach the watch.

use std::ffi::OsStr;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use openios_preview::{Diagnostic, CANNOT_WATCH};

use crate::preview::{emit, render_and_emit, PreviewArgs};
use crate::report::Report;

/// A render starts once the file has been left alone this long.
const QUIET: Duration = Duration::from_millis(100);
/// A file that never settles is rendered after this long anyway.
const LIMIT: Duration = Duration::from_secs(2);

/// Renders now and after every change, until the process is killed. Returns
/// only if watching is impossible.
pub fn run(args: &PreviewArgs) -> anyhow::Result<ExitCode> {
    let (sender, changes) = mpsc::channel();
    // Watching starts before the first render so that no change is missed.
    let _watcher = match watch(&args.file, sender) {
        Ok(watcher) => watcher,
        Err(reason) => {
            let file = args.file.display().to_string();
            let message = format!("cannot watch {file}: {reason}");
            let report = Report::failed(Diagnostic::file_error(CANNOT_WATCH, &file, message));
            emit(args, &report)?;
            return Ok(ExitCode::FAILURE);
        }
    };
    status(format_args!(
        "watching {} (Ctrl+C to stop)",
        args.file.display()
    ))?;
    loop {
        let report = render_and_emit(args)?;
        if !args.json {
            let millis = report.duration.as_millis();
            match (&report.view, report.ok) {
                (Some(view), true) => status(format_args!(
                    "rendered {view} to {} in {millis} ms",
                    args.output.display()
                ))?,
                _ => status(format_args!("render failed; waiting for changes"))?,
            }
        }
        if !wait_for_change(&changes, QUIET, LIMIT) {
            anyhow::bail!("the file watcher stopped");
        }
    }
}

fn status(message: std::fmt::Arguments) -> std::io::Result<()> {
    writeln!(std::io::stderr(), "{message}")
}

/// Sends `()` for every event that may have changed `file`.
fn watch(file: &Path, sender: Sender<()>) -> Result<RecommendedWatcher, String> {
    let name = file.file_name().ok_or("not a file path")?.to_os_string();
    let directory = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let handler = move |event: notify::Result<Event>| match event {
        Ok(event) if concerns(&event, &name) => {
            // Sending fails only while the process is shutting down.
            let _ = sender.send(());
        }
        Ok(_) => {}
        Err(error) => {
            // Nothing can be done if stderr is gone.
            let _ = status(format_args!("warning: file watcher: {error}"));
        }
    };
    let mut watcher = notify::recommended_watcher(handler).map_err(|e| e.to_string())?;
    watcher
        .watch(directory, RecursiveMode::NonRecursive)
        .map_err(|e| e.to_string())?;
    Ok(watcher)
}

fn concerns(event: &Event, name: &OsStr) -> bool {
    // Events were lost, so the file may have changed.
    if event.need_rescan() {
        return true;
    }
    // Reading the file, as rendering does, must not trigger another render.
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    event
        .paths
        .iter()
        .filter_map(|path| path.file_name())
        .any(|changed| same_name(changed, name))
}

fn same_name(a: &OsStr, b: &OsStr) -> bool {
    if cfg!(windows) {
        // The path may have been typed in another case than the one on disk.
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// Blocks until a change arrives and the burst it starts is over: `quiet`
/// without another one, or `limit` in total. `false` once no more can arrive.
fn wait_for_change(changes: &Receiver<()>, quiet: Duration, limit: Duration) -> bool {
    if changes.recv().is_err() {
        return false;
    }
    let end = Instant::now() + limit;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        match changes.recv_timeout(quiet.min(left)) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, ModifyKind, RenameMode};
    use std::path::PathBuf;

    fn event(kind: EventKind, paths: &[&str]) -> Event {
        paths
            .iter()
            .fold(Event::new(kind), |e, p| e.add_path(PathBuf::from(p)))
    }

    #[test]
    fn only_changes_to_the_watched_name_count() {
        let name = OsStr::new("a.swift");
        let modify = EventKind::Modify(ModifyKind::Any);
        assert!(concerns(&event(modify, &["dir/a.swift"]), name));
        assert!(!concerns(&event(modify, &["dir/preview.png"]), name));
        assert!(!concerns(&event(modify, &["dir/a.swift~"]), name));
        let rename = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
        assert!(concerns(
            &event(rename, &["dir/a.tmp", "dir/a.swift"]),
            name
        ));
        let access = EventKind::Access(AccessKind::Any);
        assert!(!concerns(&event(access, &["dir/a.swift"]), name));
    }

    #[test]
    fn file_names_ignore_case_only_on_windows() {
        let same = same_name(OsStr::new("A.swift"), OsStr::new("a.swift"));
        assert_eq!(same, cfg!(windows));
    }

    #[test]
    fn a_burst_is_one_change() {
        let (sender, changes) = mpsc::channel();
        for _ in 0..5 {
            sender.send(()).unwrap();
        }
        let quiet = Duration::from_millis(20);
        assert!(wait_for_change(&changes, quiet, Duration::from_secs(5)));
        assert!(changes.try_recv().is_err());
        drop(sender);
        assert!(!wait_for_change(&changes, quiet, LIMIT));
    }

    #[test]
    fn a_burst_cannot_postpone_the_render_forever() {
        let (sender, changes) = mpsc::channel();
        for _ in 0..3 {
            sender.send(()).unwrap();
        }
        // With no time allowed, the first change ends the wait on its own.
        assert!(wait_for_change(&changes, LIMIT, Duration::ZERO));
        assert!(changes.try_recv().is_ok());
    }
}
