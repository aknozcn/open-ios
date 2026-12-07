//! OpenIOS preview engine.
//!
//! Output is an approximation of SwiftUI layout and rendering, not real iOS.

mod eval;
#[cfg(test)]
mod layout_chrome_tests;
#[cfg(test)]
mod layout_geometry_tests;
#[cfg(test)]
mod layout_guides_tests;
#[cfg(test)]
mod layout_rules_tests;
#[cfg(test)]
mod layout_tests;
mod parse;
#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod wire_tests;

use std::path::{Path, PathBuf};

use openios_engine::diag::{self, Diagnostics};
use openios_engine::geometry;
use openios_engine::layout;
use openios_engine::render;
use openios_engine::style;
use openios_engine::text::TextSystem;
use openios_engine::EngineError;

pub use openios_engine::diag::{
    Diagnostic, Severity, CANNOT_WATCH, CANNOT_WRITE, INTERNAL_ERROR, INVALID_REQUEST,
    PATH_CONFLICT,
};
pub use openios_engine::fonts;
pub use openios_engine::{Device, DeviceInfo, LayoutNode, Rect};
pub use parse::debug_ast;

/// What to render.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Device to emulate.
    pub device: Device,
    /// View struct to render; `None` picks the first `struct X: View`.
    pub view: Option<String>,
    /// Pixels per point to render at, as if the device were @Nx; clamped to
    /// 1..=3. Layout snaps to it. `None` uses the device's native scale.
    pub scale: Option<u32>,
}

/// A successful render. Warnings may be present in `diagnostics`.
#[derive(Debug)]
pub struct RenderOutput {
    /// Encoded PNG, the device size in points times the render scale.
    pub png: Vec<u8>,
    /// Everything that was unsupported or approximated.
    pub diagnostics: Vec<Diagnostic>,
    /// Layout tree with frames in points, absolute screen coordinates.
    pub layout: LayoutNode,
    /// Name of the rendered view struct.
    pub view: String,
}

/// Why nothing was rendered.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The source file could not be read.
    #[error("cannot read {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The source cannot be rendered; at least one diagnostic is an error.
    #[error("the source could not be rendered")]
    Source { diagnostics: Vec<Diagnostic> },
    /// The Swift parser could not be run.
    #[error("internal parser error: {0}")]
    Parser(String),
    /// Rasterizing or PNG encoding failed.
    #[error("internal render error: {0}")]
    Render(String),
}

impl From<EngineError> for Error {
    fn from(error: EngineError) -> Self {
        Error::Render(match error {
            EngineError::Render(message) => message,
            other => other.to_string(),
        })
    }
}

impl Error {
    /// The failure as diagnostics; `file` is the source that was being
    /// rendered. Never empty.
    pub fn into_diagnostics(self, file: &str) -> Vec<Diagnostic> {
        let code = match self {
            Error::Source { diagnostics } => return diagnostics,
            Error::Read { .. } => diag::CANNOT_READ,
            Error::Parser(_) | Error::Render(_) => INTERNAL_ERROR,
        };
        vec![Diagnostic::file_error(code, file, self.to_string())]
    }
}

/// Renders a view from a SwiftUI source file to PNG.
pub fn render_file(path: &Path, options: &Options) -> Result<RenderOutput, Error> {
    let source = read_source(path)?;
    render_source(&source, &path.display().to_string(), options)
}

fn read_source(path: &Path) -> Result<String, Error> {
    std::fs::read_to_string(path).map_err(|source| Error::Read {
        path: path.to_path_buf(),
        source,
    })
}

/// Renders a view from SwiftUI source text to PNG. `file` names the source in
/// diagnostics.
pub fn render_source(source: &str, file: &str, options: &Options) -> Result<RenderOutput, Error> {
    // Windows editors often write a byte order mark.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let tree = parse::parse(source)?;
    let mut device = options.device.info();
    if let Some(scale) = options.scale {
        device.scale = scale.clamp(1, 3);
    }
    let mut text = TextSystem::new()?;
    // A GeometryReader's closure depends on its own size, which only layout
    // knows: evaluate, lay out, and evaluate again for the proxies layout
    // reported, until they settle (the engine caps the rounds and says so).
    // Each round has its own diagnostics; the last round's are the result.
    let mut proxies = eval::Proxies::new();
    let mut tracker: geometry::Tracker<(u32, u32)> = geometry::Tracker::default();
    let (view, layout, diags) = loop {
        let mut diags = Diagnostics::new(file);
        let Some(view) =
            eval::eval_file_with(&tree, source, options.view.as_deref(), &mut diags, &proxies)
        else {
            return Err(Error::Source {
                diagnostics: diags.into_vec(),
            });
        };
        let scene = view.root.to_scene().map_err(EngineError::from)?;
        let layout = layout::layout_root(&scene, &device, &mut text, &mut diags)?;
        let at = |report: &geometry::Report| {
            scene
                .node(report.id)
                .map_or((0, 0), |node| (node.span.line, node.span.col))
        };
        let changed = tracker.changed_by(&layout, &device, &mut diags, at);
        if changed.is_empty() {
            break (view, layout, diags);
        }
        for report in &changed {
            proxies.insert(at(report), report.proxy);
        }
    };
    let png = render::render_png(&layout, &device, &mut text)?;
    Ok(RenderOutput {
        png,
        diagnostics: diags.into_vec(),
        layout,
        view: view.name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELLO: &str = "struct ContentView: View { var body: some View { Text(\"Merhaba\") } }\n";

    #[test]
    fn renders_hello_at_device_pixel_size() {
        let out = render_source(HELLO, "a.swift", &Options::default()).unwrap();
        assert_eq!(out.view, "ContentView");
        assert!(out.diagnostics.is_empty());
        let pixmap = tiny_skia::Pixmap::decode_png(&out.png).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (1179, 2556));
    }

    #[test]
    fn scale_overrides_the_device_scale() {
        let size = |device, scale| {
            let options = Options {
                device,
                scale,
                ..Options::default()
            };
            let out = render_source(HELLO, "a.swift", &options).unwrap();
            let pixmap = tiny_skia::Pixmap::decode_png(&out.png).unwrap();
            (pixmap.width(), pixmap.height())
        };
        assert_eq!(size(Device::Iphone16, Some(1)), (393, 852));
        assert_eq!(size(Device::Iphone16, Some(2)), (786, 1704));
        assert_eq!(size(Device::Iphone16, Some(3)), (1179, 2556));
        assert_eq!(size(Device::IphoneSe, None), (750, 1334));
        assert_eq!(size(Device::IphoneSe, Some(3)), (1125, 2001));
        assert_eq!(size(Device::Iphone16, Some(0)), (393, 852));
        assert_eq!(size(Device::Iphone16, Some(u32::MAX)), (1179, 2556));
    }

    #[test]
    fn source_errors_carry_diagnostics() {
        let result = render_source("let x = 1", "a.swift", &Options::default());
        let Err(Error::Source { diagnostics }) = result else {
            panic!("expected a source error");
        };
        assert_eq!(diagnostics[0].code, "OI1002");
    }

    #[test]
    fn missing_file_is_a_read_error() {
        let result = render_file(Path::new("does-not-exist.swift"), &Options::default());
        assert!(matches!(result, Err(Error::Read { .. })));
    }

    #[test]
    fn every_error_becomes_diagnostics() {
        let read = render_file(Path::new("does-not-exist.swift"), &Options::default());
        let diagnostics = read.unwrap_err().into_diagnostics("does-not-exist.swift");
        assert_eq!(diagnostics[0].code, "OI1005");
        assert!(diagnostics[0].message.starts_with("cannot read"));
        assert_eq!((diagnostics[0].line, diagnostics[0].col), (1, 1));
        let internal = Error::Render("boom".into()).into_diagnostics("a.swift");
        assert_eq!(internal[0].code, "OI9001");
    }

    #[test]
    fn byte_order_mark_is_ignored() {
        let path = std::env::temp_dir().join(format!("openios-bom-{}.swift", std::process::id()));
        std::fs::write(&path, format!("\u{feff}{HELLO}")).unwrap();
        let result = render_file(&path, &Options::default());
        std::fs::remove_file(&path).unwrap();
        assert!(result.unwrap().diagnostics.is_empty());
        let inline = render_source(&format!("\u{feff}{HELLO}"), "a.swift", &Options::default());
        assert!(inline.unwrap().diagnostics.is_empty());
    }
}
