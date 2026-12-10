//! Installs a signed `.ipa` on a USB-connected iPhone: usbmuxd, lockdown,
//! AFC upload to `PublicStaging`, then installation_proxy. It never pairs
//! and never uninstalls anything.

use std::cell::RefCell;
use std::fmt;
use std::path::Path;

use idevice::installation_proxy::InstallationProxyClient;
use idevice::lockdown::LockdownClient;
use idevice::provider::IdeviceProvider;
use idevice::provider::UsbmuxdProvider;
use idevice::usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdDevice};
use idevice::{afc::opcode::AfcFopenMode, afc::AfcClient, amfi::AmfiClient};
use idevice::{IdeviceError, IdeviceService};

/// Where Developer Mode is switched on (Apple's menu path).
pub const DEVELOPER_MODE_PATH: &str = "Settings > Privacy & Security > Developer Mode > On > \
     Restart > after the reboot tap Turn On and enter the passcode.";

/// Size of one upload step; also the granularity of upload progress.
const CHUNK: usize = 1024 * 1024;

/// A step reported while installing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Connecting,
    Device {
        udid: String,
    },
    DeveloperModeOff,
    Uploading {
        percent: u8,
    },
    Installing {
        percent: u8,
    },
    Done,
    /// The app is being started (see `launch_app`).
    Launching {
        bundle_id: String,
    },
    Launched {
        pid: u32,
    },
}

impl fmt::Display for Progress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Connecting => write!(f, "Connecting to Apple's USB service..."),
            Self::Device { udid } => write!(f, "Found iPhone {udid}."),
            Self::DeveloperModeOff => write!(
                f,
                "Developer Mode is off on the phone. The app will not open until you turn it on: {DEVELOPER_MODE_PATH} Trying anyway."
            ),
            Self::Uploading { percent } => write!(f, "Uploading to the phone: {percent}%"),
            Self::Installing { percent } => write!(f, "Installing on the phone: {percent}%"),
            Self::Done => write!(f, "Installed. Tap the icon on the phone."),
            Self::Launching { bundle_id } => write!(f, "Starting {bundle_id} on the phone..."),
            Self::Launched { pid } => write!(f, "Started (process {pid})."),
        }
    }
}

/// Why an install did not happen.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InstallError {
    #[error("Apple's USB service is not running. Install 'Apple Devices' from the Microsoft Store (or iTunes), open it once, then retry.")]
    ServiceNotRunning,
    #[error("No iPhone found. Plug in and unlock the iPhone; use a data cable.")]
    NoDevice,
    #[error("More than one iPhone is connected ({}). Pick one with --udid.", .0.join(", "))]
    ManyDevices(Vec<String>),
    #[error("The iPhone {0} is not connected over USB. Plug it in and unlock it.")]
    UdidNotConnected(String),
    #[error("This PC is not trusted by the iPhone. Open Apple Devices, tap Trust on the phone, enter the passcode, then retry.")]
    NotTrusted,
    #[error("The iPhone is locked. Unlock the phone, then retry.")]
    Locked,
    #[error("The phone refused the app: {plain} (Apple's error: {name}: {raw})")]
    Rejected {
        name: String,
        plain: String,
        raw: String,
    },
    #[error("Could not talk to the iPhone: {0}")]
    Device(String),
    #[error("Cannot read the .ipa file: {0}")]
    Ipa(String),
}

impl InstallError {
    /// The stable diagnostic code (see DIAGNOSTICS.md).
    pub fn code(&self) -> &'static str {
        match self {
            Self::ServiceNotRunning => "OI7010",
            Self::NoDevice => "OI7011",
            Self::ManyDevices(_) => "OI7012",
            Self::UdidNotConnected(_) => "OI7013",
            Self::NotTrusted => "OI7014",
            Self::Locked => "OI7015",
            Self::Rejected { .. } => "OI7016",
            Self::Device(_) => "OI7017",
            Self::Ipa(_) => "OI7018",
        }
    }
}

/// A USB device as far as selection needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub udid: String,
    pub device_id: u32,
}

/// Picks the device: the one matching `udid`, or the only one connected.
pub fn select_device(devices: &[Candidate], udid: Option<&str>) -> Result<Candidate, InstallError> {
    match udid {
        Some(want) => devices
            .iter()
            .find(|d| d.udid.eq_ignore_ascii_case(want))
            .cloned()
            .ok_or_else(|| InstallError::UdidNotConnected(want.to_owned())),
        None => match devices {
            [] => Err(InstallError::NoDevice),
            [one] => Ok(one.clone()),
            many => Err(InstallError::ManyDevices(
                many.iter().map(|d| d.udid.clone()).collect(),
            )),
        },
    }
}

/// Turns a failure after the first connection into a plain error.
pub(crate) fn classify(e: &IdeviceError) -> InstallError {
    let text = e.to_string();
    let detail = format!("{e:?}");
    if matches!(e, IdeviceError::DeviceLocked) || detail.contains("PasswordProtected") {
        InstallError::Locked
    } else if matches!(e, IdeviceError::InvalidHostID)
        || detail.contains("InvalidHostID")
        || detail.contains("UserDeniedPairing")
    {
        InstallError::NotTrusted
    } else if matches!(e, IdeviceError::Socket(_)) {
        // Include the cause: the plain Display text is only "device socket io failed".
        InstallError::Device(format!("{text} ({detail})"))
    } else {
        InstallError::Device(text)
    }
}

/// Plain text for known installation_proxy error names, matched in the
/// error text the phone sent.
const KNOWN_REJECTIONS: [(&str, &str); 3] = [
    (
        "ApplicationVerificationFailed",
        "the signature or profile did not pass the phone's check (wrong or expired certificate, this iPhone is not in the profile, or the app was changed after signing)",
    ),
    (
        "MismatchedApplicationIdentifierEntitlement",
        "the app's entitlements do not match its provisioning profile",
    ),
    (
        "DeviceOSVersionTooLow",
        "the app needs a newer iOS than this iPhone has",
    ),
];

/// Maps what installation_proxy reported to a plain error. The raw text is
/// always kept.
pub fn map_install_error(e: &IdeviceError) -> InstallError {
    if matches!(e, IdeviceError::DeviceLocked) {
        return InstallError::Locked;
    }
    let raw = e.to_string();
    if let Some((name, plain)) = KNOWN_REJECTIONS.iter().find(|(n, _)| raw.contains(n)) {
        return InstallError::Rejected {
            name: (*name).to_owned(),
            plain: (*plain).to_owned(),
            raw,
        };
    }
    if matches!(e, IdeviceError::DeveloperModeNotEnabled) {
        return InstallError::Rejected {
            name: "DeveloperModeNotEnabled".to_owned(),
            plain: format!("Developer Mode is off. Turn it on: {DEVELOPER_MODE_PATH}"),
            raw,
        };
    }
    if matches!(e, IdeviceError::Socket(_)) {
        return classify(e);
    }
    // Unknown names arrive as "Name (description)".
    let name = match e {
        IdeviceError::UnknownErrorType(t) => t.split(" (").next().unwrap_or(t).to_owned(),
        _ => "unknown".to_owned(),
    };
    InstallError::Rejected {
        name,
        plain: "the phone could not install the app".to_owned(),
        raw,
    }
}

/// Reports a percent only when it moved by at least `step` points (or ended).
fn should_report(last: &mut Option<u8>, now: u8, step: u8) -> bool {
    let due = match *last {
        None => true,
        Some(prev) => now == 100 && prev != 100 || now >= prev.saturating_add(step),
    };
    if due {
        *last = Some(now);
    }
    due
}

fn percent_of(done: usize, total: usize) -> u8 {
    if total == 0 {
        return 100;
    }
    u8::try_from((done.min(total) * 100) / total).unwrap_or(100)
}

fn remote_name(ipa: &Path) -> String {
    ipa.file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("app.ipa")
        .to_owned()
}

/// Installs `ipa_path` on the chosen USB device. Blocks until done.
pub fn install_ipa(
    ipa_path: &Path,
    udid: Option<&str>,
    progress: impl FnMut(Progress),
) -> Result<(), InstallError> {
    let bytes = std::fs::read(ipa_path).map_err(|e| InstallError::Ipa(e.to_string()))?;
    let name = remote_name(ipa_path);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| InstallError::Device(e.to_string()))?;
    runtime.block_on(run(&bytes, &name, udid, progress))
}

/// Finds the USB device `udid` names, or the only one connected.
async fn pick_device(udid: Option<&str>) -> Result<(UsbmuxdAddr, UsbmuxdDevice), InstallError> {
    let addr = UsbmuxdAddr::from_env_var()
        .map_err(|e| InstallError::Device(format!("USBMUXD_SOCKET_ADDRESS is invalid: {e}")))?;
    let mut mux = addr
        .connect(0)
        .await
        .map_err(|_| InstallError::ServiceNotRunning)?;
    let devices: Vec<UsbmuxdDevice> = mux.get_devices().await.map_err(|e| classify(&e))?;
    let usb: Vec<Candidate> = devices
        .iter()
        .filter(|d| d.connection_type == Connection::Usb)
        .map(|d| Candidate {
            udid: d.udid.clone(),
            device_id: d.device_id,
        })
        .collect();
    let chosen = select_device(&usb, udid)?;
    let device = devices
        .into_iter()
        .find(|d| d.device_id == chosen.device_id)
        .ok_or(InstallError::NoDevice)?;
    Ok((addr, device))
}

/// The UDID of the USB device `udid` names, or of the only one connected.
/// It only asks usbmuxd; the phone itself is not contacted.
pub fn connected_udid(udid: Option<&str>) -> Result<String, InstallError> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| InstallError::Device(e.to_string()))?;
    runtime.block_on(pick_device(udid)).map(|(_, d)| d.udid)
}

/// A USB connection that passed the lockdown checks.
pub(crate) struct Connected {
    pub provider: UsbmuxdProvider,
    pub udid: String,
    /// `ProductVersion`, for example "17.4.1".
    pub ios_version: String,
    /// Real screen size in pixels (lockdown `com.apple.mobile.iTunes`).
    pub screen: Option<(u32, u32)>,
}

/// Connects to the chosen USB device and opens a lockdown session with the
/// existing pair record (never creates one). A locked phone fails here.
pub(crate) async fn connect(
    udid: Option<&str>,
    say: &dyn Fn(Progress),
) -> Result<Connected, InstallError> {
    say(Progress::Connecting);
    let (addr, device) = pick_device(udid).await?;
    let chosen = Candidate {
        udid: device.udid.clone(),
        device_id: device.device_id,
    };
    say(Progress::Device {
        udid: chosen.udid.clone(),
    });
    let provider = device.to_provider(addr, "openios");

    // Pair record (never created here) and lockdown session.
    let pairing = provider
        .get_pairing_file()
        .await
        .map_err(|_| InstallError::NotTrusted)?;
    let mut lockdown = LockdownClient::connect(&provider)
        .await
        .map_err(|e| classify(&e))?;
    lockdown
        .start_session(&pairing)
        .await
        .map_err(|e| classify(&e))?;
    // A locked phone answers here, before any upload.
    let version = lockdown
        .get_value(Some("ProductVersion"), None)
        .await
        .map_err(|e| classify(&e))?;
    let ios_version = version.as_string().unwrap_or_default().to_owned();

    let dom = Some("com.apple.mobile.iTunes");
    let sw = lockdown.get_value(Some("ScreenWidth"), dom).await.ok();
    let sh = lockdown.get_value(Some("ScreenHeight"), dom).await.ok();
    let (sw, sh) = (
        sw.and_then(|v| v.as_unsigned_integer()),
        sh.and_then(|v| v.as_unsigned_integer()),
    );
    let screen = match (sw, sh) {
        (Some(w), Some(h)) => Some((w as u32, h as u32)),
        _ => None,
    };

    // Developer Mode: read-only; unreadable means unknown, so say nothing.
    if let Ok(mut amfi) = AmfiClient::connect(&provider).await {
        if let Ok(false) = amfi.get_developer_mode_status().await {
            say(Progress::DeveloperModeOff);
        }
    }
    Ok(Connected {
        provider,
        udid: chosen.udid,
        ios_version,
        screen,
    })
}

async fn run(
    bytes: &[u8],
    name: &str,
    udid: Option<&str>,
    progress: impl FnMut(Progress),
) -> Result<(), InstallError> {
    let progress = RefCell::new(progress);
    let say = |p: Progress| (progress.borrow_mut())(p);
    let Connected { provider, .. } = connect(udid, &say).await?;

    // Upload.
    let mut afc = AfcClient::connect(&provider)
        .await
        .map_err(|e| classify(&e))?;
    let _ = afc.mk_dir("PublicStaging").await; // exists on most phones
    let remote = format!("PublicStaging/{name}");
    {
        let mut file = afc
            .open(remote.clone(), AfcFopenMode::WrOnly)
            .await
            .map_err(|e| classify(&e))?;
        let mut last = None;
        let mut sent = 0usize;
        for chunk in bytes.chunks(CHUNK) {
            file.write_entire(chunk).await.map_err(|e| classify(&e))?;
            sent += chunk.len();
            let pct = percent_of(sent, bytes.len());
            if should_report(&mut last, pct, 10) {
                say(Progress::Uploading { percent: pct });
            }
        }
        file.close().await.map_err(|e| classify(&e))?;
    }

    // Install.
    let mut proxy = InstallationProxyClient::connect(&provider)
        .await
        .map_err(|e| classify(&e))?;
    let mut options = plist::Dictionary::new();
    options.insert("PackageType".into(), "Developer".into());
    let last = RefCell::new(None);
    proxy
        .install_with_callback(
            remote,
            Some(plist::Value::Dictionary(options)),
            |(pct, ())| {
                let pct = u8::try_from(pct.min(100)).unwrap_or(100);
                if should_report(&mut last.borrow_mut(), pct, 1) {
                    say(Progress::Installing { percent: pct });
                }
                async {}
            },
            (),
        )
        .await
        .map_err(|e| map_install_error(&e))?;
    say(Progress::Done);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(udid: &str, id: u32) -> Candidate {
        Candidate {
            udid: udid.into(),
            device_id: id,
        }
    }

    #[test]
    fn selects_the_only_device() {
        let got = select_device(&[cand("A", 1)], None).expect("one");
        assert_eq!(got.udid, "A");
    }

    #[test]
    fn zero_devices_is_an_error() {
        assert_eq!(select_device(&[], None), Err(InstallError::NoDevice));
    }

    #[test]
    fn many_devices_need_a_udid() {
        let two = [cand("A", 1), cand("B", 2)];
        let err = select_device(&two, None).expect_err("ambiguous");
        assert_eq!(err.code(), "OI7012");
        assert!(err.to_string().contains("A, B"));
        assert_eq!(select_device(&two, Some("b")).expect("match").device_id, 2);
    }

    #[test]
    fn unknown_udid_is_an_error() {
        let err = select_device(&[cand("A", 1)], Some("Z")).expect_err("no match");
        assert_eq!(err, InstallError::UdidNotConnected("Z".into()));
        assert_eq!(err.code(), "OI7013");
    }

    #[test]
    fn locked_and_untrusted_are_mapped() {
        assert_eq!(classify(&IdeviceError::DeviceLocked), InstallError::Locked);
        assert_eq!(
            classify(&IdeviceError::UnknownErrorType("PasswordProtected".into())),
            InstallError::Locked
        );
        assert_eq!(
            classify(&IdeviceError::InvalidHostID),
            InstallError::NotTrusted
        );
    }

    #[test]
    fn known_install_errors_get_plain_text_and_the_raw_name() {
        let e = IdeviceError::UnknownErrorType(
            "ApplicationVerificationFailed (Failed to verify code signature)".into(),
        );
        let got = map_install_error(&e);
        let InstallError::Rejected { name, raw, .. } = &got else {
            panic!("not Rejected: {got:?}");
        };
        assert_eq!(name, "ApplicationVerificationFailed");
        assert!(raw.contains("Failed to verify code signature"));
        let shown = got.to_string();
        assert!(shown.contains("signature or profile"));
        assert!(shown.contains("ApplicationVerificationFailed"));
        assert_eq!(got.code(), "OI7016");
    }

    #[test]
    fn other_known_names_are_mapped() {
        for name in [
            "MismatchedApplicationIdentifierEntitlement",
            "DeviceOSVersionTooLow",
        ] {
            let e = IdeviceError::UnknownErrorType(format!("{name} (x)"));
            let got = map_install_error(&e);
            assert!(matches!(&got, InstallError::Rejected { name: n, .. } if n == name));
        }
    }

    #[test]
    fn unknown_install_error_keeps_apples_words() {
        let e = IdeviceError::UnknownErrorType("SomethingNew (details here)".into());
        let got = map_install_error(&e);
        let shown = got.to_string();
        assert!(shown.contains("SomethingNew"));
        assert!(shown.contains("details here"));
    }

    #[test]
    fn progress_lines_read_plainly() {
        assert_eq!(
            Progress::Uploading { percent: 40 }.to_string(),
            "Uploading to the phone: 40%"
        );
        assert_eq!(
            Progress::Installing { percent: 5 }.to_string(),
            "Installing on the phone: 5%"
        );
        assert_eq!(
            Progress::Done.to_string(),
            "Installed. Tap the icon on the phone."
        );
        let off = Progress::DeveloperModeOff.to_string();
        assert!(off.contains("Settings > Privacy & Security > Developer Mode"));
        assert!(off.contains("anyway"));
    }

    #[test]
    fn reporting_is_throttled() {
        let mut last = None;
        let got: Vec<u8> = [0u8, 4, 9, 10, 15, 25, 30, 100]
            .into_iter()
            .filter(|p| should_report(&mut last, *p, 10))
            .collect();
        assert_eq!(got, vec![0, 10, 25, 100]);
        assert_eq!(percent_of(5, 10), 50);
        assert_eq!(percent_of(0, 0), 100);
    }

    #[test]
    fn remote_name_uses_the_file_name() {
        assert_eq!(remote_name(Path::new("a/b/My.ipa")), "My.ipa");
    }

    #[test]
    fn missing_ipa_is_reported_before_any_connection() {
        let err = install_ipa(Path::new("definitely-missing.ipa"), None, |_| {})
            .expect_err("missing file");
        assert_eq!(err.code(), "OI7018");
    }
}
