//! The live link to the phone's display (iOS 27 and newer): lockdown ->
//! CoreDeviceProxy tunnel -> RSD -> `com.apple.coredevice.displayservice`,
//! RTP/HEVC over UDP through the tunnel, and HID input back. idevice's
//! display futures are not `Send`, so the whole session runs on its own
//! thread with a single-threaded runtime; the public API is plain channels.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use idevice::core_device::display_stream::{
    build_keyframe_request, build_liveness, build_screen_audio_offer, build_screen_video_offer,
    build_start_audio_parameters, build_start_video_parameters, is_rtcp, parse_answer_media_blob,
    CallInfoBlob, HevcDepacketizer, ReportBlock, RtpPacket, SenderReport,
};
use idevice::core_device::hid::{
    ButtonState, IndigoHidClient, KeyboardUsage, MainKeyboardService, UniversalHidServiceClient,
    TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE,
};
use idevice::core_device::DisplayServiceClient;
use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::provider::RsdProvider;
use idevice::rsd::RsdHandshake;
use idevice::{IdeviceError, IdeviceService, ReadWrite, RsdService};

use crate::install::{connect, InstallError, Progress};
use crate::launch::ios_major;
use crate::screen::TouchPhase;
use crate::screen::{AccessUnit, Button, ButtonQueue, Input, ParamCache, SsrcPicker, StreamClock};

const DISPLAY_SERVICE: &str = "com.apple.coredevice.displayservice";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_TIMEOUT: Duration = Duration::from_secs(4);
/// What the AVConference client of macOS announces (taken from idevice's notes).
const CLIENT_FEATURES: u64 = 0;

/// Why the screen link did not start or stopped.
#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error(transparent)]
    Device(#[from] InstallError),
    #[error("This iPhone runs iOS {0}. The screen mirror needs iOS 27 or newer (there is no picture before that).")]
    IosTooOld(String),
    #[error("Could not open the secure link to the iPhone: {0}")]
    Tunnel(String),
    #[error("The phone's display service is missing: the developer disk image is not mounted. Mount it first (Xcode does this; `openios` cannot yet).")]
    DdiNotMounted,
    #[error("A call or microphone app holds the phone's media, so the screen cannot be streamed. Close it on the phone (CoreDevice error 9022), then retry.")]
    MediaBusy,
    #[error("The phone refused to start the screen stream: {0}")]
    Refused(String),
    #[error("The screen stream ended: the phone stopped sending.")]
    StreamEnded,
    #[error("The iPhone did not answer within {0} seconds.")]
    Timeout(u64),
    #[error("This iPhone is not set up for Wi-Fi yet. Plug it in with the cable once and run `openios screen`; that sets Wi-Fi up.")]
    NotPaired,
    #[error("The iPhone was not found on the Wi-Fi network. Use the same Wi-Fi as the PC (no guest network or client isolation, VPN off), unlock the phone and retry.")]
    NotOnNetwork,
    #[error("The iPhone rejected Wi-Fi pairing: {0}")]
    PairRejected(String),
}

impl ScreenError {
    /// The stable diagnostic code (see DIAGNOSTICS.md).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Device(e) => e.code(),
            Self::IosTooOld(_) => "OI7047",
            Self::Tunnel(_) => "OI7021",
            Self::DdiNotMounted => "OI7048",
            Self::MediaBusy => "OI7049",
            Self::Refused(_) => "OI7050",
            Self::StreamEnded => "OI7051",
            Self::Timeout(_) => "OI7052",
            Self::NotPaired => "OI7058",
            Self::NotOnNetwork => "OI7059",
            Self::PairRejected(_) => "OI7060",
        }
    }
}

/// How to reach the phone.
#[derive(Debug, Clone)]
pub enum Target {
    /// The USB cable (a given UDID, or the only phone connected).
    Usb(Option<String>),
    /// Wi-Fi, to a phone found on the network and paired before.
    Wifi(Box<crate::wifi::WifiTarget>),
}

impl Target {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Usb(_) => "usb",
            Self::Wifi(_) => "wifi",
        }
    }
}

/// What is known about the phone once the stream runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenInfo {
    pub udid: String,
    pub ios: String,
    /// Real screen size in pixels, when the phone said.
    pub screen: Option<(u32, u32)>,
}

/// A running mirror. Dropping it stops the stream.
pub struct ScreenSession {
    pub info: ScreenInfo,
    /// Video frames; the channel closes when the session is over.
    pub frames: Receiver<AccessUnit>,
    /// Input for the phone.
    pub control: Sender<Input>,
    stop: Arc<AtomicBool>,
    ended: Arc<Mutex<Option<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ScreenSession {
    /// Connects and starts the stream; blocks up to 30 seconds.
    pub fn start(
        target: Target,
        progress: impl FnMut(Progress) + Send + 'static,
    ) -> Result<Self, ScreenError> {
        let (ready_tx, ready_rx) = channel();
        let (frame_tx, frames) = channel();
        let (control, control_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(Mutex::new(None));
        let thread = {
            let (stop, ended) = (stop.clone(), ended.clone());
            std::thread::spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = ready_tx.send(Err(ScreenError::Device(InstallError::Device(
                            e.to_string(),
                        ))));
                        return;
                    }
                };
                let ctx = Ctx {
                    ready: ready_tx,
                    frames: frame_tx,
                    control: control_rx,
                    stop,
                };
                let result = runtime.block_on(run(target, progress, ctx));
                if let Err(reason) = result {
                    if let Ok(mut slot) = ended.lock() {
                        *slot = Some(reason);
                    }
                }
            })
        };
        match ready_rx.recv_timeout(CONNECT_TIMEOUT) {
            Ok(Ok(info)) => Ok(Self {
                info,
                frames,
                control,
                stop,
                ended,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(RecvTimeoutError::Timeout) => {
                stop.store(true, Ordering::SeqCst);
                Err(ScreenError::Timeout(CONNECT_TIMEOUT.as_secs()))
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
                let why = ended.lock().ok().and_then(|g| g.clone());
                Err(ScreenError::Refused(
                    why.unwrap_or_else(|| "the session thread stopped".to_owned()),
                ))
            }
        }
    }

    /// Hands the frame channel to another thread (this one is left closed).
    pub fn take_frames(&mut self) -> Receiver<AccessUnit> {
        std::mem::replace(&mut self.frames, channel().1)
    }

    /// Why the session ended, once `frames` is closed.
    pub fn end_reason(&self) -> Option<String> {
        self.ended.lock().ok().and_then(|g| g.clone())
    }

    /// Stops the stream and waits (a few seconds at most).
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let started = Instant::now();
            while !thread.is_finished() && started.elapsed() < STOP_TIMEOUT + Duration::from_secs(2)
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

impl Drop for ScreenSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct Ctx {
    ready: Sender<Result<ScreenInfo, ScreenError>>,
    frames: Sender<AccessUnit>,
    control: Receiver<Input>,
    stop: Arc<AtomicBool>,
}

fn debug_on() -> bool {
    std::env::var_os("OPENIOS_SCREEN_DEBUG").is_some()
}

macro_rules! debug {
    ($($arg:tt)*) => {
        if debug_on() {
            eprintln!("[screen] {}", format!($($arg)*));
        }
    };
}

fn map_start_error(e: &IdeviceError) -> ScreenError {
    let text = format!("{e} {e:?}");
    if text.contains("9022") {
        ScreenError::MediaBusy
    } else if matches!(e, IdeviceError::DeviceLocked) || text.contains("Locked") {
        ScreenError::Device(InstallError::Locked)
    } else {
        ScreenError::Refused(text)
    }
}

/// Finds the first binary blob stored under `key` anywhere in a plist.
fn find_data<'a>(value: &'a plist::Value, key: &str) -> Option<&'a [u8]> {
    match value {
        plist::Value::Dictionary(d) => {
            if let Some(plist::Value::Data(b)) = d.get(key) {
                return Some(b);
            }
            d.values().find_map(|v| find_data(v, key))
        }
        plist::Value::Array(a) => a.iter().find_map(|v| find_data(v, key)),
        _ => None,
    }
}

fn random_u32() -> u32 {
    uuid::Uuid::new_v4().as_u128() as u32
}

/// Runs the session; on failure returns the reason as the error's own text.
async fn run(target: Target, progress: impl FnMut(Progress), ctx: Ctx) -> Result<(), String> {
    let ready = ctx.ready.clone();
    match setup_and_stream(target, progress, ctx).await {
        Ok(()) => Ok(()),
        Err(e) => {
            // If setup failed nobody has the info yet: tell the starter.
            let text = e.to_string();
            let code = e.code();
            let _ = ready.send(Err(e));
            debug!("ended: {code} {text}");
            Err(text)
        }
    }
}

async fn setup_and_stream(
    target: Target,
    progress: impl FnMut(Progress),
    ctx: Ctx,
) -> Result<(), ScreenError> {
    let progress = RefCell::new(progress);
    let say = |p: Progress| (progress.borrow_mut())(p);
    let tunnel = |e: IdeviceError| ScreenError::Tunnel(format!("{e}"));
    // Whatever must stay alive as long as the tunnel does.
    let _keep: Box<dyn std::any::Any>;
    let (adapter, rsd_port, udid, ios, screen) = match target {
        Target::Usb(udid) => {
            let connected = connect(udid.as_deref(), &say).await?;
            match ios_major(&connected.ios_version) {
                Some(major) if major >= 27 => {}
                _ => return Err(ScreenError::IosTooOld(connected.ios_version)),
            }
            let proxy = CoreDeviceProxy::connect(&connected.provider)
                .await
                .map_err(|e| match crate::install::classify(&e) {
                    InstallError::Device(_) => tunnel(e),
                    other => ScreenError::Device(other),
                })?;
            let rsd_port = proxy.tunnel_info().server_rsd_port;
            let adapter = proxy.create_software_tunnel().map_err(tunnel)?;
            _keep = Box::new(());
            (
                adapter,
                rsd_port,
                connected.udid,
                connected.ios_version,
                connected.screen,
            )
        }
        Target::Wifi(wifi) => {
            match ios_major(&wifi.record.ios) {
                Some(major) if major >= 27 => {}
                _ => return Err(ScreenError::IosTooOld(wifi.record.ios.clone())),
            }
            let (adapter, rsd_port, control) = wifi_tunnel(&wifi).await?;
            _keep = Box::new(control);
            (
                adapter,
                rsd_port,
                wifi.record.udid.clone(),
                wifi.record.ios.clone(),
                wifi.record.screen,
            )
        }
    };
    let mut handle = adapter.to_async_handle();
    let rsd_stream = handle
        .connect_to_service_port(rsd_port)
        .await
        .map_err(tunnel)?;
    let mut handshake = RsdHandshake::new(rsd_stream).await.map_err(tunnel)?;
    if !handshake.services.contains_key(DISPLAY_SERVICE) {
        debug!(
            "services: {:?}",
            handshake.services.keys().collect::<Vec<_>>()
        );
        return Err(ScreenError::DdiNotMounted);
    }
    let mut display = <DisplayServiceClient<Box<dyn ReadWrite>> as RsdService>::connect_rsd(
        &mut handle,
        &mut handshake,
    )
    .await
    .map_err(tunnel)?;
    if debug_on() {
        match display.get_media_support_info().await {
            Ok(v) => debug!("support info: {v:?}"),
            Err(e) => debug!("support info failed: {e}"),
        }
    }

    // Two UDP sockets on the tunnel: one for audio, one for video.
    let io = |e: std::io::Error| ScreenError::Tunnel(e.to_string());
    let audio_sock = handle.bind_udp(0).await.map_err(io)?;
    let video_sock = handle.bind_udp(0).await.map_err(io)?;
    let local_ip = handle.host_ip().to_string();
    let peer_ip = handle.peer_ip().to_string();
    debug!(
        "udp: local {local_ip} audio {} video {} peer {peer_ip}",
        audio_sock.local_port(),
        video_sock.local_port()
    );

    let session = uuid::Uuid::new_v4();
    let call_id = session.to_string().to_uppercase();
    let info = CallInfoBlob {
        call_id: random_u32(),
        client_version: 1,
        device_type: "Mac".to_owned(),
        framework_version: "1".to_owned(),
        os_version: "26.0".to_owned(),
        device_name: Some("openios".to_owned()),
        audio_device_uid: None,
    };
    let our_ssrc = random_u32() | 1;

    // The audio stream comes first: without it the video start fails.
    let audio_offer = build_screen_audio_offer(&call_id, &info).map_err(tunnel)?;
    let params = build_start_audio_parameters(
        &local_ip,
        audio_sock.local_port(),
        &peer_ip,
        0,
        audio_offer,
        CLIENT_FEATURES,
        session,
    );
    let audio_answer = display
        .start_media_stream(params)
        .await
        .map_err(|e| map_start_error(&e))?;
    debug!("audio answer: {audio_answer:?}");

    let video_offer = build_screen_video_offer(&call_id, &info, our_ssrc).map_err(tunnel)?;
    let params = build_start_video_parameters(
        &local_ip,
        video_sock.local_port(),
        &peer_ip,
        0,
        video_offer,
        CLIENT_FEATURES,
        1,
        session,
    );
    let answer = display
        .start_media_stream(params)
        .await
        .map_err(|e| map_start_error(&e))?;
    debug!("video answer: {answer:?}");

    // What the answer tells us: the video SSRCs and the RTCP port.
    let mut expected = Vec::new();
    if let Some(bytes) = find_data(&answer, "negotiatorAnswer") {
        match parse_answer_media_blob(bytes) {
            Ok(blob) => {
                debug!("answer blob: {blob:?}");
                for group in &blob.stream_groups {
                    for s in &group.streams {
                        if s.rtp_ssrc != 0 {
                            expected.push(s.rtp_ssrc);
                        }
                    }
                }
            }
            Err(e) => debug!("answer blob unreadable: {e}"),
        }
    }
    // The answer's `streamConfig`: LocalSSRC is the phone's sender, and
    // SourcePort the phone's UDP port (RTCP goes back to it).
    let config = answer
        .as_dictionary()
        .and_then(|d| d.get("connection"))
        .and_then(|c| c.as_dictionary())
        .and_then(|c| c.get("streamConfig"))
        .and_then(|c| c.as_dictionary());
    let number = |key: &str| {
        config
            .and_then(|c| c.get(key))
            .and_then(|v| v.as_unsigned_integer())
    };
    if let Some(ssrc) = number("LocalSSRC").and_then(|n| u32::try_from(n).ok()) {
        expected.push(ssrc);
    }
    let rtcp_port = number("SourcePort").and_then(|n| u16::try_from(n).ok());
    debug!("expected ssrcs {expected:?}, rtcp port {rtcp_port:?}");

    let info = ScreenInfo { udid, ios, screen };
    let _ = ctx.ready.send(Ok(info));

    let mut stream = Stream {
        ctx: &ctx,
        video: video_sock,
        audio: audio_sock,
        our_ssrc,
        rtcp_port,
        picker: SsrcPicker::new(expected),
        depacketizer: HevcDepacketizer::new(),
        cache: ParamCache::default(),
        have_key: false,
        highest_seq: 0,
        fir_seq: 0,
        hid: Hid::default(),
        queue: ButtonQueue::default(),
    };
    let result = stream.pump(&mut handle, &mut handshake).await;
    let _ = tokio::time::timeout(STOP_TIMEOUT, display.stop_media_stream()).await;
    result
}

#[derive(Default)]
struct Hid {
    touch: Option<UniversalHidServiceClient<Box<dyn ReadWrite>>>,
    keyboard: Option<MainKeyboardService>,
    buttons: Option<IndigoHidClient<Box<dyn ReadWrite>>>,
}

struct Stream<'a> {
    ctx: &'a Ctx,
    video: idevice::tcp::handle::UdpSocketHandle,
    audio: idevice::tcp::handle::UdpSocketHandle,
    our_ssrc: u32,
    rtcp_port: Option<u16>,
    picker: SsrcPicker,
    depacketizer: HevcDepacketizer,
    cache: ParamCache,
    have_key: bool,
    highest_seq: u32,
    fir_seq: u8,
    hid: Hid,
    queue: ButtonQueue,
}

type Handle = idevice::tcp::handle::AdapterHandle;

enum Event {
    Video(std::io::Result<idevice::tcp::adapter::UdpDatagram>),
    Audio,
    Tick,
}

impl Stream<'_> {
    async fn pump(
        &mut self,
        handle: &mut Handle,
        hs: &mut RsdHandshake,
    ) -> Result<(), ScreenError> {
        let t0 = Instant::now();
        let ms = || t0.elapsed().as_millis() as u64;
        let mut clock = StreamClock::new(0);
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut rtp_port = None;
        loop {
            if self.ctx.stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            let event = tokio::select! {
                dg = self.video.recv() => Event::Video(dg),
                _ = self.audio.recv() => Event::Audio,
                _ = tick.tick() => Event::Tick,
            };
            let now = ms();
            match event {
                Event::Audio => clock.datagram(now),
                Event::Video(dg) => {
                    let dg = dg.map_err(|e| ScreenError::Tunnel(e.to_string()))?;
                    clock.datagram(now);
                    if is_rtcp(&dg.data) {
                        if let Some(sr) = SenderReport::parse_first(&dg.data) {
                            self.picker.expect(sr.ssrc);
                        }
                        self.rtcp_port = Some(dg.source_port);
                        continue;
                    }
                    rtp_port = Some(dg.source_port);
                    self.on_rtp(&dg.data, now, &mut clock);
                }
                Event::Tick => {
                    let actions = clock.tick(now);
                    if actions.ended {
                        return Err(ScreenError::StreamEnded);
                    }
                    if actions.reset {
                        debug!("stalled: resetting");
                        self.depacketizer = HevcDepacketizer::new();
                        self.have_key = false;
                    }
                    if actions.request_keyframe || actions.liveness {
                        self.send_rtcp(&actions, rtp_port).await;
                    }
                    self.inputs(handle, hs, clock.buttons_ready(now)).await;
                }
            }
        }
    }

    fn block(&self) -> ReportBlock {
        ReportBlock {
            source_ssrc: self.picker.locked().unwrap_or(0),
            highest_seq: self.highest_seq,
            ..ReportBlock::default()
        }
    }

    async fn send_rtcp(&mut self, actions: &crate::screen::Actions, rtp_port: Option<u16>) {
        let Some(port) = self.rtcp_port.or(rtp_port) else {
            return;
        };
        let blocks = [self.block()];
        let packet = if actions.request_keyframe {
            self.fir_seq = self.fir_seq.wrapping_add(1);
            build_keyframe_request(
                self.our_ssrc,
                "openios",
                self.picker.locked().unwrap_or(0),
                &blocks,
                self.fir_seq,
            )
        } else {
            build_liveness(self.our_ssrc, "openios", &blocks)
        };
        if let Err(e) = self.video.send_to(port, packet).await {
            debug!("rtcp send failed: {e}");
        }
    }

    fn on_rtp(&mut self, data: &[u8], now: u64, clock: &mut StreamClock) {
        let Some(p) = RtpPacket::parse(data) else {
            return;
        };
        if !self.picker.accept(p.ssrc) {
            return;
        }
        clock.video_packet(now);
        self.highest_seq = u32::from(p.sequence_number);
        self.depacketizer
            .push(p.sequence_number, p.timestamp, p.payload);
        if !p.marker {
            return;
        }
        let out = self.depacketizer.take_output();
        if out.is_empty() {
            return;
        }
        let au = self.cache.process(out);
        if au.is_key {
            self.have_key = true;
        }
        // Frames before the first key frame cannot be decoded.
        if !self.have_key {
            return;
        }
        clock.frame(now, au.is_key);
        let _ = self.ctx.frames.send(au);
    }

    async fn inputs(&mut self, handle: &mut Handle, hs: &mut RsdHandshake, ready: bool) {
        let mut pending = Vec::new();
        while let Ok(input) = self.ctx.control.try_recv() {
            pending.push(input);
        }
        // Several pending moves: only the newest matters.
        let mut work = Vec::new();
        for (i, input) in pending.iter().enumerate() {
            let superseded = matches!(
                (input, pending.get(i + 1)),
                (
                    Input::Touch {
                        phase: TouchPhase::Move,
                        ..
                    },
                    Some(Input::Touch {
                        phase: TouchPhase::Move | TouchPhase::Up,
                        ..
                    })
                )
            );
            if !superseded {
                work.push(input.clone());
            }
        }
        for button in self.queue.drain(ready) {
            work.push(Input::Button(button));
        }
        for input in work {
            match input {
                Input::Button(b) => {
                    if let Some(b) = self.queue.offer(b, ready) {
                        self.button(handle, hs, b).await;
                    }
                }
                other => self.hid_input(handle, hs, other).await,
            }
        }
    }

    async fn hid_input(&mut self, handle: &mut Handle, hs: &mut RsdHandshake, input: Input) {
        if self.hid.touch.is_none() {
            match UniversalHidServiceClient::connect_rsd(handle, hs).await {
                Ok(c) => self.hid.touch = Some(c),
                Err(e) => return debug!("hid open failed: {e}"),
            }
        }
        let Some(client) = self.hid.touch.as_mut() else {
            return;
        };
        let failed = match input {
            Input::Touch { phase, x, y } => {
                let state = if phase == TouchPhase::Up {
                    TOUCHSCREEN_STATE_RELEASE
                } else {
                    TOUCHSCREEN_STATE_CONTACT
                };
                client.send_touchscreen(state, x, y, None).await.is_err()
            }
            Input::Keys(usages) => {
                if self.hid.keyboard.is_none() {
                    self.hid.keyboard = client.create_main_keyboard().await.ok();
                }
                let set: BTreeSet<_> = usages
                    .iter()
                    .filter_map(|u| KeyboardUsage::new(u16::from(*u)).ok())
                    .collect();
                match self.hid.keyboard.as_mut() {
                    Some(service) => client.set_main_keyboard_usages(service, set).await.is_err(),
                    None => true,
                }
            }
            Input::Button(_) => false,
        };
        if failed {
            debug!("hid input failed: reopening next time");
            self.hid = Hid::default();
        }
    }

    async fn button(&mut self, handle: &mut Handle, hs: &mut RsdHandshake, button: Button) {
        if self.hid.buttons.is_none() {
            match IndigoHidClient::connect_rsd(handle, hs).await {
                Ok(c) => self.hid.buttons = Some(c),
                Err(e) => return debug!("button hid open failed: {e}"),
            }
        }
        let Some(client) = self.hid.buttons.as_mut() else {
            return;
        };
        let (page, usage, hold) = button.usage();
        let mut failed = client
            .send_button(page, usage, ButtonState::Down)
            .await
            .is_err();
        tokio::time::sleep(Duration::from_millis(hold)).await;
        failed |= client
            .send_button(page, usage, ButtonState::Up)
            .await
            .is_err();
        if failed {
            self.hid.buttons = None;
        }
    }
}

/// The Wi-Fi tunnel: pair-verify on the phone's remote-pairing port, ask it
/// to open a tunnel listener, and connect to that with TLS-PSK. The control
/// connection that is returned must stay open as long as the tunnel is used.
async fn wifi_tunnel(
    target: &crate::wifi::WifiTarget,
) -> Result<(idevice::tcp::adapter::Adapter, u16, Box<dyn std::any::Any>), ScreenError> {
    use idevice::remote_pairing::{
        connect_tls_psk_tunnel_native, RemotePairingClient, RpPairingSocket,
    };
    let net = |what: &str, e: &dyn std::fmt::Display| ScreenError::Tunnel(format!("{what}: {e}"));
    let open = |addr: std::net::SocketAddr| async move {
        let stream =
            tokio::time::timeout(Duration::from_secs(8), tokio::net::TcpStream::connect(addr))
                .await
                .map_err(|_| ScreenError::NotOnNetwork)?
                .map_err(|_| ScreenError::NotOnNetwork)?;
        // Small writes must not wait for an ACK or a full packet.
        let _ = stream.set_nodelay(true);
        Ok::<_, ScreenError>(stream)
    };

    let stream = open(target.addr).await?;
    let mut client = RemotePairingClient::new(RpPairingSocket::new(stream), "openios");
    let mut pairing = target.record.pairing.clone();
    client
        .attempt_pair_verify()
        .await
        .map_err(|e| ScreenError::PairRejected(e.to_string()))?;
    client
        .validate_pairing(&mut pairing)
        .await
        .map_err(|e| ScreenError::PairRejected(e.to_string()))?;
    let port = client
        .create_tcp_listener()
        .await
        .map_err(|e| net("tunnel request", &e))?;
    debug!("wifi tunnel listener on port {port}");

    let data = open(std::net::SocketAddr::new(target.addr.ip(), port)).await?;
    let tunnel = connect_tls_psk_tunnel_native(data, client.encryption_key())
        .await
        .map_err(|e| net("secure tunnel", &e))?;
    let info = tunnel.info.clone();
    let parse = |text: &str| {
        text.parse::<std::net::IpAddr>()
            .map_err(|e| net("tunnel address", &e))
    };
    let (ours, theirs) = (parse(&info.client_address)?, parse(&info.server_address)?);
    let stream = tunnel.into_inner();
    let mut adapter = idevice::tcp::adapter::Adapter::new(Box::new(stream), ours, theirs);
    adapter.set_mss((info.mtu as usize).saturating_sub(60));
    Ok((adapter, info.server_rsd_port, Box::new(client)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_the_busy_error_are_stable() {
        assert_eq!(ScreenError::IosTooOld("26.0".into()).code(), "OI7047");
        assert_eq!(ScreenError::DdiNotMounted.code(), "OI7048");
        assert_eq!(ScreenError::MediaBusy.code(), "OI7049");
        assert_eq!(ScreenError::StreamEnded.code(), "OI7051");
        let busy = IdeviceError::UnknownErrorType("CoreDevice error 9022".into());
        assert!(matches!(map_start_error(&busy), ScreenError::MediaBusy));
    }

    #[test]
    fn blobs_are_found_anywhere_in_an_answer() {
        let mut inner = plist::Dictionary::new();
        inner.insert("k".into(), plist::Value::Data(vec![1, 2]));
        let mut outer = plist::Dictionary::new();
        outer.insert(
            "a".into(),
            plist::Value::Array(vec![plist::Value::Dictionary(inner)]),
        );
        let v = plist::Value::Dictionary(outer);
        assert_eq!(find_data(&v, "k"), Some(&[1u8, 2][..]));
        assert_eq!(find_data(&v, "x"), None);
    }
}
