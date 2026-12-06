//! The layout dump: JSON for `--dump-layout` and for the simulator host.
//!
//! The text is the same as `serde_json::to_string_pretty` would write for the
//! device and the layout tree (the CLI tests compare the two).

use std::fmt::Write;

use crate::device::DeviceInfo;
use crate::layout::LayoutNode;

/// A length rounded to a thousandth of a point; whole numbers have no fraction.
fn number(value: f32) -> String {
    let rounded = (f64::from(value) * 1000.0).round() / 1000.0;
    if rounded.fract() == 0.0 {
        // Layout keeps every length finite and far inside the `i64` range.
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

/// A JSON string literal.
fn string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn node(out: &mut String, layout: &LayoutNode, depth: usize) {
    let pad = "  ".repeat(depth);
    let frame = layout.frame;
    let _ = writeln!(out, "{{");
    let _ = writeln!(out, "{pad}  \"kind\": {},", string(layout.kind));
    let _ = writeln!(out, "{pad}  \"frame\": {{");
    let _ = writeln!(out, "{pad}    \"x\": {},", number(frame.x));
    let _ = writeln!(out, "{pad}    \"y\": {},", number(frame.y));
    let _ = writeln!(out, "{pad}    \"w\": {},", number(frame.w));
    let _ = writeln!(out, "{pad}    \"h\": {}", number(frame.h));
    let _ = writeln!(out, "{pad}  }},");
    let _ = writeln!(out, "{pad}  \"line\": {},", layout.line);
    if layout.children.is_empty() {
        let _ = writeln!(out, "{pad}  \"children\": []");
    } else {
        let _ = writeln!(out, "{pad}  \"children\": [");
        for (i, child) in layout.children.iter().enumerate() {
            out.push_str(&format!("{pad}    "));
            node(out, child, depth + 2);
            out.push_str(if i + 1 < layout.children.len() {
                ",\n"
            } else {
                "\n"
            });
        }
        let _ = writeln!(out, "{pad}  ]");
    }
    let _ = write!(out, "{pad}}}");
}

/// The layout file for `root` on `device`, newline terminated.
pub fn layout_json(device: &DeviceInfo, root: &LayoutNode) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{{");
    let _ = writeln!(out, "  \"device\": {{");
    let _ = writeln!(out, "    \"name\": {},", string(device.name));
    let _ = writeln!(out, "    \"width_pt\": {},", device.width_pt);
    let _ = writeln!(out, "    \"height_pt\": {},", device.height_pt);
    let _ = writeln!(out, "    \"scale\": {}", device.scale);
    let _ = writeln!(out, "  }},");
    out.push_str("  \"root\": ");
    node(&mut out, root, 1);
    out.push_str("\n}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(393.0), "393");
        assert_eq!(number(-50.0), "-50");
        assert_eq!(number(590.0 / 3.0), "196.667");
        assert_eq!(number(-0.0001), "0");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(string("a\"b\\c\n\u{1}"), "\"a\\\"b\\\\c\\n\\u0001\"");
    }
}
