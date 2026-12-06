//! Our own structural checker for a signed `.app`. It deliberately shares no
//! code with apple-codesign: Mach-O load commands, the signature SuperBlob and
//! CodeResources are read here from the bytes, so a bug in the signer cannot
//! hide itself. It checks structure and hashes, NOT trust: it cannot say that
//! an iPhone accepts the app.

use crate::profile::Profile;
use crate::walk;
use plist::{Dictionary, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Problem(pub String);

#[derive(Debug)]
pub struct Report {
    pub identifier: String,
    pub team_id: String,
    pub code_pages: usize,
    pub sealed_files: usize,
    pub entitlement_keys: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "identifier:   {}", self.identifier)?;
        writeln!(f, "team id:      {}", self.team_id)?;
        writeln!(f, "code pages:   {} (SHA-256, all match)", self.code_pages)?;
        writeln!(
            f,
            "sealed files: {} (SHA-256, all match)",
            self.sealed_files
        )?;
        write!(f, "entitlements: {}", self.entitlement_keys.join(", "))
    }
}

const MAGIC_SUPERBLOB: u32 = 0xfade_0cc0;
const MAGIC_CODE_DIRECTORY: u32 = 0xfade_0c02;
const MAGIC_REQUIREMENTS: u32 = 0xfade_0c01;
const MAGIC_ENTITLEMENTS: u32 = 0xfade_7171;
const MAGIC_DER_ENTITLEMENTS: u32 = 0xfade_7172;
const MAGIC_CMS: u32 = 0xfade_0b01;
const SLOT_CODE_DIRECTORY: u32 = 0;
const SLOT_REQUIREMENTS: u32 = 2;
const SLOT_ENTITLEMENTS: u32 = 5;
const SLOT_DER_ENTITLEMENTS: u32 = 7;
const SLOT_CMS: u32 = 0x1_0000;
const SLOT_ALTERNATE_FIRST: u32 = 0x1000;
const CPU_ARM64: u32 = 0x0100_000c;
const LC_SEGMENT_64: u32 = 0x19;
const LC_CODE_SIGNATURE: u32 = 0x1d;

fn be32(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(b.try_into().ok()?))
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(b.try_into().ok()?))
}

fn le64(d: &[u8], at: usize) -> Option<u64> {
    let b = d.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(b.try_into().ok()?))
}

fn cstr(d: &[u8], at: usize) -> Option<String> {
    let rest = d.get(at..)?;
    let end = rest.iter().position(|&b| b == 0)?;
    String::from_utf8(rest[..end].to_vec()).ok()
}

fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Where the code signature sits, from the load commands.
struct Layout {
    linkedit: (u64, u64),
    signature: (u32, u32),
}

fn parse_macho(data: &[u8]) -> Result<Layout, String> {
    if matches!(data.get(..4), Some([0xca, 0xfe, 0xba, 0xbe | 0xbf])) {
        return Err("fat (universal) Mach-O is not supported by the checker".into());
    }
    if le32(data, 0) != Some(0xfeed_facf) {
        return Err("not a 64-bit little-endian Mach-O".into());
    }
    if le32(data, 4) != Some(CPU_ARM64) {
        return Err("Mach-O is not arm64".into());
    }
    let count = le32(data, 16).ok_or("truncated header")?;
    let mut at = 32usize;
    let (mut linkedit, mut signature) = (None, None);
    for _ in 0..count {
        let cmd = le32(data, at).ok_or("truncated load command")?;
        let size = le32(data, at + 4).ok_or("truncated load command")? as usize;
        if size < 8 {
            return Err("malformed load command size".into());
        }
        if cmd == LC_SEGMENT_64 && data.get(at + 8..at + 24) == Some(&b"__LINKEDIT\0\0\0\0\0\0"[..])
        {
            let off = le64(data, at + 40).ok_or("truncated segment")?;
            let len = le64(data, at + 48).ok_or("truncated segment")?;
            linkedit = Some((off, len));
        }
        if cmd == LC_CODE_SIGNATURE {
            let off = le32(data, at + 8).ok_or("truncated LC_CODE_SIGNATURE")?;
            let len = le32(data, at + 12).ok_or("truncated LC_CODE_SIGNATURE")?;
            signature = Some((off, len));
        }
        at = at.checked_add(size).ok_or("load command overflow")?;
    }
    Ok(Layout {
        linkedit: linkedit.ok_or("no __LINKEDIT segment")?,
        signature: signature.ok_or("no LC_CODE_SIGNATURE")?,
    })
}

/// The blobs of a SuperBlob by slot, each checked against its magic.
fn parse_superblob<'a>(sig: &'a [u8], problems: &mut Vec<Problem>) -> BTreeMap<u32, &'a [u8]> {
    let mut blobs = BTreeMap::new();
    if be32(sig, 0) != Some(MAGIC_SUPERBLOB) {
        problems.push(Problem("signature is not a SuperBlob".into()));
        return blobs;
    }
    let count = be32(sig, 8).unwrap_or(0) as usize;
    for i in 0..count {
        let (Some(slot), Some(off)) = (be32(sig, 12 + 8 * i), be32(sig, 16 + 8 * i)) else {
            problems.push(Problem("truncated SuperBlob index".into()));
            break;
        };
        let off = off as usize;
        let len = be32(sig, off.wrapping_add(4)).unwrap_or(0) as usize;
        match sig.get(off..off.saturating_add(len)) {
            Some(blob) if len >= 8 => {
                blobs.insert(slot, blob);
            }
            _ => problems.push(Problem(format!("SuperBlob slot {slot:#x} is out of range"))),
        }
    }
    blobs
}

struct CodeDirectory<'a> {
    bytes: &'a [u8],
    identifier: String,
    team_id: Option<String>,
    code_limit: u32,
}

impl<'a> CodeDirectory<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let version = be32(bytes, 8)?;
        let identifier = cstr(bytes, be32(bytes, 20)? as usize)?;
        let team_id = if version >= 0x2_0200 {
            match be32(bytes, 48)? {
                0 => None,
                off => cstr(bytes, off as usize),
            }
        } else {
            None
        };
        Some(Self {
            bytes,
            identifier,
            team_id,
            code_limit: be32(bytes, 32)?,
        })
    }

    fn hash_type(&self) -> u8 {
        self.bytes.get(37).copied().unwrap_or(0)
    }

    /// Stored hash for a special slot (1 = Info.plist, 2 = requirements, ...).
    fn special(&self, index: usize) -> Option<&[u8]> {
        let n_special = be32(self.bytes, 24)? as usize;
        if index > n_special {
            return None;
        }
        let start = (be32(self.bytes, 16)? as usize).checked_sub(index * 32)?;
        self.bytes.get(start..start + 32)
    }

    fn code_slot(&self, index: usize) -> Option<&[u8]> {
        let start = be32(self.bytes, 16)? as usize + index * 32;
        self.bytes.get(start..start + 32)
    }
}

fn read_dict(path: &Path) -> Result<Dictionary, String> {
    Value::from_file(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .into_dictionary()
        .ok_or_else(|| format!("{} is not a dictionary", path.display()))
}

/// Checks a signed `.app` folder. See the module comment for what this does
/// and does not prove.
pub fn check_app(app_dir: &Path) -> Result<Report, Vec<Problem>> {
    let mut problems = Vec::new();
    let report = run(app_dir, &mut problems);
    match report {
        Some(report) if problems.is_empty() => Ok(report),
        _ => {
            if problems.is_empty() {
                problems.push(Problem("the check could not run".into()));
            }
            Err(problems)
        }
    }
}

fn run(app: &Path, problems: &mut Vec<Problem>) -> Option<Report> {
    let mut fail = |m: String| problems.push(Problem(m));

    let info_path = app.join("Info.plist");
    let info = match read_dict(&info_path) {
        Ok(d) => d,
        Err(e) => {
            fail(format!("Info.plist: {e}"));
            return None;
        }
    };
    let text = |key: &str| info.get(key).and_then(Value::as_string).map(str::to_owned);
    let (Some(bundle_id), Some(exe_name)) =
        (text("CFBundleIdentifier"), text("CFBundleExecutable"))
    else {
        fail("Info.plist lacks CFBundleIdentifier or CFBundleExecutable".into());
        return None;
    };
    let data = match std::fs::read(app.join(&exe_name)) {
        Ok(d) => d,
        Err(e) => {
            fail(format!("main executable {exe_name}: {e}"));
            return None;
        }
    };
    let layout = match parse_macho(&data) {
        Ok(l) => l,
        Err(e) => {
            fail(format!("main executable: {e}"));
            return None;
        }
    };

    // The signature lies inside __LINKEDIT and inside the file.
    let (sig_off, sig_len) = (layout.signature.0 as u64, layout.signature.1 as u64);
    let (le_off, le_len) = layout.linkedit;
    if sig_off < le_off
        || sig_off + sig_len > le_off + le_len
        || sig_off + sig_len > data.len() as u64
    {
        fail("LC_CODE_SIGNATURE is not inside __LINKEDIT".into());
        return None;
    }
    let sig = &data[sig_off as usize..(sig_off + sig_len) as usize];
    let blobs = parse_superblob(sig, problems);
    let mut fail = |m: String| problems.push(Problem(m));

    let wanted = [
        (SLOT_CODE_DIRECTORY, MAGIC_CODE_DIRECTORY, "CodeDirectory"),
        (SLOT_REQUIREMENTS, MAGIC_REQUIREMENTS, "Requirements"),
        (SLOT_ENTITLEMENTS, MAGIC_ENTITLEMENTS, "Entitlements"),
        (
            SLOT_DER_ENTITLEMENTS,
            MAGIC_DER_ENTITLEMENTS,
            "DER entitlements",
        ),
        (SLOT_CMS, MAGIC_CMS, "CMS signature"),
    ];
    for (slot, magic, name) in wanted {
        match blobs.get(&slot) {
            None => fail(format!("SuperBlob has no {name}")),
            Some(b) if be32(b, 0) != Some(magic) => fail(format!("{name} has the wrong magic")),
            Some(_) => {}
        }
    }

    // A SHA-256 CodeDirectory: the primary, else an alternate.
    let directory = std::iter::once(SLOT_CODE_DIRECTORY)
        .chain(SLOT_ALTERNATE_FIRST..SLOT_ALTERNATE_FIRST + 5)
        .filter_map(|slot| blobs.get(&slot))
        .filter_map(|b| CodeDirectory::parse(b))
        .find(|cd| cd.hash_type() == 2);
    let Some(cd) = directory else {
        fail("no readable SHA-256 CodeDirectory".into());
        return None;
    };

    if cd.identifier != bundle_id {
        fail(format!(
            "CodeDirectory identifier '{}' is not the bundle id '{bundle_id}'",
            cd.identifier
        ));
    }
    let team_id = cd.team_id.clone().unwrap_or_default();
    if team_id.is_empty() {
        fail("CodeDirectory has no team id".into());
    }

    // Code pages.
    let page_log = cd.bytes.get(39).copied().unwrap_or(0);
    let page_size = if page_log == 0 {
        usize::MAX
    } else {
        1usize << page_log.min(30)
    };
    let limit = cd.code_limit as usize;
    if cd.code_limit as u64 != sig_off {
        fail("CodeDirectory code limit is not the start of the signature".into());
    }
    let mut code_pages = 0;
    let mut at = 0;
    while at < limit.min(data.len()) {
        let end = at.saturating_add(page_size).min(limit).min(data.len());
        if cd.code_slot(code_pages) != Some(&sha256(&data[at..end])[..]) {
            fail(format!("code page {code_pages} does not match its hash"));
        }
        code_pages += 1;
        at = end;
    }
    if be32(cd.bytes, 28).map(|n| n as usize) != Some(code_pages) {
        fail("CodeDirectory page count is wrong".into());
    }

    // Special slots.
    let resources_path = app.join("_CodeSignature").join("CodeResources");
    let resources_bytes = std::fs::read(&resources_path).unwrap_or_else(|e| {
        fail(format!("_CodeSignature/CodeResources: {e}"));
        Vec::new()
    });
    let info_bytes = std::fs::read(&info_path).unwrap_or_default();
    let special: [(usize, &str, Option<&[u8]>); 5] = [
        (1, "Info.plist", Some(&info_bytes)),
        (2, "Requirements", blobs.get(&SLOT_REQUIREMENTS).copied()),
        (3, "CodeResources", Some(&resources_bytes)),
        (5, "Entitlements", blobs.get(&SLOT_ENTITLEMENTS).copied()),
        (
            7,
            "DER entitlements",
            blobs.get(&SLOT_DER_ENTITLEMENTS).copied(),
        ),
    ];
    for (index, name, bytes) in special {
        if let Some(bytes) = bytes {
            if cd.special(index) != Some(&sha256(bytes)[..]) {
                fail(format!("special slot for {name} does not match"));
            }
        }
    }

    // Profile and entitlements.
    let mut entitlement_keys = Vec::new();
    match std::fs::read(app.join("embedded.mobileprovision")) {
        Err(e) => fail(format!("embedded.mobileprovision: {e}")),
        Ok(bytes) => match Profile::parse(&bytes) {
            Err(e) => fail(e.to_string()),
            Ok(profile) => {
                if !profile.team_ids.contains(&team_id) {
                    fail("CodeDirectory team id is not in the profile".into());
                }
                let derived = profile.derive_entitlements(&bundle_id);
                entitlement_keys = derived.keys().cloned().collect();
                let signed = blobs.get(&SLOT_ENTITLEMENTS).and_then(|b| {
                    Value::from_reader(std::io::Cursor::new(&b[8..]))
                        .ok()
                        .and_then(Value::into_dictionary)
                });
                if signed.as_ref() != Some(&derived) {
                    fail(
                        "signed entitlements differ from the ones derived from the profile".into(),
                    );
                }
            }
        },
    }

    // Sealed resources.
    let mut sealed_files = 0;
    match Value::from_reader(std::io::Cursor::new(&resources_bytes))
        .ok()
        .and_then(Value::into_dictionary)
        .and_then(|d| d.get("files2").and_then(Value::as_dictionary).cloned())
    {
        None => fail("CodeResources has no files2".into()),
        Some(files2) => {
            let items = match walk::walk(app) {
                Ok(i) => i,
                Err(e) => {
                    fail(format!("cannot list the bundle: {e}"));
                    Vec::new()
                }
            };
            let mut present = Vec::new();
            for item in items.iter().filter(|i| !i.is_dir) {
                let rel = item.rel.as_str();
                present.push(rel);
                if rel.starts_with("_CodeSignature/") || rel == exe_name {
                    continue;
                }
                let Some(entry) = files2.get(rel).and_then(Value::as_dictionary) else {
                    // Apple's rules omit these two; the CodeDirectory seals Info.plist.
                    if rel != "Info.plist" && rel != "PkgInfo" {
                        fail(format!("{rel} is not sealed in CodeResources"));
                    }
                    continue;
                };
                let want = entry.get("hash2").and_then(Value::as_data);
                match std::fs::read(&item.path) {
                    Ok(bytes) if want == Some(&sha256(&bytes)[..]) => sealed_files += 1,
                    Ok(_) => fail(format!("{rel} does not match its CodeResources hash")),
                    Err(e) => fail(format!("{rel}: {e}")),
                }
            }
            if !files2.contains_key("embedded.mobileprovision") {
                fail("embedded.mobileprovision is not sealed in CodeResources".into());
            }
            for (key, entry) in &files2 {
                let optional = entry
                    .as_dictionary()
                    .and_then(|d| d.get("optional"))
                    .and_then(Value::as_boolean)
                    .unwrap_or(false);
                if !optional && !present.contains(&key.as_str()) {
                    fail(format!(
                        "CodeResources lists {key}, which is not in the bundle"
                    ));
                }
            }
        }
    }

    Some(Report {
        identifier: cd.identifier,
        team_id,
        code_pages,
        sealed_files,
        entitlement_keys,
    })
}
