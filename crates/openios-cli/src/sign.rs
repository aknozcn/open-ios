//! `openios signing setup` and `openios sign`: sign an app with a real Apple
//! development certificate and profile fetched through the App Store Connect
//! API. The result is a signed `.app` and `.ipa`; whether an iPhone accepts
//! it is only known once it is installed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use anyhow::{bail, Context};
use clap::Args;
use openios_deploy::{
    check_app, generate_rsa_key, provision, sign_app, state_root, Account, AscClient, Jwt,
    SigningInput, DEFAULT_BASE,
};

use crate::build::zip;
use crate::sign_test::{copy_tree, unpack_ipa};

/// Overrides the App Store Connect address (for tests against a local fake).
const ENV_BASE_URL: &str = "OPENIOS_ASC_BASE_URL";

#[derive(Args)]
pub struct SetupArgs {
    /// The API key's Key ID (shown in App Store Connect)
    #[arg(long)]
    key_id: String,
    /// The Issuer ID (shown above the key list)
    #[arg(long)]
    issuer_id: String,
    /// Path of the AuthKey_<id>.p8 file; it is not copied
    #[arg(long, value_name = "P8")]
    key_path: PathBuf,
}

#[derive(Args)]
pub struct SignArgs {
    /// An unsigned .app folder or an .ipa written by `openios build`
    pub(crate) input: PathBuf,
    /// The app's bundle id (must match its Info.plist)
    #[arg(long)]
    pub(crate) bundle_id: String,
    /// The iPhone's UDID
    #[arg(long)]
    pub(crate) udid: String,
    /// Register the device in your Apple account when Apple does not know it
    #[arg(long)]
    pub(crate) register_device: bool,
    /// Where the signed .app and .ipa go (default: ./openios-signed)
    #[arg(long)]
    pub(crate) out: Option<PathBuf>,
}

pub fn setup(args: &SetupArgs) -> anyhow::Result<ExitCode> {
    let project = std::env::current_dir().context("reading the current directory")?;
    let key_path = args
        .key_path
        .canonicalize()
        .unwrap_or_else(|_| args.key_path.clone());
    let account = Account {
        key_id: args.key_id.clone(),
        issuer_id: args.issuer_id.clone(),
        key_path,
    };
    let dir = account.save(&state_root()?, &project)?;
    println!("Saved the account for Key ID {}.", account.key_id);
    println!("State folder: {}", dir.display());
    println!("Only the IDs and the path of the key file were saved; the .p8 was not copied.");
    Ok(ExitCode::SUCCESS)
}

/// Whether the bytes start like a Mach-O file (thin or fat).
fn is_macho(data: &[u8]) -> bool {
    matches!(
        data.get(..4),
        Some([0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, 0xba, 0xbe])
    )
}

/// The `.ipa` bytes for a signed app folder: `Payload/<Name>.app/...`.
fn ipa_bytes(app: &Path) -> anyhow::Result<Vec<u8>> {
    let name = app
        .file_name()
        .and_then(|n| n.to_str())
        .context("the app folder has no usable name")?;
    let root = format!("Payload/{name}/");
    let mut folders = vec!["Payload/".to_owned(), root.clone()];
    let mut files: Vec<(String, Vec<u8>, u32)> = Vec::new();
    collect(app, &root, &mut folders, &mut files)?;
    folders.sort();
    let entries: Vec<zip::Entry> = folders
        .iter()
        .map(|name| zip::Entry {
            name: name.clone(),
            data: &[],
            mode: 0o755,
        })
        .chain(files.iter().map(|(name, data, mode)| zip::Entry {
            name: name.clone(),
            data,
            mode: *mode,
        }))
        .collect();
    Ok(zip::archive_signed(&entries)?)
}

fn collect(
    dir: &Path,
    prefix: &str,
    folders: &mut Vec<String>,
    files: &mut Vec<(String, Vec<u8>, u32)>,
) -> anyhow::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let folder = format!("{name}/");
            folders.push(folder.clone());
            collect(&entry.path(), &folder, folders, files)?;
        } else if kind.is_file() {
            let data = std::fs::read(entry.path())?;
            let mode = if is_macho(&data) { 0o755 } else { 0o644 };
            files.push((name, data, mode));
        } else {
            bail!("{name} is a link; signing apps with links is not supported yet");
        }
    }
    Ok(())
}

/// Puts the unsigned app into `out` and returns the `.app` folder.
fn stage(input: &Path, out: &Path) -> anyhow::Result<PathBuf> {
    let is_ipa = input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ipa"));
    if out.is_dir() {
        for entry in std::fs::read_dir(out)? {
            let path = entry?.path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext == "app" || ext == "ipa" {
                bail!("{} already exists; pick another --out", path.display());
            }
        }
    }
    if is_ipa {
        let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
        unpack_ipa(&bytes, out)
    } else if input.is_dir() {
        let name = input.file_name().context("the input has no file name")?;
        let target = out.join(name);
        copy_tree(input, &target)?;
        Ok(target)
    } else {
        bail!("{} is neither a .app folder nor an .ipa", input.display());
    }
}

/// A signed app and the .ipa made from it.
pub(crate) struct Signed {
    pub(crate) ipa: PathBuf,
}

pub fn run(args: &SignArgs) -> anyhow::Result<ExitCode> {
    Ok(match sign(args, &mut std::io::stdout())? {
        Some(_) => ExitCode::SUCCESS,
        None => ExitCode::FAILURE,
    })
}

/// Signs and prints what it did. `None` means the structural check failed
/// (the problems are already printed).
pub(crate) fn sign(args: &SignArgs, log: &mut dyn Write) -> anyhow::Result<Option<Signed>> {
    let project = std::env::current_dir().context("reading the current directory")?;
    let root = state_root()?;
    let account = Account::load(&root)?;
    account.validate(&root.join(&account.key_id), &project)?;
    let state = account.state_dir(&root)?;

    let pem = std::fs::read_to_string(&account.key_path)
        .with_context(|| format!("reading the key file {}", account.key_path.display()))?;
    let jwt = Jwt::from_p8(&pem, &account.key_id, &account.issuer_id)?;
    let base = std::env::var(ENV_BASE_URL).unwrap_or_else(|_| DEFAULT_BASE.to_owned());
    let client = AscClient::new(&base, jwt)?;

    let out = args
        .out
        .clone()
        .unwrap_or_else(|| PathBuf::from("openios-signed"));
    let app = stage(&args.input, &out)?;

    writeln!(log, "Using App Store Connect key {}.", account.key_id)?;
    let got = provision(
        &client,
        &state,
        &args.bundle_id,
        &args.udid,
        args.register_device,
        &generate_rsa_key,
        SystemTime::now(),
    )?;
    writeln!(log, "On Apple's side:\n{}", got.actions)?;

    sign_app(
        &app,
        &SigningInput {
            key: &got.key,
            certificate: &got.certificate,
            team_id: &got.team_id,
            bundle_id: &args.bundle_id,
            profile: &got.profile,
        },
    )?;
    let report = match check_app(&app) {
        Ok(report) => report,
        Err(problems) => {
            eprintln!("Structural check FAILED:");
            for problem in problems {
                eprintln!("  - {problem}");
            }
            return Ok(None);
        }
    };

    let name = app.file_name().context("the app folder has no name")?;
    let ipa = out.join(Path::new(name).with_extension("ipa"));
    std::fs::write(&ipa, ipa_bytes(&app)?).with_context(|| format!("writing {}", ipa.display()))?;

    writeln!(log, "Signed app: {}", app.display())?;
    writeln!(log, "Signed ipa: {}", ipa.display())?;
    writeln!(log, "Structural check passed:\n{report}")?;
    writeln!(
        log,
        "Not checked: that an iPhone accepts this signature; only installing it shows that."
    )?;
    Ok(Some(Signed { ipa }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openios-sign-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn packs_an_app_as_payload_with_executable_modes() {
        let dir = scratch("ipa");
        let app = dir.join("A.app");
        std::fs::create_dir_all(app.join("res")).unwrap();
        std::fs::write(app.join("A"), [0xcf, 0xfa, 0xed, 0xfe, 0]).unwrap();
        std::fs::write(app.join("res").join("x.txt"), b"x").unwrap();
        let zip = ipa_bytes(&app).unwrap();
        let members = crate::build::zip::tests::read(&zip);
        let found: Vec<(&str, u32)> = members.iter().map(|m| (m.name.as_str(), m.mode)).collect();
        assert_eq!(
            found,
            [
                ("Payload/", 0o040_755),
                ("Payload/A.app/", 0o040_755),
                ("Payload/A.app/res/", 0o040_755),
                ("Payload/A.app/A", 0o100_755),
                ("Payload/A.app/res/x.txt", 0o100_644),
            ]
        );
        // Our own reader takes it back.
        let out = dir.join("back");
        assert_eq!(unpack_ipa(&zip, &out).unwrap(), out.join("A.app"));
        assert_eq!(
            std::fs::read(out.join("A.app").join("res").join("x.txt")).unwrap(),
            b"x"
        );
    }
}
