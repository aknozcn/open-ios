use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;

#[derive(Subcommand)]
pub enum DebugCommand {
    /// Print the tree-sitter S-expression of a Swift file
    Ast { file: PathBuf },
}

pub fn run(command: &DebugCommand) -> anyhow::Result<ExitCode> {
    match command {
        DebugCommand::Ast { file } => {
            let sexp = openios_preview::debug_ast(file)?;
            writeln!(std::io::stdout(), "{sexp}")?;
        }
    }
    Ok(ExitCode::SUCCESS)
}
