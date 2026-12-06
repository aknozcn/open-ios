//! Read-only device discovery over usbmuxd and lockdown. Never pairs, never
//! writes to the device, never touches Developer Mode.

use idevice::provider::IdeviceProvider;
use idevice::services::lockdown::LockdownClient;
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdDevice};
use idevice::{IdeviceError, IdeviceService};

/// How the phone is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionKind {
    Usb,
    Network,
}

impl ConnectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usb => "usb",
            Self::Network => "network",
        }
    }
}

/// What lockdown told us about one phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub ios_version: String,
    pub udid: String,
    pub connection: ConnectionKind,
    /// `None` when the phone does not say (older iOS, or not readable).
    pub developer_mode: Option<bool>,
}

/// One failure, one plain message (design memo D.2).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DeviceError {
    #[error("Apple's USB service is not running. Install 'Apple Devices' from the Microsoft Store (or iTunes), open it once, then retry.")]
    ServiceNotRunning,
    #[error("No iPhone found. Plug in and unlock the iPhone; use a data cable.")]
    NoDevices,
    #[error("This PC is not trusted by the iPhone. Open Apple Devices, tap Trust on the phone, enter the passcode, then retry.")]
    NotTrusted,
    #[error("The iPhone is locked. Unlock the phone, then retry.")]
    Locked,
    #[error("Cannot read the device: {0}")]
    Other(String),
}

impl DeviceError {
    /// Stable diagnostic code (docs/tech/DIAGNOSTICS.md).
    pub fn code(&self) -> &'static str {
        match self {
            Self::ServiceNotRunning => "OI7001",
            Self::NoDevices => "OI7002",
            Self::NotTrusted => "OI7003",
            Self::Locked => "OI7004",
            Self::Other(_) => "OI7005",
        }
    }
}

/// Where in the read sequence an error happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Talking to usbmuxd itself.
    Mux,
    /// Reading the pair record or opening the lockdown session.
    Trust,
    /// Reading values.
    Values,
}

fn classify(err: &IdeviceError, stage: Stage) -> DeviceError {
    match err {
        IdeviceError::Socket(_) if stage == Stage::Mux => DeviceError::ServiceNotRunning,
        IdeviceError::DeviceLocked => DeviceError::Locked,
        IdeviceError::UnknownErrorType(text) if text.contains("PasswordProtected") => {
            DeviceError::Locked
        }
        IdeviceError::InvalidHostID | IdeviceError::UnexpectedResponse(_)
            if stage == Stage::Trust =>
        {
            DeviceError::NotTrusted
        }
        other => DeviceError::Other(other.to_string()),
    }
}

/// Lists the phones usbmuxd knows, with name, iOS version, UDID and Developer
/// Mode. The address comes from `USBMUXD_SOCKET_ADDRESS`, else the platform
/// default. The first phone that cannot be read ends the call with its error.
pub fn list_devices() -> Result<Vec<DeviceInfo>, DeviceError> {
    let addr = UsbmuxdAddr::from_env_var()
        .map_err(|e| DeviceError::Other(format!("USBMUXD_SOCKET_ADDRESS is invalid: {e}")))?;
    list_devices_at(&addr)
}

/// [`list_devices`] against an explicit usbmuxd address.
pub fn list_devices_at(addr: &UsbmuxdAddr) -> Result<Vec<DeviceInfo>, DeviceError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| DeviceError::Other(e.to_string()))?;
    runtime.block_on(list(addr))
}

async fn list(addr: &UsbmuxdAddr) -> Result<Vec<DeviceInfo>, DeviceError> {
    let mut mux = addr
        .connect(0)
        .await
        .map_err(|e| classify(&e, Stage::Mux))?;
    let devices = mux
        .get_devices()
        .await
        .map_err(|e| classify(&e, Stage::Mux))?;
    if devices.is_empty() {
        return Err(DeviceError::NoDevices);
    }
    let mut infos = Vec::with_capacity(devices.len());
    for device in &devices {
        infos.push(read_device(addr, device).await?);
    }
    Ok(infos)
}

async fn read_device(
    addr: &UsbmuxdAddr,
    device: &UsbmuxdDevice,
) -> Result<DeviceInfo, DeviceError> {
    let provider = device.to_provider(addr.clone(), "openios");
    let pairing = provider
        .get_pairing_file()
        .await
        .map_err(|e| classify(&e, Stage::Trust))?;
    let mut lockdown = LockdownClient::connect(&provider)
        .await
        .map_err(|e| classify(&e, Stage::Trust))?;
    lockdown
        .start_session(&pairing)
        .await
        .map_err(|e| classify(&e, Stage::Trust))?;

    let name = read_text(&mut lockdown, "DeviceName").await?;
    let ios_version = read_text(&mut lockdown, "ProductVersion").await?;
    let udid = read_text(&mut lockdown, "UniqueDeviceID").await?;

    // Not readable on every iOS version; unknown is a valid answer.
    let developer_mode = lockdown
        .get_value(
            Some("DeveloperModeStatus"),
            Some("com.apple.security.mac.amfi"),
        )
        .await
        .ok()
        .and_then(|v| v.as_boolean());

    Ok(DeviceInfo {
        name: name.unwrap_or_else(|| "(unnamed)".into()),
        ios_version: ios_version.unwrap_or_else(|| "unknown".into()),
        udid: udid.unwrap_or_else(|| device.udid.clone()),
        connection: match device.connection_type {
            Connection::Usb => ConnectionKind::Usb,
            _ => ConnectionKind::Network,
        },
        developer_mode,
    })
}

async fn read_text(
    lockdown: &mut LockdownClient,
    key: &str,
) -> Result<Option<String>, DeviceError> {
    lockdown
        .get_value(Some(key), None)
        .await
        .map(|v| v.as_string().map(str::to_owned))
        .map_err(|e| classify(&e, Stage::Values))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn refused() -> IdeviceError {
        IdeviceError::Socket(io::Error::from(io::ErrorKind::ConnectionRefused))
    }

    #[test]
    fn socket_error_at_mux_means_service_not_running() {
        assert_eq!(
            classify(&refused(), Stage::Mux),
            DeviceError::ServiceNotRunning
        );
    }

    #[test]
    fn locked_phone_maps_to_locked_in_any_stage() {
        for stage in [Stage::Trust, Stage::Values] {
            assert_eq!(
                classify(&IdeviceError::DeviceLocked, stage),
                DeviceError::Locked
            );
            let text = IdeviceError::UnknownErrorType("PasswordProtected".into());
            assert_eq!(classify(&text, stage), DeviceError::Locked);
        }
    }

    #[test]
    fn missing_pair_record_or_bad_host_id_means_not_trusted() {
        let bad = IdeviceError::UnexpectedResponse("missing PairRecordData".into());
        assert_eq!(classify(&bad, Stage::Trust), DeviceError::NotTrusted);
        assert_eq!(
            classify(&IdeviceError::InvalidHostID, Stage::Trust),
            DeviceError::NotTrusted
        );
    }

    #[test]
    fn anything_else_keeps_its_text() {
        let err = classify(&refused(), Stage::Values);
        assert!(matches!(err, DeviceError::Other(_)));
        assert_eq!(err.code(), "OI7005");
    }

    #[test]
    fn messages_and_codes_are_stable() {
        assert!(DeviceError::ServiceNotRunning
            .to_string()
            .contains("Apple Devices"));
        assert!(DeviceError::NoDevices.to_string().contains("data cable"));
        assert!(DeviceError::NotTrusted.to_string().contains("tap Trust"));
        assert!(DeviceError::Locked.to_string().contains("Unlock"));
        let codes: Vec<_> = [
            DeviceError::ServiceNotRunning,
            DeviceError::NoDevices,
            DeviceError::NotTrusted,
            DeviceError::Locked,
        ]
        .iter()
        .map(DeviceError::code)
        .collect();
        assert_eq!(codes, ["OI7001", "OI7002", "OI7003", "OI7004"]);
    }

    #[test]
    fn closed_port_reports_service_not_running() {
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            l.local_addr().expect("addr").port()
        };
        let addr = UsbmuxdAddr::TcpSocket(([127, 0, 0, 1], port).into());
        assert_eq!(list_devices_at(&addr), Err(DeviceError::ServiceNotRunning));
    }
}
