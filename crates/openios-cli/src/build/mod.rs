//! `openios build`: compiles SwiftUI sources, or a SwiftPM package, into an
//! unsigned iPhone arm64 executable, `.app` or `.ipa` with a Swift toolchain,
//! rust-lld and a user-supplied Apple SDK.

mod app;
mod assets;
mod car;
mod catalog;
mod infokeys;
mod package;
mod pbxproj;
pub(crate) mod plugin;
mod rewrite;
mod scrub;
mod stage;
mod toolchain;
mod xcodeproj;
pub(crate) mod zip;

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use clap::Args;
use openios_preview::{Diagnostic, CANNOT_WRITE, INTERNAL_ERROR, PATH_CONFLICT};

use crate::output::{same_file, write_atomic};
pub use plugin::invoked_as_plugin;
use toolchain::Job;

const CANNOT_READ: &str = "OI1005";
const BUILD_SETUP: &str = "OI9006";
const BUILD_FAILED: &str = "OI9007";
const PACKAGE_UNSUPPORTED: &str = "OI9008";
const BUNDLE_UNSUPPORTED: &str = "OI9009";

/// Stands in for the file of a diagnostic that is about no file.
const NO_FILE: &str = "<build>";

#[derive(Args, Clone)]
pub struct BuildArgs {
    /// SwiftUI source files, one of which declares the `@main` app; or one
    /// SwiftPM package folder (or its Package.swift); or one Xcode project
    /// (.xcodeproj, or a folder holding one)
    #[arg(required = true, value_name = "FILE.SWIFT|PACKAGE|PROJECT")]
    pub(crate) files: Vec<PathBuf>,
    /// Output executable, or an unsigned app if it ends in .app or .ipa
    /// [default: the module or product name]
    #[arg(short = 'o', value_name = "OUT")]
    pub(crate) output: Option<PathBuf>,
    /// `Xcode.app/Contents/Developer` of your own Apple SDK [default: $OPENIOS_SDK]
    #[arg(long, value_name = "DEVELOPER_DIR")]
    sdk: Option<PathBuf>,
    /// Oldest iOS version to run on, for source files [default: 17.0]
    #[arg(long, value_name = "VERSION", value_parser = ios_version)]
    min_ios: Option<String>,
    /// Swift module name, for source files [default: OpenIOSApp]
    #[arg(long, value_name = "NAME", value_parser = module_name)]
    module_name: Option<String>,
    /// The executable product of a package to build, if it has several
    #[arg(long, value_name = "NAME")]
    product: Option<String>,
    /// Build a package in the release configuration
    #[arg(long)]
    release: bool,
    /// Bundle identifier of the .app or .ipa, which requires it
    #[arg(long, value_name = "ID", value_parser = app::bundle_id)]
    pub(crate) bundle_id: Option<String>,
    /// Version of the .app or .ipa [default: 1.0]
    #[arg(long, value_name = "VERSION", value_parser = app::version)]
    app_version: Option<String>,
    /// Build number of the .app or .ipa [default: 1]
    #[arg(long, value_name = "NUMBER", value_parser = app::version)]
    build_number: Option<String>,
    /// The application target of an Xcode project [default: its only one]
    #[arg(long, value_name = "NAME")]
    target: Option<String>,
    /// The build configuration of an Xcode project [default: Debug]
    #[arg(long, value_name = "NAME")]
    configuration: Option<String>,
    /// Print the swiftc and linker command lines of an Xcode project build
    #[arg(long, hide = true)]
    show_commands: bool,
    /// Add the live-mirror agent to the app, so that `openios mirror` can show
    /// and drive it from this PC (development builds only: the agent uses
    /// private iOS API; needs a .app or .ipa output)
    #[arg(long)]
    pub(crate) mirror: bool,
}

const DEFAULT_MIN_IOS: &str = "17.0";
const DEFAULT_MODULE: &str = "OpenIOSApp";

/// What a build wrote.
pub(crate) struct Built {
    pub(crate) output: PathBuf,
    /// Resource folders copied next to the executable, or into the app.
    bundles: Vec<PathBuf>,
    /// Set if `output` is an app rather than a bare executable.
    app: Option<app::Kind>,
}

/// `clap` value parser for a bundle identifier.
pub(crate) fn bundle_id_parser(text: &str) -> Result<String, String> {
    app::bundle_id(text)
}

fn ios_version(text: &str) -> Result<String, String> {
    let parts: Vec<&str> = text.split('.').collect();
    let number = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    if parts.len() <= 3 && parts.iter().all(number) {
        Ok(text.to_string())
    } else {
        Err("expected a version such as 17.0".to_string())
    }
}

fn module_name(text: &str) -> Result<String, String> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if text.starts_with(|c: char| !c.is_ascii_digit()) && text.chars().all(word) {
        Ok(text.to_string())
    } else {
        Err("expected letters, digits and '_', not starting with a digit".to_string())
    }
}

/// Builds whatever `args` names: an Xcode project, a package or source files.
pub(crate) fn produce(args: &BuildArgs) -> Result<Built, Diagnostic> {
    match xcodeproj::project_dir(&args.files) {
        Ok(Some(project)) => xcodeproj::build(args, &project),
        Ok(None) => app::options(args).and_then(|app| match package::package_dir(&args.files)? {
            Some(dir) => package::build(args, app.as_ref(), &dir),
            None => build_files(args, app.as_ref()),
        }),
        Err(error) => Err(error),
    }
}

pub fn run(args: &BuildArgs) -> anyhow::Result<ExitCode> {
    let built = match produce(args) {
        Ok(built) => built,
        Err(error) => {
            writeln!(std::io::stderr(), "{error}")?;
            return Ok(ExitCode::FAILURE);
        }
    };
    report(&built, &mut std::io::stdout())?;
    Ok(ExitCode::SUCCESS)
}

/// Says what was written, and what it is not.
fn report(built: &Built, out: &mut dyn Write) -> std::io::Result<()> {
    for bundle in &built.bundles {
        let shown = bundle.display();
        match built.app {
            None => writeln!(out, "copied resource bundle {shown} next to the executable")?,
            Some(_) => writeln!(out, "included resource bundle {shown} in the app")?,
        }
    }
    let shown = built.output.display();
    let what = match built.app {
        None => {
            return writeln!(
                out,
                "wrote {shown}: unsigned arm64 iOS Mach-O executable (not an installable app: \
                 no .app bundle, not signed, not run on a device)"
            )
        }
        Some(app::Kind::App) => ".app folder",
        Some(app::Kind::Ipa) => ".ipa archive",
    };
    writeln!(
        out,
        "wrote {shown}: unsigned iPhone arm64 {what} (it will not install on an iPhone until \
         signed, and has never been run on a device)"
    )
}

/// Compiles and links source files directly, without SwiftPM.
fn build_files(args: &BuildArgs, app: Option<&app::Options>) -> Result<Built, Diagnostic> {
    let package_only = [
        ("--product", args.product.is_some()),
        ("--release", args.release),
        ("--target", args.target.is_some()),
        ("--configuration", args.configuration.is_some()),
    ];
    if let Some((flag, _)) = package_only.iter().find(|(_, given)| *given) {
        let message = format!("{flag} applies only to a package or Xcode project build");
        return Err(Diagnostic::file_error(
            PACKAGE_UNSUPPORTED,
            NO_FILE,
            message,
        ));
    }
    let module = args.module_name.as_deref().unwrap_or(DEFAULT_MODULE);
    let output = args.output.clone().unwrap_or_else(|| PathBuf::from(module));
    let file = output.display().to_string();
    // Checked before anything is written, so that no source is overwritten.
    if args.files.iter().any(|input| same_file(&output, input)) {
        let message = format!("-o {file} is an input file; refusing to overwrite it");
        return Err(Diagnostic::file_error(PATH_CONFLICT, &file, message));
    }
    let sdk = toolchain::developer_dir(args.sdk.as_deref(), var(toolchain::SDK_VAR))
        .and_then(|dir| toolchain::find_sdk(&dir))
        .map_err(setup)?;
    let path = var("PATH");
    let swiftc =
        toolchain::find_swiftc(var(toolchain::SWIFTC_VAR), path.as_deref()).map_err(setup)?;
    let linker = toolchain::find_linker(var(toolchain::LLD_VAR), path.as_deref()).map_err(setup)?;

    let plugin = macro_plugin(&mut std::io::stderr());
    let temp =
        TempDir::new().map_err(|e| internal(format!("cannot create a temporary folder: {e}")))?;
    let mut sources = prepare(&args.files, temp.path(), &mut std::io::stderr())?;
    let min_ios = args.min_ios.as_deref().unwrap_or(DEFAULT_MIN_IOS);
    let mut objects = Vec::new();
    if app.is_some_and(|options| options.mirror.is_some()) {
        objects.push(add_mirror(
            &swiftc,
            &sdk,
            min_ios,
            temp.path(),
            &mut sources,
        )?);
    }
    let shim = foundation_shim(&swiftc, &sdk, min_ios, temp.path(), &mut std::io::stderr());
    let job = Job {
        sdk: &sdk,
        min_ios: args.min_ios.as_deref().unwrap_or(DEFAULT_MIN_IOS),
        module,
        swiftc_extra: &[],
        plugin: plugin.as_deref(),
        shim: shim.as_deref(),
        module_cache: &temp.path().join("cache"),
        sources: &sources,
        object: &temp.path().join("main.o"),
        objects: &objects,
        executable: &temp.path().join("executable"),
    };
    run_tool(
        "swiftc",
        &swiftc,
        &toolchain::swiftc_args(&job),
        temp.path(),
    )?;
    run_tool(
        "linker",
        &linker,
        &toolchain::linker_args(&job),
        temp.path(),
    )?;

    let mut bytes = std::fs::read(job.executable)
        .map_err(|e| internal(format!("cannot read the linked executable: {e}")))?;
    let mut dirs = vec![temp.path(), sdk.root.as_path(), sdk.resources.as_path()];
    let sources: Vec<PathBuf> = args
        .files
        .iter()
        .filter_map(|file| std::path::absolute(file).ok())
        .collect();
    dirs.extend(sources.iter().filter_map(|file| file.parent()));
    scrub::HostPaths::new(&dirs, var).scrub(&mut bytes, &mut std::io::stderr());
    match app {
        Some(options) => {
            let contents = app::Contents {
                name: module,
                executable: bytes,
                sdk_version: &sdk.version,
                resources: &[],
                project: None,
            };
            app::write(options, contents, &output, &mut std::io::stderr())?;
        }
        None => write_atomic(&output, &bytes).map_err(|e| {
            let message = format!("cannot write {file}: {e}");
            Diagnostic::file_error(CANNOT_WRITE, &file, message)
        })?,
    }
    Ok(Built {
        output,
        bundles: Vec::new(),
        app: app.map(|options| options.kind),
    })
}

/// Adds the mirror agent to a build: its Swift source goes into `sources`, and
/// the compiled constructor that starts it is returned, to be linked.
fn add_mirror(
    swiftc: &Path,
    sdk: &toolchain::Sdk,
    min_ios: &str,
    dir: &Path,
    sources: &mut Vec<PathBuf>,
) -> Result<PathBuf, Diagnostic> {
    use crate::mirror::agent;
    sources.push(
        agent::write_source(dir)
            .map_err(|e| internal(format!("cannot write a temporary file: {e}")))?,
    );
    let clang = toolchain::beside(swiftc, "clang").map_err(setup)?;
    agent::compile_constructor(&clang, &sdk.root, min_ios, dir)
        .map_err(|why| Diagnostic::file_error(BUILD_FAILED, NO_FILE, why))
}

/// The SwiftData macro plugin, or `None` with a warning: a build that uses no
/// SwiftData does not need it.
fn macro_plugin(log: &mut dyn Write) -> Option<PathBuf> {
    match plugin::locate(var(plugin::PLUGIN_VAR)) {
        Ok(path) => Some(path),
        Err(why) => {
            let _ = writeln!(
                log,
                "warning: the SwiftData macro plugin is unavailable ({why}); @Model and @Query will not compile"
            );
            None
        }
    }
}

/// Builds the `FoundationEssentials` shim in a folder of `base`, or warns.
fn foundation_shim(
    swiftc: &Path,
    sdk: &toolchain::Sdk,
    min_ios: &str,
    base: &Path,
    log: &mut dyn Write,
) -> Option<PathBuf> {
    match plugin::build_shim(swiftc, sdk, min_ios, &base.join("shim")) {
        Ok(dir) => Some(dir),
        Err(why) => {
            let _ = writeln!(log, "warning: #Predicate will not compile ({why})");
            None
        }
    }
}

fn var(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

fn setup(error: toolchain::Error) -> Diagnostic {
    Diagnostic::file_error(BUILD_SETUP, NO_FILE, error.to_string())
}

fn internal(message: String) -> Diagnostic {
    Diagnostic::file_error(INTERNAL_ERROR, NO_FILE, message)
}

/// Writes the rewritten copies and the support file into `dir`, reporting each
/// rewrite to `log`, and returns their paths.
fn prepare(files: &[PathBuf], dir: &Path, log: &mut dyn Write) -> Result<Vec<PathBuf>, Diagnostic> {
    let write = |name: OsString, contents: &str| {
        let path = dir.join(name);
        std::fs::write(&path, contents)
            .map_err(|e| internal(format!("cannot write a temporary file: {e}")))?;
        Ok::<_, Diagnostic>(path)
    };
    let mut copies = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let shown = file.display().to_string();
        let source = std::fs::read_to_string(file).map_err(|e| {
            let message = format!("cannot read {shown}: {e}");
            Diagnostic::file_error(CANNOT_READ, &shown, message)
        })?;
        let rewritten = rewrite::rewrite(&source, &shown)
            .map_err(|e| Diagnostic::file_error(INTERNAL_ERROR, &shown, e.to_string()))?;
        for note in &rewritten.notes {
            // A closed stderr is no reason to stop the build.
            let _ = writeln!(log, "{note}");
        }
        // The number keeps equal file names apart, which swiftc requires.
        let mut name = OsString::from(format!("{index}-"));
        name.push(file.file_stem().unwrap_or_default());
        name.push(".swift");
        copies.push(write(name, &rewritten.source)?);
    }
    copies.push(write(
        "openios-support.swift".into(),
        rewrite::SUPPORT_SOURCE,
    )?);
    Ok(copies)
}

/// Runs one tool without a shell and passes its output on to stderr.
fn run_tool(what: &str, program: &Path, args: &[OsString], dir: &Path) -> Result<(), Diagnostic> {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_remove("SDKROOT")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            let message = format!("cannot run {what} ({}): {e}", program.display());
            Diagnostic::file_error(BUILD_SETUP, NO_FILE, message)
        })?;
    let mut err = std::io::stderr().lock();
    // As above: the exit status is what matters.
    let _ = err.write_all(&output.stdout);
    let _ = err.write_all(&output.stderr);
    if output.status.success() {
        return Ok(());
    }
    let mut message = format!("{what} failed ({})", output.status);
    if output.stdout.is_empty() && output.stderr.is_empty() {
        message.push_str("; it printed nothing, so check that its runtime libraries are on PATH");
    }
    if let Some(hint) = macro_hint(&String::from_utf8_lossy(&output.stderr)) {
        message.push_str("; ");
        message.push_str(hint);
    }
    Err(Diagnostic::file_error(BUILD_FAILED, NO_FILE, message))
}

/// A hint for compiler errors about macros without a plugin on this host.
fn macro_hint(stderr: &str) -> Option<&'static str> {
    ["SwiftUIMacros", "SwiftDataMacros", "PreviewsMacros"]
        .iter()
        .any(|plugin| stderr.contains(plugin))
        .then_some(
            "hint: Apple ships this macro's compiler plugin only for macOS, and openios build \
             rewrites just @State and top-level #Preview (not @Entry, @Animatable or @Model)",
        )
}

/// A private folder that is removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!("openios-build-{}-{nanos}", std::process::id());
        let path = std::path::absolute(std::env::temp_dir().join(name))?;
        // Fails if the folder exists, so nothing foreign is ever removed.
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Nothing useful can be done about a leftover temporary folder.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolchain::tests::scratch;

    #[test]
    fn validates_versions_and_module_names() {
        for good in ["17", "17.0", "17.4.1"] {
            assert!(ios_version(good).is_ok());
        }
        for bad in ["", "17.", "x", "17.0.0.0", "17 -v"] {
            assert!(ios_version(bad).is_err(), "{bad}");
        }
        assert!(module_name("My_App2").is_ok());
        for bad in ["", "2App", "My App", "-x"] {
            assert!(module_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn copies_are_rewritten_and_originals_are_not() {
        let dir = scratch("prepare");
        let source = "struct A { @State var a = 0 }\n";
        let files = ["x", "y"].map(|sub| dir.join(sub).join("A.swift"));
        for file in &files {
            std::fs::create_dir(file.parent().unwrap()).unwrap();
            std::fs::write(file, source).unwrap();
        }
        let temp = TempDir::new().unwrap();
        let mut log = Vec::new();
        let copies = prepare(&files, temp.path(), &mut log).unwrap();
        assert_eq!(String::from_utf8(log).unwrap().matches("OI2007").count(), 2);
        let names: Vec<_> = copies.iter().filter_map(|c| c.file_name()).collect();
        assert_eq!(names, ["0-A.swift", "1-A.swift", "openios-support.swift"]);
        let copy = std::fs::read_to_string(&copies[0]).unwrap();
        assert!(copy.contains("@__OpenIOSState var a"));
        assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), source);
        let gone = temp.path().to_path_buf();
        drop(temp);
        assert!(!gone.exists());
        let missing = prepare(&[dir.join("no.swift")], &dir, &mut Vec::new()).unwrap_err();
        assert_eq!(missing.code, "OI1005");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hints_only_at_missing_macro_plugins() {
        let error = "error: external macro implementation type 'SwiftUIMacros.EntryMacro' \
                     could not be found";
        assert!(macro_hint(error).is_some());
        assert!(macro_hint("error: cannot find 'x' in scope").is_none());
    }
}
