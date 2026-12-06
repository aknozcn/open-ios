mod base64;
mod build;
mod debug;
mod devices;
mod doctor;
mod dump;
mod mcp;
mod output;
mod preview;
mod report;
mod sign_test;
mod watch;

use std::path::PathBuf;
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
    /// Compile SwiftUI into an unsigned iPhone arm64 executable (experimental)
    Build(build::BuildArgs),
    /// List connected iPhones (read-only: never pairs, never writes to the phone)
    Devices {
        /// Print machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Run the MCP server on stdin/stdout (previews are approximate, not real iOS)
    Mcp {
        /// Directory `.swift` paths must be inside (default: current directory)
        #[arg(long, value_name = "DIR")]
        root: Option<PathBuf>,
    },
    /// Developer tools
    #[command(subcommand, hide = true)]
    Debug(debug::DebugCommand),
}

fn main() -> anyhow::Result<ExitCode> {
    // A copy of this executable named `openios-macros` is the SwiftData plugin.
    if std::env::current_exe().is_ok_and(|exe| build::invoked_as_plugin(&exe)) {
        openios_macros::run();
        return Ok(ExitCode::SUCCESS);
    }
    // clap exits with code 2 on usage errors.
    match Cli::parse().command {
        Command::Doctor { json } => doctor::run(json),
        Command::Preview(args) => preview::run(&args),
        Command::Build(args) => build::run(&args),
        Command::Devices { json } => devices::run(json),
        Command::Mcp { root } => mcp::run(root),
        Command::Debug(command) => debug::run(&command),
    }
}
