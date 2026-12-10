//! The mirror protocol, PC side. Phone to PC: 1 byte kind, u32 big-endian
//! length, payload. PC to phone: newline-terminated UTF-8 lines.

/// Version both sides must speak (`hello <token> <version>`).
pub const VERSION: u32 = 1;
/// A frame message (u16 width pt, u16 height pt, u8 scale, PNG).
pub const KIND_FRAME: u8 = b'F';
pub const KIND_STATUS: u8 = b'S';
pub const KIND_ERROR: u8 = b'E';
/// Answer to a `debug` command: plain text.
pub const KIND_DEBUG: u8 = b'D';
/// More than any frame of a phone screen.
const MAX_PAYLOAD: usize = 32 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: u8,
    pub payload: Vec<u8>,
}

/// Incremental parser: feed any chunking of the byte stream.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}

impl Parser {
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Message>, String> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while self.buf.len() >= 5 {
            let len =
                u32::from_be_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]) as usize;
            if len > MAX_PAYLOAD {
                return Err(format!("a message of {len} bytes is too large"));
            }
            if self.buf.len() < 5 + len {
                break;
            }
            let payload = self.buf[5..5 + len].to_vec();
            out.push(Message {
                kind: self.buf[0],
                payload,
            });
            self.buf.drain(..5 + len);
        }
        Ok(out)
    }
}

/// The parts of a frame message.
#[derive(Debug, PartialEq, Eq)]
pub struct FrameHeader {
    pub width_pt: u16,
    pub height_pt: u16,
    pub scale: u8,
}

/// Splits a frame payload into its header and the PNG bytes.
pub fn parse_frame(payload: &[u8]) -> Option<(FrameHeader, &[u8])> {
    let head = payload.get(..5)?;
    let header = FrameHeader {
        width_pt: u16::from_be_bytes([head[0], head[1]]),
        height_pt: u16::from_be_bytes([head[2], head[3]]),
        scale: head[4],
    };
    (header.width_pt > 0 && header.height_pt > 0 && header.scale > 0)
        .then(|| (header, &payload[5..]))
}

/// What the phone says about itself once per second.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Status {
    pub app_state: String,
    pub app: String,
    pub fps: u32,
    pub render_ms: f64,
    pub width: u32,
    pub height: u32,
}

pub fn parse_status(json: &str) -> Option<(Status, serde_json::Value)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let text = |k: &str| value[k].as_str().unwrap_or_default().to_string();
    let status = Status {
        app_state: text("appState"),
        app: text("app"),
        fps: value["fps"].as_u64().unwrap_or(0) as u32,
        render_ms: value["renderMs"].as_f64().unwrap_or(0.0),
        width: value["width"].as_u64().unwrap_or(0) as u32,
        height: value["height"].as_u64().unwrap_or(0) as u32,
    };
    Some((status, value))
}

/// Percent-encodes everything but unreserved ASCII, so a text is one word.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn hello(token: &str) -> String {
    format!("hello {token} {VERSION}\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

pub fn touch(phase: Phase, x: f32, y: f32) -> String {
    let word = match phase {
        Phase::Down => "down",
        Phase::Move => "move",
        Phase::Up => "up",
    };
    format!("touch {word} {x:.1} {y:.1}\n")
}

pub fn text(text: &str) -> String {
    format!("text {}\n", percent_encode(text))
}

/// A wheel turn as a short drag centered on the pointer: down, a few moves,
/// up. `dx`, `dy` are how far the finger moves, in points.
pub fn wheel_drag(x: f32, y: f32, dx: f32, dy: f32) -> Vec<String> {
    const STEPS: u32 = 5;
    let (x0, y0) = ((x - dx / 2.0).max(1.0), (y - dy / 2.0).max(1.0));
    let mut out = vec![touch(Phase::Down, x0, y0)];
    for i in 1..=STEPS {
        let k = i as f32 / STEPS as f32;
        out.push(touch(
            Phase::Move,
            (x0 + dx * k).max(1.0),
            (y0 + dy * k).max(1.0),
        ));
    }
    out.push(touch(Phase::Up, (x0 + dx).max(1.0), (y0 + dy).max(1.0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn parses_any_chunking() {
        let mut stream = message(b'S', b"{}");
        stream.extend(message(b'F', &[1, 2, 3]));
        let mut parser = Parser::default();
        let mut got = Vec::new();
        for byte in &stream {
            got.extend(parser.feed(&[*byte]).unwrap());
        }
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0],
            Message {
                kind: b'S',
                payload: b"{}".to_vec()
            }
        );
        assert_eq!(got[1].payload, [1, 2, 3]);
        let mut all = Parser::default();
        assert_eq!(all.feed(&stream).unwrap().len(), 2);
    }

    #[test]
    fn refuses_absurd_lengths() {
        let mut parser = Parser::default();
        assert!(parser.feed(&[b'F', 0xff, 0xff, 0xff, 0xff]).is_err());
    }

    #[test]
    fn frame_header_is_big_endian() {
        let payload = [0x01, 0x86, 0x03, 0x4c, 2, 0x89, b'P', b'N', b'G'];
        let (header, png) = parse_frame(&payload).unwrap();
        assert_eq!(
            header,
            FrameHeader {
                width_pt: 390,
                height_pt: 844,
                scale: 2
            }
        );
        assert_eq!(png, [0x89, b'P', b'N', b'G']);
        assert!(parse_frame(&[0, 0, 0, 0, 0, 1]).is_none());
        assert!(parse_frame(&[1, 2]).is_none());
    }

    #[test]
    fn status_is_read_leniently() {
        let json = r#"{"appState":"background","app":"Demo","fps":9,"renderMs":27.5,"width":390,"height":844,"extra":1}"#;
        let (status, _) = parse_status(json).unwrap();
        assert_eq!(status.app_state, "background");
        assert_eq!((status.fps, status.width), (9, 390));
        assert!(parse_status("nope").is_none());
    }

    #[test]
    fn commands_are_lines() {
        assert_eq!(hello("abc"), "hello abc 1\n");
        assert_eq!(touch(Phase::Down, 10.04, 20.0), "touch down 10.0 20.0\n");
        assert_eq!(text("a b\n\u{e9}"), "text a%20b%0A%C3%A9\n");
    }

    #[test]
    fn a_wheel_turn_is_a_drag() {
        let lines = wheel_drag(100.0, 300.0, 0.0, -60.0);
        assert_eq!(lines.first().unwrap(), "touch down 100.0 330.0\n");
        assert_eq!(lines.last().unwrap(), "touch up 100.0 270.0\n");
        assert_eq!(lines.len(), 7);
    }
}
