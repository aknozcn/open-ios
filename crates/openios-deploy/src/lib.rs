//! Signing and device install. P0: dependency spike only; each function proves
//! a dependency links, without any device, account or network access.
#![forbid(unsafe_code)]

pub mod devices;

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
