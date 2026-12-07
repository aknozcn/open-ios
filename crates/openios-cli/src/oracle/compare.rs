//! Reads `NN-name.ios.json` (frames recorded on a device by the harness) and
//! compares them with the engine's layout of the same fixture.
//!
//! The recording is the expected value and the engine the actual one. A
//! fixture without a recording is skipped, never failed.

use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use openios_preview::{Device, DeviceInfo, LayoutNode};
use serde::Deserialize;

/// The `format` field of a recording this code reads.
pub const FORMAT: &str = "openios-oracle/1";

/// Largest accepted difference of any x, y, width or height, in points.
pub const TOLERANCE: f32 = 0.5;

#[derive(Debug, Deserialize)]
pub struct Recording {
    pub format: String,
    pub fixture: String,
    pub device: DeviceRecord,
    pub probes: Vec<ProbeRecord>,
}

#[derive(Debug, Deserialize)]
pub struct DeviceRecord {
    /// Model identifier such as `iPhone15,2`.
    pub model: String,
    /// `iOS 18.1`.
    pub system: String,
    pub screen: Screen,
    pub safe_area: Option<SafeArea>,
}

#[derive(Debug, Deserialize)]
pub struct Screen {
    pub width_pt: f32,
    pub height_pt: f32,
    pub scale: f32,
}

#[derive(Debug, Deserialize)]
pub struct SafeArea {
    pub top: f32,
    pub bottom: f32,
}

#[derive(Debug, Deserialize)]
pub struct ProbeRecord {
    pub seq: u32,
    pub line: u32,
    pub col: u32,
    pub kind: String,
    pub frame: FrameRecord,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct FrameRecord {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl fmt::Display for FrameRecord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let short = |v: f32| (f64::from(v) * 1000.0).round() / 1000.0;
        write!(
            f,
            "x={} y={} w={} h={}",
            short(self.x),
            short(self.y),
            short(self.w),
            short(self.h)
        )
    }
}

impl Recording {
    pub fn parse(text: &str) -> Result<Self, String> {
        let recording: Recording =
            serde_json::from_str(text).map_err(|e| format!("not a recording: {e}"))?;
        if recording.format != FORMAT {
            return Err(format!(
                "unknown format '{}' (this build reads '{FORMAT}')",
                recording.format
            ));
        }
        Ok(recording)
    }

    /// The engine device with the recorded screen size, if there is one.
    pub fn engine_device(&self) -> Option<Device> {
        [Device::Iphone16, Device::IphoneSe].into_iter().find(|d| {
            let info = d.info();
            (info.width_pt as f32 - self.device.screen.width_pt).abs() < 0.5
                && (info.height_pt as f32 - self.device.screen.height_pt).abs() < 0.5
        })
    }
}

/// One difference between the recording and the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct Mismatch {
    pub fixture: String,
    pub node: String,
    /// The recorded frame (or a description).
    pub expected: String,
    /// The engine's frame (or a description).
    pub actual: String,
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{}: {}: expected {} (device), actual {} (engine)",
            self.fixture, self.node, self.expected, self.actual
        )
    }
}

/// What comparing one fixture found.
#[derive(Debug, Default)]
pub struct Report {
    pub matched: usize,
    pub mismatches: Vec<Mismatch>,
    /// Engine nodes that have no probe, and other remarks.
    pub notes: Vec<String>,
}

/// An engine node, flattened in pre-order.
#[derive(Debug, Clone, Copy)]
pub struct Flat {
    pub kind: &'static str,
    pub line: u32,
    pub frame: FrameRecord,
}

pub fn flatten(root: &LayoutNode) -> Vec<Flat> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        out.push(Flat {
            kind: node.kind,
            line: node.line,
            frame: FrameRecord {
                x: node.frame.x,
                y: node.frame.y,
                w: node.frame.w,
                h: node.frame.h,
            },
        });
        stack.extend(node.children.iter().rev());
    }
    out
}

/// For each probe (in the order given), the engine node that answers it: the
/// next unused node of the same line and kind, in engine pre-order.
pub fn pair(probes: &[(u32, &str)], engine: &[Flat]) -> Vec<Option<usize>> {
    let mut queues: HashMap<(u32, &str), std::collections::VecDeque<usize>> = HashMap::new();
    for (index, node) in engine.iter().enumerate() {
        queues
            .entry((node.line, node.kind))
            .or_default()
            .push_back(index);
    }
    probes
        .iter()
        .map(|&(line, kind)| queues.get_mut(&(line, kind)).and_then(|q| q.pop_front()))
        .collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= TOLERANCE
}

/// Compares a recording with the engine's layout tree of its fixture.
pub fn compare(
    name: &str,
    recording: &Recording,
    device: &DeviceInfo,
    root: &LayoutNode,
) -> Report {
    let engine = flatten(root);
    let mut probes: Vec<&ProbeRecord> = recording.probes.iter().collect();
    probes.sort_by_key(|p| p.seq);
    let keys: Vec<(u32, &str)> = probes.iter().map(|p| (p.line, p.kind.as_str())).collect();
    let paired = pair(&keys, &engine);

    let mut report = Report::default();
    if !near(recording.device.screen.scale, device.scale as f32) {
        report.notes.push(format!(
            "scale differs: device {}x, engine {}x (frames are in points; pixel snapping differs)",
            recording.device.screen.scale, device.scale
        ));
    }
    if let Some(safe) = &recording.device.safe_area {
        if !near(safe.top, device.safe_top as f32) || !near(safe.bottom, device.safe_bottom as f32)
        {
            report.notes.push(format!(
                "safe area differs: device top {} bottom {}, engine top {} bottom {}",
                safe.top, safe.bottom, device.safe_top, device.safe_bottom
            ));
        }
    }
    let mut used = vec![false; engine.len()];
    for (probe, found) in probes.iter().zip(paired) {
        let node = format!(
            "{}@{}:{} (probe #{})",
            probe.kind, probe.line, probe.col, probe.seq
        );
        let Some(index) = found else {
            report.mismatches.push(Mismatch {
                fixture: name.to_string(),
                node,
                expected: probe.frame.to_string(),
                actual: "no engine node with this line and kind".to_string(),
            });
            continue;
        };
        used[index] = true;
        let (want, got) = (probe.frame, engine[index].frame);
        if near(want.x, got.x) && near(want.y, got.y) && near(want.w, got.w) && near(want.h, got.h)
        {
            report.matched += 1;
        } else {
            report.mismatches.push(Mismatch {
                fixture: name.to_string(),
                node,
                expected: want.to_string(),
                actual: got.to_string(),
            });
        }
    }
    for (index, node) in engine.iter().enumerate() {
        if !used[index] {
            report.notes.push(format!(
                "engine node {}@{} has no probe",
                node.kind, node.line
            ));
        }
    }
    if recording.probes.is_empty() {
        report
            .notes
            .push("the recording holds no probes".to_string());
    }
    report
}

/// How a directory run went.
#[derive(Debug, Default)]
pub struct Summary {
    pub compared: usize,
    pub skipped: usize,
    pub failed: usize,
}

/// The `.ios.json` path beside a fixture.
pub fn recording_path(fixture: &Path) -> PathBuf {
    fixture.with_extension("ios.json")
}

/// Compares every fixture of `dir` that has a recording; the others are
/// skipped with a message.
pub fn compare_dir(dir: &Path, out: &mut dyn Write) -> anyhow::Result<Summary> {
    let mut fixtures: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "swift"))
        .collect();
    fixtures.sort();
    let mut summary = Summary::default();
    for path in fixtures {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let recorded = recording_path(&path);
        let Ok(text) = std::fs::read_to_string(&recorded) else {
            writeln!(out, "skipped {name}: no {name}.ios.json (record it with the oracle harness on a device)")?;
            summary.skipped += 1;
            continue;
        };
        match compare_one(&name, &path, &text) {
            Err(message) => {
                writeln!(out, "FAILED {name}: {message}")?;
                summary.failed += 1;
            }
            Ok(Err(message)) => {
                writeln!(out, "skipped {name}: {message}")?;
                summary.skipped += 1;
            }
            Ok(Ok((recording, report))) => {
                summary.compared += 1;
                let (model, system) = (&recording.device.model, &recording.device.system);
                if report.mismatches.is_empty() && report.matched > 0 {
                    writeln!(
                        out,
                        "ok {name}: {} frames within {TOLERANCE} pt ({model}, {system})",
                        report.matched
                    )?;
                } else {
                    summary.failed += 1;
                    writeln!(
                        out,
                        "FAILED {name}: {} matched, {} differ ({model}, {system})",
                        report.matched,
                        report.mismatches.len()
                    )?;
                    if report.matched == 0 && report.mismatches.is_empty() {
                        writeln!(out, "  nothing was compared")?;
                    }
                }
                for mismatch in &report.mismatches {
                    writeln!(out, "  {mismatch}")?;
                }
                for note in &report.notes {
                    writeln!(out, "  note: {note}")?;
                }
            }
        }
    }
    Ok(summary)
}

/// `Err` is a failure, `Ok(Err)` a reason to skip.
#[allow(clippy::type_complexity)]
fn compare_one(
    name: &str,
    path: &Path,
    text: &str,
) -> Result<Result<(Recording, Report), String>, String> {
    let recording = Recording::parse(text)?;
    if recording.fixture != name {
        return Err(format!(
            "the recording is for '{}', not for this fixture",
            recording.fixture
        ));
    }
    let Some(device) = recording.engine_device() else {
        return Ok(Err(format!(
            "no engine device is {}x{} pt ({}); the engine knows iphone-16 and iphone-se",
            recording.device.screen.width_pt,
            recording.device.screen.height_pt,
            recording.device.model
        )));
    };
    let options = openios_preview::Options {
        device,
        ..Default::default()
    };
    let out = openios_preview::render_file(path, &options)
        .map_err(|e| format!("the engine cannot render the fixture: {e}"))?;
    let report = compare(name, &recording, &device.info(), &out.layout);
    Ok(Ok((recording, report)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "import SwiftUI\n\nstruct ContentView: View {\n    var body: some View {\n        VStack(spacing: 10) {\n            Color.red.frame(width: 100, height: 50)\n            Color.blue.frame(width: 100, height: 30)\n                .padding(5)\n        }\n    }\n}\n";

    /// A recording written by hand for `SOURCE` on an iPhone 16 sized screen.
    /// `adjust` is added to the height of the blue `Frame`.
    fn sample(adjust: f32) -> String {
        format!(
            r#"{{
  "format": "openios-oracle/1",
  "fixture": "sample",
  "device": {{
    "model": "iPhone17,3", "system": "iOS 18.1",
    "screen": {{"width_pt": 393, "height_pt": 852, "scale": 3}},
    "safe_area": {{"top": 59, "left": 0, "bottom": 34, "right": 0}}
  }},
  "probes": [
    {{"seq": 0, "line": 5, "col": 9, "kind": "VStack", "frame": {{"x": 141.5, "y": 388.5, "w": 110, "h": 100}}}},
    {{"seq": 1, "line": 8, "col": 18, "kind": "Padding", "frame": {{"x": 141.5, "y": 448.5, "w": 110, "h": 40}}}},
    {{"seq": 2, "line": 7, "col": 31, "kind": "Frame", "frame": {{"x": 146.5, "y": 453.5, "w": 100, "h": {}}}}},
    {{"seq": 3, "line": 7, "col": 13, "kind": "Color", "frame": {{"x": 146.5, "y": 453.5, "w": 100, "h": 30}}}},
    {{"seq": 4, "line": 6, "col": 31, "kind": "Frame", "frame": {{"x": 146.5, "y": 388.5, "w": 100, "h": 50}}}},
    {{"seq": 5, "line": 6, "col": 13, "kind": "Color", "frame": {{"x": 146.5, "y": 388.5, "w": 100, "h": 50}}}}
  ]
}}"#,
            30.0 + adjust
        )
    }

    fn engine() -> (DeviceInfo, LayoutNode) {
        let options = openios_preview::Options::default();
        let out = openios_preview::render_source(SOURCE, "sample.swift", &options).unwrap();
        (options.device.info(), out.layout)
    }

    #[test]
    fn parses_a_recording_and_picks_the_engine_device() {
        let recording = Recording::parse(&sample(0.0)).unwrap();
        assert_eq!(recording.device.model, "iPhone17,3");
        assert_eq!(recording.probes.len(), 6);
        assert_eq!(recording.engine_device(), Some(Device::Iphone16));
        assert!(Recording::parse("{").is_err());
        let other = sample(0.0).replace("openios-oracle/1", "openios-oracle/9");
        assert!(Recording::parse(&other)
            .unwrap_err()
            .contains("unknown format"));
    }

    #[test]
    fn frames_within_the_tolerance_match() {
        let (device, layout) = engine();
        let recording = Recording::parse(&sample(0.4)).unwrap();
        let report = compare("sample", &recording, &device, &layout);
        assert!(
            report.mismatches.is_empty(),
            "{:?}\n{:?}",
            report.mismatches,
            layout
        );
        assert_eq!(report.matched, 6);
    }

    #[test]
    fn a_difference_is_reported_with_both_frames() {
        let (device, layout) = engine();
        let recording = Recording::parse(&sample(2.0)).unwrap();
        let report = compare("sample", &recording, &device, &layout);
        assert_eq!(report.matched, 5);
        assert_eq!(
            report.mismatches,
            [Mismatch {
                fixture: "sample".into(),
                node: "Frame@7:31 (probe #2)".into(),
                expected: "x=146.5 y=453.5 w=100 h=32".into(),
                actual: "x=146.667 y=453.667 w=100 h=30".into(),
            }]
        );
        assert_eq!(
            report.mismatches[0].to_string(),
            "sample: Frame@7:31 (probe #2): expected x=146.5 y=453.5 w=100 h=32 (device), actual x=146.667 y=453.667 w=100 h=30 (engine)"
        );
    }

    #[test]
    fn a_probe_without_an_engine_node_is_a_mismatch() {
        let (device, layout) = engine();
        let text = sample(0.0).replace(
            "\"kind\": \"Color\", \"frame\": {\"x\": 146.5, \"y\": 388.5",
            "\"kind\": \"Text\", \"frame\": {\"x\": 146.5, \"y\": 388.5",
        );
        let recording = Recording::parse(&text).unwrap();
        let report = compare("sample", &recording, &device, &layout);
        assert_eq!(report.mismatches.len(), 1);
        assert_eq!(
            report.mismatches[0].actual,
            "no engine node with this line and kind"
        );
        assert!(report
            .notes
            .iter()
            .any(|n| n == "engine node Color@6 has no probe"));
    }

    #[test]
    fn a_device_the_engine_does_not_know_is_skipped() {
        let text = sample(0.0).replace("393", "390").replace("852", "844");
        let dir = std::env::temp_dir().join(format!("openios-oracle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sample.swift"), SOURCE).unwrap();
        std::fs::write(dir.join("sample.ios.json"), text).unwrap();
        std::fs::write(dir.join("other.swift"), SOURCE).unwrap();
        let mut out = Vec::new();
        let summary = compare_dir(&dir, &mut out).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let out = String::from_utf8(out).unwrap();
        assert_eq!(
            (summary.compared, summary.skipped, summary.failed),
            (0, 2, 0)
        );
        assert!(out.contains("skipped other: no other.ios.json"), "{out}");
        assert!(
            out.contains("skipped sample: no engine device is 390x844 pt"),
            "{out}"
        );
    }

    #[test]
    fn a_whole_directory_run_reports_ok_and_failed() {
        let dir = std::env::temp_dir().join(format!("openios-oracle-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sample.swift"), SOURCE).unwrap();
        std::fs::write(dir.join("sample.ios.json"), sample(0.0)).unwrap();
        let mut out = Vec::new();
        let ok = compare_dir(&dir, &mut out).unwrap();
        assert_eq!(
            (ok.compared, ok.failed),
            (1, 0),
            "{}",
            String::from_utf8_lossy(&out)
        );
        std::fs::write(dir.join("sample.ios.json"), sample(3.0)).unwrap();
        let mut out = Vec::new();
        let bad = compare_dir(&dir, &mut out).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let out = String::from_utf8(out).unwrap();
        assert_eq!((bad.compared, bad.failed), (1, 1));
        assert!(
            out.contains("FAILED sample: 5 matched, 1 differ (iPhone17,3, iOS 18.1)"),
            "{out}"
        );
        assert!(out.contains("sample: Frame@7:31 (probe #2)"), "{out}");
    }

    /// Fixtures whose recording the engine does not match yet, and why. The
    /// test fails if one of them starts to match (remove it then) or if any
    /// other fixture stops matching.
    const KNOWN_DIFFERENCES: &[(&str, &str)] = &[(
        "10-colors",
        // On iPhone16,1, iOS 27.2.1 a VStack of three 17 pt Texts and a
        // 24 pt Capsule is 96.535 pt high: the Texts touch (gap 0, which the
        // engine models) but the gap from the last Text to the Capsule is
        // 10.534 pt, not the flat 8 pt of the engine. Only this one font
        // size was recorded, so no formula for that gap is guessed. The
        // taller stack leaves the five Color rows 125.293 pt high on the
        // device instead of 125.667 to 126 pt in the engine.
        "text-to-view spacing below a 17 pt Text is 10.534 pt, not 8 pt",
    )];

    /// The recordings that exist beside the repository's fixtures. With no
    /// recording this only prints what was skipped.
    #[test]
    fn recorded_fixtures_match_the_engine() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let mut out = Vec::new();
        compare_dir(&dir, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let mut failed: Vec<&str> = out
            .lines()
            .filter_map(|line| line.strip_prefix("FAILED "))
            .filter_map(|line| line.split(':').next())
            .collect();
        failed.sort_unstable();
        let mut known: Vec<&str> = KNOWN_DIFFERENCES.iter().map(|(name, _)| *name).collect();
        known.sort_unstable();
        assert_eq!(failed, known, "{out}");
        println!("{out}");
    }
}
