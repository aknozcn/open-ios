//! The pipe between the `openios live` window process and the app process
//! (plan §2.4): one place that defines the messages, their byte layout and
//! their limits. Everything here is pure (no sockets); `link` moves the bytes.
//!
//! Framing: every message is `u32` payload length (little endian), then the
//! payload. The payload starts with one tag byte; the fields follow, all little
//! endian: `u16`/`u32`/`u64`, `f32`, and strings and byte blobs as `u32` length
//! plus bytes (strings are UTF-8). The first message of a connection is the
//! app's [`AppMsg::Hello`], which carries the magic `OIPE`, the protocol
//! [`VERSION`] and the one-time token the window process put in the app's
//! environment.
//!
//! Decoding never panics and never allocates more than the length it checked
//! against [`MAX_PAYLOAD`] (and the per-field limits below); bad bytes become a
//! [`PipeError`]. A peer that sends one is dropped, not trusted.

use std::io::Read;

/// First four bytes of a hello.
pub const MAGIC: [u8; 4] = *b"OIPE";
/// Version of the messages below. A different number is refused.
pub const VERSION: u16 = 1;
/// Largest payload of one message (a display list of a busy screen is far
/// smaller).
pub const MAX_PAYLOAD: usize = 32 << 20;
/// Longest string or reply text.
pub const MAX_STRING: usize = 16 << 20;
/// Longest token in a hello.
pub const MAX_TOKEN: usize = 128;
/// Most lines in one [`AppMsg::Notes`].
pub const MAX_LINES: usize = 1024;
/// Longest text one [`HostMsg::Text`] carries.
pub const MAX_TYPED: usize = 64 << 10;

/// Pointer message kinds (the same numbers as `EVENT_DOWN`, `EVENT_UP`,
/// `EVENT_MOVE` of the C ABI).
pub const POINTER_DOWN: u8 = 1;
pub const POINTER_UP: u8 = 2;
pub const POINTER_MOVE: u8 = 3;

/// Why bytes were not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipeError {
    /// The connection ended between two messages.
    Closed,
    /// The bytes ended inside a message.
    Truncated,
    /// A length field is over its limit.
    TooLarge(usize),
    UnknownTag(u8),
    BadUtf8,
    /// A field has a value the protocol does not allow.
    BadValue(&'static str),
    /// Bytes are left over after the last field.
    Trailing,
    BadMagic,
    /// The peer speaks another version.
    Version(u16),
    Io(String),
}

impl std::fmt::Display for PipeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => write!(f, "the connection was closed"),
            Self::Truncated => write!(f, "a message ended too early"),
            Self::TooLarge(n) => write!(f, "a length of {n} bytes is over the limit"),
            Self::UnknownTag(t) => write!(f, "unknown message tag {t}"),
            Self::BadUtf8 => write!(f, "a string is not UTF-8"),
            Self::BadValue(what) => write!(f, "bad value: {what}"),
            Self::Trailing => write!(f, "bytes left after a message"),
            Self::BadMagic => write!(f, "not an OpenIOS pipe (bad magic)"),
            Self::Version(v) => write!(f, "pipe version {v} is not supported (this is {VERSION})"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PipeError {}

/// Whether a [`AppMsg::State`] reports a restore (at launch) or a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatePhase {
    Restore,
    Save,
}

/// What the window process can ask the app to compute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// The layout JSON of the last frame (as `openios preview --dump-layout`).
    Dump,
}

/// Messages from the app process to the window process.
#[derive(Debug, Clone, PartialEq)]
pub enum AppMsg {
    Hello {
        version: u16,
        token: String,
        pid: u32,
    },
    /// One display list (`OIDL` bytes, validated by whoever rasterizes it).
    Frame { seq: u64, list: Vec<u8> },
    /// Runtime and layout notes (approximations, unsupported APIs).
    Notes { lines: Vec<String> },
    /// How many state values were kept or lost; `skipped` were not storable.
    State {
        phase: StatePhase,
        kept: u32,
        lost: u32,
        skipped: u32,
    },
    /// The answer to a [`HostMsg::Request`].
    Reply { id: u32, ok: bool, text: String },
    /// The app has handled this many input messages (all of them, in order).
    Handled { count: u32 },
    /// The app is leaving.
    Bye,
}

/// Messages from the window process to the app process.
#[derive(Debug, Clone, PartialEq)]
pub enum HostMsg {
    /// A pointer event in device points.
    Pointer {
        kind: u8,
        x: f32,
        y: f32,
    },
    /// Keyboard text for the focused field.
    Text(String),
    Request {
        id: u32,
        what: Request,
    },
    /// Write the state snapshot and report it; the app keeps running until
    /// the window process sends [`HostMsg::Close`].
    SaveState,
    /// The window was closed: exit.
    Close,
}

// Tags: app to host are 1.., host to app are 101...
const T_HELLO: u8 = 1;
const T_FRAME: u8 = 2;
const T_NOTES: u8 = 3;
const T_STATE: u8 = 4;
const T_REPLY: u8 = 5;
const T_HANDLED: u8 = 6;
const T_BYE: u8 = 7;
const T_POINTER: u8 = 101;
const T_TEXT: u8 = 102;
const T_REQUEST: u8 = 103;
const T_SAVE_STATE: u8 = 104;
const T_CLOSE: u8 = 105;

struct Out(Vec<u8>);

impl Out {
    fn new(tag: u8) -> Self {
        // The length prefix is patched in `finish`.
        Self(vec![0, 0, 0, 0, tag])
    }

    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v);
    }

    fn finish(mut self) -> Result<Vec<u8>, PipeError> {
        let payload = self.0.len() - 4;
        if payload > MAX_PAYLOAD {
            return Err(PipeError::TooLarge(payload));
        }
        self.0[..4].copy_from_slice(&(payload as u32).to_le_bytes());
        Ok(self.0)
    }
}

struct In<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], PipeError> {
        let end = self.at.checked_add(n).ok_or(PipeError::Truncated)?;
        let slice = self.data.get(self.at..end).ok_or(PipeError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, PipeError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PipeError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, PipeError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, PipeError> {
        let b = self.take(8)?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(b);
        Ok(u64::from_le_bytes(raw))
    }

    /// A finite float: a NaN or infinite coordinate is a protocol error.
    fn finite(&mut self) -> Result<f32, PipeError> {
        let b = self.take(4)?;
        let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        if v.is_finite() {
            Ok(v)
        } else {
            Err(PipeError::BadValue("a number is not finite"))
        }
    }

    fn blob(&mut self, limit: usize) -> Result<&'a [u8], PipeError> {
        let n = self.u32()? as usize;
        if n > limit {
            return Err(PipeError::TooLarge(n));
        }
        self.take(n)
    }

    fn string(&mut self, limit: usize) -> Result<String, PipeError> {
        let raw = self.blob(limit)?;
        std::str::from_utf8(raw)
            .map(str::to_string)
            .map_err(|_| PipeError::BadUtf8)
    }

    fn done(&self) -> Result<(), PipeError> {
        if self.at == self.data.len() {
            Ok(())
        } else {
            Err(PipeError::Trailing)
        }
    }
}

impl AppMsg {
    /// The message as bytes, length prefix included.
    pub fn encode(&self) -> Result<Vec<u8>, PipeError> {
        match self {
            Self::Hello {
                version,
                token,
                pid,
            } => {
                if token.len() > MAX_TOKEN {
                    return Err(PipeError::TooLarge(token.len()));
                }
                let mut o = Out::new(T_HELLO);
                o.0.extend_from_slice(&MAGIC);
                o.u16(*version);
                o.u32(*pid);
                o.bytes(token.as_bytes());
                o.finish()
            }
            Self::Frame { seq, list } => {
                let mut o = Out::new(T_FRAME);
                o.u64(*seq);
                o.bytes(list);
                o.finish()
            }
            Self::Notes { lines } => {
                if lines.len() > MAX_LINES {
                    return Err(PipeError::TooLarge(lines.len()));
                }
                let mut o = Out::new(T_NOTES);
                o.u32(lines.len() as u32);
                for line in lines {
                    o.bytes(line.as_bytes());
                }
                o.finish()
            }
            Self::State {
                phase,
                kept,
                lost,
                skipped,
            } => {
                let mut o = Out::new(T_STATE);
                o.u8(match phase {
                    StatePhase::Restore => 0,
                    StatePhase::Save => 1,
                });
                o.u32(*kept);
                o.u32(*lost);
                o.u32(*skipped);
                o.finish()
            }
            Self::Reply { id, ok, text } => {
                let mut o = Out::new(T_REPLY);
                o.u32(*id);
                o.u8(u8::from(*ok));
                o.bytes(text.as_bytes());
                o.finish()
            }
            Self::Handled { count } => {
                let mut o = Out::new(T_HANDLED);
                o.u32(*count);
                o.finish()
            }
            Self::Bye => Out::new(T_BYE).finish(),
        }
    }

    /// Reads one payload (without its length prefix).
    pub fn decode(payload: &[u8]) -> Result<Self, PipeError> {
        let mut r = In {
            data: payload,
            at: 0,
        };
        let msg = match r.u8()? {
            T_HELLO => {
                if r.take(4)? != MAGIC {
                    return Err(PipeError::BadMagic);
                }
                let version = r.u16()?;
                let pid = r.u32()?;
                let token = r.string(MAX_TOKEN)?;
                Self::Hello {
                    version,
                    token,
                    pid,
                }
            }
            T_FRAME => {
                let seq = r.u64()?;
                let list = r.blob(MAX_PAYLOAD)?.to_vec();
                Self::Frame { seq, list }
            }
            T_NOTES => {
                let n = r.u32()? as usize;
                if n > MAX_LINES {
                    return Err(PipeError::TooLarge(n));
                }
                let mut lines = Vec::with_capacity(n.min(64));
                for _ in 0..n {
                    lines.push(r.string(MAX_STRING)?);
                }
                Self::Notes { lines }
            }
            T_STATE => {
                let phase = match r.u8()? {
                    0 => StatePhase::Restore,
                    1 => StatePhase::Save,
                    _ => return Err(PipeError::BadValue("state phase")),
                };
                Self::State {
                    phase,
                    kept: r.u32()?,
                    lost: r.u32()?,
                    skipped: r.u32()?,
                }
            }
            T_REPLY => {
                let id = r.u32()?;
                let ok = match r.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err(PipeError::BadValue("reply flag")),
                };
                Self::Reply {
                    id,
                    ok,
                    text: r.string(MAX_STRING)?,
                }
            }
            T_HANDLED => Self::Handled { count: r.u32()? },
            T_BYE => Self::Bye,
            tag => return Err(PipeError::UnknownTag(tag)),
        };
        r.done()?;
        Ok(msg)
    }
}

impl HostMsg {
    /// The message as bytes, length prefix included.
    pub fn encode(&self) -> Result<Vec<u8>, PipeError> {
        match self {
            Self::Pointer { kind, x, y } => {
                let mut o = Out::new(T_POINTER);
                o.u8(*kind);
                o.f32(*x);
                o.f32(*y);
                o.finish()
            }
            Self::Text(text) => {
                if text.len() > MAX_TYPED {
                    return Err(PipeError::TooLarge(text.len()));
                }
                let mut o = Out::new(T_TEXT);
                o.bytes(text.as_bytes());
                o.finish()
            }
            Self::Request { id, what } => {
                let mut o = Out::new(T_REQUEST);
                o.u32(*id);
                o.u8(match what {
                    Request::Dump => 0,
                });
                o.finish()
            }
            Self::SaveState => Out::new(T_SAVE_STATE).finish(),
            Self::Close => Out::new(T_CLOSE).finish(),
        }
    }

    /// Reads one payload (without its length prefix).
    pub fn decode(payload: &[u8]) -> Result<Self, PipeError> {
        let mut r = In {
            data: payload,
            at: 0,
        };
        let msg = match r.u8()? {
            T_POINTER => {
                let kind = r.u8()?;
                if !(POINTER_DOWN..=POINTER_MOVE).contains(&kind) {
                    return Err(PipeError::BadValue("pointer kind"));
                }
                Self::Pointer {
                    kind,
                    x: r.finite()?,
                    y: r.finite()?,
                }
            }
            T_TEXT => Self::Text(r.string(MAX_TYPED)?),
            T_REQUEST => {
                let id = r.u32()?;
                let what = match r.u8()? {
                    0 => Request::Dump,
                    _ => return Err(PipeError::BadValue("request kind")),
                };
                Self::Request { id, what }
            }
            T_SAVE_STATE => Self::SaveState,
            T_CLOSE => Self::Close,
            tag => return Err(PipeError::UnknownTag(tag)),
        };
        r.done()?;
        Ok(msg)
    }
}

/// Reads one framed payload. A clean end of stream before the first byte is
/// [`PipeError::Closed`]; a length over [`MAX_PAYLOAD`] is refused before any
/// buffer is allocated for it.
pub fn read_payload(reader: &mut impl Read) -> Result<Vec<u8>, PipeError> {
    let mut head = [0u8; 4];
    let mut got = 0;
    while got < head.len() {
        match reader.read(&mut head[got..]) {
            Ok(0) if got == 0 => return Err(PipeError::Closed),
            Ok(0) => return Err(PipeError::Truncated),
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(PipeError::Io(e.to_string())),
        }
    }
    let len = u32::from_le_bytes(head) as usize;
    if len == 0 {
        return Err(PipeError::BadValue("empty message"));
    }
    if len > MAX_PAYLOAD {
        return Err(PipeError::TooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            PipeError::Truncated
        } else {
            PipeError::Io(e.to_string())
        }
    })?;
    Ok(payload)
}

/// Checks a hello against the token the window process expects.
pub fn check_hello(msg: &AppMsg, token: &str) -> Result<u32, PipeError> {
    match msg {
        AppMsg::Hello {
            version,
            token: got,
            pid,
        } => {
            if *version != VERSION {
                return Err(PipeError::Version(*version));
            }
            // Constant-time is not needed: the token only keeps another local
            // program from posing as the app by accident.
            if got != token {
                return Err(PipeError::BadValue("wrong token"));
            }
            Ok(*pid)
        }
        _ => Err(PipeError::BadValue("the first message must be a hello")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(bytes: &[u8]) -> &[u8] {
        &bytes[4..]
    }

    fn app_samples() -> Vec<AppMsg> {
        vec![
            AppMsg::Hello {
                version: VERSION,
                token: "abc123".into(),
                pid: 4242,
            },
            AppMsg::Frame {
                seq: 7,
                list: b"OIDL....".to_vec(),
            },
            AppMsg::Notes {
                lines: vec!["layout|a".into(), "note: \u{e9}".into()],
            },
            AppMsg::State {
                phase: StatePhase::Restore,
                kept: 3,
                lost: 1,
                skipped: 2,
            },
            AppMsg::Reply {
                id: 9,
                ok: true,
                text: "{\"a\":1}".into(),
            },
            AppMsg::Handled { count: 5 },
            AppMsg::Bye,
        ]
    }

    fn host_samples() -> Vec<HostMsg> {
        vec![
            HostMsg::Pointer {
                kind: POINTER_DOWN,
                x: 10.5,
                y: -3.0,
            },
            HostMsg::Text("hello \u{1f600}".into()),
            HostMsg::Request {
                id: 3,
                what: Request::Dump,
            },
            HostMsg::SaveState,
            HostMsg::Close,
        ]
    }

    #[test]
    fn every_message_round_trips() {
        for msg in app_samples() {
            let bytes = msg.encode().unwrap();
            let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(len, bytes.len() - 4);
            assert_eq!(AppMsg::decode(payload(&bytes)).unwrap(), msg);
        }
        for msg in host_samples() {
            let bytes = msg.encode().unwrap();
            assert_eq!(HostMsg::decode(payload(&bytes)).unwrap(), msg);
        }
    }

    #[test]
    fn every_prefix_of_a_message_is_an_error_not_a_panic() {
        for msg in app_samples() {
            let bytes = msg.encode().unwrap();
            for cut in 0..bytes.len() - 4 {
                assert!(AppMsg::decode(&payload(&bytes)[..cut]).is_err(), "{msg:?}");
            }
        }
        for msg in host_samples() {
            let bytes = msg.encode().unwrap();
            for cut in 0..bytes.len() - 4 {
                assert!(HostMsg::decode(&payload(&bytes)[..cut]).is_err(), "{msg:?}");
            }
        }
    }

    #[test]
    fn garbage_never_panics() {
        // A small LCG: deterministic "random" payloads of every length up to 64.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u8
        };
        for round in 0..20_000 {
            let len = round % 65;
            let mut bytes: Vec<u8> = (0..len).map(|_| next()).collect();
            // Half of them start with a real tag so the field readers run.
            if round % 2 == 0 && !bytes.is_empty() {
                bytes[0] = [1, 2, 3, 4, 5, 6, 7, 101, 102, 103, 104, 105][round % 12];
            }
            let _ = AppMsg::decode(&bytes);
            let _ = HostMsg::decode(&bytes);
        }
    }

    #[test]
    fn bad_fields_are_refused() {
        // Unknown tag.
        assert_eq!(AppMsg::decode(&[99]), Err(PipeError::UnknownTag(99)));
        assert_eq!(HostMsg::decode(&[1]), Err(PipeError::UnknownTag(1)));
        // Empty payload.
        assert_eq!(AppMsg::decode(&[]), Err(PipeError::Truncated));
        // Trailing bytes.
        let mut bye = AppMsg::Bye.encode().unwrap();
        bye.push(0);
        assert_eq!(AppMsg::decode(payload(&bye)), Err(PipeError::Trailing));
        // A string longer than the bytes that follow.
        let mut text = HostMsg::Text("abc".into()).encode().unwrap();
        text[5..9].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(HostMsg::decode(payload(&text)), Err(PipeError::Truncated));
        // A string over its limit is refused by its length alone.
        text[5..9].copy_from_slice(&(MAX_TYPED as u32 + 1).to_le_bytes());
        assert_eq!(
            HostMsg::decode(payload(&text)),
            Err(PipeError::TooLarge(MAX_TYPED + 1))
        );
        // Not UTF-8.
        let mut text = HostMsg::Text("abc".into()).encode().unwrap();
        text[9] = 0xff;
        assert_eq!(HostMsg::decode(payload(&text)), Err(PipeError::BadUtf8));
        // A pointer with a NaN or an unknown kind.
        let nan = HostMsg::Pointer {
            kind: POINTER_UP,
            x: f32::NAN,
            y: 0.0,
        }
        .encode()
        .unwrap();
        assert!(matches!(
            HostMsg::decode(payload(&nan)),
            Err(PipeError::BadValue(_))
        ));
        let mut kind = HostMsg::Pointer {
            kind: POINTER_UP,
            x: 1.0,
            y: 1.0,
        }
        .encode()
        .unwrap();
        kind[5] = 0;
        assert!(matches!(
            HostMsg::decode(payload(&kind)),
            Err(PipeError::BadValue(_))
        ));
        // A note count over the limit does not allocate.
        let mut notes = AppMsg::Notes { lines: vec![] }.encode().unwrap();
        notes[5..9].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            AppMsg::decode(payload(&notes)),
            Err(PipeError::TooLarge(u32::MAX as usize))
        );
    }

    #[test]
    fn encoding_refuses_oversize_content() {
        assert!(AppMsg::Hello {
            version: VERSION,
            token: "x".repeat(MAX_TOKEN + 1),
            pid: 1
        }
        .encode()
        .is_err());
        assert!(HostMsg::Text("x".repeat(MAX_TYPED + 1)).encode().is_err());
        let many = AppMsg::Notes {
            lines: vec![String::new(); MAX_LINES + 1],
        };
        assert!(many.encode().is_err());
    }

    #[test]
    fn framing_checks_the_length_before_reading() {
        // A length over the limit is refused without reading further.
        let huge = (MAX_PAYLOAD as u32 + 1).to_le_bytes();
        assert_eq!(
            read_payload(&mut &huge[..]),
            Err(PipeError::TooLarge(MAX_PAYLOAD + 1))
        );
        // Zero length, clean end, cut header, cut payload.
        assert!(matches!(
            read_payload(&mut &[0u8, 0, 0, 0][..]),
            Err(PipeError::BadValue(_))
        ));
        assert_eq!(read_payload(&mut &[][..]), Err(PipeError::Closed));
        assert_eq!(read_payload(&mut &[1u8, 0][..]), Err(PipeError::Truncated));
        assert_eq!(
            read_payload(&mut &[5u8, 0, 0, 0, 1, 2][..]),
            Err(PipeError::Truncated)
        );
        // Two messages in a row are read one at a time.
        let mut stream = AppMsg::Bye.encode().unwrap();
        stream.extend(AppMsg::Handled { count: 2 }.encode().unwrap());
        let mut cursor = &stream[..];
        let first = read_payload(&mut cursor).unwrap();
        assert_eq!(AppMsg::decode(&first).unwrap(), AppMsg::Bye);
        let second = read_payload(&mut cursor).unwrap();
        assert_eq!(
            AppMsg::decode(&second).unwrap(),
            AppMsg::Handled { count: 2 }
        );
        assert_eq!(read_payload(&mut cursor), Err(PipeError::Closed));
    }

    #[test]
    fn hello_needs_the_right_version_token_and_magic() {
        let hello = |version, token: &str| AppMsg::Hello {
            version,
            token: token.into(),
            pid: 1,
        };
        assert_eq!(check_hello(&hello(VERSION, "t"), "t"), Ok(1));
        assert_eq!(
            check_hello(&hello(VERSION + 1, "t"), "t"),
            Err(PipeError::Version(VERSION + 1))
        );
        assert!(check_hello(&hello(VERSION, "u"), "t").is_err());
        assert!(check_hello(&AppMsg::Bye, "t").is_err());
        let mut bytes = hello(VERSION, "t").encode().unwrap();
        bytes[5] = b'X';
        assert_eq!(AppMsg::decode(payload(&bytes)), Err(PipeError::BadMagic));
    }
}
