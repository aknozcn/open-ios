//! Asset catalogs (`.xcassets`) without `actool`, following the design memo
//! `asset-catalogs.md`. Everything here is BELIEVED to work from public
//! documentation and the memo; none of it has run on a device yet.
//!
//! - app icon: the iPhone (and iPad) sizes as loose PNG files next to the app
//!   and `CFBundleIcons` in the Info.plist (phase P-a.1);
//! - `GeneratedAssetSymbols.swift` for `Image(.logo)` and `Color(.brand)`
//!   (P-a.3);
//! - image sets as loose PNG files (P-a.2; whether SwiftUI finds them is
//!   decided by device test T2);
//! - color sets in a colors-only `Assets.car` and `NSAccentColorName`
//!   (P-b1, see [`super::car`]).
//!
//! Every asset kind that is not handled is returned as a note, which the
//! caller reports as a warning.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use plist::{Dictionary, Value as Plist};
use serde_json::Value;
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

use super::car::{self, Appearance, ColorAsset, Rgba, Space, Variant};

/// What the project's build settings say about assets.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    /// `ASSETCATALOG_COMPILER_APPICON_NAME`, `AppIcon` when unset.
    pub app_icon: String,
    /// `ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME`.
    pub accent: Option<String>,
    /// `ASSETCATALOG_COMPILER_GENERATE_ASSET_SYMBOLS`.
    pub symbols: bool,
    /// `ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS`.
    pub extensions: bool,
    /// The target runs on iPad (`TARGETED_DEVICE_FAMILY` has 2).
    pub ipad: bool,
    /// The major version of the deployment target.
    pub min_ios: u32,
    /// Write the colors-only `Assets.car`. Off by default: on an iPhone with
    /// iOS 27 the installer dropped the connection for an app holding it.
    pub write_car: bool,
}

/// What the catalogs add to the app.
#[derive(Debug, Default)]
pub struct Output {
    /// `(path in the app, bytes)`.
    pub files: Vec<(String, Vec<u8>)>,
    /// Info.plist keys; the project's own keys win.
    pub info: Dictionary,
    /// The text of `GeneratedAssetSymbols.swift`.
    pub symbols: Option<String>,
    /// What was left out, and why.
    pub notes: Vec<String>,
}

/// What a catalog folder holds.
#[derive(Default)]
struct Scan {
    /// `(asset name, folder)`; the name has its namespace folders in front.
    colors: Vec<(String, PathBuf)>,
    images: Vec<(String, PathBuf)>,
    icons: Vec<(String, PathBuf)>,
    notes: Vec<String>,
}

fn contents(dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(dir.join("Contents.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn shown(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn scan(dir: &Path, namespace: &str, found: &mut Scan) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        found
            .notes
            .push(format!("{} cannot be read", dir.display()));
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries.into_iter().filter(|p| p.is_dir()) {
        let name = shown(&path);
        let (stem, extension) = match name.rsplit_once('.') {
            Some((stem, extension)) => (stem.to_string(), extension.to_ascii_lowercase()),
            None => (name.clone(), String::new()),
        };
        let asset = format!("{namespace}{stem}");
        match extension.as_str() {
            "colorset" => found.colors.push((asset, path)),
            "imageset" => found.images.push((asset, path)),
            "appiconset" => found.icons.push((asset, path)),
            "" => {
                let namespaced = contents(&path)
                    .and_then(|c| c.get("properties")?.get("provides-namespace")?.as_bool())
                    .unwrap_or(false);
                let inner = if namespaced {
                    format!("{namespace}{name}/")
                } else {
                    namespace.to_string()
                };
                scan(&path, &inner, found);
            }
            other => found.notes.push(format!(
                "{name}: .{other} assets are not compiled (only color sets, image sets and the app icon are)"
            )),
        }
    }
}

// ---------------------------------------------------------------- colors

/// A component: a float (`"0.702"`), a hex byte (`"0xFF"`) or an integer
/// byte (`"255"`).
fn component(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(text) => {
            let text = text.trim();
            if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                Some(f64::from(u8::from_str_radix(hex, 16).ok()?) / 255.0)
            } else if text.contains('.') {
                text.parse().ok()
            } else {
                Some(f64::from(text.parse::<u8>().ok()?) / 255.0)
            }
        }
        _ => None,
    }
}

/// `Ok(None)` for an entry that is simply not for this build.
fn appearance(entry: &Value) -> Result<Appearance, String> {
    let Some(list) = entry.get("appearances").and_then(Value::as_array) else {
        return Ok(Appearance::Any);
    };
    match list.as_slice() {
        [] => Ok(Appearance::Any),
        [one] => match (
            one.get("appearance").and_then(Value::as_str),
            one.get("value").and_then(Value::as_str),
        ) {
            (Some("luminosity"), Some("dark")) => Ok(Appearance::Dark),
            (Some("luminosity"), Some("light")) => Ok(Appearance::Light),
            (kind, value) => Err(format!(
                "appearance {}={} is not supported (only light and dark are)",
                kind.unwrap_or("?"),
                value.unwrap_or("?")
            )),
        },
        _ => Err("combined appearances are not supported (only light and dark are)".to_string()),
    }
}

fn color_variants(name: &str, dir: &Path, notes: &mut Vec<String>) -> Vec<Variant> {
    let Some(set) = contents(dir) else {
        notes.push(format!("color {name}: Contents.json is missing or invalid"));
        return Vec::new();
    };
    let mut found: Vec<Variant> = Vec::new();
    let entries = set.get("colors").and_then(Value::as_array);
    for entry in entries.map(Vec::as_slice).unwrap_or_default() {
        let idiom = entry.get("idiom").and_then(Value::as_str);
        if !matches!(idiom, None | Some("universal" | "iphone")) {
            notes.push(format!(
                "color {name}: the {} idiom is skipped",
                idiom.unwrap_or("?")
            ));
            continue;
        }
        let appearance = match appearance(entry) {
            Ok(appearance) => appearance,
            Err(why) => {
                notes.push(format!("color {name}: {why}"));
                continue;
            }
        };
        let Some(color) = entry.get("color") else {
            notes.push(format!("color {name}: an entry has no color"));
            continue;
        };
        let space = match color.get("color-space").and_then(Value::as_str) {
            Some("srgb") => Space::Srgb,
            Some("display-p3") => Space::DisplayP3,
            other => {
                let why = other.map_or("a named system color".to_string(), |s| {
                    format!("color space '{s}'")
                });
                notes.push(format!("color {name}: {why} is not supported"));
                continue;
            }
        };
        let get = |key: &str| color.get("components")?.get(key).and_then(component);
        let (Some(r), Some(g), Some(b), Some(a)) =
            (get("red"), get("green"), get("blue"), get("alpha"))
        else {
            notes.push(format!("color {name}: the components are not readable"));
            continue;
        };
        let within = [r, g, b, a].iter().all(|c| (0.0..=1.0).contains(c));
        if !within {
            notes.push(format!("color {name}: a component is outside 0 to 1"));
            continue;
        }
        if !found.iter().any(|v| v.appearance == appearance) {
            found.push(Variant {
                appearance,
                space,
                color: Rgba { r, g, b, a },
            });
        }
    }
    if found.is_empty() {
        notes.push(format!("color {name}: no usable entry; it is left out"));
    }
    found
}

// ---------------------------------------------------------------- pictures

fn decode(path: &Path) -> Result<Pixmap, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read it: {e}"))?;
    Pixmap::decode_png(&bytes).map_err(|e| format!("not a readable PNG: {e}"))
}

/// Halves a premultiplied pixmap with a 2x2 box average.
fn halve(source: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (source.width() / 2, source.height() / 2);
    let mut out = Pixmap::new(w, h)?;
    let stride = source.width() as usize * 4;
    let data = source.data();
    for y in 0..h as usize {
        for x in 0..w as usize {
            for channel in 0..4 {
                let at = |dy: usize, dx: usize| {
                    u32::from(data[(2 * y + dy) * stride + (2 * x + dx) * 4 + channel])
                };
                let sum = at(0, 0) + at(0, 1) + at(1, 0) + at(1, 1);
                out.data_mut()[(y * w as usize + x) * 4 + channel] = ((sum + 2) / 4) as u8;
            }
        }
    }
    Some(out)
}

/// The icon at `size` pixels, composited on black: halved while the source
/// is at least twice as large, then one bicubic resample.
fn resized(source: &Pixmap, size: u32) -> Option<Pixmap> {
    let mut current = source.clone();
    while current.width() >= 2 * size && current.height() >= 2 * size {
        current = halve(&current)?;
    }
    let mut out = Pixmap::new(size, size)?;
    out.fill(Color::BLACK);
    let same = current.width() == size && current.height() == size;
    let paint = PixmapPaint {
        quality: if same {
            FilterQuality::Nearest
        } else {
            FilterQuality::Bicubic
        },
        ..PixmapPaint::default()
    };
    let transform = Transform::from_scale(
        size as f32 / current.width() as f32,
        size as f32 / current.height() as f32,
    );
    out.draw_pixmap(0, 0, current.as_ref(), &paint, transform, None);
    Some(out)
}

fn has_alpha(pixmap: &Pixmap) -> bool {
    pixmap.pixels().iter().any(|p| p.alpha() != 255)
}

/// The entries of an image or icon set.
fn image_entries(set: &Value) -> &[Value] {
    set.get("images")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

/// The icon files, and the `CFBundleIcons` keys for them.
fn app_icon(name: &str, dir: &Path, settings: &Settings, out: &mut Output) {
    let Some(set) = contents(dir) else {
        out.notes.push(format!(
            "app icon {name}: Contents.json is missing or invalid"
        ));
        return;
    };
    let entries = image_entries(&set);
    if entries.iter().any(|e| e.get("appearances").is_some()) {
        out.notes.push(format!(
            "app icon {name}: dark and tinted variants are not shipped (the default one is)"
        ));
    }
    let plain = |e: &&Value| e.get("appearances").is_none() && e.get("filename").is_some();
    let file_of = |e: &Value| {
        e.get("filename")
            .and_then(Value::as_str)
            .map(|f| dir.join(f))
    };
    let field = |e: &Value, key: &str| e.get(key).and_then(Value::as_str).map(str::to_string);
    // The large source: 1024, or else the largest entry by its stated size.
    let side = |e: &Value| {
        field(e, "size")
            .and_then(|s| s.split('x').next()?.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let big = entries
        .iter()
        .filter(plain)
        .max_by(|a, b| side(a).total_cmp(&side(b)));
    let mut big_pixmap: Option<Result<Pixmap, String>> = None;

    // (idiom, size, scale, pixels, suffix)
    let mut targets = vec![
        ("iphone", "60x60", "2x", 120, ""),
        ("iphone", "60x60", "3x", 180, ""),
    ];
    if settings.ipad {
        targets.push(("ipad", "76x76", "2x", 152, "~ipad"));
        targets.push(("ipad", "83.5x83.5", "2x", 167, "~ipad"));
    }
    let mut made: Vec<&str> = Vec::new();
    for (idiom, size, scale, pixels, suffix) in targets {
        let exact = entries.iter().filter(plain).find(|e| {
            field(e, "idiom").as_deref() == Some(idiom)
                && field(e, "size").as_deref() == Some(size)
                && field(e, "scale").as_deref() == Some(scale)
        });
        let (source, from_big) = match (exact.and_then(file_of), big.and_then(file_of)) {
            (Some(path), _) => (decode(&path), false),
            (None, Some(path)) => {
                let cached = big_pixmap.get_or_insert_with(|| decode(&path));
                (cached.clone(), true)
            }
            (None, None) => {
                out.notes.push(format!(
                    "app icon {name}: it has no image; the generic icon stays"
                ));
                return;
            }
        };
        let source = match source {
            Ok(source) => source,
            Err(why) => {
                out.notes.push(format!("app icon {name}: {why}"));
                continue;
            }
        };
        if from_big && source.width() != source.height() {
            out.notes
                .push(format!("app icon {name}: the image is not square"));
            return;
        }
        if has_alpha(&source) && !out.notes.iter().any(|n| n.contains("transparent")) {
            out.notes.push(format!(
                "app icon {name}: the image has transparent pixels; they are drawn on black"
            ));
        }
        let bytes = resized(&source, pixels).and_then(|p| p.encode_png().ok());
        let Some(bytes) = bytes else {
            out.notes
                .push(format!("app icon {name}: cannot scale it to {pixels} px"));
            continue;
        };
        out.files
            .push((format!("{name}{size}@{scale}{suffix}.png"), bytes));
        made.push(size);
    }
    if made.is_empty() {
        return;
    }
    let files = |sizes: &[&str]| {
        Plist::Array(
            sizes
                .iter()
                .filter(|s| made.contains(s))
                .map(|s| Plist::String(format!("{name}{s}")))
                .collect(),
        )
    };
    let icons = |sizes: &[&str]| {
        let mut primary = Dictionary::new();
        primary.insert("CFBundleIconFiles".into(), files(sizes));
        let mut icons = Dictionary::new();
        icons.insert("CFBundlePrimaryIcon".into(), Plist::Dictionary(primary));
        Plist::Dictionary(icons)
    };
    if made.contains(&"60x60") {
        out.info.insert("CFBundleIcons".into(), icons(&["60x60"]));
    }
    if settings.ipad && made.contains(&"76x76") {
        out.info
            .insert("CFBundleIcons~ipad".into(), icons(&["60x60", "76x76"]));
    }
}

/// Loose PNG files for an image set. Returns false when the set is skipped.
fn loose_images(name: &str, dir: &Path, out: &mut Output) {
    let Some(set) = contents(dir) else {
        out.notes
            .push(format!("image {name}: Contents.json is missing or invalid"));
        return;
    };
    if set.get("properties").is_some() {
        out.notes.push(format!(
            "image {name}: properties such as template rendering are not applied"
        ));
    }
    let mut chosen: BTreeMap<&str, (PathBuf, bool)> = BTreeMap::new();
    for entry in image_entries(&set) {
        let idiom = entry
            .get("idiom")
            .and_then(Value::as_str)
            .unwrap_or("universal");
        let Some(file) = entry.get("filename").and_then(Value::as_str) else {
            continue;
        };
        if entry.get("appearances").is_some() {
            out.notes.push(format!(
                "image {name}: the dark or high-contrast variant {file} is not shipped"
            ));
            continue;
        }
        if !matches!(idiom, "universal" | "iphone") {
            out.notes.push(format!(
                "image {name}: {file} is for the {idiom} idiom and is skipped"
            ));
            continue;
        }
        if entry.get("resizing").is_some() {
            out.notes
                .push(format!("image {name}: slicing of {file} is not applied"));
        }
        if !file.to_ascii_lowercase().ends_with(".png") {
            out.notes.push(format!(
                "image {name}: {file} is not a PNG (only PNG is copied)"
            ));
            continue;
        }
        let scale = match entry.get("scale").and_then(Value::as_str) {
            None | Some("1x") => "",
            Some("2x") => "@2x",
            Some("3x") => "@3x",
            Some(other) => {
                out.notes
                    .push(format!("image {name}: scale {other} is not supported"));
                continue;
            }
        };
        let specific = idiom == "iphone";
        if chosen.get(scale).is_none_or(|(_, was)| !*was && specific) {
            chosen.insert(scale, (dir.join(file), specific));
        }
    }
    if chosen.is_empty() {
        out.notes
            .push(format!("image {name}: no usable PNG; it is left out"));
    }
    for (scale, (path, _)) in chosen {
        match std::fs::read(&path) {
            Ok(bytes) => out.files.push((format!("{name}{scale}.png"), bytes)),
            Err(e) => out
                .notes
                .push(format!("image {name}: cannot read {}: {e}", shown(&path))),
        }
    }
}

// ---------------------------------------------------------------- symbols

const KEYWORDS: &[&str] = &[
    "associatedtype",
    "class",
    "deinit",
    "enum",
    "extension",
    "fileprivate",
    "func",
    "import",
    "init",
    "inout",
    "internal",
    "let",
    "open",
    "operator",
    "private",
    "precedencegroup",
    "protocol",
    "public",
    "rethrows",
    "static",
    "struct",
    "subscript",
    "typealias",
    "var",
    "break",
    "case",
    "catch",
    "continue",
    "default",
    "defer",
    "do",
    "else",
    "fallthrough",
    "for",
    "guard",
    "if",
    "in",
    "repeat",
    "return",
    "throw",
    "switch",
    "where",
    "while",
    "Any",
    "as",
    "await",
    "false",
    "is",
    "nil",
    "self",
    "Self",
    "super",
    "throws",
    "true",
    "try",
];

/// Words of a name: split at non-alphanumerics, lower-to-upper boundaries and
/// the end of an acronym (`URLIcon` is `URL`, `Icon`).
fn words(name: &str) -> Vec<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut found: Vec<String> = Vec::new();
    let mut word = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            if !word.is_empty() {
                found.push(std::mem::take(&mut word));
            }
            continue;
        }
        let previous = i.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i + 1).copied();
        let after_lower = previous.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit());
        let acronym_end = previous.is_some_and(char::is_uppercase)
            && next.is_some_and(char::is_lowercase)
            && c.is_uppercase();
        if c.is_uppercase() && (after_lower || acronym_end) && !word.is_empty() {
            found.push(std::mem::take(&mut word));
        }
        word.push(c);
    }
    if !word.is_empty() {
        found.push(word);
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Color,
    Image,
}

fn join(words: &[String], upper_first: bool) -> String {
    let mut text = String::new();
    for (i, word) in words.iter().enumerate() {
        if i == 0 && !upper_first {
            text.push_str(&word.to_lowercase());
        } else {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                text.extend(first.to_uppercase());
                text.push_str(chars.as_str());
            }
        }
    }
    text
}

fn safe(text: String) -> String {
    let text = if text.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("_{text}")
    } else {
        text
    };
    if KEYWORDS.contains(&text.as_str()) {
        format!("`{text}`")
    } else {
        text
    }
}

/// The Swift symbol of an asset's last path component.
fn symbol(last: &str, kind: Kind) -> Option<String> {
    let mut all = words(last);
    let suffix = match kind {
        Kind::Color => "Color",
        Kind::Image => "Image",
    };
    let drop = all.last().is_some_and(|w| w.eq_ignore_ascii_case(suffix))
        && (kind == Kind::Color || all.len() > 1);
    if drop {
        all.pop();
    }
    let text = join(&all, false);
    (!text.is_empty()).then(|| safe(text))
}

/// The enum that a namespace folder becomes.
fn enum_name(folder: &str) -> Option<String> {
    let text = join(&words(folder), true);
    (!text.is_empty()).then(|| safe(text))
}

#[derive(Default)]
struct Node {
    items: Vec<(String, String)>,
    children: Vec<(String, Node)>,
}

impl Node {
    fn child(&mut self, name: &str) -> &mut Node {
        if let Some(at) = self.children.iter().position(|(n, _)| n == name) {
            return &mut self.children[at].1;
        }
        self.children.push((name.to_string(), Node::default()));
        &mut self.children.last_mut().expect("just pushed").1
    }
}

/// Builds the namespace tree of the symbols of `names` (full asset names).
fn symbol_tree(names: &[&String], kind: Kind, notes: &mut Vec<String>) -> Node {
    let mut root = Node::default();
    let mut sorted: Vec<&String> = names.to_vec();
    sorted.sort();
    for full in sorted {
        let mut parts: Vec<&str> = full.split('/').collect();
        let last = parts.pop().unwrap_or_default();
        let Some(symbol) = symbol(last, kind) else {
            notes.push(format!(
                "asset {full}: no Swift symbol can be made from its name"
            ));
            continue;
        };
        let mut node = &mut root;
        let mut valid = true;
        for folder in parts {
            match enum_name(folder) {
                Some(name) => node = node.child(&name),
                None => valid = false,
            }
        }
        if !valid {
            notes.push(format!("asset {full}: a folder name makes no Swift symbol"));
            continue;
        }
        if node.items.iter().any(|(s, _)| *s == symbol) {
            notes.push(format!(
                "asset {full}: the symbol {symbol} is already taken by an earlier asset"
            ));
            continue;
        }
        node.items.push((symbol, full.clone()));
    }
    root
}

fn emit_node(out: &mut String, node: &Node, indent: usize, resource: &str, doc: &str) {
    let pad = " ".repeat(indent);
    for (symbol, name) in &node.items {
        out.push_str(&format!(
            "{pad}/// The \"{name}\" asset catalog {doc} resource.\n\
             {pad}static let {symbol} = DeveloperToolsSupport.{resource}(name: \"{name}\", bundle: resourceBundle)\n"
        ));
    }
    for (name, child) in &node.children {
        out.push_str(&format!("{pad}enum {name} {{\n"));
        emit_node(out, child, indent + 4, resource, doc);
        out.push_str(&format!("{pad}}}\n"));
    }
}

const AVAILABLE: &str = "@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)";

/// The text of `GeneratedAssetSymbols.swift`, for the given asset names.
fn symbols_source(
    colors: &[&String],
    images: &[&String],
    extensions: bool,
    notes: &mut Vec<String>,
) -> Option<String> {
    let colors = symbol_tree(colors, Kind::Color, notes);
    let images = symbol_tree(images, Kind::Image, notes);
    let mut text = String::from(
        "// Generated by OpenIOS from the asset catalogs. Do not edit.\n\
         import Foundation\n\
         import DeveloperToolsSupport\n\
         #if canImport(UIKit)\nimport UIKit\n#endif\n\
         #if canImport(SwiftUI)\nimport SwiftUI\n#endif\n\
         private class ResourceBundleClass {}\n\
         private let resourceBundle = Foundation.Bundle(for: ResourceBundleClass.self)\n\n",
    );
    let mut any = false;
    for (node, resource, doc) in [
        (&colors, "ColorResource", "color"),
        (&images, "ImageResource", "image"),
    ] {
        if node.items.is_empty() && node.children.is_empty() {
            continue;
        }
        any = true;
        text.push_str(&format!(
            "{AVAILABLE}\nextension DeveloperToolsSupport.{resource} {{\n"
        ));
        emit_node(&mut text, node, 4, resource, doc);
        text.push_str("}\n\n");
    }
    if !any {
        return None;
    }
    if extensions {
        // Namespaced assets get no extension symbol.
        for (symbol, _) in &colors.items {
            text.push_str(&format!(
                "#if canImport(UIKit)\n{AVAILABLE}\n\
                 extension UIKit.UIColor {{ static var {symbol}: UIKit.UIColor {{ .init(resource: .{symbol}) }} }}\n#endif\n\
                 #if canImport(SwiftUI)\n{AVAILABLE}\n\
                 extension SwiftUI.Color {{ static var {symbol}: SwiftUI.Color {{ .init(.{symbol}) }} }}\n\
                 {AVAILABLE}\n\
                 extension SwiftUI.ShapeStyle where Self == SwiftUI.Color {{ static var {symbol}: SwiftUI.Color {{ .{symbol} }} }}\n#endif\n"
            ));
        }
        for (symbol, _) in &images.items {
            text.push_str(&format!(
                "#if canImport(UIKit)\n{AVAILABLE}\n\
                 extension UIKit.UIImage {{ static var {symbol}: UIKit.UIImage {{ .init(resource: .{symbol}) }} }}\n#endif\n"
            ));
        }
        if !colors.children.is_empty() || !images.children.is_empty() {
            notes.push(
                "namespaced assets have the resource symbols only, no UIColor, Color or UIImage extension"
                    .to_string(),
            );
        }
    }
    Some(text)
}

// ---------------------------------------------------------------- compile

/// Compiles the asset catalogs `catalogs` of one target.
pub fn compile(catalogs: &[PathBuf], settings: &Settings) -> Output {
    let mut found = Scan::default();
    for catalog in catalogs {
        scan(catalog, "", &mut found);
    }
    let mut out = Output {
        notes: std::mem::take(&mut found.notes),
        ..Output::default()
    };

    // Colors, into the colors-only Assets.car.
    let mut colors: Vec<ColorAsset> = Vec::new();
    let mut color_names: Vec<String> = Vec::new();
    for (name, dir) in &found.colors {
        if color_names.contains(name) {
            out.notes.push(format!(
                "color {name}: defined twice; the first one is used"
            ));
            continue;
        }
        color_names.push(name.clone());
        let variants = color_variants(name, dir, &mut out.notes);
        if !variants.is_empty() {
            colors.push(ColorAsset {
                name: name.clone(),
                variants,
            });
        }
    }
    if !settings.write_car {
        if !colors.is_empty() {
            out.notes.push(format!(
                "{} color set(s) are not compiled: the Assets.car writer is off until it installs on a device (OPENIOS_EXPERIMENTAL_CAR=1 turns it on); colors stay the system defaults",
                colors.len()
            ));
        }
        colors.clear();
    } else if let Some(bytes) = car::write(&colors) {
        out.files.push(("Assets.car".to_string(), bytes));
        out.notes.push(
            "Assets.car holds colors only and is written by OpenIOS, not actool; an iPhone installer has rejected it, so the app may not install"
                .to_string(),
        );
    }
    let accent = settings.accent.as_deref().filter(|a| !a.is_empty());
    if let Some(accent) = accent.filter(|_| settings.write_car) {
        if colors.iter().any(|c| c.name == accent) {
            out.info.insert(
                "NSAccentColorName".into(),
                Plist::String(accent.to_string()),
            );
        } else {
            out.notes.push(format!(
                "the global accent color '{accent}' is not a usable color set; the accent stays the system blue"
            ));
        }
    }

    // Images, as loose PNG files.
    let mut image_names: Vec<&String> = Vec::new();
    for (name, dir) in &found.images {
        if image_names.contains(&name) {
            out.notes.push(format!(
                "image {name}: defined twice; the first one is used"
            ));
            continue;
        }
        image_names.push(name);
        loose_images(name, dir, &mut out);
    }

    // The app icon.
    if !settings.app_icon.is_empty() {
        match found
            .icons
            .iter()
            .find(|(name, _)| *name == settings.app_icon)
        {
            Some((name, dir)) => app_icon(name, dir, settings, &mut out),
            None => out.notes.push(format!(
                "app icon set '{}' is not in the asset catalogs; the generic icon stays",
                settings.app_icon
            )),
        }
    }
    for (name, _) in found.icons.iter().filter(|(n, _)| *n != settings.app_icon) {
        out.notes.push(format!(
            "app icon set {name} is not the app icon and is not compiled"
        ));
    }

    // Symbols.
    let any_symbol = !color_names.is_empty() || !image_names.is_empty();
    if settings.symbols && any_symbol {
        if settings.min_ios < 17 {
            out.notes.push(
                "asset symbols (Image(.logo), Color(.brand)) need a deployment target of iOS 17 or later; none are generated"
                    .to_string(),
            );
        } else {
            let colors: Vec<&String> = color_names.iter().collect();
            out.symbols =
                symbols_source(&colors, &image_names, settings.extensions, &mut out.notes);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("openios-assets-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn png(size: u32, alpha: u8) -> Vec<u8> {
        let mut pixmap = Pixmap::new(size, size).unwrap();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(200, 40, 40, alpha);
        let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, size as f32, size as f32).unwrap();
        pixmap.fill_rect(rect, &paint, Transform::identity(), None);
        pixmap.encode_png().unwrap()
    }

    fn settings() -> Settings {
        Settings {
            app_icon: "AppIcon".into(),
            accent: Some("AccentColor".into()),
            symbols: true,
            extensions: false,
            ipad: false,
            min_ios: 17,
            write_car: true,
        }
    }

    #[test]
    fn colors_are_skipped_while_the_car_writer_is_off() {
        let dir = Dir::new("car-off");
        dir.write(
            "A.xcassets/AccentColor.colorset/Contents.json",
            ACCENT.as_bytes(),
        );
        let mut s = settings();
        s.write_car = false;
        let out = compile(&[dir.0.join("A.xcassets")], &s);
        assert!(out.files.is_empty());
        assert!(!out.info.contains_key("NSAccentColorName"));
        assert!(out.notes.join("\n").contains("not compiled"));
    }

    const ACCENT: &str = r#"{ "colors": [
      { "color": { "color-space": "srgb", "components":
          { "alpha": "1.000", "blue": "0.702", "green": "0.569", "red": "0.000" } },
        "idiom": "universal" },
      { "appearances": [ { "appearance": "luminosity", "value": "dark" } ],
        "color": { "color-space": "srgb", "components":
          { "alpha": "1.000", "blue": "255", "green": "0xD1", "red": "0" } },
        "idiom": "universal" } ] }"#;

    const ICON: &str = r#"{ "images": [ { "filename": "big.png", "idiom": "universal",
        "platform": "ios", "size": "1024x1024" } ] }"#;

    fn files(out: &Output) -> Vec<&str> {
        out.files.iter().map(|(n, _)| n.as_str()).collect()
    }

    #[test]
    fn app_icon_is_resized_opaque_and_listed_in_the_plist() {
        let dir = Dir::new("icon");
        dir.write(
            "A.xcassets/AppIcon.appiconset/Contents.json",
            ICON.as_bytes(),
        );
        dir.write("A.xcassets/AppIcon.appiconset/big.png", &png(1024, 255));
        let out = compile(&[dir.0.join("A.xcassets")], &settings());
        assert_eq!(files(&out), ["AppIcon60x60@2x.png", "AppIcon60x60@3x.png"]);
        for (name, size) in [("AppIcon60x60@2x.png", 120), ("AppIcon60x60@3x.png", 180)] {
            let bytes = &out.files.iter().find(|(n, _)| n == name).unwrap().1;
            let pixmap = Pixmap::decode_png(bytes).unwrap();
            assert_eq!((pixmap.width(), pixmap.height()), (size, size));
            assert!(!has_alpha(&pixmap));
            // The red source survives the scaling.
            let p = pixmap.pixel(size / 2, size / 2).unwrap();
            assert!(p.red() > 190 && p.green() < 50, "{p:?}");
        }
        let icons = out
            .info
            .get("CFBundleIcons")
            .unwrap()
            .as_dictionary()
            .unwrap();
        let primary = icons["CFBundlePrimaryIcon"].as_dictionary().unwrap();
        assert_eq!(
            primary["CFBundleIconFiles"].as_array().unwrap()[0].as_string(),
            Some("AppIcon60x60")
        );
        assert!(!primary.contains_key("CFBundleIconName"));
        assert!(!out.info.contains_key("CFBundleIcons~ipad"));
    }

    #[test]
    fn app_icon_for_ipad_and_transparent_source_are_reported() {
        let dir = Dir::new("ipad");
        dir.write(
            "A.xcassets/AppIcon.appiconset/Contents.json",
            ICON.as_bytes(),
        );
        dir.write("A.xcassets/AppIcon.appiconset/big.png", &png(300, 128));
        let mut s = settings();
        s.ipad = true;
        let out = compile(&[dir.0.join("A.xcassets")], &s);
        assert_eq!(out.files.len(), 4);
        assert!(files(&out).contains(&"AppIcon83.5x83.5@2x~ipad.png"));
        assert!(out.notes.iter().any(|n| n.contains("transparent")));
        let ipad = out
            .info
            .get("CFBundleIcons~ipad")
            .unwrap()
            .as_dictionary()
            .unwrap();
        let list = ipad["CFBundlePrimaryIcon"].as_dictionary().unwrap()["CFBundleIconFiles"]
            .as_array()
            .unwrap();
        assert_eq!(list.len(), 2);
        let bytes = &out.files[0].1;
        assert!(!has_alpha(&Pixmap::decode_png(bytes).unwrap()));
    }

    #[test]
    fn exact_icon_entry_is_preferred_and_dark_variants_are_skipped() {
        let dir = Dir::new("exact");
        dir.write(
            "A.xcassets/AppIcon.appiconset/Contents.json",
            br#"{ "images": [
              { "filename": "big.png", "idiom": "universal", "size": "1024x1024" },
              { "filename": "d.png", "idiom": "universal", "size": "1024x1024",
                "appearances": [ { "appearance": "luminosity", "value": "dark" } ] },
              { "filename": "x.png", "idiom": "iphone", "size": "60x60", "scale": "2x" } ] }"#,
        );
        dir.write("A.xcassets/AppIcon.appiconset/big.png", &png(1024, 255));
        dir.write("A.xcassets/AppIcon.appiconset/x.png", &png(120, 255));
        let out = compile(&[dir.0.join("A.xcassets")], &settings());
        assert_eq!(out.files.len(), 2);
        assert!(out.notes.iter().any(|n| n.contains("dark and tinted")));
    }

    #[test]
    fn missing_icon_set_is_a_note() {
        let dir = Dir::new("noicon");
        dir.write("A.xcassets/Contents.json", b"{}");
        let out = compile(&[dir.0.join("A.xcassets")], &settings());
        assert!(out.files.is_empty());
        assert!(out.notes.iter().any(|n| n.contains("generic icon")));
    }

    #[test]
    fn symbols_follow_the_naming_rules() {
        let sym = |n: &str, k| symbol(n, k);
        assert_eq!(sym("AccentColor", Kind::Color).as_deref(), Some("accent"));
        assert_eq!(
            sym("LaunchBackground", Kind::Color).as_deref(),
            Some("launchBackground")
        );
        assert_eq!(
            sym("icon_home-24", Kind::Image).as_deref(),
            Some("iconHome24")
        );
        assert_eq!(sym("URLIcon", Kind::Image).as_deref(), Some("urlIcon"));
        assert_eq!(sym("1st", Kind::Image).as_deref(), Some("_1st"));
        assert_eq!(sym("GreenColor", Kind::Color).as_deref(), Some("green"));
        assert_eq!(sym("class", Kind::Image).as_deref(), Some("`class`"));
        assert_eq!(sym("Image", Kind::Image).as_deref(), Some("image"));
        assert_eq!(sym("Color", Kind::Color), None);
        assert_eq!(sym("---", Kind::Image), None);
    }

    #[test]
    fn symbols_file_has_the_memo_shape_and_namespaces() {
        let dir = Dir::new("symbols");
        dir.write(
            "A.xcassets/AccentColor.colorset/Contents.json",
            ACCENT.as_bytes(),
        );
        dir.write(
            "A.xcassets/Icons/Contents.json",
            br#"{ "properties": { "provides-namespace": true } }"#,
        );
        for set in ["logo", "Icons/home", "Icons/home_"] {
            let name = set.rsplit('/').next().unwrap();
            let path = format!(
                "A.xcassets/{}/{name}.imageset",
                set.rsplit_once('/').map_or("", |x| x.0)
            );
            let path = path.replace("//", "/");
            dir.write(
                &format!("{path}/Contents.json"),
                br#"{ "images": [ { "filename": "a.png", "idiom": "universal", "scale": "2x" } ] }"#,
            );
            dir.write(&format!("{path}/a.png"), &png(4, 255));
        }
        let mut s = settings();
        s.extensions = true;
        let out = compile(&[dir.0.join("A.xcassets")], &s);
        let text = out.symbols.unwrap();
        assert!(text.contains("import DeveloperToolsSupport"));
        assert!(text.contains(
            "static let accent = DeveloperToolsSupport.ColorResource(name: \"AccentColor\", bundle: resourceBundle)"
        ));
        assert!(
            text.contains("static let logo = DeveloperToolsSupport.ImageResource(name: \"logo\"")
        );
        assert!(text.contains("enum Icons {"));
        assert!(text.contains(
            "static let home = DeveloperToolsSupport.ImageResource(name: \"Icons/home\""
        ));
        assert!(text.contains("extension UIKit.UIColor { static var accent"));
        assert!(text.contains("extension UIKit.UIImage { static var logo"));
        // `Home` and `home` collide in the same namespace.
        assert!(
            out.notes.iter().any(|n| n.contains("already taken")),
            "{:?}",
            out.notes
        );
    }

    #[test]
    fn symbols_need_the_setting_and_ios_17() {
        let dir = Dir::new("nosymbols");
        dir.write(
            "A.xcassets/AccentColor.colorset/Contents.json",
            ACCENT.as_bytes(),
        );
        let mut s = settings();
        s.min_ios = 16;
        let out = compile(&[dir.0.join("A.xcassets")], &s);
        assert!(out.symbols.is_none());
        assert!(out.notes.iter().any(|n| n.contains("iOS 17")));
        s.min_ios = 17;
        s.symbols = false;
        assert!(compile(&[dir.0.join("A.xcassets")], &s).symbols.is_none());
    }

    #[test]
    fn images_are_copied_as_loose_pngs_by_asset_name() {
        let dir = Dir::new("images");
        dir.write(
            "A.xcassets/Cards/Contents.json",
            br#"{ "properties": { "provides-namespace": true } }"#,
        );
        dir.write(
            "A.xcassets/Cards/hero.imageset/Contents.json",
            br#"{ "images": [
              { "filename": "h1.png", "idiom": "universal", "scale": "1x" },
              { "filename": "h2.png", "idiom": "universal", "scale": "2x" },
              { "filename": "h3.png", "idiom": "universal", "scale": "3x" },
              { "filename": "dark.png", "idiom": "universal", "scale": "2x",
                "appearances": [ { "appearance": "luminosity", "value": "dark" } ] },
              { "filename": "p.jpg", "idiom": "universal" },
              { "filename": "pad.png", "idiom": "ipad", "scale": "2x" } ] }"#,
        );
        for f in ["h1.png", "h2.png", "h3.png", "dark.png", "pad.png"] {
            dir.write(&format!("A.xcassets/Cards/hero.imageset/{f}"), f.as_bytes());
        }
        let out = compile(&[dir.0.join("A.xcassets")], &settings());
        assert_eq!(
            files(&out),
            ["Cards/hero.png", "Cards/hero@2x.png", "Cards/hero@3x.png"]
        );
        assert_eq!(out.files[1].1, b"h2.png");
        let notes = out.notes.join("\n");
        assert!(notes.contains("dark.png is not shipped"), "{notes}");
        assert!(notes.contains("p.jpg is not a PNG"), "{notes}");
        assert!(notes.contains("ipad idiom"), "{notes}");
    }

    #[test]
    fn colors_make_a_car_and_the_accent_key() {
        let dir = Dir::new("colors");
        dir.write(
            "A.xcassets/AccentColor.colorset/Contents.json",
            ACCENT.as_bytes(),
        );
        let out = compile(&[dir.0.join("A.xcassets")], &settings());
        assert_eq!(files(&out), ["Assets.car"]);
        assert_eq!(
            out.info.get("NSAccentColorName").and_then(Plist::as_string),
            Some("AccentColor")
        );
        let car = &out.files[0].1;
        assert_eq!(&car[..8], b"BOMStore");
        // The int "255" and hex "0xD1" components of the dark entry parse.
        assert_eq!(component(&Value::from("0xD1")), Some(209.0 / 255.0));
        assert_eq!(component(&Value::from("255")), Some(1.0));
        assert_eq!(component(&Value::from("0.702")), Some(0.702));
    }

    #[test]
    fn unusable_accent_and_unsupported_assets_are_reported() {
        let dir = Dir::new("unsupported");
        dir.write("A.xcassets/Contents.json", b"{}");
        dir.write("A.xcassets/Sym.symbolset/Contents.json", b"{}");
        dir.write("A.xcassets/Data.dataset/Contents.json", b"{}");
        dir.write(
            "A.xcassets/P3.colorset/Contents.json",
            br#"{ "colors": [ { "idiom": "universal", "appearances": [
              { "appearance": "contrast", "value": "high" } ],
              "color": { "color-space": "srgb", "components":
              { "red": "0", "green": "0", "blue": "0", "alpha": "1" } } } ] }"#,
        );
        let mut s = settings();
        s.accent = Some("P3".into());
        let out = compile(&[dir.0.join("A.xcassets")], &s);
        let notes = out.notes.join("\n");
        assert!(notes.contains("Sym.symbolset"), "{notes}");
        assert!(notes.contains("Data.dataset"), "{notes}");
        assert!(notes.contains("appearance contrast"), "{notes}");
        assert!(notes.contains("accent"), "{notes}");
        assert!(out.files.is_empty());
        assert!(!out.info.contains_key("NSAccentColorName"));
    }
}
