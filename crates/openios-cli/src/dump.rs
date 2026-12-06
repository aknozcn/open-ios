//! `--dump-layout` JSON.

use openios_preview::{DeviceInfo, LayoutNode};
use serde::Serialize;
use serde_json::Number;

#[derive(Serialize)]
struct Dump {
    device: Device,
    root: Node,
}

/// The `device` object of both JSON outputs.
#[derive(Serialize)]
pub struct Device {
    name: &'static str,
    width_pt: u32,
    height_pt: u32,
    scale: u32,
}

impl From<DeviceInfo> for Device {
    fn from(info: DeviceInfo) -> Self {
        Self {
            name: info.name,
            width_pt: info.width_pt,
            height_pt: info.height_pt,
            scale: info.scale,
        }
    }
}

/// One node of the layout tree in JSON.
#[derive(Serialize)]
pub struct Node {
    kind: &'static str,
    frame: Frame,
    line: u32,
    children: Vec<Node>,
}

#[derive(Serialize)]
struct Frame {
    x: Number,
    y: Number,
    w: Number,
    h: Number,
}

/// A length rounded to a thousandth of a point; whole numbers have no fraction.
fn number(value: f32) -> Number {
    let rounded = (f64::from(value) * 1000.0).round() / 1000.0;
    if rounded.fract() == 0.0 {
        // Layout keeps every length finite and far inside the `i64` range.
        Number::from(rounded as i64)
    } else {
        Number::from_f64(rounded).unwrap_or_else(|| Number::from(0))
    }
}

pub fn node(layout: &LayoutNode) -> Node {
    let frame = layout.frame;
    Node {
        kind: layout.kind,
        frame: Frame {
            x: number(frame.x),
            y: number(frame.y),
            w: number(frame.w),
            h: number(frame.h),
        },
        line: layout.line,
        children: layout.children.iter().map(node).collect(),
    }
}

/// The layout file for `root` on `device`, newline terminated.
pub fn to_json(device: DeviceInfo, root: &LayoutNode) -> serde_json::Result<String> {
    let dump = Dump {
        device: device.into(),
        root: node(root),
    };
    Ok(serde_json::to_string_pretty(&dump)? + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(393.0).to_string(), "393");
        assert_eq!(number(-50.0).to_string(), "-50");
        assert_eq!(number(590.0 / 3.0).to_string(), "196.667");
    }

    /// The engine's own writer (used by the simulator host) must produce the
    /// same text as serde for every fixture.
    #[test]
    fn engine_dump_matches_serde_for_every_fixture() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let mut checked = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "swift") {
                continue;
            }
            let options = openios_preview::Options::default();
            let Ok(out) = openios_preview::render_file(&path, &options) else {
                continue;
            };
            let info = options.device.info();
            let serde = to_json(info, &out.layout).unwrap();
            assert_eq!(openios_engine::dump::layout_json(&info, &out.layout), serde);
            checked += 1;
        }
        assert!(checked > 10, "{checked}");
    }
}
