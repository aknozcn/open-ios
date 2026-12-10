//! A tiny input script for tests (hidden `--script`), one step per line.
//! Positions are fractions of the screen (0 to 1), left to right and top to
//! bottom:
//!   wait MS | tap X Y | drag X1 Y1 X2 Y2 | key NAME | button home|lock|up|down
//!   snapshot NAME
//! Lines starting with `#` are comments.

use openios_deploy::screen::{Button, Input, TouchPhase};

#[derive(Debug, PartialEq)]
pub enum Step {
    Wait(u64),
    Send(Vec<Input>),
    Snapshot(String),
}

fn point(x: f32, y: f32) -> (u16, u16) {
    let axis = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    (axis(x), axis(y))
}

fn touch(phase: TouchPhase, x: f32, y: f32) -> Input {
    let (x, y) = point(x, y);
    Input::Touch { phase, x, y }
}

pub fn parse(text: &str) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = |what: &str| format!("script line {}: {what}", n + 1);
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let numbers = |count: usize| -> Result<Vec<f32>, String> {
            let v: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect();
            (v.len() == count)
                .then_some(v)
                .ok_or_else(|| bad(&format!("expected {count} numbers")))
        };
        match word {
            "wait" => steps.push(Step::Wait(
                rest.trim()
                    .parse()
                    .map_err(|_| bad("wait needs milliseconds"))?,
            )),
            "tap" => {
                let v = numbers(2)?;
                steps.push(Step::Send(vec![touch(TouchPhase::Down, v[0], v[1])]));
                steps.push(Step::Wait(80));
                steps.push(Step::Send(vec![touch(TouchPhase::Up, v[0], v[1])]));
            }
            "drag" => {
                let v = numbers(4)?;
                steps.push(Step::Send(vec![touch(TouchPhase::Down, v[0], v[1])]));
                for i in 1..=8 {
                    let k = i as f32 / 8.0;
                    steps.push(Step::Wait(16));
                    steps.push(Step::Send(vec![touch(
                        TouchPhase::Move,
                        v[0] + (v[2] - v[0]) * k,
                        v[1] + (v[3] - v[1]) * k,
                    )]));
                }
                steps.push(Step::Send(vec![touch(TouchPhase::Up, v[2], v[3])]));
            }
            "key" => {
                let usage = match rest.trim() {
                    "return" => 0x28,
                    "backspace" => 0x2A,
                    "escape" => 0x29,
                    "tab" => 0x2B,
                    "space" => 0x2C,
                    other => return Err(bad(&format!("unknown key '{other}'"))),
                };
                steps.push(Step::Send(vec![Input::Keys(vec![usage])]));
                steps.push(Step::Wait(40));
                steps.push(Step::Send(vec![Input::Keys(vec![])]));
            }
            "button" => {
                let button = match rest.trim() {
                    "home" => Button::Home,
                    "lock" => Button::Lock,
                    "up" => Button::VolumeUp,
                    "down" => Button::VolumeDown,
                    other => return Err(bad(&format!("unknown button '{other}'"))),
                };
                steps.push(Step::Send(vec![Input::Button(button)]));
            }
            "snapshot" if !rest.trim().is_empty() => {
                steps.push(Step::Snapshot(rest.trim().to_owned()));
            }
            other => return Err(bad(&format!("unknown step '{other}'"))),
        }
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_is_down_wait_up() {
        let steps = parse("# comment\ntap 0.5 1\n").unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!(
            steps[0],
            Step::Send(vec![Input::Touch {
                phase: TouchPhase::Down,
                x: 32768,
                y: 65535
            }])
        );
        assert_eq!(steps[1], Step::Wait(80));
    }

    #[test]
    fn drag_buttons_keys_and_snapshots_parse() {
        let steps =
            parse("drag 0.5 0.8 0.5 0.2\nbutton home\nkey return\nsnapshot a\nwait 5").unwrap();
        assert_eq!(steps.len(), 1 + 8 * 2 + 1 + 1 + 3 + 1 + 1);
        assert!(steps.contains(&Step::Snapshot("a".into())));
        assert!(steps.contains(&Step::Send(vec![Input::Button(Button::Home)])));
    }

    #[test]
    fn bad_lines_say_which() {
        assert!(parse("tap 1\n").unwrap_err().contains("line 1"));
        assert!(parse("wait x").is_err());
        assert!(parse("button power").is_err());
        assert!(parse("fly").unwrap_err().contains("unknown step"));
    }
}
