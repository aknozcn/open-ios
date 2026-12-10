//! Offline signing and checking of iOS app bundles, and read-only device
//! info. The P0 smoke functions below only prove that the dependencies link.
#![forbid(unsafe_code)]

mod account;
mod asc;
mod check;
pub mod devices;
mod install;
mod jwt;
mod launch;
mod profile;
mod provision;
pub mod screen;
mod screen_session;
mod sign;
pub mod test_only;
mod walk;
pub mod wifi;

pub use account::{
    refuse_inside, state_root, Account, AccountError, ENV_ISSUER_ID, ENV_KEY_ID, ENV_KEY_PATH,
    ENV_STATE_DIR,
};
pub use asc::{AscClient, AscError, DEFAULT_BASE};
pub use check::{check_app, Problem, Report};
pub use install::{
    connected_udid, install_ipa, map_install_error, select_device, Candidate, InstallError,
    Progress, DEVELOPER_MODE_PATH,
};
pub use jwt::{Jwt, JwtError};
pub use launch::{
    ios_major, launch_app, launch_app_following, map_launch_error, Ended, LaunchError, Launched,
    TRUST_PROFILE_PATH,
};
pub use profile::{Profile, ProfileError};
pub use provision::{
    generate_rsa_key, make_csr, provision, Actions, KeyGen, Outcome, ProvisionError, Provisioned,
};
pub use screen_session::{ScreenError, ScreenInfo, ScreenSession, Target};
pub use sign::{sign_app, SignError, SigningInput};
pub use x509_certificate::{CapturedX509Certificate, InMemorySigningKeyPair};

use apple_codesign::{SettingsScope, SigningSettings};
use idevice::usbmuxd::UsbmuxdAddr;
use std::net::SocketAddr;

/// Builds in-memory signing settings and returns the identifier set on them.
pub fn codesign_smoke(identifier: &str) -> Option<String> {
    let mut settings = SigningSettings::default();
    settings.set_binary_identifier(SettingsScope::Main, identifier);
    settings
        .binary_identifier(SettingsScope::Main)
        .map(str::to_owned)
}

/// Builds the default usbmuxd address (TCP on Windows' Apple service port)
/// without connecting. Returns the TCP socket address if it is a TCP one.
pub fn usbmuxd_smoke() -> Option<SocketAddr> {
    let addr = SocketAddr::from(([127, 0, 0, 1], UsbmuxdAddr::DEFAULT_PORT));
    match UsbmuxdAddr::TcpSocket(addr) {
        UsbmuxdAddr::TcpSocket(a) => Some(a),
        #[cfg(unix)]
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codesign_settings_hold_identifier() {
        assert_eq!(
            codesign_smoke("dev.openios.x").as_deref(),
            Some("dev.openios.x")
        );
    }

    #[test]
    fn usbmuxd_addr_is_built_offline() {
        assert_eq!(usbmuxd_smoke().map(|a| a.port()), Some(27015));
    }
}
