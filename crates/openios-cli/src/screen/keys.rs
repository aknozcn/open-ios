//! Keyboard to phone: physical keys become HID keyboard usages (US layout),
//! Ctrl+A/C/V/X/Z become Cmd+key, and F1 to F4 are the phone's buttons.

use std::collections::BTreeSet;

use openios_deploy::screen::{Button, Input};
use winit::keyboard::KeyCode;

/// HID usage of the left Command key.
const CMD: u8 = 0xE3;

/// The phone button a function key stands for.
pub fn button_for(code: KeyCode) -> Option<Button> {
    match code {
        KeyCode::F1 => Some(Button::Home),
        KeyCode::F2 => Some(Button::Lock),
        KeyCode::F3 => Some(Button::VolumeUp),
        KeyCode::F4 => Some(Button::VolumeDown),
        _ => None,
    }
}

/// HID keyboard-page usage of a physical key (US layout).
pub fn usage(code: KeyCode) -> Option<u8> {
    use KeyCode::*;
    let letters = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO,
        KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY, KeyZ,
    ];
    if let Some(i) = letters.iter().position(|&k| k == code) {
        return Some(0x04 + i as u8);
    }
    let digits = [
        Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0,
    ];
    if let Some(i) = digits.iter().position(|&k| k == code) {
        return Some(0x1E + i as u8);
    }
    let function = [F5, F6, F7, F8, F9, F10, F11, F12];
    if let Some(i) = function.iter().position(|&k| k == code) {
        return Some(0x3E + i as u8);
    }
    Some(match code {
        Enter | NumpadEnter => 0x28,
        Escape => 0x29,
        Backspace => 0x2A,
        Tab => 0x2B,
        Space => 0x2C,
        Minus => 0x2D,
        Equal => 0x2E,
        BracketLeft => 0x2F,
        BracketRight => 0x30,
        Backslash => 0x31,
        Semicolon => 0x33,
        Quote => 0x34,
        Backquote => 0x35,
        Comma => 0x36,
        Period => 0x37,
        Slash => 0x38,
        CapsLock => 0x39,
        Delete => 0x4C,
        ArrowRight => 0x4F,
        ArrowLeft => 0x50,
        ArrowDown => 0x51,
        ArrowUp => 0x52,
        ControlLeft | ControlRight => return None,
        ShiftLeft => 0xE1,
        AltLeft => 0xE2,
        ShiftRight => 0xE5,
        AltRight => 0xE6,
        SuperLeft => CMD,
        SuperRight => 0xE7,
        _ => return None,
    })
}

/// Keys that Ctrl turns into Cmd shortcuts: A, C, V, X, Z.
fn is_shortcut(usage: u8) -> bool {
    matches!(usage, 0x04 | 0x06 | 0x19 | 0x1B | 0x1D)
}

/// Tracks which keys are down and reports the full pressed set to send.
#[derive(Debug, Default)]
pub struct Keyboard {
    down: BTreeSet<u8>,
    ctrl: bool,
    sent: Vec<u8>,
}

impl Keyboard {
    /// A physical key changed. Returns what to send to the phone, if
    /// anything: a button (function keys, on press) or the pressed set.
    pub fn event(&mut self, code: KeyCode, pressed: bool) -> Option<Input> {
        if matches!(code, KeyCode::ControlLeft | KeyCode::ControlRight) {
            self.ctrl = pressed;
            return self.changed();
        }
        if let Some(button) = button_for(code) {
            return pressed.then_some(Input::Button(button));
        }
        let usage = usage(code)?;
        if pressed {
            self.down.insert(usage);
        } else {
            self.down.remove(&usage);
        }
        self.changed()
    }

    /// Releases everything (the window lost focus).
    pub fn release_all(&mut self) -> Option<Input> {
        self.down.clear();
        self.ctrl = false;
        self.changed()
    }

    fn pressed_set(&self) -> Vec<u8> {
        let mut set = BTreeSet::new();
        for &u in &self.down {
            if self.ctrl && is_shortcut(u) {
                set.insert(CMD);
            }
            set.insert(u);
        }
        set.into_iter().collect()
    }

    fn changed(&mut self) -> Option<Input> {
        let now = self.pressed_set();
        if now == self.sent {
            return None;
        }
        self.sent = now.clone();
        Some(Input::Keys(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_named_keys_have_usages() {
        assert_eq!(usage(KeyCode::KeyA), Some(0x04));
        assert_eq!(usage(KeyCode::KeyZ), Some(0x1D));
        assert_eq!(usage(KeyCode::Digit1), Some(0x1E));
        assert_eq!(usage(KeyCode::Digit0), Some(0x27));
        assert_eq!(usage(KeyCode::Enter), Some(0x28));
        assert_eq!(usage(KeyCode::Backspace), Some(0x2A));
        assert_eq!(usage(KeyCode::Space), Some(0x2C));
        assert_eq!(usage(KeyCode::F5), Some(0x3E));
        assert_eq!(usage(KeyCode::ArrowUp), Some(0x52));
        assert_eq!(usage(KeyCode::ShiftLeft), Some(0xE1));
        assert_eq!(usage(KeyCode::F1), None);
    }

    #[test]
    fn function_keys_are_phone_buttons() {
        let mut k = Keyboard::default();
        assert_eq!(
            k.event(KeyCode::F1, true),
            Some(Input::Button(Button::Home))
        );
        assert_eq!(k.event(KeyCode::F1, false), None);
        assert_eq!(
            k.event(KeyCode::F2, true),
            Some(Input::Button(Button::Lock))
        );
        assert_eq!(
            k.event(KeyCode::F3, true),
            Some(Input::Button(Button::VolumeUp))
        );
        assert_eq!(
            k.event(KeyCode::F4, true),
            Some(Input::Button(Button::VolumeDown))
        );
    }

    #[test]
    fn the_full_pressed_set_is_sent_each_time() {
        let mut k = Keyboard::default();
        assert_eq!(
            k.event(KeyCode::ShiftLeft, true),
            Some(Input::Keys(vec![0xE1]))
        );
        assert_eq!(
            k.event(KeyCode::KeyB, true),
            Some(Input::Keys(vec![0x05, 0xE1]))
        );
        assert_eq!(k.event(KeyCode::KeyB, false), Some(Input::Keys(vec![0xE1])));
        assert_eq!(
            k.event(KeyCode::ShiftLeft, false),
            Some(Input::Keys(vec![]))
        );
        // Releasing nothing changes nothing.
        assert_eq!(k.event(KeyCode::ShiftLeft, false), None);
    }

    #[test]
    fn ctrl_shortcuts_become_cmd() {
        let mut k = Keyboard::default();
        assert_eq!(k.event(KeyCode::ControlLeft, true), None);
        assert_eq!(
            k.event(KeyCode::KeyC, true),
            Some(Input::Keys(vec![0x06, CMD]))
        );
        assert_eq!(k.event(KeyCode::KeyC, false), Some(Input::Keys(vec![])));
        // Other keys under Ctrl are sent as they are.
        assert_eq!(k.event(KeyCode::KeyB, true), Some(Input::Keys(vec![0x05])));
        assert_eq!(k.release_all(), Some(Input::Keys(vec![])));
        assert_eq!(k.release_all(), None);
    }
}
