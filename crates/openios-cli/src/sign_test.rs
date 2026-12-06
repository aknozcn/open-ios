//! `openios debug sign-test`: sign a COPY of an app with a throwaway
//! self-signed identity and check it with our own reader. Proves the bundle
//! layout and hashes only; no iPhone accepts the result.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use anyhow::{bail, Context};
use openios_deploy::test_only::{test_identity, test_profile};
use openios_deploy::{check_app, sign_app, SigningInput};

const END: u32 = 0x0605_4b50;
const CENTRAL: u32 = 0x0201_4b50;

fn le16(d: &[u8], at: usize) -> Option<usize> {
    let b = d.get(at..at + 2)?;
    Some(usize::from(u16::from_le_bytes(b.try_into().ok()?)))
}

fn le32(d: &[u8], at: usize) -> Option<usize> {
    let b = d.get(at..at + 4)?;
    usize::try_from(u32::from_le_bytes(b.try_into().ok()?)).ok()
}

/// A member name is safe when it stays below the output folder.
fn safe(name: &str) -> bool {
    !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && name.split('/').all(|part| part != "..")
}

/// Unpacks `Payload/<Name>.app/` of a stored (uncompressed) `.ipa`, as
/// `openios build` writes it, into `out`. Returns the `.app` folder.
pub(crate) fn unpack_ipa(zip: &[u8], out: &Path) -> anyhow::Result<PathBuf> {
    let end = (0..zip.len().saturating_sub(21))
        .rev()
        .find(|&at| le32(zip, at) == Some(END as usize))
        .context("not a zip archive")?;
    let count = le16(zip, end + 10).context("truncated archive")?;
    let mut at = le32(zip, end + 16).context("truncated archive")?;
    let mut app: Option<String> = None;
    for _ in 0..count {
        if le32(zip, at) != Some(CENTRAL as usize) {
            bail!("damaged zip directory");
        }
        let method = le16(zip, at + 10).context("truncated archive")?;
        let size = le32(zip, at + 24).context("truncated archive")?;
        let (name_len, extra, comment) = (
            le16(zip, at + 28).context("truncated archive")?,
            le16(zip, at + 30).context("truncated archive")?,
            le16(zip, at + 32).context("truncated archive")?,
        );
        let local = le32(zip, at + 42).context("truncated archive")?;
        let name = std::str::from_utf8(zip.get(at + 46..at + 46 + name_len).context("truncated")?)?;
        at += 46 + name_len + extra + comment;

        let Some(rest) = name.strip_prefix("Payload/") else {
            continue;
        };
        let top = rest.split('/').next().unwrap_or_default();
        if !safe(name) || !top.ends_with(".app") {
            continue;
        }
        if app.get_or_insert_with(|| top.to_owned()) != top {
            bail!("the .ipa holds more than one .app");
        }
        let target = out.join(rest);
        if name.ends_with('/') {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if method != 0 {
            bail!("{name} is compressed; only archives written by openios build are read");
        }
        let start = local
            + 30
            + le16(zip, local + 26).context("truncated")?
            + le16(zip, local + 28).context("truncated")?;
        let data = zip.get(start..start + size).context("truncated member")?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&target, data)?;
    }
    Ok(out.join(app.context("the .ipa has no Payload/*.app")?))
}

pub(crate) fn copy_tree(from: &Path, to: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

pub fn run(input: &Path, bundle_id: &str, out: Option<&Path>) -> anyhow::Result<ExitCode> {
    let out = out.unwrap_or(Path::new("openios-sign-test"));
    let is_ipa = input
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ipa"));
    let name = input.file_name().context("the input has no file name")?;
    let app = if is_ipa {
        let target = out.join("Payload");
        if target.exists() {
            bail!("{} already exists; pick another --out", target.display());
        }
        let bytes = std::fs::read(input).with_context(|| format!("reading {}", input.display()))?;
        unpack_ipa(&bytes, out)?
    } else if input.is_dir() {
        let target = out.join(name);
        if target.exists() {
            bail!("{} already exists; pick another --out", target.display());
        }
        copy_tree(input, &target)?;
        target
    } else {
        bail!("{} is neither a .app folder nor an .ipa", input.display());
    };

    let identity = test_identity()?;
    let week = SystemTime::now() + Duration::from_secs(7 * 86_400);
    let profile = test_profile(&identity, bundle_id, week)?;
    sign_app(
        &app,
        &SigningInput {
            key: &identity.key,
            certificate: &identity.certificate,
            team_id: &identity.team_id,
            bundle_id,
            profile: &profile,
        },
    )?;

    println!("TEST signature written to {}", app.display());
    println!("This used a throwaway self-signed certificate and a hand-made profile.");
    println!("No iPhone will accept this app; it only checks the bundle layout and hashes.");
    match check_app(&app) {
        Ok(report) => {
            println!("Structural check passed:\n{report}");
            println!("Not checked: Apple chain trust, profile acceptance, install on a device.");
            Ok(ExitCode::SUCCESS)
        }
        Err(problems) => {
            eprintln!("Structural check FAILED:");
            for problem in problems {
                eprintln!("  - {problem}");
            }
            Ok(ExitCode::FAILURE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stored zip with the given members (crc left zero; we do not read it).
    fn stored(members: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut body, mut dir) = (Vec::new(), Vec::new());
        for (name, data) in members {
            let offset = body.len() as u32;
            let (len, size) = (name.len() as u16, data.len() as u32);
            body.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            body.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            body.extend_from_slice(&[0; 4]);
            body.extend_from_slice(&[size.to_le_bytes(), size.to_le_bytes()].concat());
            body.extend_from_slice(&[len.to_le_bytes(), [0, 0]].concat());
            body.extend_from_slice(name.as_bytes());
            body.extend_from_slice(data);
            dir.extend_from_slice(&CENTRAL.to_le_bytes());
            dir.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            dir.extend_from_slice(&[0; 4]);
            dir.extend_from_slice(&[size.to_le_bytes(), size.to_le_bytes()].concat());
            dir.extend_from_slice(&[len.to_le_bytes(), [0; 2], [0; 2], [0; 2], [0; 2]].concat());
            dir.extend_from_slice(&[0; 4]);
            dir.extend_from_slice(&offset.to_le_bytes());
            dir.extend_from_slice(name.as_bytes());
        }
        let start = body.len() as u32;
        body.extend_from_slice(&dir);
        body.extend_from_slice(&END.to_le_bytes());
        body.extend_from_slice(&[0; 4]);
        body.extend_from_slice(&(members.len() as u16).to_le_bytes().repeat(2));
        body.extend_from_slice(&(dir.len() as u32).to_le_bytes());
        body.extend_from_slice(&start.to_le_bytes());
        body.extend_from_slice(&[0, 0]);
        body
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("openios-signtest-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unpacks_only_the_app_and_never_escapes() {
        let zip = stored(&[
            ("Payload/", b""),
            ("Payload/A.app/", b""),
            ("Payload/A.app/Info.plist", b"plist"),
            ("Payload/A.app/../evil.txt", b"x"),
            ("other.txt", b"x"),
        ]);
        let out = scratch("unpack");
        let app = unpack_ipa(&zip, &out).unwrap();
        assert_eq!(app, out.join("A.app"));
        assert_eq!(std::fs::read(app.join("Info.plist")).unwrap(), b"plist");
        assert!(!out.join("Payload").join("evil.txt").exists());
        assert!(!out.join("evil.txt").exists());
        assert!(!out.join("other.txt").exists());
        std::fs::remove_dir_all(out).unwrap();
    }

    #[test]
    fn refuses_non_archives() {
        assert!(unpack_ipa(b"nope", &scratch("bad")).is_err());
    }
}
