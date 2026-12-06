use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use clap::{Args, ValueEnum};
use openios_preview::{render_file, Device, Diagnostic, Error, Options};

use crate::dump;

#[derive(Clone, Copy, ValueEnum)]
pub enum DeviceArg {
    #[value(name = "iphone-16")]
    Iphone16,
    #[value(name = "iphone-se")]
    IphoneSe,
}

impl From<DeviceArg> for Device {
    fn from(arg: DeviceArg) -> Self {
        match arg {
            DeviceArg::Iphone16 => Device::Iphone16,
            DeviceArg::IphoneSe => Device::IphoneSe,
        }
    }
}

#[derive(Args)]
pub struct PreviewArgs {
    /// SwiftUI source file
    file: PathBuf,
    /// Output PNG path
    #[arg(short = 'o', value_name = "OUT.PNG", default_value = "preview.png")]
    output: PathBuf,
    /// Device to emulate
    #[arg(long, value_enum, default_value = "iphone-16")]
    device: DeviceArg,
    /// View to render (default: first `struct X: View` in the file)
    #[arg(long, value_name = "NAME")]
    view: Option<String>,
    /// Print machine-readable JSON (not implemented yet)
    #[arg(long)]
    json: bool,
    /// Write the layout tree as JSON
    #[arg(long, value_name = "OUT.JSON")]
    dump_layout: Option<PathBuf>,
    /// Re-render when the file changes (not implemented yet)
    #[arg(long)]
    watch: bool,
}

fn print_diagnostics(diagnostics: &[Diagnostic]) -> std::io::Result<()> {
    let mut err = std::io::stderr().lock();
    for diagnostic in diagnostics {
        writeln!(err, "{diagnostic}")?;
    }
    Ok(())
}

fn write(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    std::fs::write(path, contents).with_context(|| format!("cannot write {}", path.display()))
}

pub fn run(args: &PreviewArgs) -> anyhow::Result<ExitCode> {
    let unimplemented: Vec<&str> = [("--json", args.json), ("--watch", args.watch)]
        .into_iter()
        .filter_map(|(flag, used)| used.then_some(flag))
        .collect();
    if !unimplemented.is_empty() {
        for flag in unimplemented {
            writeln!(std::io::stderr(), "error: {flag} is not implemented yet")?;
        }
        return Ok(ExitCode::FAILURE);
    }

    let options = Options {
        device: args.device.into(),
        view: args.view.clone(),
    };
    match render_file(&args.file, &options) {
        Ok(output) => {
            print_diagnostics(&output.diagnostics)?;
            write(&args.output, &output.png)?;
            if let Some(path) = &args.dump_layout {
                let device = Device::from(args.device).info();
                write(path, dump::to_json(device, &output.layout)?.as_bytes())?;
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(Error::Source { diagnostics }) => {
            print_diagnostics(&diagnostics)?;
            Ok(ExitCode::FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}
