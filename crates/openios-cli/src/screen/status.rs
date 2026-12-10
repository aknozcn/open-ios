//! `status.json` of a headless run, and the numbers behind it.

use serde::Serialize;

/// Counters of a running mirror.
#[derive(Debug, Default, Clone)]
pub struct Counters {
    pub frames: u64,
    pub keyframes: u64,
    pub decode_errors: u64,
    /// Time of the first and the latest picture, in milliseconds.
    first_ms: Option<u64>,
    last_ms: u64,
}

impl Counters {
    /// A picture came out of the decoder at `now_ms`.
    pub fn picture(&mut self, now_ms: u64) {
        self.frames += 1;
        self.first_ms.get_or_insert(now_ms);
        self.last_ms = now_ms;
    }

    /// Pictures per second between the first and the latest picture.
    pub fn fps(&self) -> f64 {
        let Some(first) = self.first_ms else {
            return 0.0;
        };
        let span = self.last_ms.saturating_sub(first);
        if self.frames < 2 || span == 0 {
            return 0.0;
        }
        (self.frames - 1) as f64 * 1000.0 / span as f64
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Status {
    pub fps: f64,
    pub frames: u64,
    pub keyframes: u64,
    pub decode_errors: u64,
    pub decoder: String,
    pub width: u32,
    pub height: u32,
    pub ios: String,
    /// How the phone was reached: "usb" or "wifi".
    pub transport: String,
    pub seconds: f64,
}

impl Status {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_is_measured_between_the_first_and_last_picture() {
        let mut c = Counters::default();
        assert_eq!(c.fps(), 0.0);
        c.picture(1000);
        assert_eq!(c.fps(), 0.0);
        for i in 1..=30 {
            c.picture(1000 + i * 33);
        }
        let fps = c.fps();
        assert!((fps - 30.0).abs() < 1.0, "{fps}");
    }

    #[test]
    fn status_is_json() {
        let s = Status {
            fps: 29.5,
            frames: 10,
            keyframes: 1,
            decode_errors: 0,
            decoder: "x".into(),
            width: 1206,
            height: 2622,
            ios: "27.2.1".into(),
            transport: "wifi".into(),
            seconds: 5.0,
        };
        let v: serde_json::Value = serde_json::from_str(&s.to_json()).unwrap();
        assert_eq!(v["frames"], 10);
        assert_eq!(v["width"], 1206);
        assert_eq!(v["transport"], "wifi");
    }
}
