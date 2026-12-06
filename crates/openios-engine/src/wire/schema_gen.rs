//! Generator for the scene wire code. Reads `schema/scene.schema` and emits
//! the Rust codec and the Swift encoder. It is compiled into the unit tests
//! (to check that the checked-in files are current) and into the
//! `gen_scene_wire` example (to write them). Std only.

use std::fmt::Write;

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    U8,
    U16,
    U32,
    U64,
    F32,
    Bool,
    String,
    Usize,
    Opt(Box<Ty>),
    List(Box<Ty>),
    Named(String),
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
}

#[derive(Debug, Clone)]
pub enum Payload {
    Unit,
    Tuple(Ty),
    Fields(Vec<Field>),
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub tag: u8,
    pub name: String,
    pub payload: Payload,
}

#[derive(Debug, Clone)]
pub enum Body {
    Struct(Vec<Field>),
    Union(Vec<Variant>),
}

#[derive(Debug, Clone)]
pub struct Decl {
    pub name: String,
    pub rust: String,
    pub body: Body,
}

#[derive(Debug, Clone)]
pub struct Schema {
    pub version: u32,
    pub decls: Vec<Decl>,
}

// ---------------------------------------------------------------- parsing

fn lex(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '#' {
            while chars.next_if(|&c| c != '\n').is_some() {}
        } else if "{}(),:?[]".contains(c) {
            tokens.push(c.to_string());
            chars.next();
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                let in_path = word.starts_with("rust=") && c == ':';
                if c.is_whitespace() || (!in_path && "{}(),:?[]#".contains(c)) {
                    break;
                }
                word.push(c);
                chars.next();
            }
            tokens.push(word);
        }
    }
    tokens
}

struct Parser {
    tokens: Vec<String>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.at).map(String::as_str)
    }

    fn next(&mut self) -> Result<String, String> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token.ok_or_else(|| "unexpected end of schema".to_string())
    }

    fn expect(&mut self, want: &str) -> Result<(), String> {
        let got = self.next()?;
        if got == want {
            Ok(())
        } else {
            Err(format!("expected `{want}`, found `{got}`"))
        }
    }

    fn eat(&mut self, want: &str) -> bool {
        if self.peek() == Some(want) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn ty(&mut self) -> Result<Ty, String> {
        let mut ty = if self.eat("[") {
            let inner = self.ty()?;
            self.expect("]")?;
            Ty::List(Box::new(inner))
        } else {
            match self.next()?.as_str() {
                "u8" => Ty::U8,
                "u16" => Ty::U16,
                "u32" => Ty::U32,
                "u64" => Ty::U64,
                "f32" => Ty::F32,
                "bool" => Ty::Bool,
                "string" => Ty::String,
                "usize" => Ty::Usize,
                other => Ty::Named(other.to_string()),
            }
        };
        while self.eat("?") {
            ty = Ty::Opt(Box::new(ty));
        }
        Ok(ty)
    }

    fn fields(&mut self) -> Result<Vec<Field>, String> {
        self.expect("{")?;
        let mut fields = Vec::new();
        while !self.eat("}") {
            let name = self.next()?;
            self.expect(":")?;
            let ty = self.ty()?;
            fields.push(Field { name, ty });
            self.eat(",");
        }
        Ok(fields)
    }

    fn decl(&mut self, keyword: &str) -> Result<Decl, String> {
        let name = self.next()?;
        let rust = self
            .next()?
            .strip_prefix("rust=")
            .map(str::to_string)
            .ok_or_else(|| format!("`{name}` needs rust=<path>"))?;
        let body = if keyword == "struct" {
            Body::Struct(self.fields()?)
        } else {
            self.expect("{")?;
            let mut variants = Vec::new();
            while !self.eat("}") {
                let tag_text = self.next()?;
                let tag: u8 = tag_text
                    .parse()
                    .map_err(|_| format!("bad tag `{tag_text}` in `{name}`"))?;
                let variant = self.next()?;
                let payload = if self.eat("(") {
                    let ty = self.ty()?;
                    self.expect(")")?;
                    Payload::Tuple(ty)
                } else if self.peek() == Some("{") {
                    Payload::Fields(self.fields()?)
                } else {
                    Payload::Unit
                };
                if variants.iter().any(|v: &Variant| v.tag == tag) {
                    return Err(format!("tag {tag} used twice in `{name}`"));
                }
                variants.push(Variant {
                    tag,
                    name: variant,
                    payload,
                });
            }
            Body::Union(variants)
        };
        Ok(Decl { name, rust, body })
    }
}

pub fn parse(text: &str) -> Result<Schema, String> {
    let mut parser = Parser {
        tokens: lex(text),
        at: 0,
    };
    let mut version = None;
    let mut decls: Vec<Decl> = Vec::new();
    while let Some(keyword) = parser.peek().map(str::to_string) {
        parser.at += 1;
        match keyword.as_str() {
            "version" => {
                let n = parser.next()?;
                version = Some(n.parse().map_err(|_| format!("bad version `{n}`"))?);
            }
            "struct" | "union" => decls.push(parser.decl(&keyword)?),
            other => return Err(format!("unexpected `{other}`")),
        }
    }
    let schema = Schema {
        version: version.ok_or("the schema has no version")?,
        decls,
    };
    schema.check()?;
    Ok(schema)
}

impl Schema {
    fn find(&self, name: &str) -> Option<&Decl> {
        self.decls.iter().find(|d| d.name == name)
    }

    /// Every named type exists and is declared before it is used.
    fn check(&self) -> Result<(), String> {
        for (index, decl) in self.decls.iter().enumerate() {
            let mut used = Vec::new();
            match &decl.body {
                Body::Struct(fields) => fields.iter().for_each(|f| collect(&f.ty, &mut used)),
                Body::Union(variants) => {
                    for v in variants {
                        match &v.payload {
                            Payload::Unit => {}
                            Payload::Tuple(ty) => collect(ty, &mut used),
                            Payload::Fields(fields) => {
                                fields.iter().for_each(|f| collect(&f.ty, &mut used))
                            }
                        }
                    }
                }
            }
            for name in used {
                if !self.decls[..index].iter().any(|d| d.name == name) {
                    return Err(format!("`{}` uses `{name}` before declaring it", decl.name));
                }
            }
        }
        Ok(())
    }

    /// The fewest bytes a value of `ty` takes on the wire.
    fn min_size(&self, ty: &Ty) -> usize {
        match ty {
            Ty::U8 | Ty::Bool | Ty::Opt(_) => 1,
            Ty::U16 => 2,
            Ty::U32 | Ty::F32 | Ty::Usize | Ty::String | Ty::List(_) => 4,
            Ty::U64 => 8,
            Ty::Named(name) => match self.find(name).map(|d| &d.body) {
                Some(Body::Struct(fields)) => fields.iter().map(|f| self.min_size(&f.ty)).sum(),
                Some(Body::Union(variants)) => {
                    1 + variants
                        .iter()
                        .map(|v| self.payload_min(&v.payload))
                        .min()
                        .unwrap_or(0)
                }
                None => 0,
            },
        }
    }

    fn payload_min(&self, payload: &Payload) -> usize {
        match payload {
            Payload::Unit => 0,
            Payload::Tuple(ty) => self.min_size(ty),
            Payload::Fields(fields) => fields.iter().map(|f| self.min_size(&f.ty)).sum(),
        }
    }
}

fn collect(ty: &Ty, used: &mut Vec<String>) {
    match ty {
        Ty::Named(name) => used.push(name.clone()),
        Ty::Opt(inner) | Ty::List(inner) => collect(inner, used),
        _ => {}
    }
}

// ------------------------------------------------------------------ names

fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// `view_name` -> `viewName`.
fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in name.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// `ZStack` -> `zStack`, `Text` -> `text`.
fn lower_first(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

const SWIFT_KEYWORDS: &[&str] = &[
    "default",
    "in",
    "is",
    "as",
    "if",
    "else",
    "for",
    "while",
    "do",
    "let",
    "var",
    "func",
    "class",
    "struct",
    "enum",
    "case",
    "switch",
    "return",
    "self",
    "super",
    "init",
    "true",
    "false",
    "nil",
    "repeat",
    "import",
    "extension",
    "protocol",
    "static",
    "subscript",
    "operator",
    "where",
    "guard",
    "defer",
    "break",
    "continue",
    "fallthrough",
    "throw",
    "throws",
    "try",
    "catch",
    "internal",
    "private",
    "public",
    "open",
    "Type",
    "Protocol",
];

fn swift_ident(name: &str) -> String {
    if SWIFT_KEYWORDS.contains(&name) {
        format!("`{name}`")
    } else {
        name.to_string()
    }
}

// ------------------------------------------------------------------- Rust

const RUST_HEADER: &str =
    "// @generated by `cargo run -p openios-engine --example gen_scene_wire`\n\
// from crates/openios-engine/schema/scene.schema. Generated, do not edit.\n\n";

fn rust_prim(ty: &Ty) -> Option<&'static str> {
    Some(match ty {
        Ty::U8 => "u8",
        Ty::U16 => "u16",
        Ty::U32 => "u32",
        Ty::U64 => "u64",
        Ty::F32 => "f32",
        Ty::Bool => "bool",
        Ty::Usize => "usize",
        _ => return None,
    })
}

/// The value behind `x`, which is a `&T` expression.
fn deref(x: &str) -> String {
    match x.strip_prefix('&') {
        Some(place) => place.to_string(),
        None => format!("*{x}"),
    }
}

/// `x` as a place that methods can be called on.
fn place(x: &str) -> &str {
    x.strip_prefix('&').unwrap_or(x)
}

/// Statements that write `x`, which is a `&T`.
fn rust_enc(ty: &Ty, x: &str, depth: usize, out: &mut String, pad: &str) {
    match ty {
        Ty::String => {
            let _ = writeln!(out, "{pad}w.string({x})?;");
        }
        Ty::Usize => {
            let _ = writeln!(out, "{pad}w.usize({})?;", deref(x));
        }
        Ty::Named(name) => {
            let _ = writeln!(out, "{pad}encode_{}(w, {x})?;", snake(name));
        }
        Ty::Opt(inner) => {
            let v = format!("o{depth}");
            let _ = writeln!(out, "{pad}match {x} {{");
            let _ = writeln!(out, "{pad}    Some({v}) => {{");
            let _ = writeln!(out, "{pad}        w.u8(1);");
            rust_enc(inner, &v, depth + 1, out, &format!("{pad}        "));
            let _ = writeln!(out, "{pad}    }}");
            let _ = writeln!(out, "{pad}    None => w.u8(0),");
            let _ = writeln!(out, "{pad}}}");
        }
        Ty::List(inner) => {
            let v = format!("i{depth}");
            let _ = writeln!(out, "{pad}w.count({}.len())?;", place(x));
            let _ = writeln!(out, "{pad}for {v} in {}.iter() {{", place(x));
            rust_enc(inner, &v, depth + 1, out, &format!("{pad}    "));
            let _ = writeln!(out, "{pad}}}");
        }
        prim => {
            let name = rust_prim(prim).unwrap_or("u8");
            let _ = writeln!(out, "{pad}w.{name}({});", deref(x));
        }
    }
}

/// An expression that reads a value, ending in `?` where it can fail.
fn rust_dec(schema: &Schema, ty: &Ty) -> String {
    match ty {
        Ty::String => "r.string()?".into(),
        Ty::Named(name) => format!("decode_{}(r)?", snake(name)),
        Ty::Opt(inner) => format!(
            "if r.bool()? {{ Some({}) }} else {{ None }}",
            rust_dec(schema, inner)
        ),
        Ty::List(inner) => format!(
            "{{ let n = r.count({})?; let mut items = Vec::with_capacity(n); \
             for _ in 0..n {{ items.push({}); }} items }}",
            schema.min_size(inner),
            rust_dec(schema, inner)
        ),
        prim => format!("r.{}()?", rust_prim(prim).unwrap_or("u8")),
    }
}

pub fn rust(schema: &Schema) -> String {
    let mut out = String::from(RUST_HEADER);
    out.push_str("#![allow(clippy::all)]\n\n");
    out.push_str("use super::{Reader, WireError, Writer};\n\n");
    let _ = writeln!(out, "pub const VERSION: u32 = {};\n", schema.version);
    for decl in &schema.decls {
        let snake = snake(&decl.name);
        let path = &decl.rust;
        let _ = writeln!(
            out,
            "pub fn encode_{snake}(w: &mut Writer, v: &{path}) -> Result<(), WireError> {{"
        );
        match &decl.body {
            Body::Struct(fields) => {
                for f in fields {
                    rust_enc(&f.ty, &format!("&v.{}", f.name), 0, &mut out, "    ");
                }
            }
            Body::Union(variants) => {
                out.push_str("    match v {\n");
                for v in variants {
                    let tag = v.tag;
                    let name = &v.name;
                    match &v.payload {
                        Payload::Unit => {
                            let _ = writeln!(out, "        {path}::{name} => w.u8({tag}),");
                        }
                        Payload::Tuple(ty) => {
                            let _ = writeln!(out, "        {path}::{name}(f0) => {{");
                            let _ = writeln!(out, "            w.u8({tag});");
                            rust_enc(ty, "f0", 0, &mut out, "            ");
                            out.push_str("        }\n");
                        }
                        Payload::Fields(fields) => {
                            let binds: Vec<String> = fields
                                .iter()
                                .map(|f| format!("{0}: f_{0}", f.name))
                                .collect();
                            let _ = writeln!(
                                out,
                                "        {path}::{name} {{ {} }} => {{",
                                binds.join(", ")
                            );
                            let _ = writeln!(out, "            w.u8({tag});");
                            for f in fields {
                                rust_enc(
                                    &f.ty,
                                    &format!("f_{}", f.name),
                                    0,
                                    &mut out,
                                    "            ",
                                );
                            }
                            out.push_str("        }\n");
                        }
                    }
                }
                out.push_str("    }\n");
            }
        }
        out.push_str("    Ok(())\n}\n\n");

        let _ = writeln!(
            out,
            "pub fn decode_{snake}(r: &mut Reader) -> Result<{path}, WireError> {{"
        );
        match &decl.body {
            Body::Struct(fields) => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|f| format!("{}: {}", f.name, rust_dec(schema, &f.ty)))
                    .collect();
                let _ = writeln!(out, "    Ok({path} {{ {} }})", parts.join(", "));
            }
            Body::Union(variants) => {
                out.push_str("    Ok(match r.u8()? {\n");
                for v in variants {
                    let tag = v.tag;
                    let name = &v.name;
                    match &v.payload {
                        Payload::Unit => {
                            let _ = writeln!(out, "        {tag} => {path}::{name},");
                        }
                        Payload::Tuple(ty) => {
                            let _ = writeln!(
                                out,
                                "        {tag} => {path}::{name}({}),",
                                rust_dec(schema, ty)
                            );
                        }
                        Payload::Fields(fields) => {
                            let parts: Vec<String> = fields
                                .iter()
                                .map(|f| format!("{}: {}", f.name, rust_dec(schema, &f.ty)))
                                .collect();
                            let _ = writeln!(
                                out,
                                "        {tag} => {path}::{name} {{ {} }},",
                                parts.join(", ")
                            );
                        }
                    }
                }
                let _ = writeln!(
                    out,
                    "        tag => return Err(WireError::UnknownTag {{ ty: \"{}\", tag }}),",
                    decl.name
                );
                out.push_str("    })\n");
            }
        }
        out.push_str("}\n\n");
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

// ------------------------------------------------------------------ Swift

const SWIFT_HEADER: &str =
    "// @generated by `cargo run -p openios-engine --example gen_scene_wire`\n\
// from crates/openios-engine/schema/scene.schema. Generated, do not edit.\n\n\
import Foundation\n\n";

fn swift_type(ty: &Ty) -> String {
    match ty {
        Ty::U8 => "UInt8".into(),
        Ty::U16 => "UInt16".into(),
        Ty::U32 | Ty::Usize => "UInt32".into(),
        Ty::U64 => "UInt64".into(),
        Ty::F32 => "Float".into(),
        Ty::Bool => "Bool".into(),
        Ty::String => "String".into(),
        Ty::Opt(inner) => format!("{}?", swift_type(inner)),
        Ty::List(inner) => format!("[{}]", swift_type(inner)),
        Ty::Named(name) => format!("Wire{name}"),
    }
}

/// Statements that write the Swift expression `x`.
fn swift_enc(ty: &Ty, x: &str, depth: usize, out: &mut String, pad: &str) {
    match ty {
        Ty::U8 => {
            let _ = writeln!(out, "{pad}putU8({x})");
        }
        Ty::U16 => {
            let _ = writeln!(out, "{pad}putU16({x})");
        }
        Ty::U32 | Ty::Usize => {
            let _ = writeln!(out, "{pad}putU32({x})");
        }
        Ty::U64 => {
            let _ = writeln!(out, "{pad}putU64({x})");
        }
        Ty::F32 => {
            let _ = writeln!(out, "{pad}putF32({x})");
        }
        Ty::Bool => {
            let _ = writeln!(out, "{pad}putBool({x})");
        }
        Ty::String => {
            let _ = writeln!(out, "{pad}putString({x})");
        }
        Ty::Named(_) => {
            let _ = writeln!(out, "{pad}put({x})");
        }
        Ty::Opt(inner) => {
            let v = format!("o{depth}");
            let _ = writeln!(out, "{pad}if let {v} = {x} {{");
            let _ = writeln!(out, "{pad}    putU8(1)");
            swift_enc(inner, &v, depth + 1, out, &format!("{pad}    "));
            let _ = writeln!(out, "{pad}}} else {{");
            let _ = writeln!(out, "{pad}    putU8(0)");
            let _ = writeln!(out, "{pad}}}");
        }
        Ty::List(inner) => {
            let v = format!("i{depth}");
            let _ = writeln!(out, "{pad}putU32(UInt32(truncatingIfNeeded: {x}.count))");
            let _ = writeln!(out, "{pad}for {v} in {x} {{");
            swift_enc(inner, &v, depth + 1, out, &format!("{pad}    "));
            let _ = writeln!(out, "{pad}}}");
        }
    }
}

fn swift_fields(fields: &[Field]) -> String {
    fields
        .iter()
        .map(|f| format!("{}: {}", swift_ident(&camel(&f.name)), swift_type(&f.ty)))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn swift(schema: &Schema) -> String {
    let mut out = String::from(SWIFT_HEADER);
    for decl in &schema.decls {
        let name = format!("Wire{}", decl.name);
        match &decl.body {
            Body::Struct(fields) => {
                let _ = writeln!(out, "struct {name}: Equatable {{");
                for f in fields {
                    let _ = writeln!(
                        out,
                        "    var {}: {}",
                        swift_ident(&camel(&f.name)),
                        swift_type(&f.ty)
                    );
                }
                out.push_str("}\n\n");
            }
            Body::Union(variants) => {
                let _ = writeln!(out, "enum {name}: Equatable {{");
                for v in variants {
                    let case = swift_ident(&lower_first(&v.name));
                    match &v.payload {
                        Payload::Unit => {
                            let _ = writeln!(out, "    case {case}");
                        }
                        Payload::Tuple(ty) => {
                            let _ = writeln!(out, "    case {case}({})", swift_type(ty));
                        }
                        Payload::Fields(fields) => {
                            let _ = writeln!(out, "    case {case}({})", swift_fields(fields));
                        }
                    }
                }
                out.push_str("}\n\n");
            }
        }
    }

    out.push_str(
        "/// Builds one scene transaction: append ops, then take `finished()`.\n\
/// Pass the bytes to `oi_scene_commit`.\n\
struct SceneWriter {\n\
    static let version: UInt32 = ",
    );
    let _ = writeln!(out, "{}\n", schema.version);
    out.push_str(
        "    private var bytes: [UInt8] = [0x4F, 0x49, 0x53, 0x43]\n\
    private var opCount: UInt32 = 0\n\n\
    init() {\n\
        putU32(SceneWriter.version)\n\
        putU32(0)\n\
    }\n\n\
    /// Appends one operation.\n\
    mutating func append(_ op: WireOp) {\n\
        opCount += 1\n\
        put(op)\n\
    }\n\n\
    /// The buffer with the final operation count.\n\
    func finished() -> [UInt8] {\n\
        var out = bytes\n\
        for i in 0..<4 {\n\
            out[8 + i] = UInt8(truncatingIfNeeded: opCount >> UInt32(8 * i))\n\
        }\n\
        return out\n\
    }\n\n\
    private mutating func putU8(_ v: UInt8) { bytes.append(v) }\n\
    private mutating func putBool(_ v: Bool) { bytes.append(v ? 1 : 0) }\n\
    private mutating func putU16(_ v: UInt16) {\n\
        for i in 0..<2 { bytes.append(UInt8(truncatingIfNeeded: v >> UInt16(8 * i))) }\n\
    }\n\
    private mutating func putU32(_ v: UInt32) {\n\
        for i in 0..<4 { bytes.append(UInt8(truncatingIfNeeded: v >> UInt32(8 * i))) }\n\
    }\n\
    private mutating func putU64(_ v: UInt64) {\n\
        for i in 0..<8 { bytes.append(UInt8(truncatingIfNeeded: v >> UInt64(8 * i))) }\n\
    }\n\
    private mutating func putF32(_ v: Float) { putU32(v.bitPattern) }\n\
    private mutating func putString(_ v: String) {\n\
        let utf8 = Array(v.utf8)\n\
        putU32(UInt32(truncatingIfNeeded: utf8.count))\n\
        bytes.append(contentsOf: utf8)\n\
    }\n",
    );
    for decl in &schema.decls {
        let name = format!("Wire{}", decl.name);
        let _ = writeln!(out, "\n    private mutating func put(_ v: {name}) {{");
        match &decl.body {
            Body::Struct(fields) => {
                for f in fields {
                    swift_enc(
                        &f.ty,
                        &format!("v.{}", swift_ident(&camel(&f.name))),
                        0,
                        &mut out,
                        "        ",
                    );
                }
            }
            Body::Union(variants) => {
                out.push_str("        switch v {\n");
                for v in variants {
                    let case = swift_ident(&lower_first(&v.name));
                    let tag = v.tag;
                    match &v.payload {
                        Payload::Unit => {
                            let _ = writeln!(out, "        case .{case}:");
                            let _ = writeln!(out, "            putU8({tag})");
                        }
                        Payload::Tuple(ty) => {
                            let _ = writeln!(out, "        case .{case}(let f0):");
                            let _ = writeln!(out, "            putU8({tag})");
                            swift_enc(ty, "f0", 0, &mut out, "            ");
                        }
                        Payload::Fields(fields) => {
                            let binds: Vec<String> =
                                fields.iter().map(|f| format!("let f_{}", f.name)).collect();
                            let _ = writeln!(out, "        case .{case}({}):", binds.join(", "));
                            let _ = writeln!(out, "            putU8({tag})");
                            for f in fields {
                                swift_enc(
                                    &f.ty,
                                    &format!("f_{}", f.name),
                                    0,
                                    &mut out,
                                    "            ",
                                );
                            }
                        }
                    }
                }
                out.push_str("        }\n");
            }
        }
        out.push_str("    }\n");
    }
    out.push_str("}\n");
    out
}
