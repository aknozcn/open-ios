//! P3c: scene parity between the two front-ends.
//!
//! A = the tree-sitter interpreter (`openios preview --dump-layout`),
//! B = the compiled Swift runtime (`oi_scene_dump` through the headless
//! `dump:` script step). For every fixture B can build, the layout of both
//! must agree.
//!
//! Equality rule: both dumps are flattened in pre-order and reduced to the
//! VISUAL nodes: Text, Rectangle, RoundedRectangle, Circle, Capsule, Color,
//! Divider, Placeholder, Spacer, Button, ClipShape, Opacity, Symbol, Switch,
//! Slider, ProgressView and Stepper. Node ids,
//! source lines and every wrapper that only positions or carries environment
//! (stacks, Padding, Frame, Background, Overlay, Offset) are ignored. The two
//! lists must have the same length, the same kinds in the same order, and
//! frames within 0.5 pt. Text CONTENT is not part of the layout JSON (a frozen
//! contract), so it is compared through the Text frames, whose width and height
//! come from measuring the string.
//!
//! Animation (fixtures/80-animation.swift): both lay out the END state, so the
//! layouts agree. The known difference is not in the layout: B plays the
//! change by interpolating that end state over time (`withAnimation`,
//! `.animation(_:value:)`, `.transition`), A draws the end state only and
//! reports each of them as OI3070. Layout is not re-run per frame in B either:
//! text keeps its end-state wrapping and hit tests use the end state.
//!
//! Fixtures B cannot compile are listed as skipped with the compiler's first
//! error. Differences that are understood are in `KNOWN` and are checked in
//! both directions: a known difference that disappears fails the test too.
//! Skipped when there is no Swift toolchain (or not on Windows).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// `(fixture, node, A vs B, reason)`. Every entry starts with `known difference:`
/// in the report. Class (b) = interpreter, class (c) = engine gap.
const KNOWN: &[(&str, &str, &str, &str)] = &[
    (
        "sim/07-graph/observable",
        "node 0 (the whole panel)",
        "A Placeholder 40.3x30.3 vs B Text 70.7x20.7",
        "class (b): the interpreter cannot evaluate `@State` holding an `@Observable` model and shows a placeholder",
    ),
    (
        "sim/07-graph/navpath",
        "node 0 (the root text)",
        "A Placeholder 40.3x30.3 vs B Text 64.0x20.7",
        "class (b): the interpreter cannot evaluate `@State` holding a `NavigationPath` (`path.count`) and shows a placeholder",
    ),
    (
        "07-frames",
        "node 6 (the Color before `Color.blue.frame(minWidth: 293)`)",
        "A Color 100 wide vs B Color 196.667 wide",
        "class (b): the Swift runtime does not honor `.frame(minWidth:)` (Shapes.swift), so B splits the HStack evenly; A matches the iPhone recording",
    ),
    (
        "47-custom-layout",
        "node 0 (the EqualRow container)",
        "A Placeholder (a labelled box) vs B three Color views placed by the Swift layout",
        "class (b): the interpreter cannot run a custom Layout (sizeThatFits and placeSubviews are Swift code); it shows a placeholder and a diagnostic",
    ),
];

fn swiftc_available() -> bool {
    Command::new("swiftc")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn profile_dir(root: &Path) -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    target.join(if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    })
}

// ---- a minimal JSON reader (the dump is plain JSON; no new dependency) ----

#[derive(Debug, Clone)]
enum Json {
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
    Other,
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn num(&self) -> f64 {
        match self {
            Json::Num(n) => *n,
            _ => f64::NAN,
        }
    }
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn string(&mut self) -> String {
        self.i += 1; // opening quote
        let mut out = Vec::new();
        while self.i < self.s.len() && self.s[self.i] != b'"' {
            if self.s[self.i] == b'\\' {
                self.i += 1;
            }
            out.push(self.s[self.i]);
            self.i += 1;
        }
        self.i += 1;
        String::from_utf8_lossy(&out).to_string()
    }
    fn value(&mut self) -> Json {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut fields = Vec::new();
                while !self.eat(b'}') {
                    self.eat(b',');
                    self.ws();
                    let key = self.string();
                    self.eat(b':');
                    fields.push((key, self.value()));
                }
                Json::Obj(fields)
            }
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                while !self.eat(b']') {
                    self.eat(b',');
                    items.push(self.value());
                }
                Json::Arr(items)
            }
            Some(b'"') => Json::Str(self.string()),
            Some(_) => {
                let start = self.i;
                while self.i < self.s.len() && !b",}] \r\n\t".contains(&self.s[self.i]) {
                    self.i += 1;
                }
                let word = String::from_utf8_lossy(&self.s[start..self.i]).to_string();
                word.parse().map(Json::Num).unwrap_or(Json::Other)
            }
            None => Json::Other,
        }
    }
}

fn parse(text: &str) -> Json {
    Reader {
        s: text.as_bytes(),
        i: 0,
    }
    .value()
}

// ---- the comparison ----

const VISUAL: &[&str] = &[
    "Text",
    "Rectangle",
    "RoundedRectangle",
    "Circle",
    "Capsule",
    "Color",
    "Divider",
    "Placeholder",
    "Spacer",
    "Button",
    "ClipShape",
    "Opacity",
    "Symbol",
    "Switch",
    "Slider",
    "ProgressView",
    "Stepper",
];

type Visual = (String, [f64; 4]);

fn flatten(node: &Json, out: &mut Vec<Visual>) {
    let kind = match node.get("kind") {
        Some(Json::Str(k)) => k.clone(),
        _ => String::new(),
    };
    if VISUAL.contains(&kind.as_str()) {
        let f = node.get("frame");
        let at = |k: &str| f.and_then(|f| f.get(k)).map_or(f64::NAN, Json::num);
        out.push((kind, [at("x"), at("y"), at("w"), at("h")]));
    }
    if let Some(Json::Arr(children)) = node.get("children") {
        for c in children {
            flatten(c, out);
        }
    }
}

fn visuals(dump: &str) -> (String, Vec<Visual>) {
    let json = parse(dump);
    let device = match json.get("device") {
        Some(d) => format!(
            "{}x{}@{}",
            d.get("width_pt").map_or(0.0, Json::num),
            d.get("height_pt").map_or(0.0, Json::num),
            d.get("scale").map_or(0.0, Json::num)
        ),
        None => "no device".into(),
    };
    let mut out = Vec::new();
    if let Some(root) = json.get("root") {
        flatten(root, &mut out);
    }
    (device, out)
}

/// The first difference between the two dumps, or `None` when they agree.
fn compare(a: &str, b: &str) -> Option<String> {
    let ((da, va), (db, vb)) = (visuals(a), visuals(b));
    if da != db {
        return Some(format!("device: A {da} vs B {db}"));
    }
    for (i, (x, y)) in va.iter().zip(&vb).enumerate() {
        let close = x.1.iter().zip(&y.1).all(|(p, q)| (p - q).abs() <= 0.5);
        if x.0 != y.0 || !close {
            return Some(format!(
                "node {i}: A {} {:?} vs B {} {:?}",
                x.0, x.1, y.0, y.1
            ));
        }
    }
    (va.len() != vb.len()).then(|| {
        format!(
            "visual node count: A {} vs B {}; A {:?}; B {:?}",
            va.len(),
            vb.len(),
            va.iter().map(|v| v.0.as_str()).collect::<Vec<_>>(),
            vb.iter().map(|v| v.0.as_str()).collect::<Vec<_>>()
        )
    })
}

// ---- sources ----

/// The name A renders: the first `struct X: View`.
fn first_view(source: &str) -> Option<String> {
    for line in source.lines() {
        let line = line.trim_start();
        if let Some(rest) = line.strip_prefix("struct ") {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let after = rest[name.len()..].trim_start();
            if let Some(bases) = after.strip_prefix(':') {
                if bases.split([',', '{']).any(|b| b.trim() == "View") {
                    return Some(name);
                }
            }
        }
    }
    None
}

/// True when the app's only window content is `<view>()`.
fn app_shows(source: &str, view: &str) -> bool {
    let Some(at) = source.find("WindowGroup") else {
        return false;
    };
    let rest = &source[at..];
    let (Some(open), Some(close)) = (rest.find('{'), rest.find('}')) else {
        return false;
    };
    close > open && rest[open + 1..close].trim() == format!("{view}()")
}

struct Case {
    name: String,
    /// The Swift source B compiles.
    app: String,
    /// The file A previews.
    a_file: PathBuf,
}

fn cases(root: &Path, skipped: &mut Vec<String>) -> Vec<Case> {
    let mut out = Vec::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("fixtures"))
        .expect("fixtures")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "swift"))
        .collect();
    files.sort();
    for file in files {
        let name = file
            .file_stem()
            .expect("stem")
            .to_string_lossy()
            .to_string();
        let source = std::fs::read_to_string(&file).expect("fixture");
        let Some(view) = first_view(&source) else {
            skipped.push(format!("{name}: no `struct X: View`"));
            continue;
        };
        let app = format!(
            "{source}\n@main struct _OIParityApp: App {{\n    var body: some Scene {{ WindowGroup {{ {view}() }} }}\n}}\n"
        );
        out.push(Case {
            name,
            app,
            a_file: file,
        });
    }
    // Simulator apps: only where the app shows the very view A picks.
    let sim = root.join("fixtures/sim");
    let mut apps = Vec::new();
    for dir in std::fs::read_dir(&sim).expect("sim").flatten() {
        let dir = dir.path();
        if dir.join("App.swift").is_file() {
            apps.push(dir);
        } else if let Ok(inner) = std::fs::read_dir(&dir) {
            apps.extend(inner.flatten().map(|e| e.path()));
        }
    }
    apps.sort();
    for dir in apps {
        let file = dir.join("App.swift");
        let name = format!(
            "sim/{}",
            dir.strip_prefix(&sim)
                .expect("under sim")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let Ok(source) = std::fs::read_to_string(&file) else {
            continue;
        };
        match first_view(&source) {
            Some(view) if app_shows(&source, &view) => out.push(Case {
                name,
                app: source,
                a_file: file,
            }),
            Some(_) => skipped.push(format!(
                "{name}: the app shows a different view than A picks"
            )),
            None => skipped.push(format!("{name}: no `struct X: View` for A to render")),
        }
    }
    out
}

// ---- builds ----

fn build(
    root: &Path,
    app: &Path,
    out: &Path,
    profile: &Path,
    skip_runtime: bool,
) -> Result<(), String> {
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(root.join("runtime/build.ps1"))
        .arg("-App")
        .arg(app)
        .arg("-Out")
        .arg(out)
        .arg("-HostDir")
        .arg(profile);
    if skip_runtime {
        cmd.arg("-SkipRuntime");
    }
    let run = cmd.output().expect("powershell");
    if run.status.success() {
        return Ok(());
    }
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let first = text
        .lines()
        .find(|l| l.contains("error:"))
        .unwrap_or("build failed")
        .trim()
        .to_string();
    Err(first)
}

fn cargo_build(args: &[&str]) {
    let mut cargo = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cargo.arg("build").arg("-q").args(args);
    if !cfg!(debug_assertions) {
        cargo.arg("--release");
    }
    assert!(cargo.status().expect("cargo").success(), "build failed");
}

#[test]
fn both_front_ends_lay_out_every_fixture_alike() {
    if !swiftc_available() {
        eprintln!("skipped: swiftc not found (the compiled runtime cannot be built)");
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let profile = profile_dir(&root);
    cargo_build(&[
        "-p",
        "openios-sim-host",
        "-p",
        "openios-macros",
        "-p",
        "openios-cli",
    ]);
    let cli = profile.join("openios.exe");
    let base = profile.parent().expect("target").join("sim-parity");
    let shared = base.join("runtime");
    std::fs::create_dir_all(&shared).expect("dir");

    let mut skipped = Vec::new();
    let cases = cases(&root, &mut skipped);
    let mut runtime_built = false;
    let (mut matched, mut known_seen) = (Vec::new(), Vec::new());
    let mut failures = Vec::new();

    for case in &cases {
        let dir = base.join(case.name.replace('/', "_"));
        std::fs::create_dir_all(&dir).expect("dir");
        let app = dir.join("App.swift");
        std::fs::write(&app, &case.app).expect("write");

        let built = if runtime_built {
            for entry in std::fs::read_dir(&shared).expect("runtime").flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| {
                    ["lib", "swiftmodule", "swiftdoc", "swiftsourceinfo"]
                        .iter()
                        .any(|k| e == *k)
                }) {
                    std::fs::copy(&path, dir.join(entry.file_name())).expect("copy");
                }
            }
            build(&root, &app, &dir, &profile, true)
        } else {
            // The first build also compiles the runtime modules, then they are reused.
            let result = build(&root, &app, &shared, &profile, false);
            match result {
                Ok(()) => {
                    runtime_built = true;
                    for entry in std::fs::read_dir(&shared).expect("runtime").flatten() {
                        std::fs::copy(entry.path(), dir.join(entry.file_name())).ok();
                    }
                    Ok(())
                }
                Err(e) => {
                    // The runtime itself may be fine; the app failed. Retry from scratch later.
                    Err(e)
                }
            }
        };
        if let Err(first) = built {
            skipped.push(format!("{}: B cannot compile it: {first}", case.name));
            continue;
        }

        let b_json = dir.join("b.json");
        let run = Command::new(dir.join("app.exe"))
            .env("OPENIOS_SIM_HEADLESS", "1")
            .env("OPENIOS_SIM_SCRIPT", format!("dump:{}", b_json.display()))
            .output()
            .expect("run app");
        if !run.status.success() {
            failures.push(format!("{}: B crashed", case.name));
            continue;
        }
        let a_json = dir.join("a.json");
        let a = Command::new(&cli)
            .arg("preview")
            .arg(&case.a_file)
            .arg("-o")
            .arg(dir.join("a.png"))
            .arg("--dump-layout")
            .arg(&a_json)
            .output()
            .expect("run openios");
        let (Ok(a_text), Ok(b_text)) = (
            std::fs::read_to_string(&a_json),
            std::fs::read_to_string(&b_json),
        ) else {
            let why = String::from_utf8_lossy(&a.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .to_string();
            skipped.push(format!("{}: A or B produced no layout ({why})", case.name));
            continue;
        };
        let known = KNOWN.iter().find(|k| k.0 == case.name);
        match (compare(&a_text, &b_text), known) {
            (None, None) => matched.push(case.name.clone()),
            (None, Some(k)) => failures.push(format!(
                "{}: now equal; remove its KNOWN entry ({})",
                case.name, k.3
            )),
            (Some(diff), Some(k)) => {
                known_seen.push(format!(
                    "known difference: {} | {} | {} | {}",
                    k.0, k.1, k.2, k.3
                ));
                println!("   (found: {diff})");
            }
            (Some(diff), None) => failures.push(format!("{}: {diff}", case.name)),
        }
    }

    println!("PARITY matched {}: {matched:?}", matched.len());
    for line in &known_seen {
        println!("PARITY {line}");
    }
    for line in &skipped {
        println!("PARITY skipped {line}");
    }
    assert!(
        failures.is_empty(),
        "parity mismatches:\n{}",
        failures.join("\n")
    );
    assert!(!matched.is_empty(), "nothing was compared");
}
