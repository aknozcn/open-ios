//! Offline signing of an unpacked `.app` with apple-codesign's bundle signer.

use crate::profile::{Profile, ProfileError};
use crate::walk;
use apple_codesign::{
    cryptography::DigestType, AppleCodesignError, BundleSigner, SettingsScope, SigningSettings,
};
use std::path::Path;
use std::time::SystemTime;
use x509_certificate::{CapturedX509Certificate, InMemorySigningKeyPair};

#[derive(Debug, thiserror::Error)]
pub enum SignError {
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error("{0} is an app extension; signing extensions is not supported yet")]
    Extension(String),
    #[error("Info.plist says the bundle id is '{found}', not '{expected}'")]
    BundleIdMismatch { found: String, expected: String },
    #[error("Info.plist is unreadable or has no CFBundleIdentifier: {0}")]
    InfoPlist(String),
    #[error("signing failed: {0}")]
    Codesign(Box<AppleCodesignError>),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl From<AppleCodesignError> for SignError {
    fn from(e: AppleCodesignError) -> Self {
        Self::Codesign(Box::new(e))
    }
}

/// What signing needs. The profile is the raw `.mobileprovision` bytes.
pub struct SigningInput<'a> {
    pub key: &'a InMemorySigningKeyPair,
    pub certificate: &'a CapturedX509Certificate,
    pub team_id: &'a str,
    pub bundle_id: &'a str,
    pub profile: &'a [u8],
}

/// Signs `app_dir` IN PLACE (callers wanting to keep the original sign a
/// copy): checks the profile, copies it to `embedded.mobileprovision`, then
/// seals resources and signs the main executable with the profile's
/// entitlements. SHA-256 only, no timestamp server.
pub fn sign_app(app_dir: &Path, input: &SigningInput) -> Result<(), SignError> {
    let profile = Profile::parse(input.profile)?;
    profile.check_not_expired(SystemTime::now())?;
    profile.check_app_id(input.bundle_id)?;
    if !profile.team_ids.iter().any(|t| t == input.team_id) {
        return Err(ProfileError::TeamMismatch(input.team_id.to_owned()).into());
    }
    let der = input.certificate.encode_der()?;
    if !profile.certificates.contains(&der) {
        return Err(ProfileError::CertificateNotListed.into());
    }

    for entry in walk::walk(app_dir)? {
        if entry.is_dir && entry.rel.ends_with(".appex") {
            return Err(SignError::Extension(entry.rel));
        }
    }
    let info = plist::Value::from_file(app_dir.join("Info.plist"))
        .map_err(|e| SignError::InfoPlist(e.to_string()))?;
    let found = info
        .as_dictionary()
        .and_then(|d| d.get("CFBundleIdentifier"))
        .and_then(plist::Value::as_string)
        .ok_or_else(|| SignError::InfoPlist("no CFBundleIdentifier".into()))?;
    if found != input.bundle_id {
        return Err(SignError::BundleIdMismatch {
            found: found.to_owned(),
            expected: input.bundle_id.to_owned(),
        });
    }

    // The profile is a sealed resource, so it must be in place first.
    std::fs::write(app_dir.join("embedded.mobileprovision"), input.profile)?;

    let mut xml = Vec::new();
    plist::to_writer_xml(
        &mut xml,
        &plist::Value::Dictionary(profile.derive_entitlements(input.bundle_id)),
    )
    .map_err(|e| SignError::InfoPlist(e.to_string()))?;

    let mut settings = SigningSettings::default();
    settings.set_signing_key(input.key, input.certificate.clone());
    settings.chain_apple_certificates();
    settings.set_team_id(input.team_id);
    settings.set_digest_type(SettingsScope::Main, DigestType::Sha256);
    settings.set_entitlements_xml(SettingsScope::Main, String::from_utf8_lossy(&xml))?;

    let mut signer = BundleSigner::new_from_path(app_dir)?;
    signer.collect_nested_bundles()?;
    signer.write_signed_bundle(app_dir, &settings)?;
    Ok(())
}
