//! Stand-in icons for SF Symbols.
//!
//! The engine cannot ship Apple's symbols, so `Image(systemName:)` is
//! drawn with look-alikes from the open-source Phosphor icon set (MIT,
//! see `THIRD_PARTY_NOTICES`). **The glyph shapes differ from the real SF
//! Symbols; this is a preview approximation, never a pixel match.**
//!
//! How it fits together:
//! - `icons.bin` is generated offline by `examples/gen_icons.rs` from the
//!   upstream SVG files: one normalized path per icon and weight, in the
//!   upstream `0 0 256 256` box, using only move/line/cubic/close commands
//!   (arcs are already converted). It is checked in, so no SVG crate and no
//!   download is needed to build. Its header names the upstream commit.
//! - [`MAPPING`] (hand written) says which Phosphor icon stands in for
//!   which SF Symbol name.
//! - [`lookup`] resolves a symbol name such as `"heart.fill"` and
//!   [`IconPath::to_path`] scales it to a [`tiny_skia::Path`] ready to
//!   fill with [`tiny_skia::FillRule::Winding`] (the upstream fill rule).
//!
//! Names that are not mapped return `None`; the caller decides how to show
//! that (a labelled placeholder plus a diagnostic).

pub mod blob;
mod map;
pub mod svg;

use std::collections::HashMap;
use std::sync::OnceLock;

pub use map::MAPPING;
pub use svg::PathCmd;

/// The checked-in icon data, see [`blob`] for the format.
static BLOB: &[u8] = include_bytes!("icons.bin");

fn library() -> &'static blob::Library<'static> {
    static LIBRARY: OnceLock<blob::Library<'static>> = OnceLock::new();
    LIBRARY.get_or_init(|| blob::parse_library(BLOB).expect("icons.bin is corrupt"))
}

/// Provenance text of the checked-in data: upstream repository and commit,
/// generator and licence.
pub fn data_header() -> &'static str {
    library().header
}

/// Side of the square box all icon coordinates live in.
pub const VIEW_BOX: f32 = 256.0;

/// Which Phosphor weight to draw. SF Symbols weights are approximated: a
/// regular or lighter symbol uses [`Weight::Regular`], semibold and heavier
/// use [`Weight::Bold`]; a `.fill` symbol name always selects
/// [`Weight::Fill`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    /// Outline, regular stroke.
    Regular,
    /// Solid shape.
    Fill,
    /// Outline, heavy stroke.
    Bold,
}

/// A decoded icon: normalized commands in the `0..256` box.
#[derive(Clone, Debug, PartialEq)]
pub struct IconPath {
    commands: Vec<PathCmd>,
}

impl IconPath {
    /// Builds an icon from already normalized commands.
    pub fn new(commands: Vec<PathCmd>) -> Self {
        Self { commands }
    }

    /// The commands, in the `0..256` box.
    pub fn commands(&self) -> &[PathCmd] {
        &self.commands
    }

    /// `(min_x, min_y, max_x, max_y)` over all points, control points
    /// included, or `None` for an empty icon.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut b: Option<(f32, f32, f32, f32)> = None;
        let mut add = |x: f32, y: f32| {
            b = Some(match b {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        };
        for cmd in &self.commands {
            match *cmd {
                PathCmd::Move(x, y) | PathCmd::Line(x, y) => add(x, y),
                PathCmd::Cubic(a, b2, c, d, e, f) => {
                    add(a, b2);
                    add(c, d);
                    add(e, f);
                }
                PathCmd::Close => {}
            }
        }
        b
    }

    /// The icon as a path in a `size` x `size` box at the origin.
    /// Fill it with [`tiny_skia::FillRule::Winding`].
    pub fn to_path(&self, size: f32) -> Option<tiny_skia::Path> {
        self.to_path_at(0.0, 0.0, size)
    }

    /// The icon as a path in a `size` x `size` box whose top-left corner
    /// is `(x, y)`. `None` if the icon is empty or `size` is not a
    /// positive finite number.
    pub fn to_path_at(&self, x: f32, y: f32, size: f32) -> Option<tiny_skia::Path> {
        if !(size.is_finite() && size > 0.0) {
            return None;
        }
        let s = size / VIEW_BOX;
        let px = |v: f32| x + v * s;
        let py = |v: f32| y + v * s;
        let mut pb = tiny_skia::PathBuilder::new();
        for cmd in &self.commands {
            match *cmd {
                PathCmd::Move(a, b) => pb.move_to(px(a), py(b)),
                PathCmd::Line(a, b) => pb.line_to(px(a), py(b)),
                PathCmd::Cubic(a, b, c, d, e, f) => {
                    pb.cubic_to(px(a), py(b), px(c), py(d), px(e), py(f));
                }
                PathCmd::Close => pb.close(),
            }
        }
        pb.finish()
    }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static TABLE: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| MAPPING.iter().copied().collect())
}

/// Resolves an SF Symbol name to the Phosphor icon name and the weight
/// that will be used. A trailing `.fill` selects [`Weight::Fill`] and is
/// removed before the table lookup; the rest of the name must be listed in
/// [`MAPPING`] exactly (`"info.circle.fill"` works because `"info.circle"`
/// is listed). Returns `None` for any name without an equivalent.
pub fn resolve(sf_name: &str, weight: Weight) -> Option<(&'static str, Weight)> {
    let (base, weight) = match sf_name.strip_suffix(".fill") {
        Some(base) => (base, Weight::Fill),
        None => (sf_name, weight),
    };
    table().get(base).map(|name| (*name, weight))
}

/// Finds the stand-in icon for an SF Symbol name; see [`resolve`].
pub fn lookup(sf_name: &str, weight: Weight) -> Option<IconPath> {
    let (name, weight) = resolve(sf_name, weight)?;
    phosphor(name, weight)
}

/// An icon by its Phosphor name (`"heart"`, `"arrow-left"`), without going
/// through the SF Symbol mapping. Only icons used by [`MAPPING`] are
/// included in the checked-in data.
pub fn phosphor(name: &str, weight: Weight) -> Option<IconPath> {
    let lib = library();
    let i = lib.names.binary_search(&name).ok()?;
    let w = match weight {
        Weight::Regular => 0,
        Weight::Fill => 1,
        Weight::Bold => 2,
    };
    let commands = blob::decode_icon(lib.weights[w][i])?;
    if commands.is_empty() {
        return None;
    }
    Some(IconPath { commands })
}

/// Every SF Symbol name that has a stand-in (without the `.fill` form).
pub fn mapped_names() -> impl Iterator<Item = &'static str> {
    MAPPING.iter().map(|(sf, _)| *sf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const WEIGHTS: [Weight; 3] = [Weight::Regular, Weight::Fill, Weight::Bold];

    /// `(name, bytes)` of every stored icon of one weight.
    fn data_of(weight: Weight) -> Vec<(&'static str, &'static [u8])> {
        let lib = library();
        let w = match weight {
            Weight::Regular => 0,
            Weight::Fill => 1,
            Weight::Bold => 2,
        };
        lib.names
            .iter()
            .copied()
            .zip(lib.weights[w].iter().copied())
            .collect()
    }

    #[test]
    fn header_records_the_source_and_the_tool() {
        let h = data_header();
        assert!(h.contains("generated, do not edit"), "{h}");
        assert!(h.contains("examples/gen_icons.rs"), "{h}");
        assert!(h.contains("https://github.com/phosphor-icons/core"), "{h}");
        let commit = h
            .split("commit ")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        assert!(
            commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()),
            "{h}"
        );
        assert!(h.contains("MIT"), "{h}");
    }

    #[test]
    fn data_is_sorted_and_not_empty() {
        let names = &library().names;
        assert!(names.len() > 100, "only {} icons", names.len());
        assert!(names.windows(2).all(|p| p[0] < p[1]));
        for w in WEIGHTS {
            assert_eq!(data_of(w).len(), names.len());
        }
    }

    #[test]
    fn every_icon_decodes_non_empty_and_inside_the_box() {
        // Control points of a curve may poke a little past the drawn shape.
        let tolerance = 8.0;
        for w in WEIGHTS {
            for (name, bytes) in data_of(w) {
                let cmds = blob::decode_icon(bytes)
                    .unwrap_or_else(|| panic!("{w:?} {name}: bad icon bytes"));
                assert!(
                    cmds.iter()
                        .any(|c| !matches!(c, PathCmd::Move(..) | PathCmd::Close)),
                    "{w:?} {name} has no drawing commands"
                );
                assert!(matches!(cmds[0], PathCmd::Move(..)), "{w:?} {name}");
                let icon = IconPath::new(cmds);
                let (x0, y0, x1, y1) = icon.bounds().unwrap();
                assert!(
                    x0 >= -tolerance
                        && y0 >= -tolerance
                        && x1 <= VIEW_BOX + tolerance
                        && y1 <= VIEW_BOX + tolerance,
                    "{w:?} {name} bounds {x0},{y0},{x1},{y1}"
                );
                assert!((x1 - x0).max(y1 - y0) > 32.0, "{w:?} {name} is tiny");
                assert!(icon.to_path(24.0).is_some(), "{w:?} {name}");
            }
        }
    }

    #[test]
    fn every_mapped_phosphor_name_exists_in_all_weights() {
        for (sf, ph) in MAPPING {
            for w in WEIGHTS {
                assert!(phosphor(ph, w).is_some(), "{sf} -> {ph} missing for {w:?}");
            }
        }
    }

    #[test]
    fn mapping_has_no_duplicate_or_malformed_names() {
        let mut seen = HashSet::new();
        for (sf, ph) in MAPPING {
            assert!(seen.insert(*sf), "duplicate SF name {sf}");
            assert!(!sf.is_empty() && !ph.is_empty());
            assert!(
                !sf.ends_with(".fill"),
                "{sf}: `.fill` is implied, do not list it"
            );
            assert!(
                sf.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'),
                "{sf}"
            );
            assert!(
                ph.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{ph}"
            );
        }
        assert!(MAPPING.len() >= 150, "only {} mappings", MAPPING.len());
    }

    #[test]
    fn data_only_holds_mapped_icons() {
        let used: HashSet<&str> = MAPPING.iter().map(|(_, ph)| *ph).collect();
        let have: HashSet<&str> = library().names.iter().copied().collect();
        assert_eq!(
            have, used,
            "data and mapping are out of step, rerun gen_icons"
        );
    }

    #[test]
    fn fill_suffix_picks_the_fill_weight() {
        assert_eq!(
            resolve("heart", Weight::Regular),
            Some(("heart", Weight::Regular))
        );
        assert_eq!(
            resolve("heart.fill", Weight::Regular),
            Some(("heart", Weight::Fill))
        );
        assert_eq!(
            resolve("heart", Weight::Bold),
            Some(("heart", Weight::Bold))
        );
        // `.fill` wins over a requested weight.
        assert_eq!(
            resolve("heart.fill", Weight::Bold),
            Some(("heart", Weight::Fill))
        );
        assert_eq!(
            resolve("info.circle.fill", Weight::Regular),
            Some(("info", Weight::Fill))
        );
        assert_eq!(
            resolve("xmark.circle.fill", Weight::Regular),
            Some(("x-circle", Weight::Fill))
        );
        assert_eq!(
            resolve("person.crop.circle.badge.plus", Weight::Regular),
            Some(("user-circle-plus", Weight::Regular))
        );
        assert_eq!(
            resolve("square.and.arrow.up", Weight::Regular),
            Some(("export", Weight::Regular))
        );
    }

    #[test]
    fn unmapped_names_return_none() {
        for name in [
            "",
            ".fill",
            "not.a.symbol",
            "house.fills",
            "House",
            "heart.circle.fill.fill",
            "figure.skiing.downhill",
            "heart.",
        ] {
            assert!(lookup(name, Weight::Regular).is_none(), "{name:?}");
            assert!(resolve(name, Weight::Regular).is_none(), "{name:?}");
        }
    }

    #[test]
    fn lookup_returns_different_shapes_per_weight() {
        let regular = lookup("heart", Weight::Regular).unwrap();
        let fill = lookup("heart.fill", Weight::Regular).unwrap();
        let bold = lookup("heart", Weight::Bold).unwrap();
        assert_ne!(regular, fill);
        assert_ne!(regular, bold);
        assert_ne!(fill, bold);
    }

    #[test]
    fn to_path_scales_and_offsets() {
        let icon = lookup("plus", Weight::Regular).unwrap();
        let (x0, y0, x1, y1) = icon.bounds().unwrap();
        let p = icon.to_path_at(10.0, 20.0, 128.0).unwrap();
        let b = p.bounds();
        let eps = 0.1;
        assert!((b.left() - (10.0 + x0 * 0.5)).abs() < eps, "{b:?}");
        assert!((b.top() - (20.0 + y0 * 0.5)).abs() < eps, "{b:?}");
        assert!((b.right() - (10.0 + x1 * 0.5)).abs() < eps, "{b:?}");
        assert!((b.bottom() - (20.0 + y1 * 0.5)).abs() < eps, "{b:?}");
        assert!(icon.to_path(0.0).is_none());
        assert!(icon.to_path(-3.0).is_none());
        assert!(icon.to_path(f32::NAN).is_none());
        assert!(IconPath::new(Vec::new()).to_path(24.0).is_none());
    }

    /// Fills an icon in black on a transparent `size` square.
    fn rasterize(sf_name: &str, weight: Weight, size: u32) -> tiny_skia::Pixmap {
        let icon = lookup(sf_name, weight).unwrap_or_else(|| panic!("{sf_name} not mapped"));
        let path = icon.to_path(size as f32).unwrap();
        let mut pixmap = tiny_skia::Pixmap::new(size, size).unwrap();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(0, 0, 0, 255);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
        pixmap
    }

    fn alpha(p: &tiny_skia::Pixmap, x: u32, y: u32) -> u8 {
        p.pixel(x, y).unwrap().alpha()
    }

    /// Summed coverage in 0..=255 units over a rectangle.
    fn ink(p: &tiny_skia::Pixmap, x0: u32, y0: u32, x1: u32, y1: u32) -> u64 {
        let mut sum = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                sum += u64::from(alpha(p, x, y));
            }
        }
        sum
    }

    fn total(p: &tiny_skia::Pixmap) -> u64 {
        ink(p, 0, 0, p.width(), p.height())
    }

    #[test]
    fn house_has_ink_where_a_house_is() {
        let p = rasterize("house", Weight::Regular, 96);
        // Roof apex near the top centre, walls on the lower sides.
        assert!(ink(&p, 40, 8, 56, 24) > 0, "roof apex");
        assert!(ink(&p, 12, 50, 20, 82) > 0, "left wall");
        assert!(ink(&p, 76, 50, 84, 82) > 0, "right wall");
        assert!(ink(&p, 12, 78, 84, 86) > 0, "floor");
        // Outline: the room inside is empty, as are the top corners.
        assert_eq!(ink(&p, 42, 62, 54, 76), 0, "inside of the door");
        assert_eq!(ink(&p, 0, 0, 14, 14), 0, "top-left corner");
        assert_eq!(ink(&p, 82, 0, 96, 14), 0, "top-right corner");
    }

    #[test]
    fn heart_fill_has_more_ink_than_regular_and_bold_in_between() {
        let regular = total(&rasterize("heart", Weight::Regular, 96));
        let bold = total(&rasterize("heart", Weight::Bold, 96));
        let fill = total(&rasterize("heart.fill", Weight::Regular, 96));
        assert!(regular > 0);
        assert!(bold > regular, "bold {bold} <= regular {regular}");
        assert!(fill > bold, "fill {fill} <= bold {bold}");
        // The filled heart is solid in the middle, the outline one is not.
        let filled = rasterize("heart.fill", Weight::Regular, 96);
        let outline = rasterize("heart", Weight::Regular, 96);
        assert_eq!(alpha(&filled, 48, 40), 255);
        assert_eq!(alpha(&outline, 48, 40), 0);
        // Nothing outside the shape's corners.
        assert_eq!(ink(&filled, 0, 0, 8, 8), 0);
    }

    #[test]
    fn gear_is_a_ring_with_a_hole_and_fill_has_more_ink() {
        let regular = rasterize("gearshape", Weight::Regular, 96);
        let fill = rasterize("gearshape.fill", Weight::Regular, 96);
        // Hole in the middle for both, ink on the ring around it.
        assert_eq!(alpha(&regular, 48, 48), 0, "regular centre");
        assert_eq!(alpha(&fill, 48, 48), 0, "fill centre");
        assert!(ink(&regular, 8, 40, 28, 56) > 0, "regular left ring");
        assert!(ink(&fill, 20, 40, 36, 56) > 0, "fill left ring");
        assert!(total(&fill) > total(&regular));
    }

    /// Writes a contact sheet when `OPENIOS_ICON_SHEET` names a file; a
    /// normal run only checks that the sheet can be drawn.
    #[test]
    fn contact_sheet() {
        let names: Vec<&str> = mapped_names().collect();
        let cell = 72u32;
        let cols = 10u32;
        let rows = (names.len() as u32).div_ceil(cols);
        let mut sheet = tiny_skia::Pixmap::new(cols * cell, rows * cell).unwrap();
        sheet.fill(tiny_skia::Color::WHITE);
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(20, 20, 20, 255);
        paint.anti_alias = true;
        for (i, name) in names.iter().enumerate() {
            let (cx, cy) = ((i as u32 % cols) * cell, (i as u32 / cols) * cell);
            // Alternate regular, `.fill` and bold so one sheet shows all.
            let (sf, weight) = match i % 3 {
                0 => (name.to_string(), Weight::Regular),
                1 => (format!("{name}.fill"), Weight::Regular),
                _ => (name.to_string(), Weight::Bold),
            };
            let path = lookup(&sf, weight)
                .unwrap()
                .to_path_at(cx as f32 + 8.0, cy as f32 + 8.0, 56.0)
                .unwrap();
            sheet.fill_path(
                &path,
                &paint,
                tiny_skia::FillRule::Winding,
                tiny_skia::Transform::identity(),
                None,
            );
        }
        assert!(total(&sheet) > 0);
        if let Ok(out) = std::env::var("OPENIOS_ICON_SHEET") {
            sheet.save_png(&out).unwrap();
            let listing: Vec<String> = names
                .chunks(cols as usize)
                .enumerate()
                .map(|(r, row)| format!("row {r}: {}", row.join(", ")))
                .collect();
            std::fs::write(format!("{out}.txt"), listing.join("\n")).unwrap();
        }
    }
}
