//! TEST-ONLY helpers: a throwaway self-signed identity, a hand-made profile
//! and a tiny Mach-O. Nothing signed with these is accepted by any iPhone.

use crate::sign::SignError;
use apple_codesign::{create_self_signed_code_signing_certificate, CertificateProfile};
use plist::{Dictionary, Value};
use std::time::SystemTime;
use x509_certificate::{CapturedX509Certificate, EcdsaCurve, InMemorySigningKeyPair, KeyAlgorithm};

pub const TEST_TEAM_ID: &str = "OPENIOS000";

/// A self-signed key and certificate that no Apple chain vouches for.
pub struct TestIdentity {
    pub key: InMemorySigningKeyPair,
    pub certificate: CapturedX509Certificate,
    pub team_id: String,
}

pub fn test_identity() -> Result<TestIdentity, SignError> {
    let (certificate, key) = create_self_signed_code_signing_certificate(
        KeyAlgorithm::Ecdsa(EcdsaCurve::Secp256r1),
        CertificateProfile::AppleDevelopment,
        TEST_TEAM_ID,
        "OpenIOS TEST ONLY",
        "US",
        chrono::Duration::days(365),
    )?;
    Ok(TestIdentity {
        key,
        certificate,
        team_id: TEST_TEAM_ID.to_owned(),
    })
}

/// A hand-made profile (a bare XML property list, not CMS) for `identity`.
pub fn test_profile(
    identity: &TestIdentity,
    bundle_id: &str,
    expires: SystemTime,
) -> Result<Vec<u8>, SignError> {
    let team = &identity.team_id;
    let mut ents = Dictionary::new();
    ents.insert(
        "application-identifier".into(),
        format!("{team}.{bundle_id}").into(),
    );
    ents.insert(
        "com.apple.developer.team-identifier".into(),
        team.clone().into(),
    );
    ents.insert("get-task-allow".into(), true.into());
    ents.insert(
        "keychain-access-groups".into(),
        Value::Array(vec![format!("{team}.*").into()]),
    );
    let mut root = Dictionary::new();
    root.insert("Name".into(), "OpenIOS test profile".into());
    root.insert(
        "ProvisionedDevices".into(),
        Value::Array(vec!["00000000-0000000000000000".into()]),
    );
    root.insert(
        "DeveloperCertificates".into(),
        Value::Array(vec![Value::Data(identity.certificate.encode_der()?)]),
    );
    root.insert("Entitlements".into(), Value::Dictionary(ents));
    root.insert("ExpirationDate".into(), Value::Date(expires.into()));
    root.insert(
        "TeamIdentifier".into(),
        Value::Array(vec![team.clone().into()]),
    );
    let mut out = Vec::new();
    plist::to_writer_xml(&mut out, &Value::Dictionary(root))
        .map_err(|e| SignError::InfoPlist(e.to_string()))?;
    Ok(out)
}

fn put32(out: &mut Vec<u8>, values: &[u32]) {
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn segment(out: &mut Vec<u8>, name: &str, vm: u64, size: u64, off: u64, fsize: u64, sections: u32) {
    let mut name_bytes = [0u8; 16];
    name_bytes[..name.len()].copy_from_slice(name.as_bytes());
    put32(out, &[0x19, 72 + 80 * sections]);
    out.extend_from_slice(&name_bytes);
    for v in [vm, size, off, fsize] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let prot = match (name, sections) {
        ("__PAGEZERO", _) => 0,
        (_, 0) => 1,
        _ => 5,
    };
    put32(out, &[prot, prot, sections, 0]);
}

/// A minimal valid thin arm64 iOS executable: `__PAGEZERO`, `__TEXT` with one
/// `ret`, an empty `__LINKEDIT`, `LC_SYMTAB` and `LC_BUILD_VERSION` (iOS 17).
/// The header has plenty of room for `LC_CODE_SIGNATURE`.
pub fn test_macho() -> Vec<u8> {
    const PAGE: u64 = 0x4000;
    let mut cmds = Vec::new();
    segment(&mut cmds, "__PAGEZERO", 0, 0x1_0000_0000, 0, 0, 0);
    segment(&mut cmds, "__TEXT", 0x1_0000_0000, PAGE, 0, PAGE, 1);
    // The one section: __text at file offset 0x1000.
    let mut sect = [0u8; 16];
    sect[..6].copy_from_slice(b"__text");
    cmds.extend_from_slice(&sect);
    sect = [0u8; 16];
    sect[..6].copy_from_slice(b"__TEXT");
    cmds.extend_from_slice(&sect);
    cmds.extend_from_slice(&0x1_0000_1000u64.to_le_bytes());
    cmds.extend_from_slice(&4u64.to_le_bytes());
    put32(&mut cmds, &[0x1000, 2, 0, 0, 0x8000_0400, 0, 0, 0]);
    segment(&mut cmds, "__LINKEDIT", 0x1_0000_4000, PAGE, PAGE, 8, 0);
    put32(&mut cmds, &[0x2, 24, PAGE as u32, 0, PAGE as u32, 8]);
    // LC_BUILD_VERSION: iOS, minos 17.0, sdk 17.0, no tools.
    put32(&mut cmds, &[0x32, 24, 2, 17 << 16, 17 << 16, 0]);

    let mut out = Vec::new();
    // 64-bit magic, arm64, subtype all, MH_EXECUTE, 5 commands.
    put32(&mut out, &[0xfeed_facf, 0x0100_000c, 0, 2, 5]);
    put32(&mut out, &[cmds.len() as u32, 0x0020_0085, 0]);
    out.extend_from_slice(&cmds);
    out.resize(0x1000, 0);
    out.extend_from_slice(&[0xc0, 0x03, 0x5f, 0xd6]);
    out.resize(PAGE as usize, 0);
    out.extend_from_slice(&[0u8; 8]);
    out
}
