use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;

#[derive(Subcommand)]
pub enum DebugCommand {
    /// Print the tree-sitter S-expression of a Swift file
    Ast { file: PathBuf },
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
}

pub fn run(command: &DebugCommand) -> anyhow::Result<ExitCode> {
    match command {
        DebugCommand::Ast { file } => {
            let sexp = openios_preview::debug_ast(file)?;
            writeln!(std::io::stdout(), "{sexp}")?;
        }
        DebugCommand::SignTest {
            input,
            bundle_id,
            out,
        } => return crate::sign_test::run(input, bundle_id, out.as_deref()),
    }
    Ok(ExitCode::SUCCESS)
}
