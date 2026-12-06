//! Starts an installed app on a USB-connected iPhone (iOS 17 and newer):
//! lockdown -> CoreDeviceProxy tunnel -> RSD -> CoreDevice app service.
//! Nothing is installed, paired or uninstalled here.

use std::cell::RefCell;

use tokio::io::AsyncReadExt;

use idevice::core_device::{AppServiceClient, OpenStdioSocketClient};
use idevice::core_device_proxy::CoreDeviceProxy;
use idevice::provider::RsdProvider;
use idevice::rsd::RsdHandshake;
use idevice::{IdeviceError, IdeviceService, ReadWrite, RsdService};

use crate::install::{connect, InstallError, Progress, DEVELOPER_MODE_PATH};

/// Where the user trusts a developer profile (Apple's menu path).
pub const TRUST_PROFILE_PATH: &str =
    "Settings > General > VPN & Device Management > tap your developer name > Trust.";

/// Why an app did not start.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LaunchError {
    /// The connection to the phone failed before the launch step.
    #[error(transparent)]
    Device(#[from] InstallError),
    #[error("This iPhone runs iOS {0}. `openios run` supports iOS 17 and newer only.")]
    UnsupportedIos(String),
    #[error("Could not open the secure link to the iPhone: {0}")]
    Tunnel(String),
    #[error("{0} is not installed on the iPhone. Install it first with `openios install`.")]
    NotInstalled(String),
    #[error("Developer Mode is off. Turn it on: {DEVELOPER_MODE_PATH}")]
    DeveloperModeOff,
    #[error("The iPhone does not trust this app's developer profile yet. Trust it: {TRUST_PROFILE_PATH}")]
    ProfileNotTrusted,
    #[error("The app's signing profile has expired or is invalid. Run `openios sign` again, then install.")]
    ProfileExpired,
    #[error("The phone refused to start the app: {plain} (the phone said: {raw})")]
    Rejected { plain: String, raw: String },
}

impl LaunchError {
    /// The stable diagnostic code (see DIAGNOSTICS.md).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Device(e) => e.code(),
            Self::UnsupportedIos(_) => "OI7020",
            Self::Tunnel(_) => "OI7021",
            Self::NotInstalled(_) => "OI7022",
            Self::DeveloperModeOff => "OI7023",
            Self::ProfileNotTrusted => "OI7024",
            Self::ProfileExpired => "OI7025",
            Self::Rejected { .. } => "OI7026",
        }
    }
}

/// The major iOS version in `ProductVersion` text such as "17.4.1".
pub fn ios_major(version: &str) -> Option<u32> {
    version.split('.').next()?.trim().parse().ok()
}

/// Maps what the phone said about a launch to a plain error. The text is
/// matched case-insensitively; the raw text is always kept.
pub fn map_launch_error(e: &IdeviceError, bundle_id: &str) -> LaunchError {
    if matches!(e, IdeviceError::DeviceLocked) {
        return LaunchError::Device(InstallError::Locked);
    }
    if matches!(e, IdeviceError::DeveloperModeNotEnabled) {
        return LaunchError::DeveloperModeOff;
    }
    let raw = e.to_string();
    let lower = format!("{raw} {e:?}").to_lowercase();
    let has = |needle: &str| lower.contains(needle);
    if has("locked") || has("passwordprotected") {
        LaunchError::Device(InstallError::Locked)
    } else if has("developer mode") {
        LaunchError::DeveloperModeOff
    } else if has("explicitly trusted") || has("not been trusted") || has("untrusted") {
        LaunchError::ProfileNotTrusted
    } else if has("profile") && (has("expired") || has("invalid") || has("no matching")) {
        LaunchError::ProfileExpired
    } else if has("not found") || has("not installed") || has("no such app") || has("unknown app") {
        LaunchError::NotInstalled(bundle_id.to_owned())
    } else {
        LaunchError::Rejected {
            plain: "the phone could not start the app".to_owned(),
            raw,
        }
    }
}

/// Receives chunks of the app's output.
type Sink<'a> = dyn FnMut(&[u8]) + 'a;

/// How following an app's output ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The phone closed the output: the app exited or crashed (which of the
    /// two this cannot tell).
    AppStopped,
    /// The user pressed Ctrl+C; the app is still running on the phone.
    Interrupted,
}

/// An app that was started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launched {
    pub pid: u32,
    pub udid: String,
    /// How following the app's output ended; `None` if it was not followed.
    pub ended: Option<Ended>,
}

/// Starts `bundle_id` on the chosen USB device. With `kill_existing` a copy
/// that is already running is stopped first. Blocks until the phone answers.
pub fn launch_app(
    bundle_id: &str,
    udid: Option<&str>,
    kill_existing: bool,
    progress: impl FnMut(Progress),
) -> Result<Launched, LaunchError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| InstallError::Device(e.to_string()))?;
    runtime.block_on(launch(bundle_id, udid, kill_existing, progress, None))
}

/// Like [`launch_app`], then passes the app's standard output and error to
/// `output` until the app's output closes or the user presses Ctrl+C.
pub fn launch_app_following(
    bundle_id: &str,
    udid: Option<&str>,
    kill_existing: bool,
    progress: impl FnMut(Progress),
    mut output: impl FnMut(&[u8]),
) -> Result<Launched, LaunchError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| InstallError::Device(e.to_string()))?;
    runtime.block_on(launch(
        bundle_id,
        udid,
        kill_existing,
        progress,
        Some(&mut output),
    ))
}

async fn launch(
    bundle_id: &str,
    udid: Option<&str>,
    kill_existing: bool,
    progress: impl FnMut(Progress),
    output: Option<&mut Sink<'_>>,
) -> Result<Launched, LaunchError> {
    let progress = RefCell::new(progress);
    let say = |p: Progress| (progress.borrow_mut())(p);
    let connected = connect(udid, &say).await?;
    match ios_major(&connected.ios_version) {
        Some(major) if major >= 17 => {}
        _ => return Err(LaunchError::UnsupportedIos(connected.ios_version)),
    }

    // iOS 17+ reaches CoreDevice services only through this tunnel.
    let tunnel = |e: IdeviceError| LaunchError::Tunnel(format!("{e}"));
    let proxy = CoreDeviceProxy::connect(&connected.provider)
        .await
        .map_err(|e| match crate::install::classify(&e) {
            InstallError::Device(_) => tunnel(e),
            other => LaunchError::Device(other),
        })?;
    let rsd_port = proxy.tunnel_info().server_rsd_port;
    let adapter = proxy.create_software_tunnel().map_err(tunnel)?;
    let mut handle = adapter.to_async_handle();
    let rsd_stream = handle
        .connect_to_service_port(rsd_port)
        .await
        .map_err(tunnel)?;
    let mut handshake = RsdHandshake::new(rsd_stream).await.map_err(tunnel)?;
    let mut app_service = <AppServiceClient<Box<dyn ReadWrite>> as RsdService>::connect_rsd(
        &mut handle,
        &mut handshake,
    )
    .await
    .map_err(tunnel)?;

    // The app's output comes back through a socket whose id the launch names.
    let mut stdio = None;
    let mut stdio_uuid = None;
    if output.is_some() {
        let mut socket =
            <OpenStdioSocketClient as RsdService>::connect_rsd(&mut handle, &mut handshake)
                .await
                .map_err(tunnel)?;
        stdio_uuid = Some(socket.read_uuid().await.map_err(tunnel)?);
        stdio = Some(socket);
    }

    say(Progress::Launching {
        bundle_id: bundle_id.to_owned(),
    });
    let response = app_service
        .launch_application(bundle_id, &[], kill_existing, false, None, None, stdio_uuid)
        .await
        .map_err(|e| map_launch_error(&e, bundle_id))?;
    say(Progress::Launched { pid: response.pid });
    let mut ended = None;
    if let (Some(mut socket), Some(output)) = (stdio, output) {
        let mut buf = vec![0u8; 8192];
        ended = Some(loop {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => break Ended::Interrupted,
                read = socket.inner.read(&mut buf) => match read {
                    Ok(0) | Err(_) => break Ended::AppStopped,
                    Ok(n) => output(&buf[..n]),
                },
            }
        });
    }
    Ok(Launched {
        pid: response.pid,
        udid: connected.udid,
        ended,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unknown(text: &str) -> IdeviceError {
        IdeviceError::UnknownErrorType(text.to_owned())
    }

    #[test]
    fn reads_the_major_version() {
        assert_eq!(ios_major("27.2.1"), Some(27));
        assert_eq!(ios_major("16.7"), Some(16));
        assert_eq!(ios_major(""), None);
        assert_eq!(ios_major("beta"), None);
    }

    #[test]
    fn locked_phone_is_mapped() {
        assert_eq!(
            map_launch_error(&IdeviceError::DeviceLocked, "a.b"),
            LaunchError::Device(InstallError::Locked)
        );
        let e = unknown(
            "The request was denied: the device was not, or could not be, unlocked (Locked)",
        );
        assert_eq!(
            map_launch_error(&e, "a.b"),
            LaunchError::Device(InstallError::Locked)
        );
    }

    #[test]
    fn developer_mode_and_trust_are_mapped() {
        assert_eq!(
            map_launch_error(&IdeviceError::DeveloperModeNotEnabled, "a.b"),
            LaunchError::DeveloperModeOff
        );
        let e = unknown(
            "Invalid code signature, or its profile has not been explicitly trusted by the user",
        );
        assert_eq!(map_launch_error(&e, "a.b"), LaunchError::ProfileNotTrusted);
    }

    #[test]
    fn expired_profile_and_missing_app_are_mapped() {
        let e = unknown("provisioning profile has expired");
        assert_eq!(map_launch_error(&e, "a.b"), LaunchError::ProfileExpired);
        let e = unknown("Application with bundle identifier a.b was not found");
        assert_eq!(
            map_launch_error(&e, "a.b"),
            LaunchError::NotInstalled("a.b".into())
        );
    }

    #[test]
    fn unknown_failures_keep_the_phones_words() {
        let got = map_launch_error(&unknown("Weird failure 42"), "a.b");
        assert_eq!(got.code(), "OI7026");
        assert!(got.to_string().contains("Weird failure 42"));
    }

    #[test]
    fn codes_are_stable() {
        assert_eq!(LaunchError::Device(InstallError::NoDevice).code(), "OI7011");
        assert_eq!(LaunchError::UnsupportedIos("16.0".into()).code(), "OI7020");
        assert_eq!(LaunchError::Tunnel("x".into()).code(), "OI7021");
        assert_eq!(LaunchError::DeveloperModeOff.code(), "OI7023");
    }
}

/// Needs a USB-connected, unlocked iPhone with iOS 17+. Run with
/// `OPENIOS_LAUNCH_BUNDLE=<installed bundle id> cargo test -p openios-deploy -- --ignored launches_on_a_real_phone --nocapture`.
#[cfg(test)]
mod device_tests {
    use super::*;

    #[test]
    #[ignore = "needs a real iPhone"]
    fn launches_on_a_real_phone() {
        let Ok(bundle) = std::env::var("OPENIOS_LAUNCH_BUNDLE") else {
            eprintln!("OPENIOS_LAUNCH_BUNDLE is not set; skipped");
            return;
        };
        let got = launch_app(&bundle, None, true, |p| eprintln!("{p}")).expect("launch");
        assert!(got.pid > 0);
    }
}

#[cfg(test)]
mod follow_device_tests {
    use super::*;

    /// Follows the app's output until Ctrl+C. Same environment as above.
    #[test]
    #[ignore = "needs a real iPhone and Ctrl+C to end"]
    fn follows_on_a_real_phone() {
        let Ok(bundle) = std::env::var("OPENIOS_LAUNCH_BUNDLE") else {
            return;
        };
        let got = launch_app_following(
            &bundle,
            None,
            true,
            |p| eprintln!("{p}"),
            |b| eprint!("{}", String::from_utf8_lossy(b)),
        )
        .expect("launch");
        eprintln!("ended: {:?}", got.ended);
    }
}
