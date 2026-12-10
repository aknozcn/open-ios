use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;

#[derive(Subcommand)]
pub enum DebugCommand {
    /// Print the tree-sitter S-expression of a Swift file
    Ast { file: PathBuf },
    /// Write the conformance-oracle harness app for the layout fixtures
    /// (nothing is built, signed or installed)
    OracleGen(crate::oracle::GenArgs),
    /// Compare frames recorded on a device (`NN-name.ios.json`) with the
    /// engine's layout of the same fixtures
    OracleCompare(crate::oracle::CompareArgs),
    /// Sign a copy of a .app or .ipa with a throwaway TEST identity and
    /// check it. No iPhone accepts the result.
    SignTest {
        /// A .app folder or an .ipa written by `openios build`
        input: PathBuf,
        /// The bundle id in the app's Info.plist
        #[arg(long)]
        bundle_id: String,
        /// Where the signed copy goes (default: ./openios-sign-test)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Start an installed app on a USB-connected iPhone (puts it in front)
    Launch {
        /// The bundle id, such as com.apple.Preferences
        bundle_id: String,
        /// The iPhone's UDID (needed only when several are connected)
        #[arg(long)]
        udid: Option<String>,
    },
}

pub fn run(command: &DebugCommand) -> anyhow::Result<ExitCode> {
    match command {
        DebugCommand::Ast { file } => {
            let sexp = openios_preview::debug_ast(file)?;
            writeln!(std::io::stdout(), "{sexp}")?;
        }
        DebugCommand::Launch { bundle_id, udid } => {
            let mut said = |p: openios_deploy::Progress| {
                let _ = writeln!(std::io::stdout(), "{p}");
            };
            return match openios_deploy::launch_app(bundle_id, udid.as_deref(), false, &mut said) {
                Ok(launched) => {
                    writeln!(
                        std::io::stdout(),
                        "started {bundle_id} (pid {})",
                        launched.pid
                    )?;
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => {
                    eprintln!("error[{}]: {e}", e.code());
                    Ok(ExitCode::FAILURE)
                }
            };
        }
        DebugCommand::OracleGen(args) => return crate::oracle::run_gen(args),
        DebugCommand::OracleCompare(args) => return crate::oracle::run_compare(args),
        DebugCommand::SignTest {
            input,
            bundle_id,
            out,
        } => return crate::sign_test::run(input, bundle_id, out.as_deref()),
    }
    Ok(ExitCode::SUCCESS)
}
