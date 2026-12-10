mod adapt;
mod base64;
mod build;
mod debug;
mod devices;
mod dns;
mod doctor;
mod dump;
mod install;
mod live;
mod live_run;
mod mcp;
mod mirror;
mod oracle;
mod output;
mod preview;
mod report;
mod run;
mod screen;
mod sign;
mod sign_test;
mod sim_build;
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
    /// Open a window that follows a project folder and re-renders on every
    /// save (approximate, not real iOS)
    Live(live::LiveArgs),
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
    /// Sign an app with your Apple development certificate (via the App
    /// Store Connect API) and write a signed .app and .ipa
    Sign(sign::SignArgs),
    /// Install a signed .ipa on a USB-connected iPhone
    Install(install::InstallArgs),
    /// Build, sign, install and start an app on a USB-connected iPhone
    Run(run::RunArgs),
    /// Show an app that runs on your iPhone (also in the background) in a
    /// window on this PC, and drive it with mouse and keyboard
    ///
    /// The app must be built and started with `openios run <project> --mirror`.
    /// This is the real app on the real phone, but the pictures are drawn in
    /// software by the app itself: blur and material effects and some
    /// animations are missing, and some things (video, camera, Metal) may not
    /// show. Phone and PC must be on the same Wi-Fi. The link is protected by
    /// a token that only builds made on this PC know; --mirror builds are for
    /// development only (they use private iOS API to inject touches).
    Mirror(mirror::MirrorArgs),
    /// Show the real iPhone's screen (iOS 27 and newer) in a window over USB
    ///
    /// Needs Developer Mode and the developer disk image mounted. Mouse and
    /// keyboard go back to the phone. This is a preview for development.
    Screen(screen::ScreenArgs),
    /// Set up the App Store Connect account used for signing
    #[command(subcommand)]
    Signing(SigningCommand),
    /// Developer tools
    #[command(subcommand, hide = true)]
    Debug(debug::DebugCommand),
}

#[derive(Subcommand)]
enum SigningCommand {
    /// Save the account's Key ID, Issuer ID and the path of its .p8 key
    Setup(sign::SetupArgs),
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
        Command::Live(args) => live::run(args),
        Command::Build(args) => build::run(&args),
        Command::Sign(args) => sign::run(&args),
        Command::Install(args) => install::run(&args),
        Command::Run(args) => run::run(&args),
        Command::Mirror(args) => mirror::run(&args),
        Command::Screen(args) => screen::run(&args),
        Command::Signing(SigningCommand::Setup(args)) => sign::setup(&args),
        Command::Devices { json } => devices::run(json),
        Command::Mcp { root } => mcp::run(root),
        Command::Debug(command) => debug::run(&command),
    }
}
