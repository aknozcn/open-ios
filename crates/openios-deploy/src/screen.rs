//! Pure parts of the iPhone screen mirror (iOS 27 and newer): picking the
//! video stream out of the RTP traffic, keeping the HEVC parameter sets, and
//! the timers that keep the phone sending. Nothing here touches the network,
//! so it is all testable with injected time.

/// What the user does to the mirrored phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
}

/// A hardware button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Home,
    Lock,
    VolumeUp,
    VolumeDown,
}

impl Button {
    /// HID usage on the consumer page (0x0C) and how long the press lasts.
    pub fn usage(self) -> (u64, u64, u64) {
        match self {
            Self::Home => (0x0C, 0x40, 50),
            Self::Lock => (0x0C, 0x30, 500),
            Self::VolumeUp => (0x0C, 0xE9, 50),
            Self::VolumeDown => (0x0C, 0xEA, 50),
        }
    }
}

/// An input event for the phone. Touch coordinates are 0..=65535 over the
/// portrait screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Touch {
        phase: TouchPhase,
        x: u16,
        y: u16,
    },
    /// The complete set of pressed keyboard usages (HID page 7). An empty
    /// set releases every key.
    Keys(Vec<u8>),
    Button(Button),
}

/// One video frame as Annex B bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessUnit {
    pub data: Vec<u8>,
    /// The frame starts a decodable picture (an IRAP frame).
    pub is_key: bool,
}

/// Buttons pressed in the first seconds of a stream are dropped by the phone.
pub const BUTTON_QUIET_MS: u64 = 3000;

const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// The NAL units of an Annex B buffer (without start codes).
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(data.len(), |next| next - 3);
        // A four-byte start code leaves one zero at the end of the previous NAL.
        while end > start && data[end - 1] == 0 && n + 1 < starts.len() {
            end -= 1;
        }
        if end > start {
            out.push(&data[start..end]);
        }
    }
    out
}

/// The HEVC NAL type of a unit.
fn nal_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| (b >> 1) & 0x3F)
}

const VPS: u8 = 32;
const SPS: u8 = 33;
const PPS: u8 = 34;

fn is_irap(t: u8) -> bool {
    (16..=23).contains(&t)
}

/// Keeps the last VPS/SPS/PPS and puts them in front of a key frame that has
/// none, so a decoder can always start on a key frame.
#[derive(Debug, Default)]
pub struct ParamCache {
    vps: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
}

impl ParamCache {
    /// Remembers the parameter sets in `au`; returns the access unit with the
    /// cached sets prepended when it is a key frame without its own.
    pub fn process(&mut self, au: Vec<u8>) -> AccessUnit {
        let mut has_vps = false;
        let mut has_sps = false;
        let mut has_pps = false;
        let mut is_key = false;
        for nal in nal_units(&au) {
            match nal_type(nal) {
                Some(VPS) => {
                    has_vps = true;
                    self.vps = Some(nal.to_vec());
                }
                Some(SPS) => {
                    has_sps = true;
                    self.sps = Some(nal.to_vec());
                }
                Some(PPS) => {
                    has_pps = true;
                    self.pps = Some(nal.to_vec());
                }
                Some(t) if is_irap(t) => is_key = true,
                _ => {}
            }
        }
        if !is_key || (has_vps && has_sps && has_pps) {
            return AccessUnit { data: au, is_key };
        }
        let mut data = Vec::with_capacity(au.len() + 128);
        for (have, cached) in [
            (has_vps, &self.vps),
            (has_sps, &self.sps),
            (has_pps, &self.pps),
        ] {
            if let (false, Some(set)) = (have, cached) {
                data.extend_from_slice(&START_CODE);
                data.extend_from_slice(set);
            }
        }
        // The sets that came with the frame must still precede its slices; a
        // missing one is placed first, which every decoder accepts.
        data.extend_from_slice(&au);
        AccessUnit { data, is_key }
    }
}

/// Chooses which RTP stream is the screen video. The phone also sends stray
/// single packets under other SSRCs; feeding those to the decoder freezes it.
#[derive(Debug, Default)]
pub struct SsrcPicker {
    expected: Vec<u32>,
    locked: Option<u32>,
    seen: Vec<(u32, u32)>,
    total: u32,
}

/// Packets without an expected SSRC after which the busiest one wins.
const PICK_AFTER: u32 = 24;

impl SsrcPicker {
    /// `expected` are the SSRCs the phone's answer names for the video (may
    /// be empty).
    pub fn new(expected: Vec<u32>) -> Self {
        Self {
            expected,
            ..Self::default()
        }
    }

    /// Names one more SSRC the video may use (from an RTCP sender report).
    pub fn expect(&mut self, ssrc: u32) {
        if !self.expected.contains(&ssrc) {
            self.expected.push(ssrc);
        }
    }

    pub fn locked(&self) -> Option<u32> {
        self.locked
    }

    /// True when the packet belongs to the video stream.
    pub fn accept(&mut self, ssrc: u32) -> bool {
        if let Some(locked) = self.locked {
            return locked == ssrc;
        }
        if self.expected.contains(&ssrc) {
            self.locked = Some(ssrc);
            return true;
        }
        self.total += 1;
        match self.seen.iter_mut().find(|(s, _)| *s == ssrc) {
            Some((_, n)) => *n += 1,
            None => self.seen.push((ssrc, 1)),
        }
        if self.total >= PICK_AFTER {
            let busiest = self.seen.iter().max_by_key(|(_, n)| *n).map(|(s, _)| *s);
            self.locked = busiest;
            return busiest == Some(ssrc);
        }
        false
    }
}

/// What the receive loop should do now.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Actions {
    /// Send a receiver report and source description.
    pub liveness: bool,
    /// Ask the phone for a key frame.
    pub request_keyframe: bool,
    /// Drop the half-built frame before asking (the stream stalled).
    pub reset: bool,
    /// Nothing arrived for too long: the phone ended the session.
    pub ended: bool,
}

const LIVENESS_EVERY_MS: u64 = 1000;
const KEYFRAME_EVERY_MS: u64 = 200;
const STALL_MS: u64 = 3000;
const SILENCE_MS: u64 = 8000;

/// Timer logic of the receive loop, driven by the caller's clock (in
/// milliseconds) so it can be tested.
#[derive(Debug)]
pub struct StreamClock {
    started: u64,
    last_datagram: u64,
    last_packet: Option<u64>,
    last_frame: u64,
    last_liveness: u64,
    last_request: Option<u64>,
    want_key: bool,
}

impl StreamClock {
    pub fn new(now: u64) -> Self {
        Self {
            started: now,
            last_datagram: now,
            last_packet: None,
            last_frame: now,
            last_liveness: now,
            last_request: None,
            want_key: true,
        }
    }

    /// Any datagram (RTP or RTCP) arrived.
    pub fn datagram(&mut self, now: u64) {
        self.last_datagram = now;
    }

    /// A packet of the video stream arrived.
    pub fn video_packet(&mut self, now: u64) {
        self.last_packet = Some(now);
    }

    /// A whole frame was put together.
    pub fn frame(&mut self, now: u64, is_key: bool) {
        self.last_frame = now;
        if is_key {
            self.want_key = false;
        }
    }

    /// Milliseconds since the stream started.
    pub fn age(&self, now: u64) -> u64 {
        now.saturating_sub(self.started)
    }

    /// True once buttons are no longer dropped by the phone.
    pub fn buttons_ready(&self, now: u64) -> bool {
        self.age(now) >= BUTTON_QUIET_MS
    }

    /// What to do at `now`. Call it often (every ~50 ms).
    pub fn tick(&mut self, now: u64) -> Actions {
        let mut actions = Actions::default();
        if now.saturating_sub(self.last_datagram) >= SILENCE_MS {
            actions.ended = true;
            return actions;
        }
        if now.saturating_sub(self.last_liveness) >= LIVENESS_EVERY_MS {
            self.last_liveness = now;
            actions.liveness = true;
        }
        // Packets keep coming but no frame completes: start over.
        let receiving = self
            .last_packet
            .is_some_and(|p| now.saturating_sub(p) < STALL_MS);
        if receiving && now.saturating_sub(self.last_frame) >= STALL_MS {
            self.last_frame = now;
            self.want_key = true;
            self.last_request = Some(now);
            actions.reset = true;
            actions.request_keyframe = true;
            return actions;
        }
        if self.want_key
            && self
                .last_request
                .is_none_or(|r| now.saturating_sub(r) >= KEYFRAME_EVERY_MS)
        {
            self.last_request = Some(now);
            actions.request_keyframe = true;
        }
        actions
    }
}

/// Holds buttons back until the stream is old enough for the phone to take them.
#[derive(Debug, Default)]
pub struct ButtonQueue {
    waiting: Vec<Button>,
}

impl ButtonQueue {
    /// Returns the button to press now, or keeps it for later.
    pub fn offer(&mut self, button: Button, ready: bool) -> Option<Button> {
        if ready {
            Some(button)
        } else {
            self.waiting.push(button);
            None
        }
    }

    /// Buttons that were held back, once the stream is ready.
    pub fn drain(&mut self, ready: bool) -> Vec<Button> {
        if ready {
            std::mem::take(&mut self.waiting)
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nal(t: u8, body: &[u8]) -> Vec<u8> {
        let mut v = START_CODE.to_vec();
        v.push(t << 1);
        v.push(1);
        v.extend_from_slice(body);
        v
    }

    #[test]
    fn splits_annex_b_units() {
        let mut au = nal(32, &[1, 2]);
        au.extend(nal(19, &[9, 9, 9]));
        let units = nal_units(&au);
        assert_eq!(units.len(), 2);
        assert_eq!(nal_type(units[0]), Some(32));
        assert_eq!(units[0].len(), 4);
        assert_eq!(nal_type(units[1]), Some(19));
    }

    #[test]
    fn a_key_frame_without_parameter_sets_gets_the_cached_ones() {
        let mut cache = ParamCache::default();
        let mut first = nal(32, &[1]);
        first.extend(nal(33, &[2]));
        first.extend(nal(34, &[3]));
        first.extend(nal(19, &[4]));
        let got = cache.process(first.clone());
        assert!(got.is_key);
        assert_eq!(got.data, first);

        let bare = nal(19, &[5]);
        let got = cache.process(bare.clone());
        assert!(got.is_key);
        let units = nal_units(&got.data);
        let types: Vec<_> = units.iter().filter_map(|n| nal_type(n)).collect();
        assert_eq!(types, vec![32, 33, 34, 19]);

        let delta = nal(1, &[6]);
        let got = cache.process(delta.clone());
        assert!(!got.is_key);
        assert_eq!(got.data, delta);
    }

    #[test]
    fn a_key_frame_with_some_sets_gets_only_the_missing_ones() {
        let mut cache = ParamCache::default();
        let mut full = nal(32, &[1]);
        full.extend(nal(33, &[2]));
        full.extend(nal(34, &[3]));
        full.extend(nal(19, &[4]));
        cache.process(full);
        let mut partial = nal(34, &[7]);
        partial.extend(nal(19, &[8]));
        let got = cache.process(partial);
        let types: Vec<_> = nal_units(&got.data)
            .iter()
            .filter_map(|n| nal_type(n))
            .collect();
        assert_eq!(types, vec![32, 33, 34, 19]);
    }

    #[test]
    fn an_expected_ssrc_wins_and_strays_are_ignored() {
        let mut p = SsrcPicker::new(vec![7]);
        assert!(!p.accept(99));
        assert!(p.accept(7));
        assert!(!p.accept(99));
        assert_eq!(p.locked(), Some(7));
    }

    #[test]
    fn without_an_expected_ssrc_the_busiest_wins() {
        let mut p = SsrcPicker::new(vec![]);
        for _ in 0..PICK_AFTER - 1 {
            // A stray one in every ten packets.
            p.accept(5);
        }
        p.accept(6);
        assert_eq!(p.locked(), Some(5));
        assert!(p.accept(5));
        assert!(!p.accept(6));
    }

    #[test]
    fn keyframes_are_requested_at_start_and_every_200_ms_until_one_arrives() {
        let mut c = StreamClock::new(0);
        assert!(c.tick(0).request_keyframe);
        assert!(!c.tick(100).request_keyframe);
        assert!(c.tick(200).request_keyframe);
        c.frame(250, true);
        assert!(!c.tick(450).request_keyframe);
    }

    #[test]
    fn liveness_goes_out_every_second() {
        let mut c = StreamClock::new(0);
        assert!(!c.tick(500).liveness);
        assert!(c.tick(1000).liveness);
        assert!(!c.tick(1500).liveness);
        c.datagram(1900);
        assert!(c.tick(2000).liveness);
    }

    #[test]
    fn a_stall_resets_and_asks_again() {
        let mut c = StreamClock::new(0);
        c.frame(10, true);
        c.video_packet(2900);
        c.datagram(2900);
        let a = c.tick(3100);
        assert!(a.reset && a.request_keyframe);
        // Not again right away.
        assert!(!c.tick(3150).reset);
    }

    #[test]
    fn eight_silent_seconds_end_the_session() {
        let mut c = StreamClock::new(0);
        c.datagram(1000);
        assert!(!c.tick(8900).ended);
        assert!(c.tick(9000).ended);
    }

    #[test]
    fn buttons_wait_for_the_quiet_period() {
        let c = StreamClock::new(0);
        assert!(!c.buttons_ready(2999));
        assert!(c.buttons_ready(3000));
        let mut q = ButtonQueue::default();
        assert_eq!(q.offer(Button::Home, false), None);
        assert!(q.drain(false).is_empty());
        assert_eq!(q.drain(true), vec![Button::Home]);
        assert_eq!(q.offer(Button::Lock, true), Some(Button::Lock));
    }

    #[test]
    fn button_usages() {
        assert_eq!(Button::Home.usage(), (0x0C, 0x40, 50));
        assert_eq!(Button::Lock.usage().2, 500);
        assert_eq!(Button::VolumeUp.usage().1, 0xE9);
        assert_eq!(Button::VolumeDown.usage().1, 0xEA);
    }
}
