use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, ValueEnum};

#[derive(Clone, Copy, ValueEnum)]
pub enum Device {
    #[value(name = "iphone-16")]
    Iphone16,
    #[value(name = "iphone-se")]
    IphoneSe,
}

// The arguments are parsed to fix the CLI contract; nothing reads them yet.
#[allow(dead_code)]
#[derive(Args)]
pub struct PreviewArgs {
    /// SwiftUI source file
    file: PathBuf,
    /// Output PNG path
    #[arg(short = 'o', value_name = "OUT.PNG", default_value = "preview.png")]
    output: PathBuf,
    /// Device to emulate
    #[arg(long, value_enum, default_value = "iphone-16")]
    device: Device,
    /// View to render (default: first `struct X: View` in the file)
    #[arg(long, value_name = "NAME")]
    view: Option<String>,
    /// Print machine-readable JSON
    #[arg(long)]
    json: bool,
    /// Write the layout tree as JSON
    #[arg(long, value_name = "OUT.JSON")]
    dump_layout: Option<PathBuf>,
    /// Re-render when the file changes
    #[arg(long)]
    watch: bool,
}

pub fn run(_args: &PreviewArgs) -> anyhow::Result<ExitCode> {
    writeln!(std::io::stderr(), "error: preview is not implemented")?;
    Ok(ExitCode::FAILURE)
}
