//! `openios build` for a SwiftPM package: stage a copy, resolve it, rewrite,
//! and run `swift build` with a Swift SDK bundle generated for the user's Apple
//! SDK. Everything written for the build lies below `<package>/.build/openios`.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use openios_preview::{Diagnostic, PATH_CONFLICT};
use serde::Deserialize;

use super::app;
use super::plugin;
use super::scrub::HostPaths;
use super::stage::{self, key, refused, RewrittenFiles, SUPPORT_NAME};
use super::zip;
use super::{
    internal, macro_hint, rewrite, setup, toolchain, var, BuildArgs, Built, BUILD_FAILED,
    BUILD_SETUP, NO_FILE,
};
use crate::output::write_atomic;

const PINS_CHANGED: &str = "OI2011";
const BUNDLE_LEFTOVERS: &str = "OI2012";
const PINS: &str = "Package.resolved";

/// The package folder, if the arguments name a package rather than sources.
pub fn package_dir(files: &[PathBuf]) -> Result<Option<PathBuf>, Diagnostic> {
    let names_package =
        |p: &&PathBuf| p.is_dir() || p.file_name() == Some("Package.swift".as_ref());
    let Some(named) = files.iter().find(names_package) else {
        return Ok(None);
    };
    if files.len() > 1 {
        let message = "give either one package or Swift source files, not both or several";
        return Err(refused(named, message.to_string()));
    }
    let dir = match named.parent() {
        _ if named.is_dir() => named.as_path(),
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let dir = std::path::absolute(dir).map_err(|e| refused(named, e.to_string()))?;
    if !dir.join("Package.swift").is_file() {
        let message = format!("no Package.swift in {}", dir.display());
        return Err(refused(named, message));
    }
    Ok(Some(dir))
}

fn refused_options(args: &BuildArgs, package: &Path) -> Result<(), Diagnostic> {
    if args.mirror {
        let message = "--mirror is not supported for a SwiftPM package yet; use an Xcode project \
                       or source files"
            .to_string();
        return Err(refused(&package.join("Package.swift"), message));
    }
    let options = [
        ("--min-ios", args.min_ios.is_some(), "platforms"),
        ("--module-name", args.module_name.is_some(), "targets"),
    ];
    match options.iter().find(|(_, given, _)| *given) {
        None => Ok(()),
        Some((flag, _, field)) => {
            let message = format!(
                "{flag} does not apply to a package build: the manifest's '{field}' decides"
            );
            Err(refused(&package.join("Package.swift"), message))
        }
    }
}

/// The parts of `swift package describe --type json` that are used.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Description {
    dependencies: Vec<Dependency>,
    products: Vec<Product>,
    targets: Vec<Target>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Dependency {
    identity: String,
    #[serde(rename = "type")]
    kind: String,
    path: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Product {
    name: String,
    #[serde(rename = "type")]
    kind: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Target {
    name: String,
    /// Relative to the package.
    path: String,
    #[serde(rename = "type")]
    kind: String,
    module_type: String,
    /// Relative to `path`.
    sources: Vec<String>,
}

impl Target {
    /// Whether it is Swift code compiled for the device.
    fn is_device_swift(&self) -> bool {
        self.module_type == "SwiftTarget" && matches!(self.kind.as_str(), "library" | "executable")
    }

    fn source_files<'a>(&'a self, package: &Path) -> impl Iterator<Item = PathBuf> + 'a {
        let dir = package.join(&self.path);
        self.sources.iter().map(move |source| dir.join(source))
    }
}

/// The executable product to build.
fn select_product(
    description: &Description,
    wanted: Option<&str>,
    manifest: &Path,
) -> Result<String, Diagnostic> {
    let names: Vec<&str> = description
        .products
        .iter()
        .filter(|p| p.kind.contains_key("executable"))
        .map(|p| p.name.as_str())
        .collect();
    let list = names.join(", ");
    let message = match (wanted, names.as_slice()) {
        (_, []) => "the package has no executable product (it contains only libraries or \
                    other targets); openios build needs an app executable"
            .to_string(),
        (Some(wanted), _) if names.contains(&wanted) => return Ok(wanted.to_string()),
        (Some(wanted), _) => format!("no executable product '{wanted}'; there is: {list}"),
        (None, [only]) => return Ok((*only).to_string()),
        (None, _) => format!("several executable products, pick one with --product: {list}"),
    };
    Err(refused(manifest, message))
}

/// One package and its folder.
struct Package {
    dir: PathBuf,
    description: Description,
}

/// The folders of the local path dependencies of a package, all of which must
/// lie inside `boundary`.
fn local_dependencies(
    description: &Description,
    boundary: &Path,
    manifest: &Path,
) -> Result<Vec<PathBuf>, Diagnostic> {
    let mut found = Vec::new();
    for dependency in &description.dependencies {
        let name = &dependency.identity;
        let message = match (dependency.kind.as_str(), &dependency.path) {
            ("sourceControl", _) => continue,
            ("fileSystem", Some(path)) if key(path).starts_with(key(boundary)) => {
                found.push(path.clone());
                continue;
            }
            ("fileSystem", _) => format!(
                "local path dependency '{name}' is outside the package folder (or given as an \
                 absolute path), which openios build does not copy"
            ),
            (kind, _) => format!("dependency '{name}' of kind '{kind}' is not supported"),
        };
        return Err(refused(manifest, message));
    }
    Ok(found)
}

/// Git settings for the checkouts SwiftPM makes, appended after any the user
/// already passes through `GIT_CONFIG_COUNT`: some dependencies (RxSwift via
/// Moya) contain symlinks that Windows refuses to create, others nest
/// submodules past the 260-character path limit. Neither file is compiled.
fn git_overrides(existing: Option<&str>) -> Vec<(String, String)> {
    let first = existing
        .and_then(|n| n.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let settings = [("core.symlinks", "false"), ("core.longpaths", "true")];
    let mut env = vec![(
        "GIT_CONFIG_COUNT".to_owned(),
        (first + settings.len()).to_string(),
    )];
    for (i, (key, value)) in settings.iter().enumerate() {
        env.push((format!("GIT_CONFIG_KEY_{}", first + i), (*key).to_owned()));
        env.push((
            format!("GIT_CONFIG_VALUE_{}", first + i),
            (*value).to_owned(),
        ));
    }
    env
}

/// How to run `swift`.
struct Swift {
    program: PathBuf,
    /// Output paths below this folder are shown below `package`.
    stage: PathBuf,
    package: PathBuf,
}

impl Swift {
    fn output(&self, args: &[OsString], dir: &Path) -> Result<Output, Diagnostic> {
        // SDKROOT stays: the manifest is compiled for this host.
        let count = std::env::var("GIT_CONFIG_COUNT").ok();
        Command::new(&self.program)
            .args(args)
            .envs(git_overrides(count.as_deref()))
            .current_dir(dir)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| {
                let message = format!("cannot run swift ({}): {e}", self.program.display());
                Diagnostic::file_error(BUILD_SETUP, NO_FILE, message)
            })
    }

    fn shown(&self, bytes: &[u8]) -> String {
        original_paths(&String::from_utf8_lossy(bytes), &self.stage, &self.package)
    }

    /// Runs `swift`, passes its messages on and returns its standard output;
    /// with `echo` that is passed on as well.
    fn run(
        &self,
        what: &str,
        args: &[OsString],
        dir: &Path,
        echo: bool,
    ) -> Result<Vec<u8>, Diagnostic> {
        let output = self.output(args, dir)?;
        let failed = !output.status.success();
        let mut text = String::new();
        if echo || failed {
            text.push_str(&self.shown(&output.stdout));
        }
        text.push_str(&self.shown(&output.stderr));
        // A closed stderr is no reason to stop: the exit status is what matters.
        let _ = std::io::stderr().write_all(text.as_bytes());
        if !failed {
            return Ok(output.stdout);
        }
        let mut message = format!("{what} failed ({})", output.status);
        if output.stdout.is_empty() && output.stderr.is_empty() {
            message
                .push_str("; it printed nothing, so check that its runtime libraries are on PATH");
        }
        if let Some(hint) = macro_hint(&text) {
            message.push_str("; ");
            message.push_str(hint);
        }
        Err(Diagnostic::file_error(BUILD_FAILED, NO_FILE, message))
    }

    fn describe(&self, dir: &Path, scratch: &Path) -> Result<Description, Diagnostic> {
        let args = args(&[
            &"package",
            &"--scratch-path",
            &scratch,
            &"describe",
            &"--type",
            &"json",
        ]);
        let json = self.run("swift package describe", &args, dir, false)?;
        serde_json::from_slice(&json)
            .map_err(|e| internal(format!("cannot read 'swift package describe' output: {e}")))
    }

    /// The package in `dir`, first, and its local dependencies inside it.
    fn describe_tree(&self, dir: &Path, scratch: &Path) -> Result<Vec<Package>, Diagnostic> {
        let mut found: Vec<Package> = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(next) = pending.pop() {
            if found.iter().any(|p| key(&p.dir) == key(&next)) {
                continue;
            }
            let description = self.describe(&next, scratch)?;
            let manifest = next.join("Package.swift");
            pending.extend(local_dependencies(&description, dir, &manifest)?);
            found.push(Package {
                dir: next,
                description,
            });
        }
        Ok(found)
    }
}

fn args(parts: &[&dyn AsRef<OsStr>]) -> Vec<OsString> {
    parts.iter().map(|a| (*a).as_ref().to_os_string()).collect()
}

/// Replaces the staged folder by the package folder in tool output.
fn original_paths(text: &str, stage: &Path, package: &Path) -> String {
    let native = |p: &Path| p.display().to_string();
    let forward = |p: &Path| native(p).replace('\\', "/");
    text.replace(&native(stage), &native(package))
        .replace(&forward(stage), &forward(package))
}

/// A target that needs the alias, and the first of its rewritten files.
struct Needed {
    package: PathBuf,
    target: String,
    first: PathBuf,
}

fn needing_support(packages: &[Package], rewritten: &RewrittenFiles) -> Vec<Needed> {
    let mut needed = Vec::new();
    for package in packages {
        let targets = &package.description.targets;
        for target in targets.iter().filter(|t| t.is_device_swift()) {
            let first = target
                .source_files(&package.dir)
                .find_map(|source| rewritten.get(&key(&source)));
            if let Some(first) = first {
                needed.push(Needed {
                    package: package.dir.clone(),
                    target: target.name.clone(),
                    first: first.clone(),
                });
            }
        }
    }
    needed
}

/// Whether the manifest compiles `file` as part of the target.
fn compiles(package: &Path, description: &Description, target: &str, file: &Path) -> bool {
    description
        .targets
        .iter()
        .filter(|t| t.name == target)
        .any(|t| t.source_files(package).any(|s| key(&s) == key(file)))
}

/// Declares the alias once in each target that had a rewrite: in a support
/// file next to the first rewritten source or, if the manifest's source list
/// leaves that file out, at the end of that source.
fn add_support(
    swift: &Swift,
    scratch: &Path,
    trees: &[PathBuf],
    needed: &[Needed],
) -> Result<(), Diagnostic> {
    let files: Vec<PathBuf> = needed
        .iter()
        .map(|n| n.first.with_file_name(SUPPORT_NAME))
        .collect();
    for tree in trees {
        stage::drop_stale_support(tree, &files)?;
    }
    for file in &files {
        stage::write_if_changed(file, rewrite::SUPPORT_SOURCE.as_bytes())?;
    }
    let mut described: Vec<(&Path, Description)> = Vec::new();
    for (need, file) in needed.iter().zip(&files) {
        let dir = need.package.as_path();
        if !described.iter().any(|(known, _)| *known == dir) {
            described.push((dir, swift.describe(dir, scratch)?));
        }
        let listed = described
            .iter()
            .any(|(known, d)| *known == dir && compiles(dir, d, &need.target, file));
        if !listed {
            stage::remove(file).map_err(|e| stage::cannot_write(file, &e))?;
            let mut source = std::fs::read(&need.first)
                .map_err(|e| internal(format!("cannot read a staged source: {e}")))?;
            source.extend_from_slice(stage::appended_support().as_bytes());
            stage::write_if_changed(&need.first, &source)?;
        }
    }
    Ok(())
}

/// Refuses an output path that would replace part of the package.
fn check_output(output: &Path, package: &Path, target_dirs: &[PathBuf]) -> Result<(), Diagnostic> {
    let shown = output.display().to_string();
    let refuse = |why: &str| {
        let message = format!("-o {shown} {why}; refusing to write it");
        Err(Diagnostic::file_error(PATH_CONFLICT, &shown, message))
    };
    let path = key(output);
    let build = package.join(".build");
    if path.starts_with(key(&build.join("openios"))) {
        return refuse("is inside .build/openios, which belongs to openios build");
    }
    if !path.starts_with(key(package)) || path.starts_with(key(&build)) {
        return Ok(());
    }
    let name = output.file_name().unwrap_or_default();
    if stage::is_manifest(name) || name.eq_ignore_ascii_case(PINS) {
        return refuse("is a package manifest");
    }
    if path.starts_with(key(&package.join(".git"))) {
        return refuse("is inside .git");
    }
    if target_dirs.iter().any(|dir| path.starts_with(key(dir))) {
        return refuse("is inside the sources of a target");
    }
    if output.is_file() && !is_macho(output) && !zip::is_ours(output) {
        return refuse("is an existing file of the package");
    }
    Ok(())
}

/// Whether the file is a 64-bit Mach-O, such as an earlier output of ours.
fn is_macho(path: &Path) -> bool {
    let mut magic = [0; 4];
    std::fs::File::open(path)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut magic))
        .is_ok_and(|()| u32::from_le_bytes(magic) == 0xfeed_facf)
}

/// The folders of all targets, as they are in the user's package.
fn target_dirs(packages: &[Package], stage: &Path, package: &Path) -> Vec<PathBuf> {
    let stage = key(stage);
    packages
        .iter()
        .flat_map(|p| p.description.targets.iter().map(|t| p.dir.join(&t.path)))
        .filter_map(|dir| Some(package.join(key(&dir).strip_prefix(&stage).ok()?)))
        .collect()
}

/// The resource folders SwiftPM put next to the executable.
fn resource_bundles(bin: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(bin)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension() == Some("bundle".as_ref()) && path.is_dir())
        .collect();
    found.sort();
    found
}

/// Copies one resource folder to `to`. Files already there and not in the
/// bundle are left alone, and reported.
fn copy_bundle(from: &Path, to: &Path) -> Result<(), Diagnostic> {
    if std::fs::symlink_metadata(to).is_ok_and(|m| !m.is_dir()) {
        let error = std::io::Error::other("it exists and is not a folder");
        return Err(stage::cannot_write(to, &error));
    }
    for file in stage::files_below(from)? {
        let target = to.join(file.strip_prefix(from).unwrap_or(&file));
        let copy = || -> std::io::Result<()> {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_atomic(&target, &std::fs::read(&file)?)
        };
        copy().map_err(|e| stage::cannot_write(&target, &e))?;
    }
    let extra = stage::files_below(to)?
        .iter()
        .any(|old| !from.join(old.strip_prefix(to).unwrap_or(old)).is_file());
    if extra {
        let message = "holds files that are not part of the new bundle; they were left in place";
        let note = stage::warning(BUNDLE_LEFTOVERS, to, message);
        stage::report(&mut std::io::stderr(), &note);
    }
    Ok(())
}

/// Folders of our own below `<package>/.build/openios`.
struct Work {
    scratch: PathBuf,
    sdks: PathBuf,
    bundle: PathBuf,
    stage: PathBuf,
    /// Originals of rewritten dependency sources.
    pristine: PathBuf,
    /// SwiftPM's scratch folder for describing dependencies.
    describe: PathBuf,
    linker: PathBuf,
}

/// Creates the folders, refusing any that is a link.
fn work_folders(package: &Path) -> Result<Work, Diagnostic> {
    let name = package.file_name().ok_or_else(|| {
        let message = "a package at the root of a drive is not supported";
        refused(package, message.to_string())
    })?;
    let build = package.join(".build");
    let root = build.join("openios");
    let stages = root.join("stage");
    let sdks = root.join("sdks");
    let work = Work {
        scratch: root.join("scratch"),
        bundle: sdks.join("openios.artifactbundle"),
        sdks,
        stage: stages.join(name),
        pristine: root.join("pristine"),
        describe: root.join("describe"),
        linker: root.join("bin"),
    };
    for dir in [
        &build,
        &root,
        &work.scratch,
        &work.sdks,
        &work.bundle,
        &stages,
        &work.pristine,
        &work.describe,
        &work.linker,
    ] {
        stage::real_dir(dir)?;
    }
    Ok(work)
}

/// SwiftPM's dependency checkouts.
fn checkouts(scratch: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(scratch.join("checkouts"))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()))
        .collect();
    found.sort();
    found
}

/// Rewrites the sources of dependency checkouts that a target compiles, adding
/// the packages involved to `packages`.
fn rewrite_checkouts(
    swift: &Swift,
    work: &Work,
    packages: &mut Vec<Package>,
    rewritten: &mut RewrittenFiles,
    log: &mut dyn Write,
) -> Result<(), Diagnostic> {
    for checkout in checkouts(&work.scratch) {
        let saved = work.pristine.join(checkout.file_name().unwrap_or_default());
        let found = stage::candidates(&checkout, &saved, log)?;
        if found.is_empty() {
            continue;
        }
        let tree = swift.describe_tree(&checkout, &work.describe)?;
        let compiled: Vec<PathBuf> = tree
            .iter()
            .flat_map(|p| {
                p.description
                    .targets
                    .iter()
                    .filter(|t| t.is_device_swift())
                    .flat_map(|t| t.source_files(&p.dir))
            })
            .map(|source| key(&source))
            .collect();
        for candidate in &found {
            let file = key(candidate.path());
            if compiled.contains(&file) {
                candidate.apply(log)?;
                rewritten.insert(file, candidate.path().to_path_buf());
            }
        }
        packages.extend(tree);
    }
    Ok(())
}

/// Resolves the dependencies of the staged package.
fn resolve(swift: &Swift, work: &Work, log: &mut dyn Write) -> Result<(), Diagnostic> {
    // A closed stderr is no reason to stop the build.
    let _ = writeln!(
        log,
        "resolving dependencies (SwiftPM fetches any remote ones over the network)"
    );
    let resolve = args(&[&"package", &"--scratch-path", &work.scratch, &"resolve"]);
    swift.run("swift package resolve", &resolve, &work.stage, true)?;
    let theirs = std::fs::read(swift.package.join(PINS)).ok();
    if theirs.is_some() && theirs != std::fs::read(work.stage.join(PINS)).ok() {
        let message = "SwiftPM changed the pins in the compiled copy; your file is unchanged";
        let note = stage::warning(PINS_CHANGED, &swift.package.join(PINS), message);
        stage::report(log, &note);
    }
    let registry = work.scratch.join("registry").join("downloads");
    if std::fs::read_dir(registry).is_ok_and(|mut d| d.next().is_some()) {
        let message = "registry dependencies are not supported".to_string();
        return Err(refused(&swift.package.join("Package.swift"), message));
    }
    Ok(())
}

pub fn build(
    options: &BuildArgs,
    app: Option<&app::Options>,
    package: &Path,
) -> Result<Built, Diagnostic> {
    refused_options(options, package)?;
    // Checked before anything is written; again once the targets are known.
    if let Some(output) = &options.output {
        check_output(output, package, &[])?;
    }
    let sdk = toolchain::developer_dir(options.sdk.as_deref(), var(toolchain::SDK_VAR))
        .and_then(|dir| toolchain::find_sdk(&dir))
        .map_err(setup)?;
    let path = var("PATH");
    let swiftc =
        toolchain::find_swiftc(var(toolchain::SWIFTC_VAR), path.as_deref()).map_err(setup)?;
    let program = toolchain::beside(&swiftc, "swift").map_err(setup)?;
    let librarian = toolchain::beside(&swiftc, "llvm-ar").map_err(setup)?;
    let linker = toolchain::find_linker(var(toolchain::LLD_VAR), path.as_deref()).map_err(setup)?;
    toolchain::check_host_sdk(cfg!(windows), var("SDKROOT")).map_err(setup)?;
    let host = toolchain::host_triple(&swiftc).map_err(setup)?;

    let work = work_folders(package)?;
    let swift = Swift {
        program,
        stage: work.stage.clone(),
        package: package.to_path_buf(),
    };
    let mut log = std::io::stderr();
    let mut rewritten = stage::sync(package, &work.stage, &mut log)?;

    // Describing needs no dependencies, so refusals come before any download.
    let mut packages = swift.describe_tree(&work.stage, &work.scratch)?;
    let Some(root) = packages.first() else {
        return Err(internal("the package was not described".to_string()));
    };
    let manifest = package.join("Package.swift");
    let product = select_product(&root.description, options.product.as_deref(), &manifest)?;
    let output = options
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from(&product));
    let protected = target_dirs(&packages, &work.stage, package);
    check_output(&output, package, &protected)?;

    resolve(&swift, &work, &mut log)?;
    rewrite_checkouts(&swift, &work, &mut packages, &mut rewritten, &mut log)?;
    let mut trees = checkouts(&work.scratch);
    trees.push(work.stage.clone());
    let needed = needing_support(&packages, &rewritten);
    add_support(&swift, &work.describe, &trees, &needed)?;

    let ld = work.linker.join(toolchain::executable("ld64.lld"));
    toolchain::copy_linker(&linker, &ld).map_err(|e| stage::cannot_write(&ld, &e))?;
    for (file, contents) in toolchain::bundle_files(&sdk, &host, &librarian, &ld).map_err(setup)? {
        stage::write_if_changed(&work.bundle.join(file), contents.as_bytes())?;
    }

    let mut command = args(&[
        &"build",
        &"--build-system",
        &"native",
        &"--swift-sdks-path",
        &work.sdks,
        &"--swift-sdk",
        &toolchain::SDK_ID,
        &"--scratch-path",
        &work.scratch,
        &"--product",
        &product,
    ]);
    if options.release {
        command.extend(args(&[&"-c", &"release"]));
    }
    command.extend(plugin::swiftpm_cross_import());
    if let Some(plugin) = super::macro_plugin(&mut log) {
        command.extend(plugin::swiftpm_flags(&plugin));
    }
    if let Some(dir) = super::foundation_shim(&swiftc, &sdk, "17.0", &work.linker, &mut log) {
        command.extend(plugin::swiftpm_shim_flags(&dir));
    }
    let mut query = command.clone();
    query.push("--show-bin-path".into());
    let bin = swift.run("swift build --show-bin-path", &query, &work.stage, false)?;
    let bin = PathBuf::from(String::from_utf8_lossy(&bin).trim());
    if !key(&bin).starts_with(key(&work.scratch)) {
        let message = format!(
            "SwiftPM names an unexpected build folder: {}",
            bin.display()
        );
        return Err(internal(message));
    }
    // Bundles of an earlier build must not be mistaken for those of this one.
    for old in resource_bundles(&bin) {
        stage::remove(&old).map_err(|e| stage::cannot_write(&old, &e))?;
    }
    swift.run("swift build", &command, &work.stage, true)?;
    let mut dirs = vec![
        package,
        &work.stage,
        &work.scratch,
        &sdk.root,
        &sdk.resources,
    ];
    dirs.extend(swiftc.parent());
    let executable = read_executable(&bin, &product, &HostPaths::new(&dirs, var))?;
    match app {
        Some(app) => deliver_app(app, &bin, &product, executable, &sdk.version, output),
        None => deliver(&bin, executable, output, package, &protected),
    }
}

/// The built executable, without the paths of this host.
fn read_executable(bin: &Path, product: &str, host: &HostPaths) -> Result<Vec<u8>, Diagnostic> {
    let mut bytes = std::fs::read(bin.join(product))
        .map_err(|e| internal(format!("cannot read the built executable: {e}")))?;
    host.scrub(&mut bytes, &mut std::io::stderr());
    Ok(bytes)
}

/// Packages the executable and its resource bundles as an app. SwiftPM's
/// `Bundle.module` looks for them at the root of the app.
fn deliver_app(
    app: &app::Options,
    bin: &Path,
    product: &str,
    executable: Vec<u8>,
    sdk_version: &str,
    output: PathBuf,
) -> Result<Built, Diagnostic> {
    let resources = resource_bundles(bin);
    let contents = app::Contents {
        name: product,
        executable,
        sdk_version,
        resources: &resources,
        project: None,
    };
    app::write(app, contents, &output, &mut std::io::stderr())?;
    Ok(Built {
        output,
        bundles: resources
            .iter()
            .filter_map(|path| path.file_name().map(PathBuf::from))
            .collect(),
        app: Some(app.kind),
    })
}

/// Copies the executable and its resource bundles out of the build folder.
fn deliver(
    bin: &Path,
    bytes: Vec<u8>,
    output: PathBuf,
    package: &Path,
    protected: &[PathBuf],
) -> Result<Built, Diagnostic> {
    let beside = match output.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let bundles: Vec<(PathBuf, PathBuf)> = resource_bundles(bin)
        .into_iter()
        .filter_map(|from| {
            let to = beside.join(from.file_name()?);
            Some((from, to))
        })
        .collect();
    for (_, to) in &bundles {
        check_output(to, package, protected)?;
    }
    write_atomic(&output, &bytes).map_err(|e| stage::cannot_write(&output, &e))?;
    for (from, to) in &bundles {
        copy_bundle(from, to)?;
    }
    Ok(Built {
        output,
        bundles: bundles.into_iter().map(|(_, to)| to).collect(),
        app: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::toolchain::tests::{scratch, touch};

    #[test]
    fn git_overrides_append_after_the_users_own() {
        let pair = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(
            git_overrides(None),
            vec![
                pair("GIT_CONFIG_COUNT", "2"),
                pair("GIT_CONFIG_KEY_0", "core.symlinks"),
                pair("GIT_CONFIG_VALUE_0", "false"),
                pair("GIT_CONFIG_KEY_1", "core.longpaths"),
                pair("GIT_CONFIG_VALUE_1", "true"),
            ]
        );
        let after = git_overrides(Some("3"));
        assert_eq!(after[0], pair("GIT_CONFIG_COUNT", "5"));
        assert_eq!(after[1], pair("GIT_CONFIG_KEY_3", "core.symlinks"));
        assert_eq!(
            git_overrides(Some("junk"))[0],
            pair("GIT_CONFIG_COUNT", "2")
        );
    }

    fn description(json: &str) -> Description {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn selects_the_executable_product() {
        let manifest = Path::new("Package.swift");
        let one = description(
            r#"{"name":"P","products":[
                {"name":"L","type":{"library":["automatic"]},"targets":["L"]},
                {"name":"App","type":{"executable":null},"targets":["App"]}]}"#,
        );
        assert_eq!(select_product(&one, None, manifest).unwrap(), "App");
        assert_eq!(select_product(&one, Some("App"), manifest).unwrap(), "App");
        let error = select_product(&one, Some("L"), manifest).unwrap_err();
        assert_eq!(error.code, "OI9008");
        assert!(error.message.contains("there is: App"));
        let two = description(
            r#"{"products":[{"name":"A","type":{"executable":null}},
                            {"name":"B","type":{"executable":null}}]}"#,
        );
        let error = select_product(&two, None, manifest).unwrap_err();
        assert!(error.message.contains("--product: A, B"));
        assert_eq!(select_product(&two, Some("B"), manifest).unwrap(), "B");
        let none = description(r#"{"products":[{"name":"L","type":{"library":["automatic"]}}]}"#);
        for wanted in [None, Some("L")] {
            let error = select_product(&none, wanted, manifest).unwrap_err();
            assert!(error.message.contains("no executable product"));
        }
    }

    #[test]
    fn refuses_dependencies_outside_the_package() {
        let dir = scratch("deps");
        let one = |kind: &str, path: &Path| {
            let dependency = serde_json::json!({"identity": "d", "type": kind, "path": path});
            description(&serde_json::json!({"dependencies": [dependency]}).to_string())
        };
        let manifest = dir.join("Package.swift");
        let inside = one("fileSystem", &dir.join("Inner"));
        let found = local_dependencies(&inside, &dir, &manifest).unwrap();
        assert_eq!(found, [dir.join("Inner")]);
        let remote = one("sourceControl", &dir);
        let found = local_dependencies(&remote, &dir, &manifest).unwrap();
        assert!(found.is_empty());
        for (kind, path) in [
            ("fileSystem", dir.join("..").join("other")),
            ("registry", dir.clone()),
        ] {
            let error = local_dependencies(&one(kind, &path), &dir, &manifest).unwrap_err();
            assert_eq!(error.code, "OI9008", "{kind}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_the_targets_that_need_the_alias() {
        let dir = scratch("needed");
        let file = touch(dir.join("Sources/A/Sub/A.swift"), "");
        let description = description(
            r#"{"targets":[
              {"name":"A","path":"Sources/A","type":"library","module_type":"SwiftTarget",
               "sources":["B.swift","Sub/A.swift"]},
              {"name":"T","path":"Sources/A","type":"test","module_type":"SwiftTarget",
               "sources":["Sub/A.swift"]}]}"#,
        );
        let package = Package {
            dir: dir.clone(),
            description,
        };
        let rewritten = RewrittenFiles::from([(key(&file), file.clone())]);
        let needed = needing_support(std::slice::from_ref(&package), &rewritten);
        assert_eq!(needed.len(), 1);
        assert_eq!(needed[0].target, "A");
        assert!(compiles(&dir, &package.description, "A", &file));
        let support = file.with_file_name(SUPPORT_NAME);
        assert!(!compiles(&dir, &package.description, "A", &support));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn never_overwrites_the_package() {
        let dir = scratch("outputs");
        let source = touch(dir.join("Sources/A/A.swift"), "");
        let readme = touch(dir.join("README"), "text");
        let manifest = touch(dir.join("Package.swift"), "");
        let targets = [dir.join("Sources/A")];
        for bad in [
            source,
            readme,
            manifest,
            dir.join(PINS),
            dir.join("Package@swift-6.0.swift"),
            dir.join("Sources/A/new"),
            dir.join(".git/config"),
            dir.join(".build/openios/x"),
        ] {
            let error = check_output(&bad, &dir, &targets).unwrap_err();
            assert_eq!(error.code, "OI9004", "{}", bad.display());
        }
        let archive = dir.join("App.ipa");
        std::fs::write(&archive, zip::archive(&[]).unwrap()).unwrap();
        check_output(&archive, &dir, &targets).unwrap();
        let earlier = dir.join("App");
        std::fs::write(&earlier, 0xfeed_facf_u32.to_le_bytes()).unwrap();
        for good in [earlier, dir.join("new"), dir.join(".build/out")] {
            check_output(&good, &dir, &targets).unwrap();
        }
        check_output(&dir.join("../elsewhere"), &dir, &targets).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recognizes_package_arguments() {
        let dir = scratch("detect");
        assert_eq!(package_dir(&[dir.join("A.swift")]).unwrap(), None);
        let error = package_dir(std::slice::from_ref(&dir)).unwrap_err();
        assert!(error.message.starts_with("no Package.swift"));
        let manifest = touch(dir.join("Package.swift"), "");
        for given in [dir.clone(), manifest.clone()] {
            assert_eq!(package_dir(&[given]).unwrap(), Some(dir.clone()));
        }
        let error = package_dir(&[manifest, dir.join("A.swift")]).unwrap_err();
        assert_eq!(error.code, "OI9008");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shows_original_paths() {
        let stage = Path::new("/p/.build/openios/stage/p");
        let text = "/p/.build/openios/stage/p/Sources/a.swift:1:1: error";
        assert_eq!(
            original_paths(text, stage, Path::new("/p")),
            "/p/Sources/a.swift:1:1: error"
        );
    }

    #[test]
    fn copies_bundles_without_deleting() {
        let dir = scratch("bundle");
        touch(dir.join("bin/P_A.bundle/sub/seed.json"), "[]");
        let from = resource_bundles(&dir.join("bin"));
        assert_eq!(from.len(), 1);
        let to = dir.join("out/P_A.bundle");
        let old = touch(to.join("old.txt"), "old");
        copy_bundle(&from[0], &to).unwrap();
        assert!(to.join("sub/seed.json").is_file() && old.is_file());
        let file = touch(dir.join("out/file.bundle"), "");
        assert_eq!(copy_bundle(&from[0], &file).unwrap_err().code, "OI9002");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
