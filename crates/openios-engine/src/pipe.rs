//! The pipe between the `openios live` window process and the app process
//! (plan §2.4): one place that defines the messages, their byte layout and
//! their limits. Everything here is pure (no sockets, no clock); the host
//! crate's `link` moves the bytes, and a headless host can loop the same
//! messages back in-process through [`AppMsg::encode`] and [`AppMsg::read`].
//!
//! Framing (protocol [`PROTO`] 4): every message is an 8-byte header and a
//! body. The header is `u32` body length, `u16` message type, `u16` reserved
//! (must be zero), all little endian. The body fields follow, little endian:
//! `u8`/`u16`/`u32`/`u64`, `f32`, and strings and byte blobs as `u32` length
//! plus bytes (strings are UTF-8).
//!
//! Message types: app to window are `0x0001..`, window to app are `0x0101..`.
//! A type that is reserved for a later phase (see [`reserved`]) is refused
//! with [`PipeError::Reserved`], not [`PipeError::UnknownType`], so a peer
//! that is newer than this code is told apart from garbage. There is no
//! partial compatibility: both sides start with a [`Hello`] that carries the
//! protocol number and the engine build, and any difference ends the
//! connection with a message for the user.
//!
//! Time: every timestamp (`time_us`) is microseconds on the window process's
//! clock. The app only echoes it; it never reads a wall clock for what is on
//! screen.
//!
//! Decoding never panics and never allocates more than the length it checked
//! against [`MAX_PAYLOAD`] (and the per-field limits below); bad bytes become a
//! [`PipeError`]. A peer that sends one is dropped, not trusted.

use std::io::Read;

/// First four bytes of a hello body.
pub const MAGIC: [u8; 4] = *b"OIPE";
/// Version of the messages below. A different number is refused.
///
/// 3: a frame's display list keeps its scroll regions (`PushScroll`) and the
/// `SCRL` section describes them, so the window process scrolls by itself; the
/// window reports settled offsets with [`HostMsg::ScrollChanged`].
///
/// 4: while the scene animates, a frame carries [`FLAG_WANTS_TICKS`] and the
/// window answers with [`HostMsg::Tick`], which makes the app paint the next
/// step of the animation (see `openios_engine::anim`).
pub const PROTO: u16 = 4;
/// Length of the header in front of every body.
pub const HEADER_LEN: usize = 8;
/// Largest body of one message (a display list of a busy screen is far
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
/// Most sections in one [`Frame`].
pub const MAX_SECTIONS: usize = 8;

/// A build number of this engine: a hash of the crate version. Two processes
/// that disagree were not built from the same sources.
pub const fn engine_build() -> u32 {
    let bytes = env!("CARGO_PKG_VERSION").as_bytes();
    let mut hash: u32 = 0x811c_9dc5;
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u32;
        hash = hash.wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
}

/// Message type numbers.
pub mod ty {
    // App to window.
    pub const HELLO_APP: u16 = 0x0001;
    pub const FRAME: u16 = 0x0002;
    pub const NOTES: u16 = 0x0003;
    pub const STATE: u16 = 0x0004;
    pub const REPLY: u16 = 0x0005;
    pub const HANDLED: u16 = 0x0006;
    pub const BYE: u16 = 0x0007;
    // Window to app.
    pub const HELLO_HOST: u16 = 0x0101;
    pub const POINTER: u16 = 0x0102;
    pub const TEXT: u16 = 0x0103;
    pub const REQUEST: u16 = 0x0104;
    pub const SAVE_STATE: u16 = 0x0105;
    pub const CLOSE: u16 = 0x0106;
    pub const SCROLL_CHANGED: u16 = 0x010a;
    pub const TICK: u16 = 0x0109;
}

/// Type numbers kept for later phases (scroll and animation, P9). They are
/// not messages yet: decoding one is an error.
pub mod reserved {
    /// App to window: scroll a region (`ScrollTo{region, x, y, animated}`).
    pub const SCROLL_TO: u16 = 0x0008;
    /// App to window: structured diagnostics.
    pub const DIAGNOSTICS: u16 = 0x0009;
    /// Window to app: a wheel step no scroll region took.
    pub const WHEEL: u16 = 0x0107;
    /// Window to app: a key.
    pub const KEY: u16 = 0x0108;

    pub fn is_reserved(ty: u16) -> bool {
        matches!(ty, SCROLL_TO | DIAGNOSTICS | WHEEL | KEY)
    }
}

/// Section tags of a [`Frame`].
pub const TAG_DLST: [u8; 4] = *b"DLST";
/// The scroll regions of the display list (see `compose::wire`).
pub const TAG_SCRL: [u8; 4] = *b"SCRL";
/// Reserved: layer animation descriptors.
pub const TAG_ANIM: [u8; 4] = *b"ANIM";
/// Reserved: rectangles where the app captures a drag.
pub const TAG_HITS: [u8; 4] = *b"HITS";

/// The app wants a [`HostMsg::Tick`] after this frame: something animates.
pub const FLAG_WANTS_TICKS: u32 = 1;
/// The frame replaces the old one without animating (the first frame after a
/// restore).
pub const FLAG_NO_ANIMATION: u32 = 2;
const KNOWN_FLAGS: u32 = FLAG_WANTS_TICKS | FLAG_NO_ANIMATION;

/// Why bytes were not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipeError {
    /// The connection ended between two messages.
    Closed,
    /// The bytes ended inside a message.
    Truncated,
    /// A length field is over its limit.
    TooLarge(usize),
    UnknownType(u16),
    /// A type that belongs to a later phase.
    Reserved(u16),
    BadUtf8,
    /// A field has a value the protocol does not allow.
    BadValue(&'static str),
    /// Bytes are left over after the last field.
    Trailing,
    BadMagic,
    /// The peer speaks another protocol number.
    Version(u16),
    /// The peer was built from other engine sources.
    Build(u32),
    Io(String),
}

impl std::fmt::Display for PipeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => write!(f, "the connection was closed"),
            Self::Truncated => write!(f, "a message ended too early"),
            Self::TooLarge(n) => write!(f, "a length of {n} bytes is over the limit"),
            Self::UnknownType(t) => write!(f, "unknown message type {t:#06x}"),
            Self::Reserved(t) => write!(f, "message type {t:#06x} is reserved for a later phase"),
            Self::BadUtf8 => write!(f, "a string is not UTF-8"),
            Self::BadValue(what) => write!(f, "bad value: {what}"),
            Self::Trailing => write!(f, "bytes left after a message"),
            Self::BadMagic => write!(f, "not an OpenIOS pipe (bad magic)"),
            Self::Version(v) => write!(
                f,
                "the peer speaks pipe protocol {v}, this is {PROTO}: rebuild the app with this openios"
            ),
            Self::Build(b) => write!(
                f,
                "the peer was built from other engine sources (build {b:#010x}, this is {:#010x}): rebuild the app with this openios",
                engine_build()
            ),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PipeError {}

/// The first message each side sends. The app's carries the one-time token the
/// window process put in its environment; the window's reply leaves it empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub proto: u16,
    pub engine_build: u32,
    pub pid: u32,
    pub token: String,
}

impl Hello {
    /// This process's hello.
    pub fn new(token: &str) -> Self {
        Self {
            proto: PROTO,
            engine_build: engine_build(),
            pid: std::process::id(),
            token: token.to_string(),
        }
    }

    /// Fails unless the peer speaks this protocol and was built from the same
    /// engine. There is no partial compatibility.
    pub fn check_compatible(&self) -> Result<(), PipeError> {
        if self.proto != PROTO {
            return Err(PipeError::Version(self.proto));
        }
        if self.engine_build != engine_build() {
            return Err(PipeError::Build(self.engine_build));
        }
        Ok(())
    }

    /// What the window process checks of the app's hello: the token, then
    /// compatibility. Returns the app's process id.
    pub fn check_app(&self, token: &str) -> Result<u32, PipeError> {
        // Constant-time is not needed: the token only keeps another local
        // program from posing as the app by accident. It is checked first, so
        // a stranger learns nothing about versions.
        if self.token != token {
            return Err(PipeError::BadValue("wrong token"));
        }
        self.check_compatible()?;
        Ok(self.pid)
    }
}

/// One tagged part of a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub tag: [u8; 4],
    pub data: Vec<u8>,
}

/// One picture of the app: the `DLST` section (the display list, with
/// `PushScroll`/`PopScroll` around scrolled content) and the `SCRL` section
/// (its regions). The other tags are reserved: a window must skip them, not
/// reject them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Counts the frames of this app, from 1.
    pub seq: u64,
    /// Window-clock time of the newest window message the app had handled
    /// when it made this frame (0 before any).
    pub time_us: u64,
    pub flags: u32,
    pub sections: Vec<Section>,
}

impl Frame {
    /// A frame with a display list (`OIDL` bytes) and nothing else.
    pub fn with_list(seq: u64, time_us: u64, list: Vec<u8>) -> Self {
        Self {
            seq,
            time_us,
            flags: 0,
            sections: vec![Section {
                tag: TAG_DLST,
                data: list,
            }],
        }
    }

    /// The section tagged `tag`.
    pub fn section(&self, tag: [u8; 4]) -> Option<&[u8]> {
        self.sections
            .iter()
            .find(|s| s.tag == tag)
            .map(|s| s.data.as_slice())
    }

    /// The display list (`OIDL` bytes).
    pub fn list(&self) -> Option<&[u8]> {
        self.section(TAG_DLST)
    }

    /// The scroll regions (`compose::wire` bytes), if the frame has any.
    pub fn scroll(&self) -> Option<&[u8]> {
        self.section(TAG_SCRL)
    }

    /// True if the app wants a [`HostMsg::Tick`] after this frame.
    pub fn wants_ticks(&self) -> bool {
        self.flags & FLAG_WANTS_TICKS != 0
    }

    /// A frame with a display list and the scroll regions it refers to.
    pub fn with_scroll(seq: u64, time_us: u64, list: Vec<u8>, scroll: Vec<u8>) -> Self {
        let mut frame = Self::with_list(seq, time_us, list);
        frame.sections.push(Section {
            tag: TAG_SCRL,
            data: scroll,
        });
        frame
    }
}

/// Whether a reported offset is final or the region still moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollPhase {
    /// The region came to rest.
    Settled,
    /// The region still moves; sent only just before a pointer event so the
    /// app hit-tests what is on screen.
    Moving,
}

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

/// The phase of a raw pointer event. The window process forwards what the
/// pointer does; it does not decide what is a tap (a scroll may claim a drag).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerPhase {
    Down,
    Move,
    Up,
    /// The window took the gesture back (for example it became a scroll).
    Cancel,
}

/// The numbers of `Down`, `Up` and `Move` are those of `EVENT_DOWN`,
/// `EVENT_UP` and `EVENT_MOVE` of the C ABI.
pub const POINTER_DOWN: u8 = 1;
pub const POINTER_UP: u8 = 2;
pub const POINTER_MOVE: u8 = 3;
pub const POINTER_CANCEL: u8 = 4;

impl PointerPhase {
    pub fn code(self) -> u8 {
        match self {
            Self::Down => POINTER_DOWN,
            Self::Up => POINTER_UP,
            Self::Move => POINTER_MOVE,
            Self::Cancel => POINTER_CANCEL,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            POINTER_DOWN => Self::Down,
            POINTER_UP => Self::Up,
            POINTER_MOVE => Self::Move,
            POINTER_CANCEL => Self::Cancel,
            _ => return None,
        })
    }
}

/// Messages from the app process to the window process.
#[derive(Debug, Clone, PartialEq)]
pub enum AppMsg {
    Hello(Hello),
    Frame(Frame),
    /// Runtime and layout notes (approximations, unsupported APIs).
    Notes {
        lines: Vec<String>,
    },
    /// How many state values were kept or lost; `skipped` were not storable.
    State {
        phase: StatePhase,
        kept: u32,
        lost: u32,
        skipped: u32,
    },
    /// The answer to a [`HostMsg::Request`].
    Reply {
        id: u32,
        ok: bool,
        text: String,
    },
    /// The app has handled this many input messages (all of them, in order).
    Handled {
        count: u32,
    },
    /// The app is leaving.
    Bye,
}

/// Messages from the window process to the app process.
#[derive(Debug, Clone, PartialEq)]
pub enum HostMsg {
    Hello(Hello),
    /// A raw pointer event in device points. `seq` counts the pointer events
    /// of the connection from 1; `time_us` is the window clock.
    Pointer {
        phase: PointerPhase,
        x: f32,
        y: f32,
        seq: u64,
        time_us: u64,
    },
    /// Where a scroll region is (points from the top left of its content). The
    /// window process scrolls by itself; this is only the news, in order with
    /// the pointer events: one is always sent before a `Pointer` whose
    /// offsets changed, and one when a region settles.
    ScrollChanged {
        /// The region's node id, and the hash of its identity path (the id of
        /// an app that restarted differs, the hash does not).
        region: u64,
        key_hash: u64,
        x: f32,
        y: f32,
        phase: ScrollPhase,
    },
    /// The window clock has reached `time_us` and the last frame asked for
    /// ticks: the app paints the animation at that time and sends the frame.
    /// The window sends the next one after that frame arrives (or after 100 ms).
    Tick {
        time_us: u64,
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

struct Out(Vec<u8>);

impl Out {
    fn new(ty: u16) -> Self {
        // The length is patched in `finish`; the reserved field stays zero.
        let mut bytes = vec![0, 0, 0, 0];
        bytes.extend_from_slice(&ty.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        Self(bytes)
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
        let body = self.0.len() - HEADER_LEN;
        if body > MAX_PAYLOAD {
            return Err(PipeError::TooLarge(body));
        }
        self.0[..4].copy_from_slice(&(body as u32).to_le_bytes());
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

fn encode_hello(ty: u16, hello: &Hello) -> Result<Vec<u8>, PipeError> {
    if hello.token.len() > MAX_TOKEN {
        return Err(PipeError::TooLarge(hello.token.len()));
    }
    let mut o = Out::new(ty);
    o.0.extend_from_slice(&MAGIC);
    o.u16(hello.proto);
    o.u32(hello.engine_build);
    o.u32(hello.pid);
    o.bytes(hello.token.as_bytes());
    o.finish()
}

fn decode_hello(r: &mut In<'_>) -> Result<Hello, PipeError> {
    if r.take(4)? != MAGIC {
        return Err(PipeError::BadMagic);
    }
    Ok(Hello {
        proto: r.u16()?,
        engine_build: r.u32()?,
        pid: r.u32()?,
        token: r.string(MAX_TOKEN)?,
    })
}

fn valid_tag(tag: [u8; 4]) -> bool {
    tag.iter().all(u8::is_ascii_uppercase)
}

impl AppMsg {
    /// The message as bytes, header included.
    pub fn encode(&self) -> Result<Vec<u8>, PipeError> {
        match self {
            Self::Hello(hello) => encode_hello(ty::HELLO_APP, hello),
            Self::Frame(frame) => {
                if frame.sections.len() > MAX_SECTIONS {
                    return Err(PipeError::TooLarge(frame.sections.len()));
                }
                if frame.flags & !KNOWN_FLAGS != 0 {
                    return Err(PipeError::BadValue("frame flags"));
                }
                let mut o = Out::new(ty::FRAME);
                o.u64(frame.seq);
                o.u64(frame.time_us);
                o.u32(frame.flags);
                o.u32(frame.sections.len() as u32);
                for section in &frame.sections {
                    if !valid_tag(section.tag) {
                        return Err(PipeError::BadValue("section tag"));
                    }
                    o.0.extend_from_slice(&section.tag);
                    o.bytes(&section.data);
                }
                o.finish()
            }
            Self::Notes { lines } => {
                if lines.len() > MAX_LINES {
                    return Err(PipeError::TooLarge(lines.len()));
                }
                let mut o = Out::new(ty::NOTES);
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
                let mut o = Out::new(ty::STATE);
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
                let mut o = Out::new(ty::REPLY);
                o.u32(*id);
                o.u8(u8::from(*ok));
                o.bytes(text.as_bytes());
                o.finish()
            }
            Self::Handled { count } => {
                let mut o = Out::new(ty::HANDLED);
                o.u32(*count);
                o.finish()
            }
            Self::Bye => Out::new(ty::BYE).finish(),
        }
    }

    /// Reads a message of type `ty` from its `body` (no header).
    pub fn decode(ty: u16, body: &[u8]) -> Result<Self, PipeError> {
        let mut r = In { data: body, at: 0 };
        let msg = match ty {
            ty::HELLO_APP => Self::Hello(decode_hello(&mut r)?),
            ty::FRAME => {
                let seq = r.u64()?;
                let time_us = r.u64()?;
                let flags = r.u32()?;
                if flags & !KNOWN_FLAGS != 0 {
                    return Err(PipeError::BadValue("frame flags"));
                }
                let n = r.u32()? as usize;
                if n > MAX_SECTIONS {
                    return Err(PipeError::TooLarge(n));
                }
                let mut sections: Vec<Section> = Vec::with_capacity(n);
                for _ in 0..n {
                    let raw = r.take(4)?;
                    let tag = [raw[0], raw[1], raw[2], raw[3]];
                    if !valid_tag(tag) {
                        return Err(PipeError::BadValue("section tag"));
                    }
                    if sections.iter().any(|s| s.tag == tag) {
                        return Err(PipeError::BadValue("duplicate section"));
                    }
                    let data = r.blob(MAX_PAYLOAD)?.to_vec();
                    sections.push(Section { tag, data });
                }
                Self::Frame(Frame {
                    seq,
                    time_us,
                    flags,
                    sections,
                })
            }
            ty::NOTES => {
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
            ty::STATE => {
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
            ty::REPLY => {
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
            ty::HANDLED => Self::Handled { count: r.u32()? },
            ty::BYE => Self::Bye,
            other if reserved::is_reserved(other) => return Err(PipeError::Reserved(other)),
            other => return Err(PipeError::UnknownType(other)),
        };
        r.done()?;
        Ok(msg)
    }

    /// Reads the next message from a stream.
    pub fn read(reader: &mut impl Read) -> Result<Self, PipeError> {
        let (ty, body) = read_message(reader)?;
        Self::decode(ty, &body)
    }
}

impl HostMsg {
    /// The message as bytes, header included.
    pub fn encode(&self) -> Result<Vec<u8>, PipeError> {
        match self {
            Self::Hello(hello) => encode_hello(ty::HELLO_HOST, hello),
            Self::Pointer {
                phase,
                x,
                y,
                seq,
                time_us,
            } => {
                let mut o = Out::new(ty::POINTER);
                o.u8(phase.code());
                o.f32(*x);
                o.f32(*y);
                o.u64(*seq);
                o.u64(*time_us);
                o.finish()
            }
            Self::ScrollChanged {
                region,
                key_hash,
                x,
                y,
                phase,
            } => {
                if !x.is_finite() || !y.is_finite() || *x < 0.0 || *y < 0.0 {
                    return Err(PipeError::BadValue("scroll offset"));
                }
                let mut o = Out::new(ty::SCROLL_CHANGED);
                o.u64(*region);
                o.u64(*key_hash);
                o.f32(*x);
                o.f32(*y);
                o.u8(match phase {
                    ScrollPhase::Settled => 0,
                    ScrollPhase::Moving => 1,
                });
                o.finish()
            }
            Self::Tick { time_us } => {
                let mut o = Out::new(ty::TICK);
                o.u64(*time_us);
                o.finish()
            }
            Self::Text(text) => {
                if text.len() > MAX_TYPED {
                    return Err(PipeError::TooLarge(text.len()));
                }
                let mut o = Out::new(ty::TEXT);
                o.bytes(text.as_bytes());
                o.finish()
            }
            Self::Request { id, what } => {
                let mut o = Out::new(ty::REQUEST);
                o.u32(*id);
                o.u8(match what {
                    Request::Dump => 0,
                });
                o.finish()
            }
            Self::SaveState => Out::new(ty::SAVE_STATE).finish(),
            Self::Close => Out::new(ty::CLOSE).finish(),
        }
    }

    /// Reads a message of type `ty` from its `body` (no header).
    pub fn decode(ty: u16, body: &[u8]) -> Result<Self, PipeError> {
        let mut r = In { data: body, at: 0 };
        let msg = match ty {
            ty::HELLO_HOST => Self::Hello(decode_hello(&mut r)?),
            ty::POINTER => {
                let phase =
                    PointerPhase::from_code(r.u8()?).ok_or(PipeError::BadValue("pointer phase"))?;
                Self::Pointer {
                    phase,
                    x: r.finite()?,
                    y: r.finite()?,
                    seq: r.u64()?,
                    time_us: r.u64()?,
                }
            }
            ty::SCROLL_CHANGED => {
                let region = r.u64()?;
                let key_hash = r.u64()?;
                let (x, y) = (r.finite()?, r.finite()?);
                if x < 0.0 || y < 0.0 {
                    return Err(PipeError::BadValue("scroll offset"));
                }
                let phase = match r.u8()? {
                    0 => ScrollPhase::Settled,
                    1 => ScrollPhase::Moving,
                    _ => return Err(PipeError::BadValue("scroll phase")),
                };
                Self::ScrollChanged {
                    region,
                    key_hash,
                    x,
                    y,
                    phase,
                }
            }
            ty::TICK => Self::Tick { time_us: r.u64()? },
            ty::TEXT => Self::Text(r.string(MAX_TYPED)?),
            ty::REQUEST => {
                let id = r.u32()?;
                let what = match r.u8()? {
                    0 => Request::Dump,
                    _ => return Err(PipeError::BadValue("request kind")),
                };
                Self::Request { id, what }
            }
            ty::SAVE_STATE => Self::SaveState,
            ty::CLOSE => Self::Close,
            other if reserved::is_reserved(other) => return Err(PipeError::Reserved(other)),
            other => return Err(PipeError::UnknownType(other)),
        };
        r.done()?;
        Ok(msg)
    }

    /// Reads the next message from a stream.
    pub fn read(reader: &mut impl Read) -> Result<Self, PipeError> {
        let (ty, body) = read_message(reader)?;
        Self::decode(ty, &body)
    }
}

/// Reads one framed message: its type and body. A clean end of stream before
/// the first byte is [`PipeError::Closed`]; a length over [`MAX_PAYLOAD`] is
/// refused before any buffer is allocated for it, and a header whose reserved
/// field is not zero is refused (it would mean a layout this code does not
/// know).
pub fn read_message(reader: &mut impl Read) -> Result<(u16, Vec<u8>), PipeError> {
    let mut head = [0u8; HEADER_LEN];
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
    let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
    let ty = u16::from_le_bytes([head[4], head[5]]);
    if head[6..8] != [0, 0] {
        return Err(PipeError::BadValue("reserved header field"));
    }
    if len > MAX_PAYLOAD {
        return Err(PipeError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            PipeError::Truncated
        } else {
            PipeError::Io(e.to_string())
        }
    })?;
    Ok((ty, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(bytes: &[u8]) -> &[u8] {
        &bytes[HEADER_LEN..]
    }

    fn type_of(bytes: &[u8]) -> u16 {
        u16::from_le_bytes([bytes[4], bytes[5]])
    }

    fn app_samples() -> Vec<AppMsg> {
        vec![
            AppMsg::Hello(Hello::new("abc123")),
            AppMsg::Frame(Frame::with_list(7, 1_500, b"OIDL....".to_vec())),
            AppMsg::Frame(Frame {
                seq: 8,
                time_us: 0,
                flags: FLAG_WANTS_TICKS | FLAG_NO_ANIMATION,
                sections: vec![
                    Section {
                        tag: TAG_DLST,
                        data: vec![1, 2, 3],
                    },
                    Section {
                        tag: TAG_SCRL,
                        data: vec![],
                    },
                    Section {
                        tag: TAG_HITS,
                        data: vec![9],
                    },
                ],
            }),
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
        let mut samples = vec![
            HostMsg::Hello(Hello::new("")),
            HostMsg::Text("hello \u{1f600}".into()),
            HostMsg::Request {
                id: 3,
                what: Request::Dump,
            },
            HostMsg::SaveState,
            HostMsg::Close,
            HostMsg::ScrollChanged {
                region: 7,
                key_hash: u64::MAX,
                x: 0.0,
                y: 494.5,
                phase: ScrollPhase::Settled,
            },
            HostMsg::ScrollChanged {
                region: 1,
                key_hash: 0,
                x: 12.25,
                y: 3.0,
                phase: ScrollPhase::Moving,
            },
        ];
        for (i, phase) in [
            PointerPhase::Down,
            PointerPhase::Move,
            PointerPhase::Up,
            PointerPhase::Cancel,
        ]
        .into_iter()
        .enumerate()
        {
            samples.push(HostMsg::Pointer {
                phase,
                x: 10.5,
                y: -3.0,
                seq: i as u64 + 1,
                time_us: 123_456 + i as u64,
            });
        }
        samples.push(HostMsg::Tick { time_us: 16_000 });
        samples
    }

    #[test]
    fn every_message_round_trips() {
        for msg in app_samples() {
            let bytes = msg.encode().unwrap();
            let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(len, bytes.len() - HEADER_LEN);
            assert_eq!(&bytes[6..8], &[0, 0], "the reserved field is zero");
            assert_eq!(AppMsg::decode(type_of(&bytes), body(&bytes)).unwrap(), msg);
            assert_eq!(AppMsg::read(&mut &bytes[..]).unwrap(), msg);
        }
        for msg in host_samples() {
            let bytes = msg.encode().unwrap();
            assert_eq!(HostMsg::decode(type_of(&bytes), body(&bytes)).unwrap(), msg);
            assert_eq!(HostMsg::read(&mut &bytes[..]).unwrap(), msg);
        }
    }

    #[test]
    fn message_types_do_not_overlap_and_app_and_window_ranges_differ() {
        let app: Vec<u16> = app_samples()
            .iter()
            .map(|m| type_of(&m.encode().unwrap()))
            .collect();
        let host: Vec<u16> = host_samples()
            .iter()
            .map(|m| type_of(&m.encode().unwrap()))
            .collect();
        assert!(app.iter().all(|t| *t < 0x0100));
        assert!(host.iter().all(|t| (0x0101..0x0200).contains(t)));
        for t in &app {
            assert!(!reserved::is_reserved(*t));
        }
        for t in &host {
            assert!(!reserved::is_reserved(*t));
        }
    }

    #[test]
    fn every_prefix_of_a_message_is_an_error_not_a_panic() {
        for msg in app_samples() {
            let bytes = msg.encode().unwrap();
            for cut in 0..bytes.len() - HEADER_LEN {
                assert!(
                    AppMsg::decode(type_of(&bytes), &body(&bytes)[..cut]).is_err(),
                    "{msg:?}"
                );
            }
            // The same cut in the stream is a truncated read.
            for cut in 1..bytes.len() {
                assert!(AppMsg::read(&mut &bytes[..cut]).is_err(), "{msg:?}");
            }
        }
        for msg in host_samples() {
            let bytes = msg.encode().unwrap();
            for cut in 0..bytes.len() - HEADER_LEN {
                assert!(
                    HostMsg::decode(type_of(&bytes), &body(&bytes)[..cut]).is_err(),
                    "{msg:?}"
                );
            }
        }
    }

    #[test]
    fn garbage_never_panics() {
        // A small LCG: deterministic "random" bodies of every length up to 80.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u8
        };
        let types = [
            ty::HELLO_APP,
            ty::FRAME,
            ty::NOTES,
            ty::STATE,
            ty::REPLY,
            ty::HANDLED,
            ty::BYE,
            ty::HELLO_HOST,
            ty::POINTER,
            ty::TEXT,
            ty::REQUEST,
            ty::SAVE_STATE,
            ty::CLOSE,
            ty::SCROLL_CHANGED,
            ty::TICK,
            0x7fff,
        ];
        for round in 0..30_000 {
            let len = round % 81;
            let bytes: Vec<u8> = (0..len).map(|_| next()).collect();
            let t = types[round % types.len()];
            let _ = AppMsg::decode(t, &bytes);
            let _ = HostMsg::decode(t, &bytes);
            // Garbage as a whole stream too (header and body unchecked).
            let _ = AppMsg::read(&mut &bytes[..]);
            let _ = HostMsg::read(&mut &bytes[..]);
        }
    }

    #[test]
    fn a_frame_carries_its_scroll_regions_and_scroll_changed_is_checked() {
        let frame = Frame::with_scroll(4, 9, b"OIDL".to_vec(), vec![0, 0, 0, 0]);
        let bytes = AppMsg::Frame(frame.clone()).encode().unwrap();
        let AppMsg::Frame(back) = AppMsg::read(&mut &bytes[..]).unwrap() else {
            panic!("not a frame")
        };
        assert_eq!(back.list(), Some(&b"OIDL"[..]));
        assert_eq!(back.scroll(), Some(&[0u8, 0, 0, 0][..]));
        assert_eq!(back, frame);
        assert_eq!(Frame::with_list(1, 0, vec![]).scroll(), None);
        // A NaN, infinite or negative offset is refused both ways.
        for (x, y) in [
            (f32::NAN, 0.0),
            (0.0, f32::INFINITY),
            (-1.0, 0.0),
            (0.0, -0.5),
        ] {
            let msg = HostMsg::ScrollChanged {
                region: 1,
                key_hash: 2,
                x,
                y,
                phase: ScrollPhase::Settled,
            };
            assert!(msg.encode().is_err(), "{x} {y}");
        }
        let good = HostMsg::ScrollChanged {
            region: 1,
            key_hash: 2,
            x: 1.0,
            y: 2.0,
            phase: ScrollPhase::Settled,
        }
        .encode()
        .unwrap();
        let t = type_of(&good);
        let mut nan = body(&good).to_vec();
        nan[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(HostMsg::decode(t, &nan).is_err());
        let mut negative = body(&good).to_vec();
        negative[20..24].copy_from_slice(&(-2.0f32).to_le_bytes());
        assert!(HostMsg::decode(t, &negative).is_err());
        let mut phase = body(&good).to_vec();
        phase[24] = 7;
        assert_eq!(
            HostMsg::decode(t, &phase),
            Err(PipeError::BadValue("scroll phase"))
        );
        let mut trailing = body(&good).to_vec();
        trailing.push(0);
        assert_eq!(HostMsg::decode(t, &trailing), Err(PipeError::Trailing));
        // It is a window message: the app side does not take it.
        assert_eq!(
            AppMsg::decode(t, body(&good)),
            Err(PipeError::UnknownType(t))
        );
    }

    #[test]
    fn reserved_types_are_told_apart_from_unknown_ones() {
        for t in [
            reserved::SCROLL_TO,
            reserved::DIAGNOSTICS,
            reserved::WHEEL,
            reserved::KEY,
        ] {
            assert!(reserved::is_reserved(t));
            assert_eq!(AppMsg::decode(t, &[]), Err(PipeError::Reserved(t)));
            assert_eq!(HostMsg::decode(t, &[]), Err(PipeError::Reserved(t)));
        }
        assert_eq!(
            AppMsg::decode(0x00ff, &[]),
            Err(PipeError::UnknownType(0xff))
        );
        // A host type is not an app message, and the other way round.
        assert_eq!(
            AppMsg::decode(ty::CLOSE, &[]),
            Err(PipeError::UnknownType(ty::CLOSE))
        );
        assert_eq!(
            HostMsg::decode(ty::BYE, &[]),
            Err(PipeError::UnknownType(ty::BYE))
        );
    }

    #[test]
    fn bad_fields_are_refused() {
        // Trailing bytes.
        let mut bye = AppMsg::Bye.encode().unwrap();
        bye.push(0);
        assert_eq!(
            AppMsg::decode(ty::BYE, body(&bye)),
            Err(PipeError::Trailing)
        );
        // A string longer than the bytes that follow.
        let mut text = HostMsg::Text("abc".into()).encode().unwrap();
        text[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&1000u32.to_le_bytes());
        assert_eq!(
            HostMsg::decode(ty::TEXT, body(&text)),
            Err(PipeError::Truncated)
        );
        // A string over its limit is refused by its length alone.
        text[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&(MAX_TYPED as u32 + 1).to_le_bytes());
        assert_eq!(
            HostMsg::decode(ty::TEXT, body(&text)),
            Err(PipeError::TooLarge(MAX_TYPED + 1))
        );
        // Not UTF-8.
        let mut text = HostMsg::Text("abc".into()).encode().unwrap();
        text[HEADER_LEN + 4] = 0xff;
        assert_eq!(
            HostMsg::decode(ty::TEXT, body(&text)),
            Err(PipeError::BadUtf8)
        );
        // A pointer with a NaN, or a phase that does not exist.
        let pointer = |x: f32| {
            HostMsg::Pointer {
                phase: PointerPhase::Up,
                x,
                y: 0.0,
                seq: 1,
                time_us: 1,
            }
            .encode()
            .unwrap()
        };
        let nan = pointer(f32::NAN);
        assert!(matches!(
            HostMsg::decode(ty::POINTER, body(&nan)),
            Err(PipeError::BadValue(_))
        ));
        let mut phase = pointer(1.0);
        for bad in [0u8, 5, 255] {
            phase[HEADER_LEN] = bad;
            assert!(matches!(
                HostMsg::decode(ty::POINTER, body(&phase)),
                Err(PipeError::BadValue(_))
            ));
        }
        // A note count over the limit does not allocate.
        let mut notes = AppMsg::Notes { lines: vec![] }.encode().unwrap();
        notes[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            AppMsg::decode(ty::NOTES, body(&notes)),
            Err(PipeError::TooLarge(u32::MAX as usize))
        );
    }

    #[test]
    fn frame_sections_are_checked() {
        let frame = |flags, sections: Vec<Section>| {
            AppMsg::Frame(Frame {
                seq: 1,
                time_us: 0,
                flags,
                sections,
            })
        };
        let dlst = Section {
            tag: TAG_DLST,
            data: vec![1],
        };
        // Unknown flags and bad tags cannot be encoded ...
        assert!(frame(4, vec![dlst.clone()]).encode().is_err());
        let lower = Section {
            tag: *b"dlst",
            data: vec![],
        };
        assert!(frame(0, vec![lower]).encode().is_err());
        assert!(frame(0, vec![dlst.clone(); MAX_SECTIONS + 1])
            .encode()
            .is_err());
        // ... nor read: flags, a lowercase tag, a duplicate, a huge count.
        let good = frame(0, vec![dlst.clone()]).encode().unwrap();
        let mut flags = good.clone();
        flags[HEADER_LEN + 16] = 8;
        assert_eq!(
            AppMsg::decode(ty::FRAME, body(&flags)),
            Err(PipeError::BadValue("frame flags"))
        );
        let mut tag = good.clone();
        tag[HEADER_LEN + 24] = b'd';
        assert_eq!(
            AppMsg::decode(ty::FRAME, body(&tag)),
            Err(PipeError::BadValue("section tag"))
        );
        let twice = frame(0, vec![dlst.clone(), dlst.clone()]).encode().unwrap();
        assert_eq!(
            AppMsg::decode(ty::FRAME, body(&twice)),
            Err(PipeError::BadValue("duplicate section"))
        );
        let mut count = good.clone();
        count[HEADER_LEN + 20..HEADER_LEN + 24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(
            AppMsg::decode(ty::FRAME, body(&count)),
            Err(PipeError::TooLarge(u32::MAX as usize))
        );
        // A section that claims more bytes than the message has.
        let mut long = good.clone();
        long[HEADER_LEN + 28..HEADER_LEN + 32].copy_from_slice(&(1u32 << 20).to_le_bytes());
        assert_eq!(
            AppMsg::decode(ty::FRAME, body(&long)),
            Err(PipeError::Truncated)
        );
        // Reserved sections are carried and found by tag.
        let AppMsg::Frame(f) = AppMsg::decode(ty::FRAME, body(&good)).unwrap() else {
            panic!("a frame");
        };
        assert_eq!(f.list(), Some(&[1u8][..]));
        assert_eq!(f.section(TAG_SCRL), None);
    }

    #[test]
    fn encoding_refuses_oversize_content() {
        let mut hello = Hello::new("x");
        hello.token = "x".repeat(MAX_TOKEN + 1);
        assert!(AppMsg::Hello(hello).encode().is_err());
        assert!(HostMsg::Text("x".repeat(MAX_TYPED + 1)).encode().is_err());
        let many = AppMsg::Notes {
            lines: vec![String::new(); MAX_LINES + 1],
        };
        assert!(many.encode().is_err());
    }

    #[test]
    fn framing_checks_the_header_before_reading() {
        let header = |len: u32, ty: u16, reserved: u16| {
            let mut h = len.to_le_bytes().to_vec();
            h.extend_from_slice(&ty.to_le_bytes());
            h.extend_from_slice(&reserved.to_le_bytes());
            h
        };
        // A length over the limit is refused without reading further.
        assert_eq!(
            read_message(&mut &header(MAX_PAYLOAD as u32 + 1, ty::BYE, 0)[..]),
            Err(PipeError::TooLarge(MAX_PAYLOAD + 1))
        );
        // The reserved field must be zero.
        assert!(matches!(
            read_message(&mut &header(0, ty::BYE, 1)[..]),
            Err(PipeError::BadValue(_))
        ));
        // Clean end, cut header, cut body.
        assert_eq!(read_message(&mut &[][..]), Err(PipeError::Closed));
        assert_eq!(read_message(&mut &[1u8, 0][..]), Err(PipeError::Truncated));
        let mut cut = header(5, ty::TEXT, 0);
        cut.extend_from_slice(&[1, 2]);
        assert_eq!(read_message(&mut &cut[..]), Err(PipeError::Truncated));
        // An empty body is fine (a bye has none).
        assert_eq!(
            read_message(&mut &header(0, ty::BYE, 0)[..]),
            Ok((ty::BYE, vec![]))
        );
        // Two messages in a row are read one at a time.
        let mut stream = AppMsg::Bye.encode().unwrap();
        stream.extend(AppMsg::Handled { count: 2 }.encode().unwrap());
        let mut cursor = &stream[..];
        assert_eq!(AppMsg::read(&mut cursor).unwrap(), AppMsg::Bye);
        assert_eq!(
            AppMsg::read(&mut cursor).unwrap(),
            AppMsg::Handled { count: 2 }
        );
        assert_eq!(AppMsg::read(&mut cursor), Err(PipeError::Closed));
    }

    #[test]
    fn hello_needs_the_same_protocol_build_token_and_magic() {
        let hello = Hello::new("t");
        assert_eq!(hello.check_app("t"), Ok(std::process::id()));
        assert!(hello.check_app("u").is_err());
        let old = Hello {
            proto: PROTO + 1,
            ..hello.clone()
        };
        assert_eq!(old.check_app("t"), Err(PipeError::Version(PROTO + 1)));
        assert_eq!(old.check_compatible(), Err(PipeError::Version(PROTO + 1)));
        let other = Hello {
            engine_build: engine_build() ^ 1,
            ..hello.clone()
        };
        assert_eq!(
            other.check_compatible(),
            Err(PipeError::Build(engine_build() ^ 1))
        );
        // The messages for the user say what to do.
        assert!(PipeError::Version(1).to_string().contains("rebuild"));
        assert!(PipeError::Build(1).to_string().contains("rebuild"));
        // A hello with the wrong magic is not one.
        let mut bytes = AppMsg::Hello(hello).encode().unwrap();
        bytes[HEADER_LEN] = b'X';
        assert_eq!(
            AppMsg::decode(ty::HELLO_APP, body(&bytes)),
            Err(PipeError::BadMagic)
        );
    }
}
