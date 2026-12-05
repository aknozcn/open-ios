use std::io::Write;
use std::process::ExitCode;

use openios_preview::fonts::bundled_fonts;
use serde::Serialize;

#[derive(Serialize)]
struct Report {
    ok: bool,
    version: &'static str,
    os: &'static str,
    arch: &'static str,
    fonts: Vec<FontStatus>,
}

#[derive(Serialize)]
struct FontStatus {
    name: &'static str,
    present: bool,
    bytes: usize,
}

fn collect() -> Report {
    let fonts: Vec<FontStatus> = bundled_fonts()
        .iter()
        .map(|font| FontStatus {
            name: font.name,
            present: font.has_valid_ttf_header(),
            bytes: font.byte_size(),
        })
        .collect();
    Report {
        ok: !fonts.is_empty() && fonts.iter().all(|f| f.present),
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        fonts,
    }
}

fn write_human(out: &mut impl Write, report: &Report) -> std::io::Result<()> {
    writeln!(out, "openios {}", report.version)?;
    writeln!(out, "os: {} ({})", report.os, report.arch)?;
    for font in &report.fonts {
        let state = if font.present { "ok" } else { "MISSING" };
        writeln!(out, "font {}: {state} ({} bytes)", font.name, font.bytes)?;
    }
    let status = if report.ok { "ok" } else { "problems found" };
    writeln!(out, "status: {status}")
}

pub fn run(json: bool) -> anyhow::Result<ExitCode> {
    let report = collect();
    let mut out = std::io::stdout().lock();
    if json {
        writeln!(out, "{}", serde_json::to_string(&report)?)?;
    } else {
        write_human(&mut out, &report)?;
    }
    Ok(if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
