//! Wi-Fi for the screen mirror: the one-time pairing over USB (iOS
//! "remote pairing"), the saved pairing records, and matching a phone found
//! on the network (mDNS `_remotepairing._tcp`) to a record.

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use idevice::lockdown::LockdownClient;
use idevice::provider::IdeviceProvider;
use idevice::remote_pairing::{PeerDevice, RemotePairingLockdownService, RpPairingFile};
use idevice::IdeviceService;

use crate::account::state_root;
use crate::install::{connect, InstallError, Progress};
use crate::screen_session::ScreenError;

/// The service name a phone advertises on the network for remote pairing.
pub const SERVICE: &str = "_remotepairing._tcp.local";
/// The name this PC gives itself when pairing.
const HOST_NAME: &str = "openios";
/// Newer iOS versions want some PIN; the phone already trusts this PC, so
/// the value is never shown.
const PIN: &str = "000000";
const PAIR_TIMEOUT: Duration = Duration::from_secs(25);

/// What is saved per phone.
#[derive(Debug, Clone)]
pub struct WifiRecord {
    pub udid: String,
    pub ios: String,
    /// Real screen size in pixels.
    pub screen: Option<(u32, u32)>,
    pub pairing: RpPairingFile,
}

/// A phone found on the network, with its record.
#[derive(Debug, Clone)]
pub struct WifiTarget {
    pub record: WifiRecord,
    pub addr: SocketAddr,
}

/// Where the record of `udid` lives: `<state>/wifi/<udid>.plist` and
/// `<state>/wifi/<udid>.json` (iOS version and screen size).
pub fn record_paths(root: &Path, udid: &str) -> (PathBuf, PathBuf) {
    // A UDID is hex and dashes; anything else must not escape the folder.
    let safe: String = udid
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let dir = root.join("wifi");
    (
        dir.join(format!("{safe}.plist")),
        dir.join(format!("{safe}.json")),
    )
}

fn root() -> Result<PathBuf, ScreenError> {
    state_root().map_err(|e| ScreenError::Refused(e.to_string()))
}

/// Saves a record.
pub fn save_record(root: &Path, record: &WifiRecord) -> Result<(), ScreenError> {
    let (plist_path, json_path) = record_paths(root, &record.udid);
    let io =
        |e: std::io::Error| ScreenError::Refused(format!("cannot save the Wi-Fi pairing: {e}"));
    if let Some(dir) = plist_path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    std::fs::write(&plist_path, record.pairing.to_bytes()).map_err(io)?;
    let meta = serde_json::json!({
        "udid": record.udid,
        "ios": record.ios,
        "screen": record.screen,
    });
    std::fs::write(&json_path, meta.to_string()).map_err(io)
}

/// Reads the record of `udid`, if there is one.
pub fn load_record(root: &Path, udid: &str) -> Option<WifiRecord> {
    let (plist_path, json_path) = record_paths(root, udid);
    let pairing = RpPairingFile::from_bytes(&std::fs::read(plist_path).ok()?).ok()?;
    pairing.alt_irk()?;
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(json_path).ok()?).ok()?;
    let screen = meta.get("screen").and_then(|s| {
        let w = s.get(0)?.as_u64()?;
        let h = s.get(1)?.as_u64()?;
        Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
    });
    Some(WifiRecord {
        udid: udid.to_owned(),
        ios: meta.get("ios")?.as_str()?.to_owned(),
        screen,
        pairing,
    })
}

/// Every saved record.
pub fn load_all(root: &Path) -> Vec<WifiRecord> {
    let Ok(entries) = std::fs::read_dir(root.join("wifi")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "plist" {
                return None;
            }
            load_record(root, path.file_stem()?.to_str()?)
        })
        .collect()
}

/// The records in the default state folder.
pub fn saved_records() -> Vec<WifiRecord> {
    root().map(|r| load_all(&r)).unwrap_or_default()
}

/// The record of one phone in the default state folder.
pub fn saved_record(udid: &str) -> Option<WifiRecord> {
    load_record(&root().ok()?, udid)
}

/// True when the `authTag` of an advertisement (base64, 6 bytes) belongs to
/// the record whose key is `alt_irk`: SipHash-2-4 of the `identifier`.
pub fn auth_tag_matches(alt_irk: &[u8], identifier: &str, auth_tag: &str) -> bool {
    PeerDevice::validate_auth_tag(alt_irk, identifier, auth_tag)
}

/// Finds the record an advertisement (its TXT strings `key=value`) belongs to.
pub fn match_record<'a>(records: &'a [WifiRecord], txt: &[String]) -> Option<&'a WifiRecord> {
    let value = |key: &str| {
        txt.iter()
            .find_map(|t| t.strip_prefix(key)?.strip_prefix('='))
    };
    let (identifier, tag) = (value("identifier")?, value("authTag")?);
    records.iter().find(|r| {
        r.pairing
            .alt_irk()
            .is_some_and(|irk| auth_tag_matches(irk, identifier, tag))
    })
}

/// Sets up Wi-Fi for the USB-connected phone: turns on Wi-Fi connections,
/// pairs (the phone already trusts this PC, so there is normally no prompt)
/// and saves the record. Blocks.
pub fn pair_over_usb(
    udid: Option<&str>,
    progress: impl FnMut(Progress),
) -> Result<WifiRecord, ScreenError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| ScreenError::Device(InstallError::Device(e.to_string())))?;
    runtime.block_on(pair(udid, progress))
}

async fn pair(
    udid: Option<&str>,
    progress: impl FnMut(Progress),
) -> Result<WifiRecord, ScreenError> {
    let progress = std::cell::RefCell::new(progress);
    let say = |p: Progress| (progress.borrow_mut())(p);
    let connected = connect(udid, &say).await?;
    let rejected = |e: idevice::IdeviceError| ScreenError::PairRejected(e.to_string());

    // Wi-Fi connections must be allowed on the phone.
    let pairing = connected
        .provider
        .get_pairing_file()
        .await
        .map_err(|_| InstallError::NotTrusted)?;
    let mut lockdown = LockdownClient::connect(&connected.provider)
        .await
        .map_err(|e| crate::install::classify(&e))?;
    lockdown
        .start_session(&pairing)
        .await
        .map_err(|e| crate::install::classify(&e))?;
    lockdown
        .set_value(
            "EnableWifiConnections",
            plist::Value::Boolean(true),
            Some("com.apple.mobile.wireless_lockdown"),
        )
        .await
        .map_err(rejected)?;

    let root = root()?;
    let existing = load_record(&root, &connected.udid);
    let mut file = match &existing {
        Some(r) => r.pairing.clone(),
        None => RpPairingFile::generate(HOST_NAME),
    };
    let service = RemotePairingLockdownService::connect(&connected.provider)
        .await
        .map_err(rejected)?;
    let mut client = service
        .into_client(HOST_NAME)
        .map_err(|e| ScreenError::PairRejected(e.to_string()))?;
    let paired = tokio::time::timeout(
        PAIR_TIMEOUT,
        client.connect(&mut file, || async { PIN.to_owned() }),
    )
    .await;
    match paired {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(ScreenError::PairRejected(e.to_string())),
        Err(_) => {
            return Err(ScreenError::PairRejected(
                "no answer in 25 seconds: look at the iPhone, it may ask you to confirm".into(),
            ))
        }
    }
    if file.alt_irk().is_none() {
        // Verified an old record that predates the stored key.
        return Err(ScreenError::PairRejected(
            "the saved record has no Wi-Fi key; delete it and pair again".into(),
        ));
    }
    let record = WifiRecord {
        udid: connected.udid.clone(),
        ios: connected.ios_version.clone(),
        screen: connected.screen,
        pairing: file,
    };
    save_record(&root, &record)?;
    Ok(record)
}

/// Where the phone can be reached, from an advertisement.
pub fn addr_of(ip: IpAddr, port: u16) -> SocketAddr {
    SocketAddr::new(ip, port)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(irk: Option<Vec<u8>>) -> WifiRecord {
        let mut pairing = RpPairingFile::generate("t");
        pairing.alt_irk = irk;
        WifiRecord {
            udid: "00008130-000A0B0C0D0E0F10".into(),
            ios: "27.2.1".into(),
            screen: Some((1179, 2556)),
            pairing,
        }
    }

    // The vector from idevice's own tests.
    const IRK: &str = "Mgp6ZGPzXM2ku9br46vsiw==";

    fn irk() -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(IRK)
            .unwrap()
    }

    #[test]
    fn the_auth_tag_picks_the_right_record() {
        let records = vec![record(Some(vec![7; 16])), record(Some(irk()))];
        let txt = vec![
            "identifier=2BE6E510-0325-4365-923E-B14C6F57DB3A".to_owned(),
            "authTag=kXjlTr2l".to_owned(),
        ];
        let hit = match_record(&records, &txt).expect("match");
        assert_eq!(hit.pairing.alt_irk(), Some(&irk()[..]));
        let wrong = vec![
            "identifier=2BE6E510-0325-4365-923E-B14C6F57DB3A".to_owned(),
            "authTag=AAAAAAAA".to_owned(),
        ];
        assert!(match_record(&records, &wrong).is_none());
        assert!(match_record(&records, &[]).is_none());
    }

    #[test]
    fn records_have_a_safe_path_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("openios-wifi-{}", std::process::id()));
        let (p, j) = record_paths(&dir, "../evil/0000-AA");
        assert_eq!(p, dir.join("wifi").join("evil0000-AA.plist"));
        assert_eq!(j, dir.join("wifi").join("evil0000-AA.json"));
        let r = record(Some(irk()));
        save_record(&dir, &r).unwrap();
        let back = load_record(&dir, &r.udid).unwrap();
        assert_eq!(back.screen, Some((1179, 2556)));
        assert_eq!(back.ios, "27.2.1");
        assert_eq!(back.pairing.alt_irk(), Some(&irk()[..]));
        assert_eq!(load_all(&dir).len(), 1);
        // A record without the Wi-Fi key is not usable.
        let bare = WifiRecord {
            udid: "bare".into(),
            ..record(None)
        };
        save_record(&dir, &bare).unwrap();
        assert!(load_record(&dir, "bare").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
