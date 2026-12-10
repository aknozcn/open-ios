//! The connection to the agent: finds the phone, says hello, reads messages
//! and reconnects every second when the link drops.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::state;
use super::wire::{self, FrameHeader, Message, Parser, Status};
use crate::dns;

pub const NOT_FOUND: &str = "OI7040";
pub const WRONG_TOKEN: &str = "OI7041";
pub const PROTOCOL: &str = "OI7042";
pub const LOST: &str = "OI7043";
pub const NO_TOKEN: &str = "OI7044";
pub const AGENT: &str = "OI7045";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The agent sends a status every second; silence for this long is a dead link.
const SILENCE: Duration = Duration::from_secs(6);
const DISCOVERY: Duration = Duration::from_secs(4);
const RETRY: Duration = Duration::from_secs(1);

/// Where to look for the phone and whom to be.
#[derive(Clone)]
pub struct Target {
    pub bundle_id: String,
    pub host: Option<String>,
    pub port: u16,
    /// Overrides the saved token.
    pub token: Option<String>,
    pub fps: u32,
    pub scale: u8,
}

pub enum Event {
    Connected(SocketAddr),
    Frame {
        header: FrameHeader,
        png: Vec<u8>,
    },
    Status(Status, serde_json::Value),
    /// The answer to a `debug` command.
    Debug(String),
    /// A diagnostic: stable code and plain text. The session keeps trying.
    Problem {
        code: &'static str,
        text: String,
    },
}

/// Lets any thread send commands to the phone while it is connected.
#[derive(Clone, Default)]
pub struct Commands {
    stream: Arc<Mutex<Option<TcpStream>>>,
}

impl Commands {
    /// Sends one line (with its newline). False if there is no connection.
    pub fn send(&self, line: &str) -> bool {
        let Ok(mut slot) = self.stream.lock() else {
            return false;
        };
        match slot.as_mut() {
            Some(stream) => stream.write_all(line.as_bytes()).is_ok(),
            None => false,
        }
    }

    fn set(&self, stream: Option<TcpStream>) {
        if let Ok(mut slot) = self.stream.lock() {
            *slot = stream;
        }
    }
}

pub struct Session {
    pub events: Receiver<Event>,
    pub sender: Commands,
    stop: Arc<AtomicBool>,
}

impl Session {
    pub fn start(target: Target) -> Self {
        let (tx, events) = mpsc::channel();
        let sender = Commands::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (sender.clone(), stop.clone());
        std::thread::spawn(move || run(&target, &tx, &s, &st));
        Self {
            events,
            sender,
            stop,
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.sender.set(None);
    }
}

fn run(target: &Target, tx: &Sender<Event>, sender: &Commands, stop: &AtomicBool) {
    let mut last_problem = String::new();
    // The same trouble is reported once, not every second.
    fn say(last: &mut String, tx: &Sender<Event>, code: &'static str, text: String) {
        let key = format!("{code} {text}");
        if key != *last {
            *last = key;
            let _ = tx.send(Event::Problem { code, text });
        }
    }
    while !stop.load(Ordering::SeqCst) {
        let token = target
            .token
            .clone()
            .or_else(|| state::load_token(&target.bundle_id));
        let Some(token) = token else {
            let text = format!(
                "no mirror token for {}: build and run the app with `openios run ... --mirror` first",
                target.bundle_id
            );
            say(&mut last_problem, tx, NO_TOKEN, text);
            sleep(stop, RETRY);
            continue;
        };
        match connect(target) {
            Some((stream, addr)) => {
                last_problem.clear();
                let ended = talk(target, &token, stream, addr, tx, sender, stop);
                sender.set(None);
                if let Some((code, text)) = ended {
                    say(&mut last_problem, tx, code, text);
                }
            }
            None => say(&mut last_problem, tx, NOT_FOUND, not_found(target)),
        }
        sleep(stop, RETRY);
    }
}

fn not_found(target: &Target) -> String {
    match &target.host {
        Some(host) => format!(
            "nothing answers at {host}:{}: is the app running on the phone, on the same Wi-Fi?",
            target.port
        ),
        None => format!(
            "{} was not found on the network: open the app on the phone (built with --mirror), \
             stay on the same Wi-Fi, allow Local Network access, or pass --host <phone IP>",
            target.bundle_id
        ),
    }
}

fn sleep(stop: &AtomicBool, total: Duration) {
    let step = Duration::from_millis(50);
    let mut left = total;
    while left > Duration::ZERO && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(step.min(left));
        left = left.saturating_sub(step);
    }
}

fn try_connect(addr: SocketAddr) -> Option<TcpStream> {
    let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok()?;
    let _ = stream.set_nodelay(true);
    Some(stream)
}

/// A connection to the agent: `--host`, else the address that worked last,
/// else whatever mDNS finds.
fn connect(target: &Target) -> Option<(TcpStream, SocketAddr)> {
    if let Some(host) = &target.host {
        return (host.as_str(), target.port)
            .to_socket_addrs()
            .ok()?
            .find_map(|addr| try_connect(addr).map(|s| (s, addr)));
    }
    if let Some(addr) = state::load_last(&target.bundle_id) {
        if let Some(stream) = try_connect(addr) {
            return Some((stream, addr));
        }
    }
    let found = dns::discover(Some(&target.bundle_id), DISCOVERY).ok()?;
    found
        .iter()
        .filter(|s| same_instance(&s.instance, &target.bundle_id) && s.port != 0)
        .flat_map(|s| s.addrs.iter().map(|ip| SocketAddr::from((*ip, s.port))))
        .find_map(|addr| try_connect(addr).map(|s| (s, addr)))
}

/// The agent shortens long bundle ids to 60 characters in its Bonjour name.
fn same_instance(instance: &str, bundle_id: &str) -> bool {
    instance == bundle_id || (instance.len() >= 60 && bundle_id.starts_with(instance))
}

type Ended = Option<(&'static str, String)>;

/// Runs one connection until it ends; says why if the user should know.
fn talk(
    target: &Target,
    token: &str,
    mut stream: TcpStream,
    addr: SocketAddr,
    tx: &Sender<Event>,
    sender: &Commands,
    stop: &AtomicBool,
) -> Ended {
    let start = format!(
        "{}fps {}\nscale {}\n",
        wire::hello(token),
        target.fps,
        target.scale
    );
    if stream.write_all(start.as_bytes()).is_err() {
        return Some((LOST, "the connection closed while saying hello".into()));
    }
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let Ok(writer) = stream.try_clone() else {
        return Some((LOST, "cannot share the connection".into()));
    };
    sender.set(Some(writer));
    let _ = tx.send(Event::Connected(addr));
    if target.host.is_none() {
        state::save_last(&target.bundle_id, addr);
    }

    let mut parser = Parser::default();
    let mut buf = vec![0u8; 64 * 1024];
    let mut silent = Duration::ZERO;
    let mut rejected: Ended = None;
    while !stop.load(Ordering::SeqCst) {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                silent = Duration::ZERO;
                match parser.feed(&buf[..n]) {
                    Ok(messages) => {
                        for message in messages {
                            if let Some(problem) = deliver(message, tx) {
                                rejected = Some(problem);
                            }
                        }
                    }
                    Err(why) => return Some((PROTOCOL, why)),
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                silent += Duration::from_millis(500);
                if silent >= SILENCE {
                    return Some((LOST, "the phone stopped answering".into()));
                }
            }
            Err(e) => return Some((LOST, format!("the connection broke: {e}"))),
        }
    }
    rejected.or_else(|| {
        (!stop.load(Ordering::SeqCst)).then(|| (LOST, "the phone closed the connection".into()))
    })
}

/// Passes a message on; returns the problem if the agent refused us.
fn deliver(message: Message, tx: &Sender<Event>) -> Ended {
    match message.kind {
        wire::KIND_FRAME => {
            if let Some((header, png)) = wire::parse_frame(&message.payload) {
                let _ = tx.send(Event::Frame {
                    header,
                    png: png.to_vec(),
                });
            }
            None
        }
        wire::KIND_STATUS => {
            let json = String::from_utf8_lossy(&message.payload);
            if let Some((status, raw)) = wire::parse_status(&json) {
                let _ = tx.send(Event::Status(status, raw));
            }
            None
        }
        wire::KIND_DEBUG => {
            let _ = tx.send(Event::Debug(
                String::from_utf8_lossy(&message.payload).into_owned(),
            ));
            None
        }
        wire::KIND_ERROR => {
            let text = String::from_utf8_lossy(&message.payload).into_owned();
            let (code, plain) = classify(&text);
            let _ = tx.send(Event::Problem { code, text: plain });
            // The agent closes the connection after an auth or protocol error.
            matches!(code, WRONG_TOKEN | PROTOCOL).then(|| (code, "refused by the app".to_string()))
        }
        _ => None,
    }
}

/// Maps the agent's `"<kind>: <text>"` error to a diagnostic code.
pub fn classify(text: &str) -> (&'static str, String) {
    let (kind, rest) = text.split_once(':').unwrap_or(("", text));
    let rest = rest.trim();
    match kind {
        "auth" => (
            WRONG_TOKEN,
            format!("the app refused this PC ({rest}): rebuild with --mirror, or check the token"),
        ),
        "protocol" => (
            PROTOCOL,
            format!("protocol mismatch ({rest}): update openios or rebuild the app with --mirror"),
        ),
        _ => (AGENT, text.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_errors_get_codes() {
        assert_eq!(classify("auth: wrong token").0, WRONG_TOKEN);
        assert_eq!(
            classify("protocol: this app speaks version 2, not 1").0,
            PROTOCOL
        );
        let (code, text) = classify("selector: _touchesEvent is missing");
        assert_eq!(code, AGENT);
        assert!(text.contains("_touchesEvent"));
    }

    #[test]
    fn long_bundle_ids_match_their_shortened_instance() {
        let long = "com.example.".to_string() + &"a".repeat(60);
        assert!(same_instance(&long[..60], &long));
        assert!(same_instance("com.x", "com.x"));
        assert!(!same_instance("com.x", "com.y"));
        assert!(!same_instance("com", "com.x"));
    }

    #[test]
    fn talks_to_a_fake_agent_and_reads_its_messages() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let agent = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut seen = Vec::new();
            let mut buf = [0u8; 256];
            while !seen.ends_with(b"scale 2\n") {
                let n = conn.read(&mut buf).unwrap();
                seen.extend_from_slice(&buf[..n]);
            }
            let status = br#"{"appState":"active","app":"Demo","fps":5,"renderMs":1.5,"width":10,"height":20}"#;
            let mut out = vec![b'S'];
            out.extend_from_slice(&(status.len() as u32).to_be_bytes());
            out.extend_from_slice(status);
            let frame = [0, 10, 0, 20, 2, 1, 2, 3];
            out.push(b'F');
            out.extend_from_slice(&(frame.len() as u32).to_be_bytes());
            out.extend_from_slice(&frame);
            conn.write_all(&out).unwrap();
            String::from_utf8(seen).unwrap()
        });
        let target = Target {
            bundle_id: "com.test.fake".into(),
            host: Some("127.0.0.1".into()),
            port,
            token: Some("tok".into()),
            fps: 10,
            scale: 2,
        };
        let session = Session::start(target);
        let mut got_frame = false;
        let mut got_status = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline && !(got_frame && got_status) {
            match session.events.recv_timeout(Duration::from_millis(200)) {
                Ok(Event::Frame { header, png }) => {
                    assert_eq!((header.width_pt, header.height_pt), (10, 20));
                    assert_eq!(png, [1, 2, 3]);
                    got_frame = true;
                }
                Ok(Event::Status(status, _)) => {
                    assert_eq!(status.app, "Demo");
                    got_status = true;
                }
                _ => {}
            }
        }
        session.stop();
        assert!(got_frame && got_status);
        assert_eq!(agent.join().unwrap(), "hello tok 1\nfps 10\nscale 2\n");
    }
}
