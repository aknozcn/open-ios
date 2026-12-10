//! A tiny input script for tests (hidden `--script`): one command per line.
//!   wait MS | tap X Y | drag X1 Y1 X2 Y2 | touch down|move|up X Y
//!   text PLAIN TEXT | key backspace|return | snapshot NAME | raw LINE
//! Lines starting with `#` are comments.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::session::Commands;
use super::wire::{self, Phase};

/// One step of a script.
#[derive(Debug, PartialEq)]
pub enum Step {
    Wait(u64),
    Send(Vec<String>),
    Snapshot(String),
}

pub fn parse(text: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let bad = |what: &str| format!("script line {}: {what}", n + 1);
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let numbers = |count: usize| -> Result<Vec<f32>, String> {
            let values: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|v| v.parse().ok())
                .collect();
            (values.len() == count)
                .then_some(values)
                .ok_or_else(|| bad(&format!("expected {count} numbers")))
        };
        let step = match word {
            "wait" => Step::Wait(
                rest.trim()
                    .parse()
                    .map_err(|_| bad("wait needs milliseconds"))?,
            ),
            "tap" => {
                let v = numbers(2)?;
                // Held for a moment, as a finger is: a switch needs it.
                let down = Step::Send(vec![wire::touch(Phase::Down, v[0], v[1])]);
                steps.extend([down, Step::Wait(80)]);
                Step::Send(vec![wire::touch(Phase::Up, v[0], v[1])])
            }
            "drag" => {
                let v = numbers(4)?;
                let mut lines = vec![wire::touch(Phase::Down, v[0], v[1])];
                for i in 1..=8 {
                    let k = i as f32 / 8.0;
                    lines.push(wire::touch(
                        Phase::Move,
                        v[0] + (v[2] - v[0]) * k,
                        v[1] + (v[3] - v[1]) * k,
                    ));
                }
                lines.push(wire::touch(Phase::Up, v[2], v[3]));
                Step::Send(lines)
            }
            "touch" | "key" | "raw" => Step::Send(vec![if word == "raw" {
                format!("{rest}\n")
            } else {
                format!("{word} {rest}\n")
            }]),
            "text" => Step::Send(vec![wire::text(rest)]),
            "snapshot" if !rest.trim().is_empty() => Step::Snapshot(rest.trim().to_string()),
            other => return Err(bad(&format!("unknown step '{other}'"))),
        };
        steps.push(step);
    }
    Ok(steps)
}

/// Runs the script on its own thread; sets `done` when it has finished.
pub fn start(
    text: &str,
    commands: Commands,
    out: Option<PathBuf>,
    done: Arc<AtomicBool>,
) -> Result<(), String> {
    let steps = parse(text)?;
    std::thread::spawn(move || {
        for step in steps {
            match step {
                Step::Wait(ms) => std::thread::sleep(Duration::from_millis(ms)),
                Step::Send(lines) => {
                    for line in lines {
                        // Without a connection yet, wait for one.
                        let mut tries = 0;
                        while !commands.send(&line) && tries < 100 {
                            tries += 1;
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                Step::Snapshot(name) => {
                    if let Some(dir) = &out {
                        let _ =
                            std::fs::copy(dir.join("screen.png"), dir.join(format!("{name}.png")));
                        let _ = std::fs::copy(
                            dir.join("status.json"),
                            dir.join(format!("{name}.status.json")),
                        );
                    }
                }
            }
        }
        // The script's end ends the run.
        std::thread::sleep(Duration::from_millis(300));
        done.store(true, Ordering::SeqCst);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steps() {
        let steps =
            parse("# c\nwait 50\ntap 10 20\ntext hi there\nkey return\nsnapshot a\n").unwrap();
        assert_eq!(steps[0], Step::Wait(50));
        assert_eq!(steps[1], Step::Send(vec!["touch down 10.0 20.0\n".into()]));
        assert_eq!(steps[2], Step::Wait(80));
        assert_eq!(steps[3], Step::Send(vec!["touch up 10.0 20.0\n".into()]));
        assert_eq!(steps[4], Step::Send(vec!["text hi%20there\n".into()]));
        assert_eq!(steps[5], Step::Send(vec!["key return\n".into()]));
        assert_eq!(steps[6], Step::Snapshot("a".into()));
    }

    #[test]
    fn a_drag_has_down_moves_up() {
        let steps = parse("drag 100 400 100 200").unwrap();
        let Step::Send(lines) = &steps[0] else {
            panic!()
        };
        assert_eq!(lines.len(), 10);
        assert_eq!(lines[9], "touch up 100.0 200.0\n");
    }

    #[test]
    fn bad_lines_are_errors() {
        assert!(parse("tap 1").is_err());
        assert!(parse("fly away").is_err());
        assert!(parse("wait soon").is_err());
    }
}
