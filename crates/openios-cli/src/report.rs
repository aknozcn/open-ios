//! The result of one render, and its `--json` form.

use std::time::Duration;

use openios_preview::{DeviceInfo, Diagnostic};
use serde::Serialize;

use crate::dump::Device;

/// What one render produced.
pub struct Report {
    /// Everything that was asked for has been written.
    pub ok: bool,
    /// The PNG written by this render.
    pub output: Option<String>,
    /// The rendered view; `None` when nothing was rendered.
    pub view: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub duration: Duration,
}

/// Field order and names are the output contract.
#[derive(Serialize)]
struct Json<'a> {
    ok: bool,
    output: Option<&'a str>,
    device: Device,
    view: Option<&'a str>,
    diagnostics: Vec<Entry<'a>>,
    duration_ms: u64,
}

/// The form of one diagnostic in every JSON output.
#[derive(Serialize)]
pub struct Entry<'a> {
    severity: String,
    code: &'a str,
    message: &'a str,
    file: &'a str,
    line: u32,
    col: u32,
}

impl<'a> From<&'a Diagnostic> for Entry<'a> {
    fn from(d: &'a Diagnostic) -> Self {
        Self {
            severity: d.severity.to_string(),
            code: d.code,
            message: &d.message,
            file: &d.file,
            line: d.line,
            col: d.col,
        }
    }
}

impl Report {
    /// A run that failed before anything was rendered.
    pub fn failed(diagnostic: Diagnostic) -> Self {
        Self {
            ok: false,
            output: None,
            view: None,
            diagnostics: vec![diagnostic],
            duration: Duration::ZERO,
        }
    }

    /// One line of JSON, without a trailing newline.
    pub fn to_json(&self, device: DeviceInfo) -> serde_json::Result<String> {
        serde_json::to_string(&Json {
            ok: self.ok,
            output: self.output.as_deref(),
            device: device.into(),
            view: self.view.as_deref(),
            diagnostics: self.diagnostics.iter().map(Entry::from).collect(),
            duration_ms: u64::try_from(self.duration.as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openios_preview::CANNOT_WRITE;

    #[test]
    fn json_is_one_line_with_nulls_for_missing_values() {
        let report = Report {
            ok: false,
            output: None,
            view: None,
            diagnostics: vec![Diagnostic::file_error(CANNOT_WRITE, "o.png", "no")],
            duration: Duration::from_millis(7),
        };
        assert_eq!(
            report
                .to_json(openios_preview::Device::IphoneSe.info())
                .unwrap(),
            concat!(
                r#"{"ok":false,"output":null,"#,
                r#""device":{"name":"iphone-se","width_pt":375,"height_pt":667,"scale":2},"#,
                r#""view":null,"diagnostics":[{"severity":"error","code":"OI9002","#,
                r#""message":"no","file":"o.png","line":1,"col":1}],"duration_ms":7}"#,
            )
        );
    }
}
