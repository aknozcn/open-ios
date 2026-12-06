//! `openios mcp`, driven over stdio through a real process.
//!
//! Every read and the final exit have a deadline, so a stuck server fails the
//! test instead of hanging it.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Generous, so that a loaded machine does not fail the test.
const TIMEOUT: Duration = Duration::from_secs(60);
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);

const HELLO: &str = "struct ContentView: View {
    var body: some View {
        Text(\"Merhaba\")
    }
}
";

const SHADOW: &str = "struct ContentView: View {
    var body: some View {
        Text(\"a\")
            .shadow(radius: 2)
    }
}
";

/// A fresh, empty directory.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create dir");
    dir
}

/// A fresh server root holding `Hello.swift`.
fn hello_root(name: &str) -> PathBuf {
    let root = scratch(name).join("root");
    std::fs::create_dir(&root).expect("create root");
    std::fs::write(root.join("Hello.swift"), HELLO).expect("write source");
    root
}

fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            let entry = entry.expect("dir entry");
            let len = entry.metadata().expect("metadata").len();
            (entry.file_name().to_string_lossy().into_owned(), len)
        })
        .collect();
    entries.sort();
    entries
}

fn server(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_openios"));
    command.arg("mcp").arg("--root").arg(root);
    command
}

/// A running server, killed when dropped.
struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: u64,
    initialized: Value,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Session {
    fn start(root: &Path) -> Self {
        let mut child = server(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn openios");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped stdout");
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut session = Self {
            child,
            stdin,
            lines,
            next_id: 0,
            initialized: Value::Null,
        };
        let id = session.send(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"},
            }),
        );
        session.initialized = session.response(id)["result"].clone();
        session.write(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        session
    }

    fn write(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin is open");
        writeln!(stdin, "{message}").expect("write request");
        stdin.flush().expect("flush request");
    }

    /// Sends a request and returns its id.
    fn send(&mut self, method: &str, params: Value) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// The next line of stdout, which must be a JSON-RPC message.
    fn message(&mut self) -> Value {
        let line = self.lines.recv_timeout(TIMEOUT).expect("no response");
        parse_message(&line)
    }

    fn response(&mut self, id: u64) -> Value {
        loop {
            let message = self.message();
            if message["id"] == id {
                return message;
            }
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        self.response(id)
    }

    /// Calls a tool that must answer with a result.
    fn call(&mut self, tool: &str, arguments: Value) -> Reply {
        let response = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        Reply::from(&response)
    }

    /// Closes stdin: the server must exit cleanly, having written only
    /// JSON-RPC.
    fn finish(mut self) {
        drop(self.stdin.take());
        let end = Instant::now() + EXIT_TIMEOUT;
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("wait for openios") {
                break status;
            }
            assert!(Instant::now() < end, "server did not exit");
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(0));
        while let Ok(line) = self.lines.recv_timeout(EXIT_TIMEOUT) {
            parse_message(&line);
        }
    }
}

fn parse_message(line: &str) -> Value {
    let message: Value = serde_json::from_str(line).expect("stdout line is not JSON");
    assert_eq!(message["jsonrpc"], "2.0", "{line}");
    message
}

/// A tool result.
struct Reply {
    is_error: bool,
    blocks: Vec<Value>,
    text: String,
    envelope: Value,
}

impl Reply {
    fn from(response: &Value) -> Self {
        let result = &response["result"];
        let blocks = result["content"]
            .as_array()
            .unwrap_or_else(|| panic!("no content: {response}"))
            .clone();
        assert!(result.get("structuredContent").is_none());
        assert_eq!(blocks[0]["type"], "text");
        let text = blocks[0]["text"].as_str().expect("text").to_string();
        assert!(!text.contains('\n'));
        let envelope = serde_json::from_str(&text).expect("envelope");
        Self {
            is_error: result["isError"].as_bool().unwrap_or(false),
            blocks,
            text,
            envelope,
        }
    }

    fn assert_failed(&self, code: &str) -> &Value {
        assert!(self.is_error, "{}", self.text);
        assert_eq!(self.blocks.len(), 1);
        assert_eq!(self.envelope["ok"], false);
        assert_eq!(self.envelope["view"], Value::Null);
        let diagnostic = &self.envelope["diagnostics"][0];
        assert_eq!(diagnostic["code"], code, "{}", self.text);
        diagnostic
    }

    /// The pixel size in the header of the image block.
    fn png_size(&self) -> (u32, u32) {
        let image = &self.blocks[1];
        assert_eq!(image["type"], "image");
        assert_eq!(image["mimeType"], "image/png");
        let data = image["data"].as_str().expect("data");
        assert!(data.starts_with("iVBORw0KGgo"));
        let mut header = Vec::new();
        let (mut bits, mut count) = (0u32, 0);
        for c in data.bytes().take(32) {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                _ => 63,
            };
            bits = (bits << 6) | u32::from(value);
            count += 6;
            if count >= 8 {
                count -= 8;
                header.push((bits >> count) as u8);
            }
        }
        let word = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("4 bytes"));
        (word(16), word(20))
    }
}

/// The keys of the envelope appear exactly in this order.
fn assert_keys(reply: &Reply, keys: &[&str]) {
    let object = reply.envelope.as_object().expect("object");
    assert_eq!(object.len(), keys.len(), "{}", reply.text);
    let positions: Vec<_> = keys
        .iter()
        .map(|key| reply.text.find(&format!("\"{key}\":")).expect("key"))
        .collect();
    assert!(positions.is_sorted(), "{}", reply.text);
}

#[test]
fn initialize_and_tool_list() {
    let root = hello_root("list");
    let mut session = Session::start(&root);
    let info = &session.initialized;
    assert_eq!(info["serverInfo"]["name"], "openios");
    assert!(info["capabilities"]["tools"].is_object());
    assert_eq!(info["capabilities"].as_object().map(|o| o.len()), Some(1));
    assert!(info["instructions"]
        .as_str()
        .is_some_and(|s| s.contains("not real iOS")));

    let result = session.request("tools/list", json!({}))["result"].clone();
    let tools = result["tools"].as_array().expect("tools");
    let mut names: Vec<_> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "live_state",
            "preview_diagnostics",
            "preview_layout",
            "preview_render"
        ]
    );
    for tool in tools {
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        for key in ["oneOf", "anyOf", "allOf", "required"] {
            assert!(schema.get(key).is_none(), "{key}");
        }
        assert!(tool.get("outputSchema").is_none());
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["idempotentHint"], true);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
        let mut expected = vec!["device", "path", "source", "view"];
        if tool["name"] == "preview_render" {
            expected.insert(2, "scale");
        }
        if tool["name"] == "live_state" {
            expected = vec!["image", "state_dir"];
        }
        let mut properties: Vec<_> = schema["properties"]
            .as_object()
            .expect("properties")
            .keys()
            .map(String::as_str)
            .collect();
        properties.sort_unstable();
        assert_eq!(properties, expected);
        let description = tool["description"].as_str().expect("description");
        let caveat = if tool["name"] == "preview_diagnostics" {
            "Not a Swift compiler"
        } else {
            "not real iOS"
        };
        assert!(description.contains(caveat), "{description}");
    }

    let snapshot = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mcp/tools-list.json");
    if std::env::var_os("OPENIOS_BLESS").is_some() {
        let json = serde_json::to_string_pretty(&result).expect("encode") + "\n";
        std::fs::create_dir_all(snapshot.parent().expect("parent")).expect("create dir");
        std::fs::write(&snapshot, json).expect("write snapshot");
    }
    let expected = std::fs::read_to_string(&snapshot).expect("read snapshot");
    let expected: Value = serde_json::from_str(&expected).expect("snapshot JSON");
    assert_eq!(result, expected);
    session.finish();
}

#[test]
fn live_state_reads_the_files_of_a_live_session() {
    let root = hello_root("live-state");
    let mut session = Session::start(&root);

    // No session has written anything yet.
    let reply = session.call("live_state", json!({}));
    assert!(reply.is_error, "{}", reply.text);
    assert_eq!(reply.envelope["ok"], false);

    let dir = root.join(".openios-live");
    std::fs::create_dir(&dir).expect("create state dir");
    std::fs::write(
        dir.join("state.json"),
        r#"{"status":"ok","mode":"run","seq":3,"updated_unix_ms":1,"run":{"phase":"running"}}"#,
    )
    .expect("write state");
    std::fs::write(dir.join("screen.png"), b"PNG fake").expect("write screen");
    let before = listing(&dir);

    let reply = session.call("live_state", json!({}));
    assert!(!reply.is_error, "{}", reply.text);
    assert_eq!(reply.blocks.len(), 1);
    assert_eq!(reply.envelope["ok"], true);
    assert_eq!(reply.envelope["state"]["mode"], "run");
    assert_eq!(reply.envelope["state"]["run"]["phase"], "running");
    assert!(reply.envelope["age_ms"].as_u64().is_some());

    let reply = session.call("live_state", json!({"image": true}));
    assert_eq!(reply.blocks.len(), 2);
    assert_eq!(reply.blocks[1]["type"], "image");

    // Only inside the server root, and never UNC or device paths.
    for dir in ["..", r"\\server\share", "NUL"] {
        let reply = session.call("live_state", json!({"state_dir": dir}));
        assert!(reply.is_error, "{dir}: {}", reply.text);
    }
    assert_eq!(listing(&dir), before, "the tool never writes");
    session.finish();
}

#[test]
fn renders_the_login_fixture() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut session = Session::start(&fixtures);
    let reply = session.call("preview_render", json!({"path": "18-login.swift"}));
    assert!(!reply.is_error, "{}", reply.text);
    assert_eq!(reply.blocks.len(), 2);
    assert_eq!(reply.envelope["ok"], true);
    assert!(reply.envelope["view"].is_string());
    assert_eq!(reply.png_size(), (786, 1704));
    session.finish();
}

#[test]
fn render_envelope_and_image() {
    let root = hello_root("render");
    let before = listing(&root);
    let mut session = Session::start(&root);

    for arguments in [json!({"path": "Hello.swift"}), json!({"source": HELLO})] {
        let reply = session.call("preview_render", arguments);
        assert!(!reply.is_error);
        assert_eq!(reply.blocks.len(), 2);
        assert_keys(
            &reply,
            &[
                "ok",
                "device",
                "view",
                "diagnostics",
                "duration_ms",
                "image",
            ],
        );
        assert_eq!(reply.envelope["ok"], true);
        assert_eq!(reply.envelope["view"], "ContentView");
        assert_eq!(
            reply.envelope["device"],
            json!({"name": "iphone-16", "width_pt": 393, "height_pt": 852, "scale": 3})
        );
        assert_eq!(
            reply.envelope["image"],
            json!({"mime_type": "image/png", "width_px": 786, "height_px": 1704, "scale": 2})
        );
        assert_eq!(reply.envelope["diagnostics"], json!([]));
        assert_eq!(reply.png_size(), (786, 1704));
    }

    for (device, scale, size) in [
        ("iphone-16", Some(1), (393, 852)),
        ("iphone-16", Some(3), (1179, 2556)),
        ("iphone-se", None, (750, 1334)),
        ("iphone-se", Some(3), (1125, 2001)),
    ] {
        let mut arguments = json!({"path": "Hello.swift", "device": device});
        if let Some(scale) = scale {
            arguments["scale"] = json!(scale);
        }
        let reply = session.call("preview_render", arguments);
        assert_eq!(reply.png_size(), size, "{device} {scale:?}");
        assert_eq!(reply.envelope["image"]["width_px"], size.0);
        assert_eq!(reply.envelope["image"]["height_px"], size.1);
        let native = if device == "iphone-se" { 2 } else { 3 };
        assert_eq!(reply.envelope["device"]["scale"], native);
    }

    assert_eq!(listing(&root), before);
    session.finish();
}

#[test]
fn source_problems_are_diagnostics() {
    let root = hello_root("problems");
    std::fs::write(root.join("Shadow.swift"), SHADOW).expect("write source");
    let mut session = Session::start(&root);

    let reply = session.call("preview_render", json!({"source": "let x = 1"}));
    let diagnostic = reply.assert_failed("OI1002");
    assert_eq!(diagnostic["file"], "<source>");
    assert_eq!(reply.envelope["image"], Value::Null);
    assert!(reply.text.contains("\"image\":null"));

    for (arguments, file) in [
        (json!({"source": SHADOW}), "<source>"),
        (json!({"path": "Shadow.swift"}), "Shadow.swift"),
    ] {
        let reply = session.call("preview_render", arguments);
        assert!(!reply.is_error);
        let diagnostic = &reply.envelope["diagnostics"][0];
        assert_eq!(diagnostic["severity"], "warning");
        assert_eq!(diagnostic["code"], "OI2002");
        assert_eq!(diagnostic["file"], file);
        assert!(diagnostic["line"].as_u64().is_some_and(|n| n > 1));
        assert!(diagnostic["col"].as_u64().is_some_and(|n| n >= 1));
    }

    let reply = session.call("preview_render", json!({"path": "Missing.swift"}));
    assert_eq!(reply.assert_failed("OI1005")["file"], "Missing.swift");

    let reply = session.call(
        "preview_diagnostics",
        json!({"path": "Hello.swift", "view": "Nope"}),
    );
    reply.assert_failed("OI1002");
    session.finish();
}

#[test]
fn invalid_requests_are_refused() {
    let root = hello_root("invalid");
    let outside = root.parent().expect("parent").join("Outside.swift");
    std::fs::write(&outside, HELLO).expect("write outside");
    std::fs::write(root.join("notes.txt"), HELLO).expect("write notes");
    std::fs::write(root.join("Big.swift"), " ".repeat((1 << 20) + 1)).expect("write big");
    let outside = outside.to_str().expect("utf-8 path");
    let before = listing(&root);
    let mut session = Session::start(&root);

    for (arguments, file) in [
        (json!({"path": "../Outside.swift"}), "../Outside.swift"),
        (json!({"path": outside}), outside),
        (json!({"path": "notes.txt"}), "notes.txt"),
        (json!({"path": "Big.swift"}), "Big.swift"),
        (json!({"path": ""}), "<request>"),
        (json!({"path": "NUL.swift"}), "NUL.swift"),
        (json!({"path": r"\\?\C:\a.swift"}), r"\\?\C:\a.swift"),
        (
            json!({"path": "Hello.swift", "source": HELLO}),
            "Hello.swift",
        ),
        (json!({}), "<request>"),
        (json!({"source": HELLO, "scale": 4}), "<request>"),
        (json!({"path": "Hello.swift", "scale": 0}), "Hello.swift"),
    ] {
        let reply = session.call("preview_render", arguments);
        let diagnostic = reply.assert_failed("OI9005");
        assert_eq!(diagnostic["file"], file);
        assert_eq!(
            (&diagnostic["line"], &diagnostic["col"]),
            (&json!(1), &json!(1))
        );
    }

    let inside = root.join("Hello.swift");
    let inside = inside.to_str().expect("utf-8 path");
    let reply = session.call("preview_render", json!({"path": inside}));
    assert!(!reply.is_error, "{}", reply.text);

    assert_eq!(listing(&root), before);
    session.finish();
}

#[test]
fn layout_matches_the_cli_and_diagnostics_is_minimal() {
    let root = hello_root("layout");
    let out = scratch("layout-cli");
    let status = Command::new(env!("CARGO_BIN_EXE_openios"))
        .arg("preview")
        .arg(root.join("Hello.swift"))
        .arg("-o")
        .arg(out.join("out.png"))
        .arg("--dump-layout")
        .arg(out.join("layout.json"))
        .status()
        .expect("run openios");
    assert!(status.success());
    let dump = std::fs::read_to_string(out.join("layout.json")).expect("read layout");
    let dump: Value = serde_json::from_str(&dump).expect("layout JSON");

    let mut session = Session::start(&root);
    let reply = session.call("preview_layout", json!({"path": "Hello.swift"}));
    assert!(!reply.is_error);
    assert_eq!(reply.blocks.len(), 1);
    assert_keys(
        &reply,
        &["ok", "device", "view", "diagnostics", "duration_ms", "root"],
    );
    assert_eq!(reply.envelope["root"], dump["root"]);
    assert_eq!(reply.envelope["device"], dump["device"]);

    let reply = session.call("preview_layout", json!({"source": "let x = 1"}));
    reply.assert_failed("OI1002");
    assert!(reply.text.contains("\"root\":null"));

    let reply = session.call("preview_diagnostics", json!({"path": "Hello.swift"}));
    assert!(!reply.is_error);
    assert_eq!(reply.blocks.len(), 1);
    assert_keys(
        &reply,
        &["ok", "device", "view", "diagnostics", "duration_ms"],
    );
    session.finish();
}

#[test]
fn rejected_calls_leave_the_server_running() {
    let root = hello_root("rejected");
    let mut session = Session::start(&root);
    for (name, arguments) in [
        ("preview_nothing", json!({})),
        (
            "preview_render",
            json!({"path": "Hello.swift", "device": "ipad"}),
        ),
        ("preview_render", json!({"path": 3})),
        ("preview_layout", json!({"path": "Hello.swift", "scale": 2})),
    ] {
        let response = session.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(
            response.get("error").is_some() || response["result"]["isError"] == true,
            "{response}"
        );
        let reply = session.call("preview_diagnostics", json!({"path": "Hello.swift"}));
        assert!(!reply.is_error);
    }
    session.finish();
}

#[test]
fn concurrent_calls_are_all_answered() {
    let root = hello_root("concurrent");
    let mut session = Session::start(&root);
    let mut pending: Vec<u64> = (0..8)
        .map(|_| {
            session.send(
                "tools/call",
                json!({"name": "preview_render", "arguments": {"path": "Hello.swift"}}),
            )
        })
        .collect();
    while !pending.is_empty() {
        let response = session.message();
        let id = response["id"].as_u64().expect("id");
        let at = pending.iter().position(|p| *p == id).expect("known id");
        pending.remove(at);
        assert_eq!(Reply::from(&response).envelope["ok"], true);
    }
    session.finish();
}

#[test]
fn every_call_reads_the_file_again() {
    let root = hello_root("reread");
    let mut session = Session::start(&root);
    let first = session.call("preview_render", json!({"path": "Hello.swift"}));
    assert_eq!(first.envelope["view"], "ContentView");
    std::fs::write(
        root.join("Hello.swift"),
        HELLO.replace("ContentView", "Other"),
    )
    .expect("rewrite source");
    let second = session.call("preview_render", json!({"path": "Hello.swift"}));
    assert_eq!(second.envelope["view"], "Other");
    assert_ne!(first.blocks[0], second.blocks[0]);
    session.finish();
}

/// Runs a server whose stdin is already closed.
fn run_without_input(root: &Path) -> std::process::Output {
    let mut child = server(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn openios");
    let end = Instant::now() + TIMEOUT;
    while child.try_wait().expect("wait for openios").is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            panic!("server did not exit");
        }
        thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().expect("output")
}

#[test]
fn startup_and_immediate_eof() {
    let root = hello_root("startup");
    let output = run_without_input(&root);
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty());

    for bad in [root.join("nowhere"), root.join("Hello.swift")] {
        let output = run_without_input(&bad);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn deeply_nested_source_does_not_overflow() {
    let root = hello_root("nested");
    let mut session = Session::start(&root);
    let depth = 1000;
    let source = format!(
        "struct A: View {{ var body: some View {{ {}Text(\"a\"){} }} }}",
        "VStack { ".repeat(depth),
        " }".repeat(depth)
    );
    let reply = session.call("preview_diagnostics", json!({"source": source}));
    assert!(!reply.is_error, "{}", reply.text);
    session.finish();
}
