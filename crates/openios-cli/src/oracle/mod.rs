//! The conformance oracle (device-free half): `openios debug oracle-gen`
//! turns the layout fixtures into one iOS harness app, and `openios debug
//! oracle-compare` compares frames recorded by that app with the engine's.
//!
//! The device half (building, signing, installing, running, pulling the JSON)
//! is started by the user; see `crates/openios-cli/ORACLE.md`.

mod compare;
mod harness;
mod instrument;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;

#[derive(Args)]
pub struct GenArgs {
    /// Folder with the `NN-name.swift` fixtures
    #[arg(long, value_name = "DIR", default_value = "fixtures")]
    fixtures: PathBuf,
    /// Where the harness project is written (a new or empty folder, or the
    /// output of an earlier run)
    #[arg(
        short,
        long,
        value_name = "DIR",
        default_value = "openios-oracle-harness"
    )]
    out: PathBuf,
    /// Bundle identifier of the harness app
    #[arg(long, value_name = "ID", default_value = harness::DEFAULT_BUNDLE_ID)]
    bundle_id: String,
}

#[derive(Args)]
pub struct CompareArgs {
    /// Folder with the fixtures and their `NN-name.ios.json` recordings
    #[arg(long, value_name = "DIR", default_value = "fixtures")]
    fixtures: PathBuf,
}

fn valid_bundle_id(id: &str) -> bool {
    id.contains('.')
        && !id.starts_with('.')
        && !id.ends_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

/// `openios debug oracle-gen`.
pub fn run_gen(args: &GenArgs) -> anyhow::Result<ExitCode> {
    let mut log = std::io::stdout();
    generate(args, &mut log)
}

/// Writes the harness for `fixtures` into `out` with the default bundle id
/// and drops the log (for the project-reader test in `build`).
#[cfg(test)]
pub(crate) fn generate_into(fixtures: &Path, out: &Path) -> anyhow::Result<()> {
    let args = GenArgs {
        fixtures: fixtures.to_path_buf(),
        out: out.to_path_buf(),
        bundle_id: harness::DEFAULT_BUNDLE_ID.to_string(),
    };
    generate(&args, &mut Vec::new()).map(|_| ())
}

fn generate(args: &GenArgs, log: &mut dyn Write) -> anyhow::Result<ExitCode> {
    if !valid_bundle_id(&args.bundle_id) {
        anyhow::bail!("'{}' is not a bundle identifier", args.bundle_id);
    }
    check_output(&args.out)?;
    let mut fixtures: Vec<PathBuf> = std::fs::read_dir(&args.fixtures)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", args.fixtures.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "swift"))
        .collect();
    fixtures.sort();

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    let mut manifest_fixtures = Vec::new();
    for path in &fixtures {
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let shown = path.display().to_string();
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(e) => {
                writeln!(log, "SKIPPED {id}: cannot read {shown}: {e}")?;
                skipped.push((id, vec![format!("cannot read: {e}")]));
                continue;
            }
        };
        let namespace = harness::namespace(&id);
        match instrument::instrument(&source, &shown, &namespace) {
            Ok(done) => {
                writeln!(log, "included {id}: {} probes", done.probes.len())?;
                for note in &done.notes {
                    writeln!(log, "{note}")?;
                }
                manifest_fixtures.push(serde_json::json!({
                    "id": id,
                    "probes": done.probes.iter().map(instrument::Probe::tag).collect::<Vec<_>>(),
                }));
                entries.push(harness::Entry {
                    id,
                    namespace,
                    source: done.source,
                });
            }
            Err(problems) => {
                writeln!(log, "SKIPPED {id}: cannot be instrumented")?;
                let mut reasons = Vec::new();
                for problem in &problems {
                    writeln!(log, "{problem}")?;
                    reasons.push(format!(
                        "{}:{}: {}",
                        problem.line, problem.col, problem.message
                    ));
                }
                skipped.push((id, reasons));
            }
        }
    }
    if entries.is_empty() {
        anyhow::bail!("no fixture could be instrumented; nothing was written");
    }
    harness::write_project(&args.out, &entries, &args.bundle_id)?;
    let manifest = serde_json::json!({
        "format": compare::FORMAT,
        "bundle_id": args.bundle_id,
        "fixtures": manifest_fixtures,
        "skipped": skipped
            .iter()
            .map(|(id, reasons)| serde_json::json!({"id": id, "reasons": reasons}))
            .collect::<Vec<_>>(),
    });
    std::fs::write(
        args.out.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;
    writeln!(
        log,
        "wrote {} ({} fixtures, {} skipped). Not built, not signed, nothing installed.",
        args.out.display(),
        entries.len(),
        skipped.len()
    )?;
    Ok(ExitCode::SUCCESS)
}

/// The folder must be new, empty, or an earlier harness (which is replaced).
fn check_output(out: &Path) -> anyhow::Result<()> {
    if !out.exists() {
        return Ok(());
    }
    let mut entries = std::fs::read_dir(out)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", out.display()))?
        .peekable();
    if entries.peek().is_none() {
        return Ok(());
    }
    let ours = out.join(format!("{}.xcodeproj", harness::APP));
    if !ours.is_dir() {
        anyhow::bail!(
            "{} is not empty and holds no earlier harness; choose another folder",
            out.display()
        );
    }
    let _ = std::fs::remove_dir_all(&ours);
    let _ = std::fs::remove_dir_all(out.join(harness::APP));
    Ok(())
}

/// `openios debug oracle-compare`.
pub fn run_compare(args: &CompareArgs) -> anyhow::Result<ExitCode> {
    let summary = compare::compare_dir(&args.fixtures, &mut std::io::stdout())?;
    println!(
        "{} compared, {} skipped, {} failed",
        summary.compared, summary.skipped, summary.failed
    );
    Ok(if summary.failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    /// Instruments every real fixture; the probes of each must pair up with
    /// the engine's own nodes (same line and kind), which checks the tags
    /// without a device.
    #[test]
    fn probes_pair_with_engine_nodes_for_every_instrumentable_fixture() {
        let mut instrumented = 0;
        let mut paired = 0;
        for entry in std::fs::read_dir(fixtures_dir()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "swift") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let name = path.file_stem().unwrap().to_str().unwrap().to_string();
            let Ok(done) = instrument::instrument(&source, &name, "Fx") else {
                continue;
            };
            let options = openios_preview::Options::default();
            let out = openios_preview::render_file(&path, &options).unwrap();
            let engine = compare::flatten(&out.layout);
            let keys: Vec<(u32, &str)> = done.probes.iter().map(|p| (p.line, p.kind)).collect();
            let found = compare::pair(&keys, &engine);
            for (probe, node) in done.probes.iter().zip(&found) {
                assert!(node.is_some(), "{name}: no engine node for {}", probe.tag());
            }
            instrumented += 1;
            paired += found.len();
        }
        assert!(instrumented >= 5, "{instrumented}");
        assert!(paired >= 20, "{paired}");
    }

    #[test]
    fn generates_a_project_and_names_what_it_skips() {
        let dir = std::env::temp_dir().join(format!("openios-oracle-gen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let args = GenArgs {
            fixtures: fixtures_dir(),
            out: dir.join("h"),
            bundle_id: harness::DEFAULT_BUNDLE_ID.to_string(),
        };
        let mut log = Vec::new();
        let _ = generate(&args, &mut log).unwrap();
        let log = String::from_utf8(log).unwrap();
        // A second run replaces the first.
        let _ = generate(&args, &mut Vec::new()).unwrap();
        let project =
            std::fs::read_to_string(dir.join("h/OracleHarness.xcodeproj/project.pbxproj")).unwrap();
        let registry =
            std::fs::read_to_string(dir.join("h/OracleHarness/OracleFixtures.swift")).unwrap();
        let manifest = std::fs::read_to_string(dir.join("h/manifest.json")).unwrap();
        let font = dir.join("h/OracleHarness/Inter-Regular.ttf").is_file();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(log.contains("included 02-vstack-colors"), "{log}");
        assert!(
            log.contains("SKIPPED 12-unsupported: cannot be instrumented"),
            "{log}"
        );
        assert!(log.contains("OI2301"), "{log}");
        assert!(registry.contains("id: \"02-vstack-colors\""));
        assert!(!registry.contains("12-unsupported"));
        assert!(project.contains("Fixtures/02-vstack-colors.swift"));
        assert!(manifest.contains("\"12-unsupported\""));
        assert!(font);
    }

    #[test]
    fn refuses_a_folder_that_is_not_ours() {
        let dir = std::env::temp_dir().join(format!("openios-oracle-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("precious.txt"), "x").unwrap();
        let args = GenArgs {
            fixtures: fixtures_dir(),
            out: dir.clone(),
            bundle_id: harness::DEFAULT_BUNDLE_ID.to_string(),
        };
        let error = generate(&args, &mut Vec::new()).unwrap_err().to_string();
        let kept = dir.join("precious.txt").is_file();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(error.contains("not empty"), "{error}");
        assert!(kept);
    }

    #[test]
    fn bundle_ids_are_checked() {
        assert!(valid_bundle_id("dev.openios.oracleharness"));
        assert!(!valid_bundle_id("nodots"));
        assert!(!valid_bundle_id("a b.c"));
    }
}
