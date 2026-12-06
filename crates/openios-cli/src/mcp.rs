//! `openios mcp`: an MCP server on stdin/stdout with read-only preview tools.
//!
//! Stdout carries only JSON-RPC; nothing else in this path may print to it.
//! Previews are an approximation of SwiftUI, not real iOS.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use openios_preview::{
    render_source, Device, DeviceInfo, Diagnostic, Options, RenderOutput, INTERNAL_ERROR,
    INVALID_REQUEST,
};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::service::ServerInitializeError;
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler, ServiceExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::Semaphore;

use crate::base64;
use crate::dump;
use crate::report::Entry;

/// Longest a call may take, waiting for its turn included.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Largest source, from a file or inline.
const MAX_SOURCE_BYTES: u64 = 1 << 20;
const DEFAULT_RENDER_SCALE: u8 = 2;
/// The engine recurses once or more per nesting level and a stack overflow
/// cannot be caught, so render threads get far more than the default 2 MiB.
const RENDER_STACK_BYTES: usize = 64 << 20;
/// File label of inline source.
const SOURCE_LABEL: &str = "<source>";
/// File label of a request that names no file.
const REQUEST_LABEL: &str = "<request>";

const INSTRUCTIONS: &str =
    "OpenIOS renders a subset of SwiftUI approximately. It is not real iOS. \
Edit the file, call preview_diagnostics, then preview_render.";

#[derive(Debug, Clone, Copy, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars", inline)]
enum DeviceArg {
    #[serde(rename = "iphone-16")]
    Iphone16,
    #[serde(rename = "iphone-se")]
    IphoneSe,
}

impl From<DeviceArg> for Device {
    fn from(arg: DeviceArg) -> Self {
        match arg {
            DeviceArg::Iphone16 => Device::Iphone16,
            DeviceArg::IphoneSe => Device::IphoneSe,
        }
    }
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
struct RenderArgs {
    /// `.swift` file, relative to the server root or absolute inside it. Pass either `path` or `source`.
    path: Option<String>,
    /// Inline Swift source, at most 1 MiB. Pass either `path` or `source`.
    source: Option<String>,
    /// View struct to preview (default: the first `struct X: View`).
    view: Option<String>,
    /// Device to emulate (default: iphone-16).
    device: Option<DeviceArg>,
    /// Image pixels per point, 1 to 3 (default: 2).
    #[schemars(range(min = 1, max = 3))]
    scale: Option<u8>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
struct SourceArgs {
    /// `.swift` file, relative to the server root or absolute inside it. Pass either `path` or `source`.
    path: Option<String>,
    /// Inline Swift source, at most 1 MiB. Pass either `path` or `source`.
    source: Option<String>,
    /// View struct to preview (default: the first `struct X: View`).
    view: Option<String>,
    /// Device to emulate (default: iphone-16).
    device: Option<DeviceArg>,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars")]
struct LiveArgs {
    /// Folder `openios live` writes its state files to, relative to the server root or absolute inside it (default: `.openios-live`).
    state_dir: Option<String>,
    /// Also return `screen.png`, the picture the live window shows (default: false).
    image: Option<bool>,
}

/// Folder of the state files of `openios live`, under the server root.
const LIVE_STATE_DIR: &str = ".openios-live";
/// Largest `state.json` or `screen.png` that is read.
const MAX_LIVE_BYTES: u64 = 8 << 20;

/// What `live_state` returns: the state of a running `openios live` session.
fn live_state_result(root: &Path, args: &LiveArgs) -> CallToolResult {
    let fail = |message: String| {
        let text = json!({ "ok": false, "error": message }).to_string();
        CallToolResult::error(vec![ContentBlock::text(text)])
    };
    let dir = args.state_dir.as_deref().unwrap_or(LIVE_STATE_DIR);
    if dir.is_empty() || is_unc_or_device(dir) {
        return fail("state_dir is empty, or a UNC or device path".into());
    }
    let Ok(canonical) = fs::canonicalize(root.join(dir)) else {
        return fail(format!(
            "no live session wrote {dir} (start one with 'openios live <folder> --run')"
        ));
    };
    if !canonical.starts_with(root) {
        return fail("state_dir is outside the server root".into());
    }
    let read = |name: &str| -> Result<Vec<u8>, String> {
        let file = canonical.join(name);
        let len = fs::metadata(&file)
            .map_err(|_| format!("{name} is not there yet"))?
            .len();
        if len > MAX_LIVE_BYTES {
            return Err(format!("{name} is larger than 8 MiB"));
        }
        fs::read(&file).map_err(|e| format!("cannot read {name}: {e}"))
    };
    let state: serde_json::Value = match read("state.json")
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| format!("state.json: {e}")))
    {
        Ok(state) => state,
        Err(message) => return fail(message),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let age_ms = state["updated_unix_ms"]
        .as_u64()
        .map(|updated| now.saturating_sub(updated));
    let text = json!({
        "ok": true,
        "state_dir": canonical.display().to_string(),
        "age_ms": age_ms,
        "state": state,
    })
    .to_string();
    let mut blocks = vec![ContentBlock::text(text)];
    if args.image == Some(true) {
        match read("screen.png") {
            Ok(png) => blocks.push(ContentBlock::image(base64::encode(&png), PNG)),
            Err(message) => return fail(message),
        }
    }
    CallToolResult::success(blocks)
}

/// Which tool was called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Render,
    Layout,
    Diagnostics,
}

/// Whether merely looking `path` up could leave the local disk: UNC and device
/// namespace paths (`\\server\share`, `//server/share`, `\\?\UNC\...`,
/// `\\.\COM1`, `\??\...`) and reserved device names such as `NUL.swift`.
/// Reaching a UNC server can hand it the user's Windows credentials, so this
/// looks at the text only.
fn is_unc_or_device(path: &str) -> bool {
    const SEPARATORS: [char; 2] = ['/', '\\'];
    let namespace = path
        .strip_prefix(SEPARATORS)
        .is_some_and(|rest| rest.starts_with(SEPARATORS) || rest.starts_with("??"));
    namespace || path.split(SEPARATORS).any(is_device_name)
}

/// Windows treats these as devices in any directory and with any extension.
fn is_device_name(component: &str) -> bool {
    let stem = component.split(['.', ':']).next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let number = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    number.is_some_and(|n| {
        let mut digits = n.chars();
        matches!(digits.next(), Some('0'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
    })
}

/// The arguments of one call, whichever the tool.
#[derive(Debug)]
struct Request {
    kind: Kind,
    path: Option<String>,
    source: Option<String>,
    view: Option<String>,
    device: Device,
    /// Render scale; `None` is the device's native scale.
    scale: Option<u8>,
}

impl Request {
    fn from_source_args(kind: Kind, args: SourceArgs) -> Self {
        Self {
            kind,
            path: args.path,
            source: args.source,
            view: args.view,
            device: args.device.map_or_else(Device::default, Device::from),
            scale: None,
        }
    }

    /// What diagnostics about the request as a whole point at.
    fn label(&self) -> String {
        match &self.path {
            Some(path) if !path.is_empty() => path.clone(),
            _ => REQUEST_LABEL.to_string(),
        }
    }

    fn invalid(&self, message: &str) -> Vec<Diagnostic> {
        vec![Diagnostic::file_error(
            INVALID_REQUEST,
            &self.label(),
            message,
        )]
    }

    /// Validates the request and renders it. `root` must be canonical.
    fn render(&self, root: &Path) -> Result<RenderOutput, Vec<Diagnostic>> {
        if self.scale.is_some_and(|s| !(1..=3).contains(&s)) {
            return Err(self.invalid("scale must be 1, 2 or 3"));
        }
        let options = Options {
            device: self.device,
            view: self.view.clone(),
            scale: self.scale.map(u32::from),
        };
        let (text, label) = match (&self.path, &self.source) {
            (Some(path), None) => (self.read(root, path)?, path.as_str()),
            (None, Some(source)) => {
                if source.len() as u64 > MAX_SOURCE_BYTES {
                    return Err(self.invalid("source is larger than 1 MiB"));
                }
                (source.clone(), SOURCE_LABEL)
            }
            _ => return Err(self.invalid("pass exactly one of `path` and `source`")),
        };
        render_source(&text, label, &options).map_err(|e| e.into_diagnostics(label))
    }

    /// Reads a `.swift` file inside `root`.
    fn read(&self, root: &Path, path: &str) -> Result<String, Vec<Diagnostic>> {
        if path.is_empty() {
            return Err(self.invalid("path is empty"));
        }
        // Must stay ahead of every filesystem call.
        if is_unc_or_device(path) {
            return Err(self.invalid("UNC and device paths are not allowed"));
        }
        // `join` keeps an absolute path as it is.
        let joined = root.join(path);
        if !joined
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("swift"))
        {
            return Err(self.invalid("path is not a .swift file"));
        }
        let unreadable = |source| {
            openios_preview::Error::Read {
                path: PathBuf::from(path),
                source,
            }
            .into_diagnostics(path)
        };
        // Both sides are canonical, so links and `..` cannot lead outside.
        let canonical = fs::canonicalize(joined).map_err(unreadable)?;
        if !canonical.starts_with(root) {
            return Err(self.invalid("path is outside the server root"));
        }
        if fs::metadata(&canonical).map_err(unreadable)?.len() > MAX_SOURCE_BYTES {
            return Err(self.invalid("file is larger than 1 MiB"));
        }
        fs::read_to_string(&canonical).map_err(unreadable)
    }
}

/// The text block of every result. Field order and names are the contract.
#[derive(Serialize)]
struct Envelope<'a> {
    ok: bool,
    device: dump::Device,
    view: Option<&'a str>,
    diagnostics: Vec<Entry<'a>>,
    duration_ms: u64,
    /// Present, possibly `null`, only for `preview_render`.
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<Option<Image>>,
    /// Present, possibly `null`, only for `preview_layout`.
    #[serde(skip_serializing_if = "Option::is_none")]
    root: Option<Option<dump::Node>>,
}

#[derive(Serialize)]
struct Image {
    mime_type: &'static str,
    width_px: u32,
    height_px: u32,
    scale: u32,
}

const PNG: &str = "image/png";

/// The tool result for what a call produced.
fn respond(
    kind: Kind,
    device: DeviceInfo,
    scale: Option<u8>,
    outcome: Result<RenderOutput, Vec<Diagnostic>>,
    duration: Duration,
) -> Result<CallToolResult, ErrorData> {
    let (rendered, diagnostics) = match &outcome {
        Ok(rendered) => (Some(rendered), &rendered.diagnostics),
        Err(diagnostics) => (None, diagnostics),
    };
    let scale = scale.map_or(device.scale, u32::from);
    let envelope = Envelope {
        ok: rendered.is_some(),
        device: device.into(),
        view: rendered.map(|r| r.view.as_str()),
        diagnostics: diagnostics.iter().map(Entry::from).collect(),
        duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        image: (kind == Kind::Render).then(|| {
            rendered.map(|_| Image {
                mime_type: PNG,
                width_px: device.width_pt * scale,
                height_px: device.height_pt * scale,
                scale,
            })
        }),
        root: (kind == Kind::Layout).then(|| rendered.map(|r| dump::node(&r.layout))),
    };
    let json = serde_json::to_string(&envelope).map_err(|e| {
        ErrorData::internal_error(
            format!("{INTERNAL_ERROR}: cannot encode the result: {e}"),
            None,
        )
    })?;
    let mut blocks = vec![ContentBlock::text(json)];
    let Some(rendered) = rendered else {
        return Ok(CallToolResult::error(blocks));
    };
    if kind == Kind::Render {
        blocks.push(ContentBlock::image(base64::encode(&rendered.png), PNG));
    }
    Ok(CallToolResult::success(blocks))
}

/// Runs `job` on a blocking thread once `gate` lets it, giving up after
/// `limit`. A job that outlives the limit keeps its permit until it ends.
async fn guarded<T: Send + 'static>(
    gate: Arc<Semaphore>,
    limit: Duration,
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let work = async {
        let permit = gate.acquire_owned().await.map_err(|e| e.to_string())?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            job()
        })
        .await
        .map_err(|e| format!("the render failed: {e}"))
    };
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err(format!("the render took more than {} s", limit.as_secs())))
}

#[derive(Clone)]
struct Server {
    /// Canonical directory that `path` arguments must be inside.
    root: PathBuf,
    /// One permit: renders run one at a time.
    gate: Arc<Semaphore>,
    tool_router: ToolRouter<Self>,
}

impl Server {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            gate: Arc::new(Semaphore::new(1)),
            tool_router: Self::tool_router(),
        }
    }

    /// Every render failure, panics and timeouts included, is an `Ok` result
    /// flagged as an error.
    async fn call(&self, request: Request) -> Result<CallToolResult, ErrorData> {
        let start = Instant::now();
        let (kind, scale, device) = (request.kind, request.scale, request.device.info());
        let label = request.label();
        let root = self.root.clone();
        let job = move || {
            let outcome = request.render(&root);
            respond(kind, device, scale, outcome, start.elapsed())
        };
        match guarded(self.gate.clone(), TIMEOUT, job).await {
            Ok(result) => result,
            Err(message) => {
                let failure = Diagnostic::file_error(INTERNAL_ERROR, &label, message);
                respond(kind, device, scale, Err(vec![failure]), start.elapsed())
            }
        }
    }
}

#[tool_router]
impl Server {
    #[tool(
        name = "preview_render",
        description = "Render a SwiftUI view from a .swift file to a PNG screenshot with OpenIOS, an approximate SwiftUI renderer that needs no Mac or Xcode. The result is an approximation, not real iOS: unsupported views are drawn as dashed magenta boxes and every approximation is listed in `diagnostics`. Returns a JSON report followed by the image. Pass either `path` (inside the project) or `source` (inline Swift), not both. `scale` 1 is the cheapest image, 2 is the default, 3 is device-native and costs far more image tokens. Never writes files.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn preview_render(
        &self,
        Parameters(args): Parameters<RenderArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(Request {
            kind: Kind::Render,
            path: args.path,
            source: args.source,
            view: args.view,
            device: args.device.map_or_else(Device::default, Device::from),
            scale: Some(args.scale.unwrap_or(DEFAULT_RENDER_SCALE)),
        })
        .await
    }

    #[tool(
        name = "preview_layout",
        description = "Compute the layout tree of a SwiftUI view with OpenIOS: every node's kind, source line and frame in points (absolute screen coordinates, origin top-left). An approximation of SwiftUI layout, not real iOS. Use it to check sizes and positions exactly; it is cheaper than an image. Pass either `path` or `source`. Never writes files.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn preview_layout(
        &self,
        Parameters(args): Parameters<SourceArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(Request::from_source_args(Kind::Layout, args))
            .await
    }

    #[tool(
        name = "preview_diagnostics",
        description = "Check a SwiftUI file with OpenIOS and return only its diagnostics: parse errors and every view or modifier OpenIOS does not support or approximates. Not a Swift compiler: code that passes here may still fail in Xcode. The cheapest call; run it after each edit. Pass either `path` or `source`. Never writes files.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn preview_diagnostics(
        &self,
        Parameters(args): Parameters<SourceArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        self.call(Request::from_source_args(Kind::Diagnostics, args))
            .await
    }

    #[tool(
        name = "live_state",
        description = "Read what a running `openios live` session shows right now: its state.json (status, mode `run` or `preview`, run phase, build and edit-to-pixels times, compiler and preview diagnostics, notes of the running app, how much app state was kept across the last restart) and optionally the picture of its window. A `run` session is a real app on the OpenIOS simulator runtime, not real iOS; a `preview` one is an approximate SwiftUI preview, not real iOS. `age_ms` says how old the state is. Never writes files and never starts a session.",
        annotations(read_only_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    async fn live_state(
        &self,
        Parameters(args): Parameters<LiveArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let root = self.root.clone();
        let job = move || live_state_result(&root, &args);
        match guarded(self.gate.clone(), TIMEOUT, job).await {
            Ok(result) => Ok(result),
            Err(message) => Ok(CallToolResult::error(vec![ContentBlock::text(
                json!({ "ok": false, "error": message }).to_string(),
            )])),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("openios", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// Serves until stdin closes.
pub fn run(root: Option<PathBuf>) -> anyhow::Result<ExitCode> {
    let root = root.unwrap_or_else(|| PathBuf::from("."));
    let root = fs::canonicalize(&root)
        .with_context(|| format!("cannot use {} as the server root", root.display()))?;
    anyhow::ensure!(
        root.is_dir(),
        "the server root {} is not a directory",
        root.display()
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_stack_size(RENDER_STACK_BYTES)
        .build()?;
    let served = runtime.block_on(async {
        match Server::new(root).serve(rmcp::transport::stdio()).await {
            Ok(service) => {
                service.waiting().await?;
                Ok(())
            }
            // The client left before saying anything.
            Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
            Err(error) => Err(anyhow::Error::new(error)),
        }
    });
    // A render that never ends must not keep the process alive.
    runtime.shutdown_timeout(Duration::from_secs(1));
    served.map(|()| ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(limit: Duration, job: impl FnOnce() -> u8 + Send + 'static) -> Result<u8, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let result = runtime.block_on(guarded(Arc::new(Semaphore::new(1)), limit, job));
        runtime.shutdown_timeout(Duration::ZERO);
        result
    }

    #[test]
    fn panics_and_timeouts_become_messages() {
        assert_eq!(guard(TIMEOUT, || 7), Ok(7));
        let panicked = guard(TIMEOUT, || panic!("boom")).unwrap_err();
        assert!(panicked.starts_with("the render failed"), "{panicked}");
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let slow = guard(Duration::from_millis(20), move || {
            let _ = wait.recv_timeout(TIMEOUT);
            0
        });
        drop(release);
        assert!(slow.unwrap_err().starts_with("the render took more than"));
    }

    #[test]
    fn unc_and_device_paths_are_refused_before_any_lookup() {
        // The root does not exist, so a lookup would report something else.
        let root = Path::new("no-such-root");
        for path in [
            r"\\server\share\a.swift",
            "//server/share/a.swift",
            r"\/server\share\a.swift",
            r"/\server\share\a.swift",
            r"\\?\UNC\server\share\a.swift",
            r"\\?\C:\a.swift",
            r"\\.\pipe\a.swift",
            r"\??\UNC\server\share\a.swift",
            "NUL.swift",
            "views/con.swift",
            r"views\Com1.view.swift",
            "LPT¹.swift",
            "aux .swift",
            "CONOUT$",
        ] {
            let request = Request {
                kind: Kind::Diagnostics,
                path: Some(path.to_string()),
                source: None,
                view: None,
                device: Device::default(),
                scale: None,
            };
            let diagnostics = request.render(root).unwrap_err();
            assert_eq!(diagnostics[0].code, "OI9005", "{path}");
            assert_eq!(
                diagnostics[0].message, "UNC and device paths are not allowed",
                "{path}"
            );
        }
        for path in [
            "a.swift",
            "../a.swift",
            r"C:\project\a.swift",
            "/home/me/a.swift",
            "Console.swift",
            "COM10.swift",
            "nullable/Company.swift",
        ] {
            assert!(!is_unc_or_device(path), "{path}");
        }
    }

    #[test]
    fn oversized_input_is_an_invalid_request() {
        let root = fs::canonicalize(env!("CARGO_MANIFEST_DIR")).unwrap();
        let request = Request {
            kind: Kind::Diagnostics,
            path: None,
            source: Some(" ".repeat(MAX_SOURCE_BYTES as usize + 1)),
            view: None,
            device: Device::default(),
            scale: None,
        };
        let diagnostics = request.render(&root).unwrap_err();
        assert_eq!(diagnostics[0].code, "OI9005");
        assert_eq!(diagnostics[0].file, REQUEST_LABEL);
    }
}
