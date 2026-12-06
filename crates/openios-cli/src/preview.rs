//! `openios preview`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Args, ValueEnum};
use openios_preview::{
    render_file, Device, Diagnostic, Options, RenderOutput, CANNOT_WRITE, INTERNAL_ERROR,
    PATH_CONFLICT,
};

use crate::output::{same_file, write_atomic};
use crate::report::Report;
use crate::{dump, watch};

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
    pub file: PathBuf,
    /// Output PNG path
    #[arg(short = 'o', value_name = "OUT.PNG", default_value = "preview.png")]
    pub output: PathBuf,
    /// Device to emulate
    #[arg(long, value_enum, default_value = "iphone-16")]
    device: DeviceArg,
    /// View to render (default: first `struct X: View` in the file)
    #[arg(long, value_name = "NAME")]
    view: Option<String>,
    /// Print the result as one line of JSON on stdout
    #[arg(long)]
    pub json: bool,
    /// Write the layout tree as JSON
    #[arg(long, value_name = "OUT.JSON")]
    dump_layout: Option<PathBuf>,
    /// Render again whenever the file changes (Ctrl+C to stop)
    #[arg(long)]
    watch: bool,
}

pub fn run(args: &PreviewArgs) -> anyhow::Result<ExitCode> {
    // Checked before anything is written, so that no source is overwritten.
    if let Some(conflict) = path_conflict(args) {
        emit(args, &Report::failed(conflict))?;
        return Ok(ExitCode::FAILURE);
    }
    if args.watch {
        return watch::run(args);
    }
    let report = render_and_emit(args)?;
    Ok(if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// An output that would overwrite the source or the other output.
fn path_conflict(args: &PreviewArgs) -> Option<Diagnostic> {
    let png = ("-o", args.output.as_path());
    let layout = args.dump_layout.as_deref().map(|p| ("--dump-layout", p));
    let conflict = |(flag, path): (&str, &Path), other: &str| {
        let file = path.display().to_string();
        let message = format!("{flag} {file} is {other}; refusing to overwrite it");
        Diagnostic::file_error(PATH_CONFLICT, &file, message)
    };
    for output in std::iter::once(png).chain(layout) {
        if same_file(output.1, &args.file) {
            return Some(conflict(output, "the input file"));
        }
    }
    layout
        .filter(|(_, path)| same_file(path, png.1))
        .map(|layout| conflict(layout, "also the -o file"))
}

/// Renders once and emits the result.
pub fn render_and_emit(args: &PreviewArgs) -> anyhow::Result<Report> {
    let report = render_once(args);
    emit(args, &report)?;
    Ok(report)
}

/// Renders and writes the requested files. Every failure ends up in the report.
fn render_once(args: &PreviewArgs) -> Report {
    let start = Instant::now();
    let options = Options {
        device: args.device.into(),
        view: args.view.clone(),
        scale: None,
    };
    let mut report = Report {
        ok: false,
        output: None,
        view: None,
        diagnostics: Vec::new(),
        duration: Default::default(),
    };
    match render_file(&args.file, &options) {
        Ok(rendered) => {
            save(args, &rendered, &mut report);
            report.view = Some(rendered.view);
        }
        Err(error) => {
            report.diagnostics = error.into_diagnostics(&args.file.display().to_string());
        }
    }
    report.duration = start.elapsed();
    report
}

/// Writes the PNG and, if asked for, the layout; stops at the first failure.
fn save(args: &PreviewArgs, rendered: &RenderOutput, report: &mut Report) {
    report.diagnostics = rendered.diagnostics.clone();
    if let Err(error) = write(&args.output, &rendered.png) {
        report.diagnostics.push(error);
        return;
    }
    report.output = Some(args.output.display().to_string());
    if let Some(path) = &args.dump_layout {
        let device = Device::from(args.device).info();
        let written = dump::to_json(device, &rendered.layout)
            .map_err(|e| {
                let message = format!("cannot encode the layout: {e}");
                Diagnostic::file_error(INTERNAL_ERROR, &path.display().to_string(), message)
            })
            .and_then(|json| write(path, json.as_bytes()));
        if let Err(error) = written {
            report.diagnostics.push(error);
            return;
        }
    }
    report.ok = true;
}

fn write(path: &Path, contents: &[u8]) -> Result<(), Diagnostic> {
    write_atomic(path, contents).map_err(|e| {
        let file = path.display().to_string();
        let message = format!("cannot write {file}: {e}");
        Diagnostic::file_error(CANNOT_WRITE, &file, message)
    })
}

/// With `--json`, one line on stdout; otherwise the diagnostics on stderr.
pub fn emit(args: &PreviewArgs, report: &Report) -> anyhow::Result<()> {
    if args.json {
        let json = report.to_json(Device::from(args.device).info())?;
        let mut out = std::io::stdout().lock();
        writeln!(out, "{json}")?;
        out.flush()?;
    } else {
        let mut err = std::io::stderr().lock();
        for diagnostic in &report.diagnostics {
            writeln!(err, "{diagnostic}")?;
        }
    }
    Ok(())
}
