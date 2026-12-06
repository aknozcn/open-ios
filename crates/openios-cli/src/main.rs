mod debug;
mod doctor;
mod dump;
mod output;
mod preview;
mod report;
mod watch;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// OpenIOS: approximate SwiftUI previews (not real iOS).
#[derive(Parser)]
#[command(name = "openios", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check the local OpenIOS installation
    Doctor {
        /// Print machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Render a SwiftUI file to PNG (approximate, not real iOS)
    Preview(preview::PreviewArgs),
    /// Developer tools
    #[command(subcommand, hide = true)]
    Debug(debug::DebugCommand),
}

fn main() -> anyhow::Result<ExitCode> {
    // clap exits with code 2 on usage errors.
    match Cli::parse().command {
        Command::Doctor { json } => doctor::run(json),
        Command::Preview(args) => preview::run(&args),
        Command::Debug(command) => debug::run(&command),
    }
}
