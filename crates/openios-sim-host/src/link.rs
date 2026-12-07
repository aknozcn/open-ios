//! The two ends of the pipe (see `openios_engine::pipe` for what travels on it).
//!
//! The transport is a TCP connection on `127.0.0.1` with a port the OS picks:
//! the app's own `stdout`/`stderr` stay free for the user's `print`, and the
//! window process needs no extra Windows API. The window process listens; the
//! app connects with the address and a one-time token from its environment
//! (`OPENIOS_SIM_PIPE`, `OPENIOS_SIM_PIPE_TOKEN`) and proves it with a hello.
//! Only loopback is bound, and a connection that does not start with a valid
//! hello is dropped. The window process answers a good hello with its own, and
//! the app waits for it: a peer on another protocol number or another engine
//! build ends the connection with a message for the user (no partial
//! compatibility).

use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use openios_engine::pipe::{
    AppMsg, Frame, Hello, HostMsg, PipeError, StatePhase, FLAG_WANTS_TICKS,
};

/// `host:port` of the window process's listener.
pub const ENV_PIPE: &str = "OPENIOS_SIM_PIPE";
/// The one-time token the app must send in its hello.
pub const ENV_TOKEN: &str = "OPENIOS_SIM_PIPE_TOKEN";

/// How long a connection has to send its hello.
const HELLO_WAIT: Duration = Duration::from_secs(5);

/// A random token without a random-number crate: the standard hasher is
/// seeded from the OS for every `RandomState`.
fn random_token() -> String {
    let state = std::collections::hash_map::RandomState::new();
    let mut text = String::new();
    for round in 0..2u64 {
        let mut hasher = state.build_hasher();
        hasher.write_u64(round);
        hasher.write_u32(std::process::id());
        text.push_str(&format!("{:016x}", hasher.finish()));
    }
    text
}

/// What the app reported when it saved its state: kept, lost, skipped.
pub type StateCounts = (u32, u32, u32);

/// What the window process hears from one app connection.
#[derive(Debug, Clone, PartialEq)]
pub enum LinkEvent {
    /// The app said hello (right protocol, right build, right token).
    Connected {
        pid: u32,
    },
    Msg(AppMsg),
    /// The connection ended; the text says why (empty for a clean end).
    Closed(String),
}

/// A listening socket and the token it expects.
pub struct Listener {
    listener: TcpListener,
    token: String,
}

impl Listener {
    pub fn bind() -> std::io::Result<Self> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
        Ok(Self {
            listener,
            token: random_token(),
        })
    }

    /// The environment that makes an app connect here.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let addr = self
            .listener
            .local_addr()
            .map_or_else(|_| String::new(), |a| a.to_string());
        vec![(ENV_PIPE, addr), (ENV_TOKEN, self.token.clone())]
    }

    #[cfg(test)]
    pub fn addr(&self) -> SocketAddr {
        self.listener.local_addr().expect("bound")
    }

    #[cfg(test)]
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// The window process's side of one app: send input, wait for the saved state.
pub struct HostLink {
    writer: Arc<Mutex<Option<TcpStream>>>,
    stop: Arc<AtomicBool>,
    saved: Arc<(Mutex<Option<StateCounts>>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl HostLink {
    /// Waits up to `wait` for the app to connect, then reads its messages on a
    /// thread and hands every event to `sink`. Never blocks the caller.
    pub fn start(
        listener: Listener,
        wait: Duration,
        sink: impl Fn(LinkEvent) + Send + 'static,
    ) -> Self {
        let writer: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let saved: Arc<(Mutex<Option<StateCounts>>, Condvar)> =
            Arc::new((Mutex::new(None), Condvar::new()));
        let thread = {
            let (writer, stop, saved) = (writer.clone(), stop.clone(), saved.clone());
            std::thread::Builder::new()
                .name("openios-pipe-host".into())
                .spawn(move || serve(listener, wait, &sink, &writer, &stop, &saved))
                .ok()
        };
        Self {
            writer,
            stop,
            saved,
            thread,
        }
    }

    /// Sends `msg`. False when the app is not connected (or gone).
    pub fn send(&self, msg: &HostMsg) -> bool {
        let Ok(bytes) = msg.encode() else {
            return false;
        };
        let Ok(mut slot) = self.writer.lock() else {
            return false;
        };
        match slot.as_mut() {
            Some(stream) => stream.write_all(&bytes).is_ok(),
            None => false,
        }
    }

    /// Waits until the app reports that it saved its state.
    pub fn wait_saved(&self, timeout: Duration) -> Option<StateCounts> {
        let (lock, cvar) = &*self.saved;
        let guard = lock.lock().ok()?;
        let (guard, _) = cvar
            .wait_timeout_while(guard, timeout, |counts| counts.is_none())
            .ok()?;
        *guard
    }

    /// Asks the app to write its state snapshot and waits for its report. The
    /// app keeps running. `None` when it does not answer in time.
    pub fn request_save(&self, timeout: Duration) -> Option<StateCounts> {
        if let Ok(mut slot) = self.saved.0.lock() {
            *slot = None;
        }
        if !self.send(&HostMsg::SaveState) {
            return None;
        }
        self.wait_saved(timeout)
    }

    /// Ends the connection (the app sees it as the window closing).
    pub fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(slot) = self.writer.lock() {
            if let Some(stream) = slot.as_ref() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for HostLink {
    fn drop(&mut self) {
        self.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    listener: Listener,
    wait: Duration,
    sink: &(impl Fn(LinkEvent) + Send),
    writer: &Mutex<Option<TcpStream>>,
    stop: &AtomicBool,
    saved: &(Mutex<Option<StateCounts>>, Condvar),
) {
    let Listener { listener, token } = listener;
    if listener.set_nonblocking(true).is_err() {
        sink(LinkEvent::Closed("cannot listen for the app".into()));
        return;
    }
    let end = Instant::now() + wait;
    let (mut stream, pid) = loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(HELLO_WAIT));
                // Garbage or anything but a hello: keep listening until the
                // time is up.
                if let Ok(AppMsg::Hello(hello)) = AppMsg::read(&mut stream) {
                    match hello.check_app(&token) {
                        Ok(pid) => {
                            // Answer before anything else, so the app can
                            // check us too.
                            let reply = HostMsg::Hello(Hello::new("")).encode();
                            if reply.is_ok_and(|bytes| stream.write_all(&bytes).is_ok()) {
                                break (stream, pid);
                            }
                        }
                        // Our app, but built for another protocol or engine:
                        // tell it who we are and tell the user why.
                        Err(error @ (PipeError::Version(_) | PipeError::Build(_))) => {
                            if let Ok(bytes) = HostMsg::Hello(Hello::new("")).encode() {
                                let _ = stream.write_all(&bytes);
                            }
                            sink(LinkEvent::Closed(error.to_string()));
                            return;
                        }
                        // Not our app (wrong token): keep listening.
                        Err(_) => {}
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= end {
                    sink(LinkEvent::Closed("the app did not connect in time".into()));
                    return;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            Err(e) => {
                sink(LinkEvent::Closed(format!("cannot accept the app: {e}")));
                return;
            }
        }
    };
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_nodelay(true);
    if let Ok(clone) = stream.try_clone() {
        if let Ok(mut slot) = writer.lock() {
            *slot = Some(clone);
        }
    }
    sink(LinkEvent::Connected { pid });
    loop {
        match AppMsg::read(&mut stream) {
            Ok(msg) => {
                if let AppMsg::State {
                    phase: StatePhase::Save,
                    kept,
                    lost,
                    skipped,
                } = &msg
                {
                    let (lock, cvar) = saved;
                    if let Ok(mut slot) = lock.lock() {
                        *slot = Some((*kept, *lost, *skipped));
                        cvar.notify_all();
                    }
                }
                let bye = msg == AppMsg::Bye;
                sink(LinkEvent::Msg(msg));
                if bye {
                    sink(LinkEvent::Closed(String::new()));
                    break;
                }
            }
            Err(PipeError::Closed) => {
                sink(LinkEvent::Closed(String::new()));
                break;
            }
            Err(error) => {
                if !stop.load(Ordering::SeqCst) {
                    sink(LinkEvent::Closed(error.to_string()));
                }
                break;
            }
        }
    }
    if let Ok(mut slot) = writer.lock() {
        *slot = None;
    }
}

/// The app's side: sends frames and reports, hands input to a handler.
pub struct AppLink {
    writer: Mutex<TcpStream>,
    seq: AtomicU64,
    handled: AtomicU32,
    /// Window-clock times of the input messages not yet acknowledged, oldest
    /// first (0 for one that carries no time).
    pending: Arc<Mutex<VecDeque<u64>>>,
    /// The window-clock time of the newest input message acknowledged.
    handled_time: AtomicU64,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// Most input times kept for an app that never acknowledges.
const MAX_PENDING: usize = 4096;

impl AppLink {
    /// Connects to `addr` (`host:port`), says hello with `token`, and reads
    /// the window process's messages on a thread: each goes to `handler`. When
    /// the connection ends `handler` gets [`HostMsg::Close`] once, so an app
    /// whose window process died ends too.
    pub fn connect(
        addr: &str,
        token: &str,
        handler: impl Fn(HostMsg) + Send + 'static,
    ) -> std::io::Result<Self> {
        let addr: SocketAddr = addr
            .parse()
            .map_err(|_| std::io::Error::other("the pipe address is not host:port"))?;
        if !addr.ip().is_loopback() {
            return Err(std::io::Error::other("the pipe address is not loopback"));
        }
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
        stream.set_nodelay(true)?;
        let hello = AppMsg::Hello(Hello::new(token))
            .encode()
            .map_err(std::io::Error::other)?;
        stream.write_all(&hello)?;
        // The window process answers with its own hello: both must be the same
        // protocol and engine build.
        stream.set_read_timeout(Some(HELLO_WAIT))?;
        match HostMsg::read(&mut stream) {
            Ok(HostMsg::Hello(host)) => host.check_compatible().map_err(std::io::Error::other)?,
            Ok(_) => {
                return Err(std::io::Error::other(
                    "the window process did not say hello",
                ))
            }
            Err(e) => return Err(std::io::Error::other(e)),
        }
        stream.set_read_timeout(None)?;
        let mut reader = stream.try_clone()?;
        let pending: Arc<Mutex<VecDeque<u64>>> = Arc::new(Mutex::new(VecDeque::new()));
        let queue = pending.clone();
        let thread = std::thread::Builder::new()
            .name("openios-pipe-app".into())
            .spawn(move || {
                while let Ok(msg) = HostMsg::read(&mut reader) {
                    // Every message the runtime acknowledges (all but a close
                    // and a request) leaves its window time behind, in order.
                    let time = match &msg {
                        HostMsg::Pointer { time_us, .. } => Some(*time_us),
                        HostMsg::Text(_) | HostMsg::SaveState => Some(0),
                        _ => None,
                    };
                    if let (Some(time), Ok(mut queue)) = (time, queue.lock()) {
                        if queue.len() >= MAX_PENDING {
                            queue.pop_front();
                        }
                        queue.push_back(time);
                    }
                    handler(msg);
                }
                handler(HostMsg::Close);
            })?;
        Ok(Self {
            writer: Mutex::new(stream),
            seq: AtomicU64::new(0),
            handled: AtomicU32::new(0),
            pending,
            handled_time: AtomicU64::new(0),
            thread: Mutex::new(Some(thread)),
        })
    }

    pub fn send(&self, msg: &AppMsg) -> bool {
        let Ok(bytes) = msg.encode() else {
            return false;
        };
        match self.writer.lock() {
            Ok(mut stream) => stream.write_all(&bytes).is_ok(),
            Err(_) => false,
        }
    }

    /// The window-clock time a frame made now answers to: the oldest input
    /// message still being handled, else the newest one handled (0 before any).
    /// The app never reads a clock of its own for what is on screen.
    fn frame_time(&self) -> u64 {
        let front = self
            .pending
            .lock()
            .ok()
            .and_then(|queue| queue.front().copied());
        front.unwrap_or_else(|| self.handled_time.load(Ordering::SeqCst))
    }

    /// Sends one display list as the next frame.
    pub fn send_frame(&self, list: Vec<u8>) -> bool {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(&AppMsg::Frame(Frame::with_list(
            seq,
            self.frame_time(),
            list,
        )))
    }

    /// Sends a display list that still has its scroll regions, with the
    /// `SCRL` bytes that describe them: the window process scrolls it.
    /// `wants_ticks` asks the window for a [`HostMsg::Tick`]: the scene animates.
    pub fn send_scroll_frame(&self, list: Vec<u8>, scroll: Vec<u8>, wants_ticks: bool) -> bool {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let mut frame = Frame::with_scroll(seq, self.frame_time(), list, scroll);
        if wants_ticks {
            frame.flags |= FLAG_WANTS_TICKS;
        }
        self.send(&AppMsg::Frame(frame))
    }

    /// Reports one more input message as handled.
    pub fn ack_input(&self) -> bool {
        if let Some(time) = self.pending.lock().ok().and_then(|mut q| q.pop_front()) {
            self.handled_time.store(time, Ordering::SeqCst);
        }
        let count = self.handled.fetch_add(1, Ordering::SeqCst) + 1;
        self.send(&AppMsg::Handled { count })
    }

    /// Says goodbye and ends the connection; the reader thread is joined.
    pub fn close(&self) {
        let _ = self.send(&AppMsg::Bye);
        if let Ok(stream) = self.writer.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let thread = self.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(thread) = thread {
            if thread.thread().id() != std::thread::current().id() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openios_engine::pipe::{PointerPhase, Request};
    use std::sync::mpsc;

    fn host(
        wait: Duration,
    ) -> (
        HostLink,
        mpsc::Receiver<LinkEvent>,
        Vec<(&'static str, String)>,
    ) {
        let listener = Listener::bind().unwrap();
        let env = listener.env();
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let link = HostLink::start(listener, wait, move |event| {
            let _ = tx.lock().unwrap().send(event);
        });
        (link, rx, env)
    }

    fn env_of(env: &[(&'static str, String)], key: &str) -> String {
        env.iter().find(|(k, _)| *k == key).unwrap().1.clone()
    }

    fn list_of(event: LinkEvent) -> (u64, u64, Vec<u8>) {
        match event {
            LinkEvent::Msg(AppMsg::Frame(frame)) => {
                let list = frame.list().expect("a display list").to_vec();
                (frame.seq, frame.time_us, list)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn frames_and_input_cross_the_pipe() {
        let (link, events, env) = host(Duration::from_secs(5));
        let (msg_tx, msgs) = mpsc::channel();
        let msg_tx = Mutex::new(msg_tx);
        let app = AppLink::connect(
            &env_of(&env, ENV_PIPE),
            &env_of(&env, ENV_TOKEN),
            move |m| {
                let _ = msg_tx.lock().unwrap().send(m);
            },
        )
        .unwrap();
        let first = events.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(first, LinkEvent::Connected { pid } if pid == std::process::id()));
        assert!(app.send_frame(b"OIDL1".to_vec()));
        assert!(app.send_frame(b"OIDL2".to_vec()));
        assert!(app.ack_input());
        for (want_seq, want) in [(1, b"OIDL1"), (2, b"OIDL2")] {
            let (seq, time_us, list) =
                list_of(events.recv_timeout(Duration::from_secs(5)).unwrap());
            assert_eq!((seq, time_us, list.as_slice()), (want_seq, 0, &want[..]));
        }
        assert_eq!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            LinkEvent::Msg(AppMsg::Handled { count: 1 })
        );
        // Input goes the other way.
        let down = HostMsg::Pointer {
            phase: PointerPhase::Down,
            x: 1.0,
            y: 2.0,
            seq: 1,
            time_us: 7_000,
        };
        assert!(link.send(&down));
        assert!(link.send(&HostMsg::Request {
            id: 4,
            what: Request::Dump
        }));
        assert_eq!(msgs.recv_timeout(Duration::from_secs(5)).unwrap(), down);
        assert!(matches!(
            msgs.recv_timeout(Duration::from_secs(5)).unwrap(),
            HostMsg::Request { id: 4, .. }
        ));
        // A frame made while the event is being handled carries its window
        // time; after the ack it keeps the time of the last handled event.
        assert!(app.send_frame(vec![3]));
        assert_eq!(
            list_of(events.recv_timeout(Duration::from_secs(5)).unwrap()).1,
            7_000
        );
        assert!(app.ack_input());
        assert!(app.send_frame(vec![4]));
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            LinkEvent::Msg(AppMsg::Handled { count: 2 })
        ));
        assert_eq!(
            list_of(events.recv_timeout(Duration::from_secs(5)).unwrap()).1,
            7_000
        );
        // A save report wakes `wait_saved`.
        assert!(link.wait_saved(Duration::from_millis(20)).is_none());
        assert!(app.send(&AppMsg::State {
            phase: StatePhase::Save,
            kept: 5,
            lost: 0,
            skipped: 1
        }));
        assert_eq!(link.wait_saved(Duration::from_secs(5)), Some((5, 0, 1)));
        // The app leaving is a clean close; so is the window process leaving.
        app.close();
        loop {
            match events.recv_timeout(Duration::from_secs(5)).unwrap() {
                LinkEvent::Closed(why) => {
                    assert!(why.is_empty(), "{why}");
                    break;
                }
                LinkEvent::Msg(_) => {}
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            msgs.recv_timeout(Duration::from_secs(5)).unwrap(),
            HostMsg::Close
        );
    }

    #[test]
    fn a_wrong_token_is_dropped_and_the_right_app_still_connects() {
        let (link, events, env) = host(Duration::from_secs(5));
        let addr = env_of(&env, ENV_PIPE);
        // An impostor with the wrong token never gets the window's hello.
        assert!(AppLink::connect(&addr, "not-the-token", |_| {}).is_err());
        // Garbage bytes on another connection.
        let mut raw = TcpStream::connect(&addr).unwrap();
        raw.write_all(&[0xff; 64]).unwrap();
        let real = AppLink::connect(&addr, &env_of(&env, ENV_TOKEN), |_| {}).unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            LinkEvent::Connected { .. }
        ));
        assert!(real.send_frame(vec![1]));
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            LinkEvent::Msg(AppMsg::Frame(_))
        ));
        real.close();
        drop(link);
    }

    #[test]
    fn no_app_means_a_closed_event_after_the_wait() {
        let (_link, events, _env) = host(Duration::from_millis(60));
        match events.recv_timeout(Duration::from_secs(5)).unwrap() {
            LinkEvent::Closed(why) => assert!(why.contains("did not connect"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_peer_that_sends_bad_bytes_ends_the_connection_without_a_panic() {
        let (_link, events, env) = host(Duration::from_secs(5));
        // Connect like an app, then send a message with an unknown type.
        let mut stream = TcpStream::connect(env_of(&env, ENV_PIPE)).unwrap();
        let mut hello = Hello::new(&env_of(&env, ENV_TOKEN));
        hello.pid = 1;
        stream
            .write_all(&AppMsg::Hello(hello).encode().unwrap())
            .unwrap();
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(5)).unwrap(),
            LinkEvent::Connected { pid: 1 }
        ));
        stream.write_all(&[0, 0, 0, 0, 0xee, 0x7f, 0, 0]).unwrap();
        match events.recv_timeout(Duration::from_secs(5)).unwrap() {
            LinkEvent::Closed(why) => assert!(why.contains("unknown message type"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_app_on_another_protocol_or_build_is_refused_with_a_message() {
        for (name, bad) in [
            (
                "protocol",
                Hello {
                    proto: 1,
                    ..Hello::new("")
                },
            ),
            (
                "build",
                Hello {
                    engine_build: openios_engine::pipe::engine_build() ^ 0xff,
                    ..Hello::new("")
                },
            ),
        ] {
            let (_link, events, env) = host(Duration::from_secs(5));
            let mut stream = TcpStream::connect(env_of(&env, ENV_PIPE)).unwrap();
            let hello = Hello {
                token: env_of(&env, ENV_TOKEN),
                ..bad
            };
            stream
                .write_all(&AppMsg::Hello(hello).encode().unwrap())
                .unwrap();
            match events.recv_timeout(Duration::from_secs(5)).unwrap() {
                LinkEvent::Closed(why) => assert!(why.contains("rebuild"), "{name}: {why}"),
                other => panic!("{name}: {other:?}"),
            }
            // The window still said who it is, so the app can say why too.
            assert!(matches!(HostMsg::read(&mut stream), Ok(HostMsg::Hello(_))));
        }
    }

    #[test]
    fn the_app_refuses_a_non_loopback_address() {
        assert!(AppLink::connect("8.8.8.8:80", "t", |_| {}).is_err());
        assert!(AppLink::connect("nonsense", "t", |_| {}).is_err());
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(random_token(), random_token());
        let listener = Listener::bind().unwrap();
        assert!(listener.addr().ip().is_loopback());
        assert_eq!(listener.token().len(), 32);
    }
}
