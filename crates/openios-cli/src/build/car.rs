//! A writer for `Assets.car` files that hold colors only (phase P-b1).
//!
//! BELIEVED, NOT VERIFIED. The layout follows the design memo
//! `asset-catalogs.md`, which itself is written from public descriptions of
//! the format (Timac, dbg.re, Apple Wiki, ipsw, xcbuild) and not re-checked
//! against a file. Nothing here has been loaded by CoreUI on a device yet.
//! The uncertain points are marked `UNCERTAIN` below; the device tests T3 and
//! T4 of the memo decide them.
//!
//! The file is a BOM container (big-endian) whose blocks hold little-endian
//! payloads. Four-character tags are little-endian `u32`s, so they read
//! reversed on disk.

use std::collections::BTreeMap;

/// An sRGB or Display P3 color, components 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Srgb,
    DisplayP3,
}

/// The appearance a color rendition is for (`APPEARANCEKEYS` ids).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Appearance {
    Any,
    Dark,
    Light,
}

impl Appearance {
    fn id(self) -> u16 {
        match self {
            Self::Any => 0,
            Self::Dark => 1,
            Self::Light => 4,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Any => "UIAppearanceAny",
            Self::Dark => "UIAppearanceDark",
            Self::Light => "UIAppearanceLight",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub appearance: Appearance,
    pub space: Space,
    pub color: Rgba,
}

/// Sizes the memo fixes (and the tests check).
pub const CARHEADER_SIZE: usize = 436;
pub const METADATA_SIZE: usize = 1028;
pub const TREE_HEADER_SIZE: usize = 21;
pub const CSI_HEADER_SIZE: usize = 184;
pub const COLOR_PAYLOAD_SIZE: usize = 48;
const LEAF_CAPACITY: usize = 256;

// Attribute ids of the key format, in the order the memo lists them.
const KEY_FORMAT: [u32; 9] = [7, 12, 15, 16, 24, 25, 17, 1, 2];
/// Attribute values of a color facet and rendition.
const ELEMENT_COLOR: u16 = 85;
const PART_COLOR: u16 = 217;
/// UNCERTAIN: CoreUI version and storage version of the header, and the
/// schema, color-space and key-semantics fields. The memo asks to copy them
/// from an open-source writer (AssetKit targets CoreUI 970); that source was
/// not available, so these are values remembered from public write-ups.
const CORE_UI_VERSION: u32 = 970;
const STORAGE_VERSION: u32 = 17;
const SCHEMA_VERSION: u32 = 2;
const HEADER_COLOR_SPACE: u32 = 1;
const KEY_SEMANTICS: u32 = 1;
/// The layout id of a color rendition.
const LAYOUT_COLOR: u16 = 1009;

/// A color asset: its name and every variant.
#[derive(Debug, Clone)]
pub struct ColorAsset {
    pub name: String,
    pub variants: Vec<Variant>,
}

/// A four-character tag as it reads on disk (reversed).
fn tag(text: &str) -> [u8; 4] {
    let mut bytes: [u8; 4] = [0; 4];
    for (slot, byte) in bytes.iter_mut().zip(text.bytes().rev()) {
        *slot = byte;
    }
    bytes
}

fn fixed<const N: usize>(text: &str) -> [u8; N] {
    let mut bytes = [0; N];
    // Keep a final zero byte.
    for (slot, byte) in bytes.iter_mut().zip(text.bytes().take(N - 1)) {
        *slot = byte;
    }
    bytes
}

fn u32le(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn u16le(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn u32be(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Two FNV-1a runs with different seeds; reproducible, not cryptographic.
fn digest(data: &[u8]) -> [u8; 16] {
    let run = |seed: u64| {
        let mut hash = seed;
        for byte in data {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    };
    let mut out = [0; 16];
    out[..8].copy_from_slice(&run(0xcbf2_9ce4_8422_2325).to_le_bytes());
    out[8..].copy_from_slice(&run(0x8422_2325_cbf2_9ce4).to_le_bytes());
    out
}

fn car_header(renditions: u32, content_hash: [u8; 16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(CARHEADER_SIZE);
    out.extend_from_slice(&tag("CTAR"));
    u32le(&mut out, CORE_UI_VERSION);
    u32le(&mut out, STORAGE_VERSION);
    u32le(&mut out, 0); // timestamp: zero, for reproducible output
    u32le(&mut out, renditions);
    out.extend_from_slice(&fixed::<128>(concat!(
        "OpenIOS ",
        env!("CARGO_PKG_VERSION")
    )));
    out.extend_from_slice(&fixed::<256>(concat!(
        "OpenIOS ",
        env!("CARGO_PKG_VERSION")
    )));
    out.extend_from_slice(&content_hash);
    u32le(&mut out, 0); // checksum
    u32le(&mut out, SCHEMA_VERSION);
    u32le(&mut out, HEADER_COLOR_SPACE);
    u32le(&mut out, KEY_SEMANTICS);
    out
}

fn extended_metadata() -> Vec<u8> {
    let mut out = Vec::with_capacity(METADATA_SIZE);
    out.extend_from_slice(&tag("META"));
    out.extend_from_slice(&[0; 256]); // thinning arguments
    out.extend_from_slice(&[0; 256]); // deployment platform version
    out.extend_from_slice(&fixed::<256>("ios"));
    out.extend_from_slice(&fixed::<256>(concat!(
        "OpenIOS ",
        env!("CARGO_PKG_VERSION")
    )));
    out
}

fn key_format() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&tag("kfmt"));
    u32le(&mut out, 0);
    u32le(&mut out, KEY_FORMAT.len() as u32);
    for attribute in KEY_FORMAT {
        u32le(&mut out, attribute);
    }
    out
}

/// The rendition key of a color: one `u16` per `KEY_FORMAT` attribute.
fn color_key(appearance: Appearance, id: u16) -> Vec<u8> {
    let mut out = Vec::new();
    for attribute in KEY_FORMAT {
        let value = match attribute {
            7 => appearance.id(),
            12 => 1, // scale: colors have scale 1
            17 => id,
            1 => ELEMENT_COLOR,
            2 => PART_COLOR,
            _ => 0, // idiom, subtype, gamut, deployment target
        };
        u16le(&mut out, value);
    }
    out
}

/// The facet value of an asset: `u16 0, u16 0, u16 3` then the attributes.
fn facet_value(id: u16) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [0, 0, 3, 1, ELEMENT_COLOR, 2, PART_COLOR, 17, id] {
        u16le(&mut out, value);
    }
    out
}

fn color_csi(name: &str, variant: &Variant) -> Vec<u8> {
    let mut out = Vec::with_capacity(CSI_HEADER_SIZE + COLOR_PAYLOAD_SIZE);
    out.extend_from_slice(&tag("CTSI"));
    u32le(&mut out, 1); // version
    u32le(&mut out, 0); // flags
    u32le(&mut out, 0); // width
    u32le(&mut out, 0); // height
    u32le(&mut out, 100); // scale x 100
    u32le(&mut out, 0); // pixel format: none for a color
    u32le(&mut out, 0); // color space id: UNCERTAIN
    u32le(&mut out, 0); // modification time
    u16le(&mut out, LAYOUT_COLOR);
    u16le(&mut out, 0);
    out.extend_from_slice(&fixed::<128>(name));
    u32le(&mut out, 0); // TLV length: none
    u32le(&mut out, 1);
    u32le(&mut out, 0);
    u32le(&mut out, COLOR_PAYLOAD_SIZE as u32);
    // The payload.
    out.extend_from_slice(&tag("COLR"));
    u32le(&mut out, 0);
    u32le(
        &mut out,
        match variant.space {
            Space::Srgb => 0,
            Space::DisplayP3 => 2,
        },
    );
    u32le(&mut out, 4);
    for component in [
        variant.color.r,
        variant.color.g,
        variant.color.b,
        variant.color.a,
    ] {
        out.extend_from_slice(&component.to_le_bytes());
    }
    out
}

/// The blocks of a BOM file, numbered from 1, and its named variables.
#[derive(Default)]
struct Bom {
    blocks: Vec<Vec<u8>>,
    vars: Vec<(String, u32)>,
}

impl Bom {
    fn block(&mut self, data: Vec<u8>) -> u32 {
        self.blocks.push(data);
        self.blocks.len() as u32
    }

    fn named(&mut self, name: &str, data: Vec<u8>) {
        let index = self.block(data);
        self.vars.push((name.to_string(), index));
    }

    /// A tree of `(key, value)` pairs, sorted by key bytes. Every key and
    /// every value is its own block. Returns the tree's block.
    fn tree(&mut self, mut entries: Vec<(Vec<u8>, Vec<u8>)>) -> u32 {
        entries.sort();
        let count = entries.len() as u32;
        let mut leaves: Vec<(u32, Vec<u8>)> = Vec::new(); // (node block, last key)
        let mut leaf_nodes: Vec<Vec<(u32, u32)>> = Vec::new();
        for chunk in entries.chunks(LEAF_CAPACITY) {
            let mut pairs = Vec::new();
            for (key, value) in chunk {
                let value = self.block(value.clone());
                let key = self.block(key.clone());
                pairs.push((value, key));
            }
            leaf_nodes.push(pairs);
            if let Some((last, _)) = chunk.last() {
                leaves.push((0, last.clone()));
            }
        }
        if leaf_nodes.is_empty() {
            leaf_nodes.push(Vec::new());
            leaves.push((0, Vec::new()));
        }
        // Reserve the leaf block numbers first so they can link to each other.
        let first = self.blocks.len() as u32 + 1;
        let total = leaf_nodes.len() as u32;
        for (index, pairs) in leaf_nodes.iter().enumerate() {
            let forward = if (index as u32) + 1 < total {
                first + index as u32 + 1
            } else {
                0
            };
            let backward = if index > 0 {
                first + index as u32 - 1
            } else {
                0
            };
            let block = self.block(node(true, forward, backward, pairs));
            leaves[index].0 = block;
        }
        let root = if leaves.len() == 1 {
            leaves[0].0
        } else {
            let mut pairs = Vec::new();
            for (child, last) in &leaves {
                let key = self.block(last.clone());
                pairs.push((*child, key));
            }
            self.block(node(false, 0, 0, &pairs))
        };
        let mut header = Vec::with_capacity(TREE_HEADER_SIZE);
        header.extend_from_slice(b"tree");
        u32be(&mut header, 1);
        u32be(&mut header, root);
        u32be(&mut header, 4096);
        u32be(&mut header, count);
        header.push(0);
        self.block(header)
    }

    /// Lays the file out: header, blocks, index, variables.
    fn finish(self) -> Vec<u8> {
        let mut body = Vec::new();
        let mut index: Vec<(u32, u32)> = vec![(0, 0)];
        for block in &self.blocks {
            index.push((32 + body.len() as u32, block.len() as u32));
            body.extend_from_slice(block);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let mut table = Vec::new();
        u32be(&mut table, index.len() as u32);
        for (address, length) in &index {
            u32be(&mut table, *address);
            u32be(&mut table, *length);
        }
        u32be(&mut table, 0); // free list: empty
        let mut vars = Vec::new();
        u32be(&mut vars, self.vars.len() as u32);
        for (name, block) in &self.vars {
            u32be(&mut vars, *block);
            vars.push(name.len() as u8);
            vars.extend_from_slice(name.as_bytes());
        }
        let index_offset = 32 + body.len() as u32;
        let vars_offset = index_offset + table.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"BOMStore");
        u32be(&mut out, 1);
        u32be(&mut out, index.len() as u32 - 1);
        u32be(&mut out, index_offset);
        u32be(&mut out, table.len() as u32);
        u32be(&mut out, vars_offset);
        u32be(&mut out, vars.len() as u32);
        out.extend_from_slice(&body);
        out.extend_from_slice(&table);
        out.extend_from_slice(&vars);
        out
    }
}

/// A tree node: `u16 isLeaf, u16 count, u32 forward, u32 backward`, then
/// `{value block, key block}` pairs.
fn node(leaf: bool, forward: u32, backward: u32, pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u16::from(leaf).to_be_bytes());
    out.extend_from_slice(&(pairs.len() as u16).to_be_bytes());
    u32be(&mut out, forward);
    u32be(&mut out, backward);
    for (value, key) in pairs {
        u32be(&mut out, *value);
        u32be(&mut out, *key);
    }
    out
}

/// Builds the file for `colors`; returns `None` when there is no color.
/// Ids are given in name order; the output does not depend on the input order.
pub fn write(colors: &[ColorAsset]) -> Option<Vec<u8>> {
    let mut by_name: BTreeMap<&str, &ColorAsset> = BTreeMap::new();
    for color in colors.iter().filter(|c| !c.variants.is_empty()) {
        by_name.entry(color.name.as_str()).or_insert(color);
    }
    if by_name.is_empty() {
        return None;
    }
    let mut renditions = Vec::new();
    let mut facets = Vec::new();
    let mut appearances = vec![Appearance::Any];
    let mut content = Vec::new();
    for (position, (name, asset)) in by_name.iter().enumerate() {
        // Ids run from 1 and stay below 65536; more colors are cut off.
        let Ok(id) = u16::try_from(position + 1) else {
            break;
        };
        facets.push((name.as_bytes().to_vec(), facet_value(id)));
        content.extend_from_slice(name.as_bytes());
        for variant in &asset.variants {
            if !appearances.contains(&variant.appearance) {
                appearances.push(variant.appearance);
            }
            let csi = color_csi(name, variant);
            content.extend_from_slice(&csi);
            renditions.push((color_key(variant.appearance, id), csi));
        }
    }
    appearances.sort();
    let appearance_entries = appearances
        .iter()
        .map(|a| {
            let mut value = Vec::new();
            u16le(&mut value, a.id());
            (a.name().as_bytes().to_vec(), value)
        })
        .collect();
    let mut bom = Bom::default();
    bom.named(
        "CARHEADER",
        car_header(renditions.len() as u32, digest(&content)),
    );
    bom.named("EXTENDED_METADATA", extended_metadata());
    bom.named("KEYFORMAT", key_format());
    let tree = bom.tree(renditions);
    bom.vars.push(("RENDITIONS".to_string(), tree));
    let tree = bom.tree(facets);
    bom.vars.push(("FACETKEYS".to_string(), tree));
    let tree = bom.tree(appearance_entries);
    bom.vars.push(("APPEARANCEKEYS".to_string(), tree));
    Some(bom.finish())
}

#[cfg(test)]
pub mod reader {
    //! A reader for what [`super::write`] produces, to round-trip it.
    use super::*;

    type Entries = Vec<(Vec<u8>, Vec<u8>)>;

    pub struct Car {
        pub vars: BTreeMap<String, Vec<u8>>,
        pub trees: BTreeMap<String, Entries>,
        pub header_fields: (u32, u32, u32),
    }

    fn be32(data: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
    }

    pub fn read(data: &[u8]) -> Car {
        assert_eq!(&data[..8], b"BOMStore");
        let nonnull = be32(data, 12);
        let (index_at, index_len) = (be32(data, 16) as usize, be32(data, 20) as usize);
        let (vars_at, vars_len) = (be32(data, 24) as usize, be32(data, 28) as usize);
        let index = &data[index_at..index_at + index_len];
        let count = be32(index, 0) as usize;
        assert_eq!(count as u32 - 1, nonnull);
        let block = |n: u32| -> &[u8] {
            let at = 4 + 8 * n as usize;
            let (addr, len) = (be32(index, at) as usize, be32(index, at + 4) as usize);
            &data[addr..addr + len]
        };
        let vars = &data[vars_at..vars_at + vars_len];
        let mut car = Car {
            vars: BTreeMap::new(),
            trees: BTreeMap::new(),
            header_fields: (0, 0, 0),
        };
        let mut at = 4;
        for _ in 0..be32(vars, 0) {
            let n = be32(vars, at);
            let len = vars[at + 4] as usize;
            let name = String::from_utf8(vars[at + 5..at + 5 + len].to_vec()).unwrap();
            at += 5 + len;
            let payload = block(n);
            if payload.starts_with(b"tree") {
                let mut entries = Vec::new();
                let mut pending = vec![be32(payload, 8)];
                // Walk the leaves in order through the root, or the one leaf.
                let mut leaves = Vec::new();
                while let Some(b) = pending.pop() {
                    let node = block(b);
                    let (leaf, n) = (
                        u16::from_be_bytes([node[0], node[1]]),
                        u16::from_be_bytes([node[2], node[3]]) as usize,
                    );
                    let pairs: Vec<(u32, u32)> = (0..n)
                        .map(|i| (be32(node, 12 + 8 * i), be32(node, 16 + 8 * i)))
                        .collect();
                    if leaf == 1 {
                        leaves.push(pairs);
                    } else {
                        for (child, _) in pairs.iter().rev() {
                            pending.push(*child);
                        }
                    }
                }
                for pairs in leaves {
                    for (value, key) in pairs {
                        entries.push((block(key).to_vec(), block(value).to_vec()));
                    }
                }
                assert_eq!(entries.len() as u32, be32(payload, 16));
                car.trees.insert(name, entries);
            } else {
                if name == "CARHEADER" {
                    let le = |o: usize| u32::from_le_bytes(payload[o..o + 4].try_into().unwrap());
                    car.header_fields = (le(4), le(8), le(16));
                }
                car.vars.insert(name, payload.to_vec());
            }
        }
        car
    }
}

#[cfg(test)]
mod tests {
    use super::reader::read;
    use super::*;

    fn color(r: f64, g: f64, b: f64) -> Rgba {
        Rgba { r, g, b, a: 1.0 }
    }

    fn accent() -> ColorAsset {
        ColorAsset {
            name: "AccentColor".into(),
            variants: vec![
                Variant {
                    appearance: Appearance::Any,
                    space: Space::Srgb,
                    color: color(0.0, 0.569, 0.702),
                },
                Variant {
                    appearance: Appearance::Dark,
                    space: Space::Srgb,
                    color: color(0.0, 0.820, 1.0),
                },
            ],
        }
    }

    #[test]
    fn fixed_block_sizes_and_reversed_tags() {
        let car = read(&write(&[accent()]).unwrap());
        assert_eq!(car.vars["CARHEADER"].len(), CARHEADER_SIZE);
        assert_eq!(&car.vars["CARHEADER"][..4], b"RATC");
        assert_eq!(car.vars["EXTENDED_METADATA"].len(), METADATA_SIZE);
        assert_eq!(&car.vars["EXTENDED_METADATA"][..4], b"ATEM");
        assert_eq!(&car.vars["KEYFORMAT"][..4], b"tmfk");
        assert_eq!(car.vars["KEYFORMAT"].len(), 12 + 4 * KEY_FORMAT.len());
        assert_eq!(TREE_HEADER_SIZE, 21);
    }

    #[test]
    fn bom_header_is_big_endian() {
        let bytes = write(&[accent()]).unwrap();
        assert_eq!(&bytes[..8], b"BOMStore");
        assert_eq!(&bytes[8..12], &[0, 0, 0, 1]);
        let index_at = u32::from_be_bytes(bytes[16..20].try_into().unwrap()) as usize;
        let index_len = u32::from_be_bytes(bytes[20..24].try_into().unwrap()) as usize;
        let vars_at = u32::from_be_bytes(bytes[24..28].try_into().unwrap()) as usize;
        assert_eq!(vars_at, index_at + index_len);
        // Entry 0 of the index is the null block.
        assert_eq!(&bytes[index_at + 4..index_at + 12], &[0; 8]);
    }

    #[test]
    fn colors_are_two_renditions_of_232_bytes() {
        let car = read(&write(&[accent()]).unwrap());
        let renditions = &car.trees["RENDITIONS"];
        assert_eq!(renditions.len(), 2);
        for (key, value) in renditions {
            assert_eq!(key.len(), 2 * KEY_FORMAT.len());
            assert_eq!(value.len(), CSI_HEADER_SIZE + COLOR_PAYLOAD_SIZE);
            assert_eq!(&value[..4], b"ISTC");
            assert_eq!(u16::from_le_bytes([value[36], value[37]]), 1009);
            assert_eq!(&value[184..188], b"RLOC");
            assert_eq!(u32::from_le_bytes(value[180..184].try_into().unwrap()), 48);
        }
        let float = |value: &[u8], i: usize| {
            f64::from_le_bytes(value[200 + 8 * i..208 + 8 * i].try_into().unwrap())
        };
        // Sorted by key bytes: the Any appearance (0) before Dark (1).
        let (any, dark) = (&renditions[0].1, &renditions[1].1);
        assert_eq!(
            [float(any, 0), float(any, 1), float(any, 2), float(any, 3)],
            [0.0, 0.569, 0.702, 1.0]
        );
        assert_eq!(float(dark, 1), 0.820);
        assert_eq!(float(dark, 2), 1.0);
        // The appearance of the key is its first u16; the id is the 7th.
        assert_eq!(renditions[0].0[0], 0);
        assert_eq!(renditions[1].0[0], 1);
        assert_eq!(renditions[0].0[12], 1);
        assert_eq!(car.header_fields.2, 2);
    }

    #[test]
    fn facets_and_appearances_name_what_is_used() {
        let car = read(&write(&[accent()]).unwrap());
        let facets = &car.trees["FACETKEYS"];
        assert_eq!(facets.len(), 1);
        assert_eq!(facets[0].0, b"AccentColor");
        let words: Vec<u16> = facets[0]
            .1
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(words, [0, 0, 3, 1, 85, 2, 217, 17, 1]);
        let names: Vec<&[u8]> = car.trees["APPEARANCEKEYS"]
            .iter()
            .map(|(k, _)| k.as_slice())
            .collect();
        assert_eq!(names, [&b"UIAppearanceAny"[..], b"UIAppearanceDark"]);
    }

    #[test]
    fn output_is_reproducible_and_independent_of_input_order() {
        let other = ColorAsset {
            name: "Brand".into(),
            variants: accent().variants[..1].to_vec(),
        };
        let a = write(&[accent(), other.clone()]).unwrap();
        let b = write(&[other, accent()]).unwrap();
        assert_eq!(a, b);
        assert!(write(&[]).is_none());
    }

    #[test]
    fn many_colors_make_several_leaves_that_round_trip() {
        let colors: Vec<ColorAsset> = (0..300)
            .map(|i| ColorAsset {
                name: format!("c{i:03}"),
                variants: accent().variants[..1].to_vec(),
            })
            .collect();
        let car = read(&write(&colors).unwrap());
        assert_eq!(car.trees["FACETKEYS"].len(), 300);
        assert_eq!(car.trees["RENDITIONS"].len(), 300);
        // Ids pass 255 and stay unique.
        let ids: std::collections::BTreeSet<u16> = car.trees["FACETKEYS"]
            .iter()
            .map(|(_, v)| u16::from_le_bytes([v[16], v[17]]))
            .collect();
        assert_eq!(ids.len(), 300);
        assert!(ids.contains(&300));
    }
}
