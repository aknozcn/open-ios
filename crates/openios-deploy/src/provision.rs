//! Ensures, on Apple's side and in the local state directory, everything a
//! development signature needs: device, DEVELOPMENT certificate with its key,
//! bundle id and provisioning profile. Existing things are reused; nothing is
//! ever revoked.

use crate::account::AccountError;
use crate::asc::{AscClient, AscError};
use crate::profile::{Profile, ProfileError};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rsa::pkcs8::EncodePrivateKey;
use rsa::rand_core::OsRng;
use rsa::RsaPrivateKey;
use serde::Serialize;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use x509_certificate::signing::Sign;
use x509_certificate::{CapturedX509Certificate, InMemorySigningKeyPair, X509CertificateBuilder};

const DAY: Duration = Duration::from_secs(86_400);
/// A certificate this close to its end is replaced.
const CERT_MARGIN: Duration = Duration::from_secs(7 * 86_400);

#[derive(Debug, thiserror::Error)]
pub enum ProvisionError {
    #[error(transparent)]
    Asc(#[from] AscError),
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Account(#[from] AccountError),
    #[error("the device {0} is not registered in your Apple account; registering it uses one of the 100 iPhone slots of the membership year. Run again with --register-device to register it")]
    UnknownDevice(String),
    #[error("the device {0} is registered but disabled in your Apple account; enable it in the developer portal")]
    DeviceDisabled(String),
    #[error("signing key problem: {0}")]
    Key(String),
    #[error("Apple's answer has no usable {0}")]
    BadContent(&'static str),
    #[error("{what}: {source}")]
    Io {
        what: String,
        source: std::io::Error,
    },
}

fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> ProvisionError {
    let what = what.into();
    move |source| ProvisionError::Io { what, source }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Created,
    Reused,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Created => "created",
            Self::Reused => "reused",
        })
    }
}

/// What happened on Apple's side, per resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Actions {
    pub device: Outcome,
    pub certificate: Outcome,
    pub bundle_id: Outcome,
    pub profile: Outcome,
}

impl fmt::Display for Actions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "device:       {}", self.device)?;
        writeln!(f, "certificate:  {}", self.certificate)?;
        writeln!(f, "bundle id:    {}", self.bundle_id)?;
        write!(f, "profile:      {}", self.profile)
    }
}

/// Everything signing needs.
pub struct Provisioned {
    pub key: InMemorySigningKeyPair,
    pub certificate: CapturedX509Certificate,
    /// The `.mobileprovision` bytes.
    pub profile: Vec<u8>,
    pub team_id: String,
    pub actions: Actions,
}

/// Makes the certificate key pair; replaceable so tests need no slow keygen.
pub type KeyGen<'a> = &'a dyn Fn() -> Result<InMemorySigningKeyPair, ProvisionError>;

/// A fresh RSA-2048 key.
pub fn generate_rsa_key() -> Result<InMemorySigningKeyPair, ProvisionError> {
    let key =
        RsaPrivateKey::new(&mut OsRng, 2048).map_err(|e| ProvisionError::Key(e.to_string()))?;
    let der = key
        .to_pkcs8_der()
        .map_err(|e| ProvisionError::Key(e.to_string()))?;
    InMemorySigningKeyPair::from_pkcs8_der(der.as_bytes())
        .map_err(|e| ProvisionError::Key(e.to_string()))
}

/// A SHA-256 RSA certificate signing request as PEM text.
pub fn make_csr(key: &InMemorySigningKeyPair) -> Result<String, ProvisionError> {
    let mut builder = X509CertificateBuilder::default();
    builder
        .subject()
        .append_common_name_utf8_string("OpenIOS Development")
        .map_err(|_| ProvisionError::Key("cannot set the CSR subject".into()))?;
    builder
        .create_certificate_signing_request(key)
        .and_then(|csr| csr.encode_pem().map_err(Into::into))
        .map_err(|e| ProvisionError::Key(e.to_string()))
}

fn pem(label: &str, der: &[u8]) -> String {
    let body = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in body.as_bytes().chunks(64) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), ProvisionError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io(format!("creating {}", parent.display())))?;
    }
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(io(format!("writing {}", path.display())))?;
        file.write_all(bytes)
            .map_err(io(format!("writing {}", path.display())))
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes).map_err(io(format!("writing {}", path.display())))
}

fn key_path(state: &Path) -> PathBuf {
    state.join("cert.key.pem")
}

fn load_key(state: &Path) -> Result<Option<InMemorySigningKeyPair>, ProvisionError> {
    let path = key_path(state);
    if !path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read(&path).map_err(io(format!("reading {}", path.display())))?;
    InMemorySigningKeyPair::from_pkcs8_pem(text)
        .map(Some)
        .map_err(|e| {
            ProvisionError::Key(format!(
                "{} is unreadable ({e}); move it away to start a new key",
                path.display()
            ))
        })
}

fn decode_content(text: &str, what: &'static str) -> Result<Vec<u8>, ProvisionError> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    STANDARD
        .decode(clean)
        .map_err(|_| ProvisionError::BadContent(what))
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Serialize)]
struct CertRecord<'a> {
    asc_id: &'a str,
    serial: &'a str,
    expires: i64,
}

fn ensure_device(
    client: &AscClient,
    udid: &str,
    register: bool,
) -> Result<(String, Outcome), ProvisionError> {
    let found = client.devices(udid)?;
    if let Some(device) = found
        .iter()
        .find(|d| d.attributes.udid.eq_ignore_ascii_case(udid))
    {
        if device.attributes.status.as_deref() == Some("DISABLED") {
            return Err(ProvisionError::DeviceDisabled(udid.to_owned()));
        }
        return Ok((device.id.clone(), Outcome::Reused));
    }
    if !register {
        return Err(ProvisionError::UnknownDevice(udid.to_owned()));
    }
    let short: String = udid
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let created = client.create_device(&format!("OpenIOS {short}"), udid)?;
    Ok((created.id, Outcome::Created))
}

fn parse_cert(content: &str) -> Result<CapturedX509Certificate, ProvisionError> {
    let der = decode_content(content, "certificate")?;
    CapturedX509Certificate::from_der(der).map_err(|_| ProvisionError::BadContent("certificate"))
}

fn save_cert(
    state: &Path,
    id: &str,
    serial: &str,
    cert: &CapturedX509Certificate,
) -> Result<(), ProvisionError> {
    let der = cert
        .encode_der()
        .map_err(|_| ProvisionError::BadContent("certificate"))?;
    write_private(&state.join("cert.der"), &der)?;
    let record = CertRecord {
        asc_id: id,
        serial,
        expires: cert.validity_not_after().timestamp(),
    };
    let json =
        serde_json::to_vec_pretty(&record).map_err(|e| ProvisionError::Key(e.to_string()))?;
    write_private(&state.join("cert.json"), &json)
}

struct CertState {
    id: String,
    serial: String,
    key: InMemorySigningKeyPair,
    certificate: CapturedX509Certificate,
    outcome: Outcome,
}

fn ensure_certificate(
    client: &AscClient,
    state: &Path,
    keygen: KeyGen,
    now: SystemTime,
) -> Result<CertState, ProvisionError> {
    let listed = client.certificates()?;
    if let Some(key) = load_key(state)? {
        let public = key.public_key_data();
        for item in &listed {
            let a = &item.attributes;
            let Some(Ok(cert)) = a.certificate_content.as_deref().map(parse_cert) else {
                continue;
            };
            let end = SystemTime::from(cert.validity_not_after());
            if cert.public_key_data() == public && end > now + CERT_MARGIN {
                let serial = a.serial_number.clone().unwrap_or_default();
                save_cert(state, &item.id, &serial, &cert)?;
                return Ok(CertState {
                    id: item.id.clone(),
                    serial,
                    key,
                    certificate: cert,
                    outcome: Outcome::Reused,
                });
            }
        }
        // Keep the old key; it may belong to a certificate we no longer list.
        let path = key_path(state);
        let old = state.join("cert.key.pem.old");
        std::fs::rename(&path, &old).map_err(io(format!("moving {}", path.display())))?;
    }
    let key = keygen()?;
    let der = key.to_pkcs8_one_asymmetric_key_der();
    // The key is saved BEFORE the request: a lost answer must not lose it.
    write_private(&key_path(state), pem("PRIVATE KEY", &der).as_bytes())?;
    let created = client.create_certificate(&make_csr(&key)?)?;
    let cert = parse_cert(
        created
            .attributes
            .certificate_content
            .as_deref()
            .ok_or(ProvisionError::BadContent("certificate"))?,
    )?;
    let serial = created.attributes.serial_number.unwrap_or_default();
    save_cert(state, &created.id, &serial, &cert)?;
    Ok(CertState {
        id: created.id,
        serial,
        key,
        certificate: cert,
        outcome: Outcome::Created,
    })
}

fn ensure_bundle_id(
    client: &AscClient,
    identifier: &str,
) -> Result<(String, Outcome), ProvisionError> {
    let found = client.bundle_ids(identifier)?;
    if let Some(item) = found.iter().find(|b| b.attributes.identifier == identifier) {
        return Ok((item.id.clone(), Outcome::Reused));
    }
    let name = format!(
        "OpenIOS {}",
        identifier.replace(|c: char| !c.is_ascii_alphanumeric(), " ")
    );
    let created = client.create_bundle_id(identifier, &name)?;
    Ok((created.id, Outcome::Created))
}

#[derive(Serialize)]
struct ProfileRecord<'a> {
    asc_id: &'a str,
    uuid: &'a str,
    expires: u64,
    cert_serial: &'a str,
    udids: &'a [String],
}

struct ProfileWanted<'a> {
    name: &'a str,
    bundle_id: &'a str,
    bundle_ref: &'a str,
    cert_ref: &'a str,
    cert_der: &'a [u8],
    cert_serial: &'a str,
    device_ref: &'a str,
    udid: &'a str,
}

/// The profile fits when it lists our certificate and device, covers the
/// bundle id and is not about to expire.
fn profile_fits(profile: &Profile, wanted: &ProfileWanted, now: SystemTime) -> bool {
    profile.expiration > now + DAY
        && profile.certificates.iter().any(|c| c == wanted.cert_der)
        && profile
            .devices
            .iter()
            .any(|d| d.eq_ignore_ascii_case(wanted.udid))
        && profile.check_app_id(wanted.bundle_id).is_ok()
}

fn cache_profile(
    state: &Path,
    id: &str,
    uuid: &str,
    bytes: &[u8],
    profile: &Profile,
    wanted: &ProfileWanted,
) -> Result<(), ProvisionError> {
    let safe: String = wanted
        .bundle_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = state.join("profiles");
    write_private(&dir.join(format!("{safe}.mobileprovision")), bytes)?;
    let record = ProfileRecord {
        asc_id: id,
        uuid,
        expires: unix(profile.expiration),
        cert_serial: wanted.cert_serial,
        udids: &profile.devices,
    };
    let json =
        serde_json::to_vec_pretty(&record).map_err(|e| ProvisionError::Key(e.to_string()))?;
    write_private(&dir.join(format!("{safe}.json")), &json)
}

fn ensure_profile(
    client: &AscClient,
    state: &Path,
    wanted: &ProfileWanted,
    now: SystemTime,
) -> Result<(Vec<u8>, Profile, Outcome), ProvisionError> {
    let listed: Vec<_> = client
        .profiles(wanted.name)?
        .into_iter()
        .filter(|p| p.attributes.name == wanted.name)
        .collect();
    for item in &listed {
        let a = &item.attributes;
        if a.profile_state.as_deref().is_some_and(|s| s != "ACTIVE") {
            continue;
        }
        let Some(content) = a.profile_content.as_deref() else {
            continue;
        };
        let bytes = decode_content(content, "profile")?;
        if let Ok(profile) = Profile::parse(&bytes) {
            if profile_fits(&profile, wanted, now) {
                let uuid = a.uuid.as_deref().unwrap_or("");
                cache_profile(state, &item.id, uuid, &bytes, &profile, wanted)?;
                return Ok((bytes, profile, Outcome::Reused));
            }
        }
    }
    // Apple refuses two profiles with one name: replace the stale ones.
    for item in &listed {
        client.delete_profile(&item.id)?;
    }
    let created = client.create_profile(
        wanted.name,
        wanted.bundle_ref,
        wanted.cert_ref,
        wanted.device_ref,
    )?;
    let a = &created.attributes;
    let bytes = decode_content(
        a.profile_content
            .as_deref()
            .ok_or(ProvisionError::BadContent("profile"))?,
        "profile",
    )?;
    let profile = Profile::parse(&bytes)?;
    cache_profile(
        state,
        &created.id,
        a.uuid.as_deref().unwrap_or(""),
        &bytes,
        &profile,
        wanted,
    )?;
    Ok((bytes, profile, Outcome::Created))
}

/// Makes sure the device, certificate, bundle id and profile exist and
/// returns what signing needs. A device Apple does not know yet is only
/// registered when `register_device` is set.
pub fn provision(
    client: &AscClient,
    state: &Path,
    bundle_id: &str,
    udid: &str,
    register_device: bool,
    keygen: KeyGen,
    now: SystemTime,
) -> Result<Provisioned, ProvisionError> {
    let (device_ref, device) = ensure_device(client, udid, register_device)?;
    let cert = ensure_certificate(client, state, keygen, now)?;
    let (bundle_ref, bundle) = ensure_bundle_id(client, bundle_id)?;

    let cert_der = cert
        .certificate
        .encode_der()
        .map_err(|_| ProvisionError::BadContent("certificate"))?;
    let name = format!("OpenIOS Dev {bundle_id}");
    let wanted = ProfileWanted {
        name: &name,
        bundle_id,
        bundle_ref: &bundle_ref,
        cert_ref: &cert.id,
        cert_der: &cert_der,
        cert_serial: &cert.serial,
        device_ref: &device_ref,
        udid,
    };
    let (bytes, profile, profile_outcome) = ensure_profile(client, state, &wanted, now)?;
    let team_id = profile
        .team_ids
        .first()
        .cloned()
        .ok_or(ProvisionError::BadContent("team identifier"))?;
    Ok(Provisioned {
        key: cert.key,
        certificate: cert.certificate,
        profile: bytes,
        team_id,
        actions: Actions {
            device,
            certificate: cert.outcome,
            bundle_id: bundle,
            profile: profile_outcome,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pem_wraps_at_64_columns() {
        let text = pem("X", &[7u8; 100]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "-----BEGIN X-----");
        assert_eq!(lines[1].len(), 64);
        assert_eq!(*lines.last().unwrap(), "-----END X-----");
    }

    #[test]
    fn a_real_rsa_key_makes_a_csr_and_survives_a_pem_round_trip() {
        let key = generate_rsa_key().unwrap();
        let csr = make_csr(&key).unwrap();
        assert!(csr.starts_with("-----BEGIN CERTIFICATE REQUEST-----"));
        assert!(csr
            .trim_end()
            .ends_with("-----END CERTIFICATE REQUEST-----"));
        let text = pem("PRIVATE KEY", &key.to_pkcs8_one_asymmetric_key_der());
        let back = InMemorySigningKeyPair::from_pkcs8_pem(text).unwrap();
        assert_eq!(back.public_key_data(), key.public_key_data());
    }
}
