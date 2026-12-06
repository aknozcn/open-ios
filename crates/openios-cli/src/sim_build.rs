//! Builds the simulator runtime modules and an app against them with
//! `swiftc`. This is the Rust port of `runtime/build.ps1`, plus a cache:
//!
//! - A runtime module is rebuilt only when its sources (or the C header, the
//!   compiler, or an earlier module) changed; the key is stored next to the
//!   output and checked on every build.
//! - The app is built whole-module for small apps (cold builds are 3 to 10
//!   times faster than swiftc's batch mode on Windows) and incrementally for
//!   larger ones (a one-file edit recompiles only that file).
//!
//! The output is a Windows executable that runs on the simulator runtime. It
//! is not an iOS app.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use thiserror::Error;

/// Apps with at least this many files build incrementally in `Auto` mode.
pub const INCREMENTAL_FROM: usize = 16;
const TARGET: &str = "x86_64-unknown-windows-msvc";
/// Command lines longer than this go through a response file.
const MAX_ARGS_BYTES: usize = 24_000;

#[derive(Debug, Error)]
pub enum SimBuildError {
    #[error("{0}")]
    Setup(String),
    #[error("the Swift compiler reported {} problem(s)", .diagnostics.len())]
    Failed {
        diagnostics: Vec<CompilerDiagnostic>,
        log: String,
    },
}

/// How the app is compiled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum BuildMode {
    /// Whole-module below `INCREMENTAL_FROM` files, incremental above.
    #[default]
    Auto,
    Wmo,
    Incremental,
}

impl BuildMode {
    fn resolve(self, files: usize) -> Self {
        match self {
            Self::Auto if files >= INCREMENTAL_FROM => Self::Incremental,
            Self::Auto => Self::Wmo,
            other => other,
        }
    }
}

/// One compiler message with a position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompilerDiagnostic {
    /// `error`, `warning` or `note`.
    pub severity: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl CompilerDiagnostic {
    pub fn is_error(&self) -> bool {
        self.severity == "error"
    }

    /// An error that belongs to no file.
    pub fn message_only(message: &str) -> Self {
        Self {
            severity: "error".into(),
            file: String::new(),
            line: 0,
            col: 0,
            message: message.to_string(),
        }
    }
}

/// Reads `file:line:col: error: message` lines from compiler output.
pub fn parse_diagnostics(output: &str) -> Vec<CompilerDiagnostic> {
    const KINDS: [&str; 3] = ["error", "warning", "note"];
    let mut out = Vec::new();
    for line in output.lines() {
        let line = line.trim_end();
        let found = KINDS.iter().find_map(|kind| {
            let marker = format!(": {kind}: ");
            line.find(&marker)
                .map(|at| {
                    (
                        *kind,
                        line[..at].to_string(),
                        line[at + marker.len()..].to_string(),
                    )
                })
                .or_else(|| {
                    line.strip_prefix(&format!("{kind}: "))
                        .map(|rest| (*kind, String::new(), rest.to_string()))
                })
        });
        let Some((kind, head, message)) = found else {
            continue;
        };
        let (file, line_no, col) = split_position(&head);
        out.push(CompilerDiagnostic {
            severity: kind.to_string(),
            file,
            line: line_no,
            col,
            message,
        });
    }
    out
}

/// `C:\dir\A.swift:12:5` -> (`C:\dir\A.swift`, 12, 5); no position -> (head, 0, 0).
fn split_position(head: &str) -> (String, u32, u32) {
    let parse = || {
        let (rest, col) = head.rsplit_once(':')?;
        let (file, line) = rest.rsplit_once(':')?;
        Some((file.to_string(), line.parse().ok()?, col.parse().ok()?))
    };
    parse().unwrap_or_else(|| (head.to_string(), 0, 0))
}

/// FNV-1a: a stable 64-bit hash; the cache needs stability, not secrecy.
#[derive(Clone, Copy)]
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, data: &[u8]) {
        for byte in data {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // A separator, so that ("ab", "c") differs from ("a", "bc").
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// The Swift toolchain pieces the build needs.
#[derive(Debug, Clone)]
pub struct Toolchain {
    swiftc: PathBuf,
    llvm_lib: PathBuf,
    sdk: PathBuf,
    /// Changes when the compiler changes.
    id: String,
}

impl Toolchain {
    /// `OPENIOS_SWIFTC`, else `swiftc` on `PATH`. Windows only for now.
    pub fn find() -> Result<Self, SimBuildError> {
        let setup = |m: String| SimBuildError::Setup(m);
        if !cfg!(windows) {
            return Err(setup(
                "the simulator build is only available on Windows for now".into(),
            ));
        }
        let swiftc = match std::env::var_os("OPENIOS_SWIFTC").filter(|v| !v.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => std::env::var_os("PATH")
                .and_then(|path| {
                    std::env::split_paths(&path)
                        .map(|dir| dir.join("swiftc.exe"))
                        .find(|file| file.is_file())
                })
                .ok_or_else(|| setup("swiftc not found: add the Swift toolchain to PATH".into()))?,
        };
        let swiftc = plain(&swiftc.canonicalize().unwrap_or(swiftc));
        let bin = swiftc.parent().map(Path::to_path_buf).unwrap_or_default();
        let llvm_lib = bin.join("llvm-lib.exe");
        if !llvm_lib.is_file() {
            return Err(setup(format!(
                "llvm-lib.exe not found in {}",
                bin.display()
            )));
        }
        // <base>\Toolchains\<version>[+Asserts]\usr\bin\swiftc.exe
        let root = bin.parent().and_then(Path::parent);
        let sdk = std::env::var_os("OPENIOS_SIM_SDK")
            .map(PathBuf::from)
            .or_else(|| {
                let root = root?;
                let base = root.parent()?.parent()?;
                let name = root.file_name()?.to_string_lossy().into_owned();
                let version = name.split('+').next().unwrap_or(&name).to_string();
                Some(
                    base.join("Platforms")
                        .join(version)
                        .join("Windows.platform/Developer/SDKs/Windows.sdk"),
                )
            })
            .filter(|sdk| sdk.is_dir())
            .ok_or_else(|| {
                setup(
                    "the Windows SDK of the Swift toolchain was not found (set OPENIOS_SIM_SDK)"
                        .into(),
                )
            })?;
        let meta = std::fs::metadata(&swiftc).ok();
        let id = format!(
            "{}|{}|{}",
            swiftc.display(),
            meta.as_ref().map_or(0, std::fs::Metadata::len),
            meta.and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs()),
        );
        Ok(Self {
            swiftc,
            llvm_lib,
            sdk,
            id,
        })
    }
}

/// Everything one build produced.
#[derive(Debug, Clone)]
pub struct BuildReport {
    pub exe: PathBuf,
    pub runtime_ms: u64,
    pub app_ms: u64,
    /// Modules compiled this time (empty = all came from the cache).
    pub runtime_rebuilt: Vec<String>,
    pub mode: BuildMode,
    pub diagnostics: Vec<CompilerDiagnostic>,
}

/// Builds runtime modules and apps into one output folder.
pub struct Builder {
    tc: Toolchain,
    runtime: PathBuf,
    host_dir: PathBuf,
    out: PathBuf,
    mode: BuildMode,
    jobs: usize,
    /// `-load-plugin-executable ...`: the SwiftData macros (empty if the
    /// plugin cannot be set up; an app without `@Model` does not need it).
    plugin: Vec<OsString>,
}

impl Builder {
    pub fn new(
        tc: Toolchain,
        runtime: PathBuf,
        host_dir: PathBuf,
        out: PathBuf,
        mode: BuildMode,
    ) -> Self {
        Self {
            tc,
            runtime: plain(&runtime),
            host_dir: plain(&host_dir),
            out: plain(&out),
            mode,
            jobs: std::thread::available_parallelism().map_or(4, std::num::NonZero::get),
            plugin: crate::build::plugin::locate(std::env::var_os(
                crate::build::plugin::PLUGIN_VAR,
            ))
            .map(|path| crate::build::plugin::swiftc_flags(&path))
            .unwrap_or_default(),
        }
    }

    fn include(&self) -> PathBuf {
        self.runtime.join("Sources/COpenIOSHost/include")
    }

    /// The modules in build order.
    fn modules(&self) -> Result<Vec<String>, SimBuildError> {
        let file = self.runtime.join("modules.txt");
        let text = std::fs::read_to_string(&file)
            .map_err(|e| SimBuildError::Setup(format!("cannot read {}: {e}", file.display())))?;
        Ok(parse_modules(&text))
    }

    fn run(&self, program: &Path, args: &[OsString]) -> Result<Output, SimBuildError> {
        Command::new(program)
            .args(args)
            .output()
            .map_err(|e| SimBuildError::Setup(format!("cannot run {}: {e}", program.display())))
    }

    fn common(&self, module: &str) -> Vec<OsString> {
        let inc = self.include();
        vec![
            "-target".into(),
            TARGET.into(),
            "-sdk".into(),
            self.tc.sdk.clone().into(),
            "-parse-as-library".into(),
            "-module-name".into(),
            module.into(),
            "-I".into(),
            self.out.clone().into(),
            "-I".into(),
            inc.clone().into(),
            "-Xcc".into(),
            format!("-I{}", inc.display()).into(),
        ]
        .into_iter()
        .chain(self.plugin.iter().cloned())
        .collect()
    }

    /// Apple's SwiftUI re-exports Foundation, CoreGraphics and UIKit, so an app
    /// that only imports SwiftUI may use their types: the same for the app.
    fn implicit_imports(&self) -> Result<Vec<OsString>, SimBuildError> {
        let modules = self.modules()?;
        let mut flags = vec![OsString::from("-D"), OsString::from("DEBUG")];
        for module in ["Foundation", "CoreGraphics", "UIKit"] {
            if module == "Foundation" || modules.iter().any(|m| m == module) {
                flags.extend(
                    ["-Xfrontend", "-import-module", "-Xfrontend", module].map(OsString::from),
                );
            }
        }
        Ok(flags)
    }

    /// Key of module `name`: compiler, header, sources and the key before it.
    fn module_key(&self, name: &str, previous: u64) -> Result<u64, SimBuildError> {
        let mut hash = Fnv::new();
        hash.bytes(self.tc.id.as_bytes());
        hash.bytes(&previous.to_le_bytes());
        hash.bytes(name.as_bytes());
        let mut files = Vec::new();
        collect(&self.include(), "h", &mut files);
        collect(
            &self.runtime.join("Sources").join(name),
            "swift",
            &mut files,
        );
        files.sort();
        for file in files {
            let text = std::fs::read(&file).map_err(|e| {
                SimBuildError::Setup(format!("cannot read {}: {e}", file.display()))
            })?;
            let relative = file.strip_prefix(&self.runtime).unwrap_or(&file);
            hash.bytes(relative.to_string_lossy().replace('\\', "/").as_bytes());
            hash.bytes(&text);
        }
        Ok(hash.0)
    }

    /// Brings every runtime module up to date; returns the modules compiled.
    pub fn build_runtime(&self) -> Result<Vec<String>, SimBuildError> {
        std::fs::create_dir_all(&self.out).map_err(|e| {
            SimBuildError::Setup(format!("cannot create {}: {e}", self.out.display()))
        })?;
        let mut rebuilt = Vec::new();
        let mut previous = 0u64;
        for module in self.modules()? {
            let key = self.module_key(&module, previous)?;
            previous = key;
            let stamp = self.out.join(format!("{module}.key"));
            let fresh = std::fs::read_to_string(&stamp)
                .is_ok_and(|s| s.trim() == format!("{key:016x}"))
                && self.out.join(format!("{module}.lib")).is_file()
                && self.out.join(format!("{module}.swiftmodule")).is_file();
            if fresh {
                continue;
            }
            let _ = std::fs::remove_file(&stamp);
            self.compile_module(&module)?;
            std::fs::write(&stamp, format!("{key:016x}")).map_err(|e| {
                SimBuildError::Setup(format!("cannot write {}: {e}", stamp.display()))
            })?;
            rebuilt.push(module);
        }
        Ok(rebuilt)
    }

    fn compile_module(&self, module: &str) -> Result<(), SimBuildError> {
        let mut sources = Vec::new();
        collect(
            &self.runtime.join("Sources").join(module),
            "swift",
            &mut sources,
        );
        sources.sort();
        let obj = self.out.join(format!("{module}.obj"));
        let mut args = self.common(module);
        // An object plus llvm-lib: swiftc's own static-library step needs MSVC link.exe.
        args.extend(["-wmo", "-static", "-emit-module", "-emit-module-path"].map(OsString::from));
        args.push(self.out.join(format!("{module}.swiftmodule")).into());
        args.extend(["-c", "-o"].map(OsString::from));
        args.push(obj.clone().into());
        args.extend(sources.into_iter().map(OsString::from));
        let output = self.run(&self.tc.swiftc, &args)?;
        check(&output)?;
        let mut lib_args: Vec<OsString> = Vec::new();
        lib_args.push(format!("/OUT:{}", self.out.join(format!("{module}.lib")).display()).into());
        lib_args.push(obj.into());
        let output = self.run(&self.tc.llvm_lib, &lib_args)?;
        check(&output)
    }

    /// Builds the runtime (cached) and the app `files` into `<out>/<name>.exe`.
    pub fn build(&self, files: &[PathBuf], name: &str) -> Result<BuildReport, SimBuildError> {
        let started = Instant::now();
        let runtime_rebuilt = self.build_runtime()?;
        let runtime_ms = started.elapsed().as_millis() as u64;
        let started = Instant::now();
        let mode = self.mode.resolve(files.len());
        let host_lib = self.host_dir.join("openios_sim_host.dll.lib");
        let host_dll = self.host_dir.join("openios_sim_host.dll");
        if !host_lib.is_file() || !host_dll.is_file() {
            return Err(SimBuildError::Setup(format!(
                "openios_sim_host.dll was not found in {} (run 'cargo build -p openios-sim-host')",
                self.host_dir.display()
            )));
        }
        let exe = self.out.join(format!("{name}.exe"));
        let mut args = self.common("App");
        args.extend(self.implicit_imports()?);
        args.extend(["-static", "-L"].map(OsString::from));
        args.push(self.out.clone().into());
        for module in self.modules()? {
            args.push("-Xlinker".into());
            args.push(self.out.join(format!("{module}.lib")).into());
        }
        args.push("-Xlinker".into());
        args.push(host_lib.into());
        match mode {
            BuildMode::Incremental => {
                let dir = self.out.join("incremental");
                let map = write_output_file_map(&dir, files)?;
                args.extend(["-incremental", "-j"].map(OsString::from));
                args.push(self.jobs.to_string().into());
                args.push("-output-file-map".into());
                args.push(map.into());
            }
            _ => args.push("-wmo".into()),
        }
        // The driver drops its incremental state when the command line differs,
        // `-o` included (measured: "different arguments were passed"). Link to
        // one fixed name and copy the result to `exe`, which is a new file for
        // every build because the old app may still be running its own.
        let linked = match mode {
            BuildMode::Incremental => self.out.join("incremental").join("app-linked.exe"),
            _ => exe.clone(),
        };
        args.push("-o".into());
        args.push(linked.clone().into());
        let sources: Vec<OsString> = files.iter().map(|f| plain(f).into()).collect();
        let sources = self.maybe_response_file(&args, sources)?;
        args.extend(sources);
        let output = self.run(&self.tc.swiftc, &args)?;
        let log = log_of(&output);
        let diagnostics = parse_diagnostics(&log);
        if !output.status.success() {
            return Err(SimBuildError::Failed { diagnostics, log });
        }
        if linked != exe {
            std::fs::copy(&linked, &exe).map_err(|e| {
                SimBuildError::Setup(format!("cannot copy the app to {}: {e}", exe.display()))
            })?;
        }
        copy_if_newer(&host_dll, &self.out.join("openios_sim_host.dll"));
        Ok(BuildReport {
            exe,
            runtime_ms,
            app_ms: started.elapsed().as_millis() as u64,
            runtime_rebuilt,
            mode,
            diagnostics,
        })
    }

    /// Long file lists go into an `@file` so the command line stays short.
    fn maybe_response_file(
        &self,
        args: &[OsString],
        sources: Vec<OsString>,
    ) -> Result<Vec<OsString>, SimBuildError> {
        let total: usize = args.iter().chain(&sources).map(|a| a.len() + 1).sum();
        if total < MAX_ARGS_BYTES {
            return Ok(sources);
        }
        let mut text = String::new();
        for source in &sources {
            let path = source.to_string_lossy().replace('\\', "/");
            let _ = writeln!(text, "\"{path}\"");
        }
        let file = self.out.join("sources.rsp");
        std::fs::write(&file, text)
            .map_err(|e| SimBuildError::Setup(format!("cannot write {}: {e}", file.display())))?;
        let mut arg = OsString::from("@");
        arg.push(file);
        Ok(vec![arg])
    }
}

/// Drops the `\\?\` prefix of canonical Windows paths: clang and the
/// Swift driver do not understand it.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

fn parse_modules(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn log_of(output: &Output) -> String {
    let mut log = String::from_utf8_lossy(&output.stderr).into_owned();
    log.push_str(&String::from_utf8_lossy(&output.stdout));
    log
}

fn check(output: &Output) -> Result<(), SimBuildError> {
    if output.status.success() {
        return Ok(());
    }
    let log = log_of(output);
    Err(SimBuildError::Failed {
        diagnostics: parse_diagnostics(&log),
        log,
    })
}

/// Files with extension `ext` under `dir`, recursively.
fn collect(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            out.push(path);
        }
    }
}

/// The output file map of an incremental build; rewritten on every build
/// because the file set can change. Dependency data stays in `dir`.
fn write_output_file_map(dir: &Path, files: &[PathBuf]) -> Result<PathBuf, SimBuildError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| SimBuildError::Setup(format!("cannot create {}: {e}", dir.display())))?;
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let mut map = serde_json::Map::new();
    map.insert(
        String::new(),
        serde_json::json!({"swift-dependencies": slash(&dir.join("master.swiftdeps"))}),
    );
    for (index, file) in files.iter().enumerate() {
        // The index keeps two files with the same name apart.
        let stem = file
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let base = dir.join(format!("{index}-{stem}"));
        let with = |ext: &str| slash(&PathBuf::from(format!("{}{ext}", base.display())));
        map.insert(
            // Must read like the source arguments (no `\?\` prefix), or the
            // driver finds no entry for its input and does not build incrementally.
            slash(&plain(file)),
            serde_json::json!({
                "object": with(".o"),
                "swift-dependencies": with(".swiftdeps"),
                "swiftmodule": with("~partial.swiftmodule"),
                "diagnostics": with(".dia"),
            }),
        );
    }
    let path = dir.join("map.json");
    let text = serde_json::to_vec_pretty(&map).map_err(|e| SimBuildError::Setup(e.to_string()))?;
    std::fs::write(&path, text)
        .map_err(|e| SimBuildError::Setup(format!("cannot write {}: {e}", path.display())))?;
    Ok(path)
}

/// Copies unless the target is already the same size and not older. A locked
/// target (a running app) is left alone.
fn copy_if_newer(from: &Path, to: &Path) {
    let same = match (std::fs::metadata(from), std::fs::metadata(to)) {
        (Ok(a), Ok(b)) => {
            a.len() == b.len() && matches!((a.modified(), b.modified()), (Ok(x), Ok(y)) if y >= x)
        }
        _ => false,
    };
    if !same {
        let _ = std::fs::copy(from, to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_file_map_keys_read_like_the_source_arguments() {
        let dir = std::env::temp_dir().join(format!("openios-ofm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A canonical path starts with `\\?\`; the compiler is given it without.
        let files = [PathBuf::from(r"\\?\C:\proj\A.swift")];
        let map = write_output_file_map(&dir, &files).unwrap();
        let text = std::fs::read_to_string(map).unwrap();
        let map: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(map.get("C:/proj/A.swift").is_some(), "{text}");
        assert!(map.get("").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_compiler_messages() {
        let log = "C:\\app\\Sources\\A.swift:12:5: error: cannot find 'x' in scope\n   12 |     x\n      |     `- error: cannot find 'x' in scope\nB.swift:3:1: warning: unused\nC.swift:1:1: note: declared here\nerror: no such module 'Foo'\nnot a message\n";
        let d = parse_diagnostics(log);
        assert_eq!(d.len(), 4, "{d:?}");
        assert_eq!(d[0].file, r"C:\app\Sources\A.swift");
        assert_eq!((d[0].line, d[0].col), (12, 5));
        assert_eq!(d[0].message, "cannot find 'x' in scope");
        assert!(d[0].is_error());
        assert_eq!(
            (d[1].severity.as_str(), d[1].file.as_str(), d[1].line),
            ("warning", "B.swift", 3)
        );
        assert_eq!(d[2].severity, "note");
        assert_eq!(d[3].file, "");
        assert_eq!(d[3].line, 0);
        assert_eq!(d[3].message, "no such module 'Foo'");
    }

    #[test]
    fn verbatim_prefix_is_dropped() {
        assert_eq!(plain(Path::new(r"\\?\C:\a\b")), Path::new(r"C:\a\b"));
        assert_eq!(plain(Path::new(r"C:\a")), Path::new(r"C:\a"));
    }

    #[test]
    fn modules_file_skips_comments() {
        assert_eq!(
            parse_modules("# order\nSwiftUI\n\n  SwiftData \n"),
            ["SwiftUI", "SwiftData"]
        );
    }

    #[test]
    fn auto_mode_switches_on_size() {
        assert_eq!(BuildMode::Auto.resolve(5), BuildMode::Wmo);
        assert_eq!(
            BuildMode::Auto.resolve(INCREMENTAL_FROM),
            BuildMode::Incremental
        );
        assert_eq!(BuildMode::Wmo.resolve(100), BuildMode::Wmo);
    }

    #[test]
    fn hash_separates_fields_and_follows_content() {
        let key = |parts: &[&str]| {
            let mut h = Fnv::new();
            for p in parts {
                h.bytes(p.as_bytes());
            }
            h.0
        };
        assert_ne!(key(&["ab", "c"]), key(&["a", "bc"]));
        assert_eq!(key(&["a", "b"]), key(&["a", "b"]));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openios-simbuild-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_builder(runtime: &Path, out: &Path) -> Builder {
        Builder::new(
            Toolchain {
                swiftc: PathBuf::from("swiftc"),
                llvm_lib: PathBuf::from("llvm-lib"),
                sdk: PathBuf::from("sdk"),
                id: "t".into(),
            },
            runtime.to_path_buf(),
            PathBuf::new(),
            out.to_path_buf(),
            BuildMode::Auto,
        )
    }

    #[test]
    fn module_key_changes_only_with_its_inputs() {
        let dir = scratch("key");
        let runtime = dir.join("runtime");
        let a = runtime.join("Sources/A");
        let b = runtime.join("Sources/B");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(runtime.join("Sources/COpenIOSHost/include")).unwrap();
        std::fs::write(a.join("x.swift"), "let a = 1").unwrap();
        std::fs::write(b.join("y.swift"), "let b = 1").unwrap();
        let builder = fake_builder(&runtime, &dir.join("out"));
        let ka = builder.module_key("A", 0).unwrap();
        let kb = builder.module_key("B", ka).unwrap();
        assert_eq!(ka, builder.module_key("A", 0).unwrap());
        // B changes: A is unaffected; B differs.
        std::fs::write(b.join("y.swift"), "let b = 2").unwrap();
        assert_eq!(ka, builder.module_key("A", 0).unwrap());
        assert_ne!(kb, builder.module_key("B", ka).unwrap());
        // A changes: B follows because it may import A.
        let kb2 = builder.module_key("B", ka).unwrap();
        std::fs::write(a.join("x.swift"), "let a = 2").unwrap();
        let ka2 = builder.module_key("A", 0).unwrap();
        assert_ne!(ka, ka2);
        assert_ne!(kb2, builder.module_key("B", ka2).unwrap());
        // The C header counts too.
        std::fs::write(runtime.join("Sources/COpenIOSHost/include/h.h"), "int x;").unwrap();
        assert_ne!(ka2, builder.module_key("A", 0).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn output_file_map_lists_every_file_once() {
        let dir = scratch("map");
        let files = vec![PathBuf::from("a/X.swift"), PathBuf::from("b/X.swift")];
        let map = write_output_file_map(&dir, &files).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(map).unwrap()).unwrap();
        let object = json.as_object().unwrap();
        assert_eq!(object.len(), 3);
        assert_ne!(json["a/X.swift"]["object"], json["b/X.swift"]["object"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
