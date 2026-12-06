//! Compact binary format for the checked-in icon data (`icons.bin`).
//!
//! Layout (all integers are LEB128 varints unless noted):
//!
//! ```text
//! magic        8 bytes  "OIICONS1"
//! scale        1 byte   coordinate units per 1.0 (always SCALE)
//! header       varint length + UTF-8 text (provenance, see gen_icons)
//! count        varint   number of icons
//! names        count x (1 byte length + ASCII name), sorted
//! weights      3 x (regular, fill, bold), each: count x (varint length + icon bytes)
//! ```
//!
//! An icon is a list of commands: `0` close, `1 dx dy` move, `2 dx dy`
//! line, `3 dx1 dy1 dx2 dy2 dx dy` cubic. Every `d*` is a zig-zag varint
//! number of `1/SCALE` units relative to the current point (the point
//! before the command; after a close, the start of the sub-path). Control
//! points are relative to the same point as the segment start, like SVG's
//! lowercase `c`. Coordinates are rounded to `1/SCALE` units once, in
//! absolute form, so rounding never accumulates along a path.

use super::svg::PathCmd;

/// Magic bytes at the start of the blob.
pub const MAGIC: &[u8; 8] = b"OIICONS1";
/// Coordinate units per 1.0 in the 256-box (1/8 unit is far below a pixel).
pub const SCALE: i32 = 8;

fn put_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_signed(out: &mut Vec<u8>, v: i32) {
    put_varint(out, ((v << 1) ^ (v >> 31)) as u32);
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let v = *self.b.get(self.i)?;
        self.i += 1;
        Some(v)
    }

    fn varint(&mut self) -> Option<u32> {
        let mut v = 0u32;
        for shift in (0..35).step_by(7) {
            let b = self.byte()?;
            v |= u32::from(b & 0x7f).checked_shl(shift)?;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    fn signed(&mut self) -> Option<i32> {
        let z = self.varint()?;
        Some(((z >> 1) as i32) ^ -((z & 1) as i32))
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.i.checked_add(n)?;
        let s = self.b.get(self.i..end)?;
        self.i = end;
        Some(s)
    }
}

fn quantize(v: f32) -> i32 {
    (v * SCALE as f32).round() as i32
}

/// Encodes one icon's commands.
pub fn encode_icon(cmds: &[PathCmd]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut cx, mut cy) = (0i32, 0i32);
    let (mut sx, mut sy) = (0i32, 0i32);
    for cmd in cmds {
        match *cmd {
            PathCmd::Close => {
                out.push(0);
                (cx, cy) = (sx, sy);
            }
            PathCmd::Move(x, y) | PathCmd::Line(x, y) => {
                let is_move = matches!(cmd, PathCmd::Move(..));
                out.push(if is_move { 1 } else { 2 });
                let (qx, qy) = (quantize(x), quantize(y));
                put_signed(&mut out, qx - cx);
                put_signed(&mut out, qy - cy);
                (cx, cy) = (qx, qy);
                if is_move {
                    (sx, sy) = (qx, qy);
                }
            }
            PathCmd::Cubic(a, b, c, d, e, f) => {
                out.push(3);
                for (x, y) in [(a, b), (c, d), (e, f)] {
                    put_signed(&mut out, quantize(x) - cx);
                    put_signed(&mut out, quantize(y) - cy);
                }
                (cx, cy) = (quantize(e), quantize(f));
            }
        }
    }
    out
}

/// Decodes one icon. `None` if the bytes are not a valid command list.
pub fn decode_icon(bytes: &[u8]) -> Option<Vec<PathCmd>> {
    let mut r = Reader { b: bytes, i: 0 };
    let mut out = Vec::new();
    let s = SCALE as f32;
    let (mut cx, mut cy) = (0i32, 0i32);
    let (mut sx, mut sy) = (0i32, 0i32);
    while r.i < bytes.len() {
        match r.byte()? {
            0 => {
                out.push(PathCmd::Close);
                (cx, cy) = (sx, sy);
            }
            op @ (1 | 2) => {
                cx = cx.checked_add(r.signed()?)?;
                cy = cy.checked_add(r.signed()?)?;
                let (x, y) = (cx as f32 / s, cy as f32 / s);
                if op == 1 {
                    out.push(PathCmd::Move(x, y));
                    (sx, sy) = (cx, cy);
                } else {
                    out.push(PathCmd::Line(x, y));
                }
            }
            3 => {
                let mut p = [0f32; 6];
                let (mut ex, mut ey) = (cx, cy);
                for k in 0..3 {
                    let x = cx.checked_add(r.signed()?)?;
                    let y = cy.checked_add(r.signed()?)?;
                    p[2 * k] = x as f32 / s;
                    p[2 * k + 1] = y as f32 / s;
                    (ex, ey) = (x, y);
                }
                out.push(PathCmd::Cubic(p[0], p[1], p[2], p[3], p[4], p[5]));
                (cx, cy) = (ex, ey);
            }
            _ => return None,
        }
    }
    Some(out)
}

/// A parsed blob: icon names (sorted) and, per weight, each icon's bytes
/// in the same order.
pub struct Library<'a> {
    /// Provenance text written by the converter.
    pub header: &'a str,
    /// Sorted Phosphor icon names.
    pub names: Vec<&'a str>,
    /// Regular, fill and bold icon bytes, parallel to `names`.
    pub weights: [Vec<&'a [u8]>; 3],
}

/// Builds a blob. `icons` must be sorted by name, with unique names.
pub fn encode_library(header: &str, icons: &[(&str, [Vec<u8>; 3])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.push(SCALE as u8);
    put_varint(&mut out, header.len() as u32);
    out.extend_from_slice(header.as_bytes());
    put_varint(&mut out, icons.len() as u32);
    for (name, _) in icons {
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
    }
    for w in 0..3 {
        for (_, data) in icons {
            put_varint(&mut out, data[w].len() as u32);
            out.extend_from_slice(&data[w]);
        }
    }
    out
}

/// Parses a blob. `None` if it is malformed or from another version.
pub fn parse_library(bytes: &[u8]) -> Option<Library<'_>> {
    let mut r = Reader { b: bytes, i: 0 };
    if r.take(MAGIC.len())? != MAGIC || r.byte()? != SCALE as u8 {
        return None;
    }
    let n = r.varint()? as usize;
    let header = std::str::from_utf8(r.take(n)?).ok()?;
    let count = r.varint()? as usize;
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        let n = r.byte()? as usize;
        names.push(std::str::from_utf8(r.take(n)?).ok()?);
    }
    if names.windows(2).any(|w| w[0] >= w[1]) {
        return None;
    }
    let mut weights: [Vec<&[u8]>; 3] = Default::default();
    for list in &mut weights {
        for _ in 0..count {
            let n = r.varint()? as usize;
            list.push(r.take(n)?);
        }
    }
    (r.i == bytes.len()).then_some(Library {
        header,
        names,
        weights,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_round_trip() {
        for v in [
            0,
            1,
            63,
            64,
            127,
            128,
            300,
            16_383,
            16_384,
            1_000_000,
            i32::MAX,
        ] {
            for v in [v, -v] {
                let mut out = Vec::new();
                put_signed(&mut out, v);
                let mut r = Reader { b: &out, i: 0 };
                assert_eq!(r.signed(), Some(v));
                assert_eq!(r.i, out.len());
            }
        }
        // Small numbers cost one byte.
        let mut out = Vec::new();
        put_signed(&mut out, -63);
        put_signed(&mut out, 63);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn icon_round_trips_at_eighth_unit_precision() {
        let cmds = vec![
            PathCmd::Move(10.0, 20.5),
            PathCmd::Line(30.25, 20.5),
            PathCmd::Cubic(40.0, 20.0, 50.0, 30.0, 50.125, 40.0),
            PathCmd::Close,
            PathCmd::Move(1.0, 1.0),
            PathCmd::Line(5.0, 1.0),
            PathCmd::Close,
            // After a close the current point is the sub-path start (1,1).
            PathCmd::Move(0.0, 0.0),
            PathCmd::Cubic(-1.0, -2.0, -3.0, -4.0, -5.5, -6.5),
        ];
        let bytes = encode_icon(&cmds);
        let back = decode_icon(&bytes).unwrap();
        assert_eq!(back, cmds);
    }

    #[test]
    fn rounding_does_not_accumulate() {
        // 200 steps of 0.3: relative rounding would drift by tens of units.
        let mut cmds = vec![PathCmd::Move(0.0, 0.0)];
        for i in 1..=200 {
            cmds.push(PathCmd::Line(i as f32 * 0.3, 0.0));
        }
        let back = decode_icon(&encode_icon(&cmds)).unwrap();
        let PathCmd::Line(x, _) = back[200] else {
            panic!("expected a line");
        };
        assert!((x - 60.0).abs() <= 0.5 / SCALE as f32 + 1e-4, "x={x}");
    }

    #[test]
    fn close_resets_the_current_point_for_the_next_delta() {
        // Encoder and decoder must agree even without an explicit Move.
        let cmds = vec![
            PathCmd::Move(8.0, 8.0),
            PathCmd::Line(16.0, 8.0),
            PathCmd::Close,
            PathCmd::Line(8.0, 16.0),
        ];
        assert_eq!(decode_icon(&encode_icon(&cmds)).unwrap(), cmds);
    }

    #[test]
    fn bad_icon_bytes_are_rejected() {
        assert!(decode_icon(&[9]).is_none());
        assert!(decode_icon(&[1, 2]).is_none(), "missing dy");
        assert!(decode_icon(&[3, 2, 2, 2]).is_none(), "short cubic");
        assert_eq!(decode_icon(&[]), Some(Vec::new()));
    }

    #[test]
    fn library_round_trips_and_rejects_garbage() {
        let a = encode_icon(&[PathCmd::Move(1.0, 1.0), PathCmd::Line(2.0, 2.0)]);
        let b = encode_icon(&[PathCmd::Move(3.0, 3.0), PathCmd::Close]);
        let icons = [
            ("alpha", [a.clone(), b.clone(), a.clone()]),
            ("beta", [b.clone(), a.clone(), b.clone()]),
        ];
        let bytes = encode_library("generated, do not edit", &icons);
        let lib = parse_library(&bytes).unwrap();
        assert_eq!(lib.header, "generated, do not edit");
        assert_eq!(lib.names, vec!["alpha", "beta"]);
        assert_eq!(lib.weights[1][0], &b[..]);
        assert_eq!(lib.weights[2][1], &b[..]);

        assert!(parse_library(&bytes[..bytes.len() - 1]).is_none());
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(parse_library(&extra).is_none());
        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(parse_library(&wrong_magic).is_none());
        assert!(parse_library(&[]).is_none());
        // Unsorted names are refused.
        let unsorted = encode_library("", &[("b", Default::default()), ("a", Default::default())]);
        assert!(parse_library(&unsorted).is_none());
    }
}
