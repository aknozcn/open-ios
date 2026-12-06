//! `openios install`: put a signed .ipa on a USB-connected iPhone. It never
//! pairs and never uninstalls anything.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use openios_deploy::install_ipa;

#[derive(Args)]
pub struct InstallArgs {
    /// A signed .ipa (for example from `openios sign`)
    ipa: PathBuf,
    /// The iPhone's UDID (needed only when several are connected)
    #[arg(long)]
    udid: Option<String>,
}

pub fn run(args: &InstallArgs) -> anyhow::Result<ExitCode> {
    let result = install_ipa(&args.ipa, args.udid.as_deref(), |p| println!("{p}"));
    match result {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(e) => {
            eprintln!("error[{}]: {e}", e.code());
            Ok(ExitCode::FAILURE)
        }
    }
}
