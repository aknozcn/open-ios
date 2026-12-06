//! The little Swift syntax analysis the SwiftData macros need: attributes,
//! the members of a class, and which members are persisted properties.

use crate::lex::{matching, tokenize, Kind, Token};

/// A problem found in the analyzed text, at a byte offset inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub offset: usize,
    pub message: String,
}

fn problem(offset: usize, message: impl Into<String>) -> Problem {
    Problem {
        offset,
        message: format!("OpenIOS: {}", message.into()),
    }
}

/// `@Name(args)`: the dotted name and the raw text between the parentheses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub args: Option<String>,
    pub offset: usize,
}

impl Attribute {
    /// The last component of the name: `Model` for `SwiftData.Model`.
    pub fn base(&self) -> &str {
        self.name.rsplit('.').next().unwrap_or(&self.name)
    }
}

const MODIFIERS: &[&str] = &[
    "static",
    "final",
    "lazy",
    "weak",
    "unowned",
    "override",
    "required",
    "convenience",
    "dynamic",
    "nonisolated",
    "mutating",
    "nonmutating",
    "private",
    "fileprivate",
    "internal",
    "public",
    "open",
    "package",
];

/// Modifiers that may carry a parenthesized detail: `private(set)`.
const DETAILED: &[&str] = &[
    "private",
    "fileprivate",
    "internal",
    "public",
    "open",
    "package",
    "nonisolated",
    "unowned",
];

const KEYWORDS: &[&str] = &[
    "var",
    "let",
    "func",
    "init",
    "deinit",
    "subscript",
    "typealias",
    "class",
    "struct",
    "enum",
    "actor",
    "protocol",
    "extension",
    "import",
];

fn starts_member(t: &Token, src: &str) -> bool {
    if t.is_punct(src, '@') || t.is_punct(src, '#') {
        return true;
    }
    t.kind == Kind::Ident && {
        let text = t.text(src);
        KEYWORDS.contains(&text) || MODIFIERS.contains(&text)
    }
}

/// Source text with its tokens.
pub struct Source<'a> {
    pub text: &'a str,
    pub tokens: Vec<Token>,
}

/// Attributes and modifiers that lead a declaration.
struct Prefix {
    attributes: Vec<Attribute>,
    modifiers: Vec<String>,
    /// Index of the token after them (the keyword).
    next: usize,
}

impl<'a> Source<'a> {
    pub fn new(text: &'a str) -> Self {
        Source {
            text,
            tokens: tokenize(text),
        }
    }

    fn tok(&self, i: usize) -> Option<&Token> {
        self.tokens.get(i)
    }

    fn word(&self, i: usize) -> &str {
        self.tok(i).map_or("", |t| t.text(self.text))
    }

    fn punct(&self, i: usize, c: char) -> bool {
        self.tok(i).is_some_and(|t| t.is_punct(self.text, c))
    }

    fn offset(&self, i: usize) -> usize {
        self.tok(i).map_or(self.text.len(), |t| t.start)
    }

    /// The text from token `from` up to, not including, token `to`.
    fn slice(&self, from: usize, to: usize) -> &'a str {
        if from >= to || from >= self.tokens.len() {
            return "";
        }
        let end = self.tokens[to.min(self.tokens.len()) - 1].end;
        self.text[self.tokens[from].start..end].trim()
    }

    fn prefix(&self, mut i: usize, to: usize) -> Prefix {
        let mut attributes = Vec::new();
        let mut modifiers = Vec::new();
        while i < to {
            if self.punct(i, '@') {
                let offset = self.offset(i);
                i += 1;
                let mut name = String::new();
                while i < to && self.tokens[i].kind == Kind::Ident {
                    name.push_str(self.word(i));
                    i += 1;
                    if self.punct(i, '.') && self.tok(i + 1).is_some_and(|t| t.kind == Kind::Ident)
                    {
                        name.push('.');
                        i += 1;
                    } else {
                        break;
                    }
                }
                let mut args = None;
                if i < to && self.punct(i, '(') && !self.tokens[i].newline_before {
                    let close = matching(&self.tokens, self.text, i);
                    args = Some(self.slice(i + 1, close).to_string());
                    i = close + 1;
                }
                attributes.push(Attribute { name, args, offset });
            } else if self.tokens[i].kind == Kind::Ident && MODIFIERS.contains(&self.word(i)) {
                let word = self.word(i);
                modifiers.push(word.to_string());
                i += 1;
                if DETAILED.contains(&word)
                    && i < to
                    && self.punct(i, '(')
                    && !self.tokens[i].newline_before
                {
                    i = matching(&self.tokens, self.text, i) + 1;
                }
            } else {
                break;
            }
        }
        Prefix {
            attributes,
            modifiers,
            next: i.min(to),
        }
    }

    /// Token ranges of the members in `from..to`.
    pub fn members(&self, from: usize, to: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut i = from;
        while i < to {
            let start = i;
            let mut k = self.prefix(i, to).next + 1;
            let mut depth = 0usize;
            while k < to {
                let t = &self.tokens[k];
                if depth == 0
                    && (t.is_punct(self.text, ';')
                        || t.newline_before && starts_member(t, self.text))
                {
                    break;
                }
                if t.kind == Kind::Punct {
                    match t.text(self.text) {
                        "(" | "[" | "{" => depth += 1,
                        ")" | "]" | "}" => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                }
                k += 1;
            }
            let k = k.max(start + 1).min(to);
            out.push((start, k));
            i = k;
            if self.punct(i, ';') {
                i += 1;
            }
        }
        out
    }
}

/// The class a `@Model` is attached to.
#[derive(Debug, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    /// `"public "`, `"package "` or empty.
    pub access: &'static str,
    /// Token range of the body, without the braces.
    pub body: (usize, usize),
}

pub fn parse_class(src: &Source) -> Result<Class, Problem> {
    let prefix = src.prefix(0, src.tokens.len());
    let keyword = prefix.next;
    if !src
        .tok(keyword)
        .is_some_and(|t| t.is_ident(src.text, "class"))
    {
        return Err(problem(
            src.offset(keyword),
            format!(
                "@Model can only be applied to a class, not to '{}'",
                src.word(keyword)
            ),
        ));
    }
    let name = match src.tok(keyword + 1) {
        Some(t) if t.kind == Kind::Ident => t.text(src.text).to_string(),
        _ => return Err(problem(src.offset(keyword + 1), "the class has no name")),
    };
    let open = (keyword + 2..src.tokens.len())
        .find(|&i| src.punct(i, '{'))
        .ok_or_else(|| problem(src.offset(keyword + 1), "the class has no body"))?;
    let close = matching(&src.tokens, src.text, open);
    let has = |m: &str| prefix.modifiers.iter().any(|x| x == m);
    let access = if has("public") || has("open") {
        "public "
    } else if has("package") {
        "package "
    } else {
        ""
    };
    Ok(Class {
        name,
        access,
        body: (open + 1, close),
    })
}

/// A stored property SwiftData persists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub ty: Option<String>,
    pub init: Option<String>,
    /// `nil` or `SwiftData.Schema.Attribute(…)` / `…Relationship(…)`.
    pub meta: String,
}

impl Property {
    pub fn default_value(&self) -> String {
        match (&self.init, &self.ty) {
            (None, _) => "nil".to_string(),
            (Some(e), Some(t)) => format!("({e}) as {t}"),
            (Some(e), None) => e.clone(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Member {
    Persisted(Property),
    /// Not persisted: methods, computed or static properties, nested types…
    Skip,
    Unsupported(Problem),
}

const PLAIN: &[&str] = &[
    "func",
    "init",
    "deinit",
    "subscript",
    "typealias",
    "class",
    "struct",
    "enum",
    "actor",
    "protocol",
    "extension",
    "import",
];

/// Classifies the member in token range `from..to`.
pub fn classify(src: &Source, from: usize, to: usize) -> Member {
    let prefix = src.prefix(from, to);
    let k = prefix.next;
    if k >= to {
        return Member::Skip;
    }
    let has = |m: &str| prefix.modifiers.iter().any(|x| x == m);
    let word = src.word(k);
    if src.punct(k, '#') {
        let what = src.word(k + 1);
        let message = match what {
            "Unique" | "Index" => format!("#{what} is not supported yet"),
            _ => format!("#{what} inside an @Model class is not supported"),
        };
        return Member::Unsupported(problem(src.offset(k), message));
    }
    if PLAIN.contains(&word) {
        return Member::Skip;
    }
    if word != "var" && word != "let" {
        return Member::Skip;
    }
    if prefix.attributes.iter().any(|a| a.base() == "Transient") || has("static") {
        return Member::Skip;
    }
    if has("lazy") {
        let at = (from..k).find(|&i| src.word(i) == "lazy").unwrap_or(k);
        return Member::Unsupported(problem(
            src.offset(at),
            "a lazy property cannot be persisted; mark it @Transient",
        ));
    }
    if word == "let" {
        return Member::Unsupported(problem(
            src.offset(k),
            "a 'let' property cannot be persisted; use 'var' or mark it @Transient",
        ));
    }
    let name_at = k + 1;
    let Some(name_tok) = src.tok(name_at).filter(|_| name_at < to) else {
        return Member::Unsupported(problem(src.offset(name_at), "the property has no name"));
    };
    if name_tok.kind != Kind::Ident {
        return Member::Unsupported(problem(
            name_tok.start,
            "a tuple pattern cannot be persisted",
        ));
    }
    if name_at + 1 < to && src.punct(name_at + 1, ',') {
        return Member::Unsupported(problem(
            src.offset(name_at + 1),
            "several properties in one declaration cannot be persisted",
        ));
    }
    let name = name_tok.text(src.text).trim_matches('`').to_string();

    let mut i = name_at + 1;
    let mut ty = None;
    if i < to && src.punct(i, ':') {
        let first = i + 1;
        i = first;
        let mut depth = 0usize;
        while i < to {
            let t = &src.tokens[i];
            if depth == 0 && (t.is_punct(src.text, '=') || t.is_punct(src.text, '{')) {
                break;
            }
            if t.kind == Kind::Punct {
                match t.text(src.text) {
                    "(" | "[" => depth += 1,
                    ")" | "]" => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            i += 1;
        }
        ty = Some(src.slice(first, i).to_string());
    }
    if i < to && src.punct(i, '{') {
        return Member::Skip;
    }
    let mut init = None;
    if i < to && src.punct(i, '=') {
        let first = i + 1;
        let mut depth = 0usize;
        let mut j = first;
        while j < to {
            let t = &src.tokens[j];
            if t.kind == Kind::Punct {
                match t.text(src.text) {
                    "{" if depth == 0 && matches!(src.word(j + 1), "willSet" | "didSet") => {
                        return Member::Unsupported(problem(
                            src.offset(j + 1),
                            "a persisted property cannot have willSet or didSet",
                        ));
                    }
                    "," if depth == 0
                        && src.tok(j + 1).is_some_and(|t| t.kind == Kind::Ident)
                        && (src.punct(j + 2, '=') || src.punct(j + 2, ':')) =>
                    {
                        return Member::Unsupported(problem(
                            src.offset(j),
                            "several properties in one declaration cannot be persisted",
                        ));
                    }
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            j += 1;
        }
        init = Some(src.slice(first, to).to_string());
    } else if ty.is_none() {
        return Member::Unsupported(problem(
            src.offset(name_at),
            "the property needs a type or an initial value",
        ));
    }

    let find = |base: &str| prefix.attributes.iter().find(|a| a.base() == base);
    let mut meta = "nil".to_string();
    for (base, schema) in [("Attribute", "Attribute"), ("Relationship", "Relationship")] {
        if let Some(a) = find(base) {
            let args = a.args.clone().unwrap_or_default();
            if base == "Attribute" && args.contains("transformable") {
                return Member::Unsupported(problem(
                    a.offset,
                    "@Attribute(.transformable) is not supported yet",
                ));
            }
            meta = format!("SwiftData.Schema.{schema}({args})");
        }
    }
    Member::Persisted(Property {
        name,
        ty,
        init,
        meta,
    })
}

/// The element type of `[E]` or `Array<E>`.
pub fn array_element(ty: &str) -> Option<String> {
    let ty = ty.trim();
    let inner = ty
        .strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .or_else(|| ty.strip_prefix("Array<").and_then(|r| r.strip_suffix('>')))?;
    let inner = inner.trim();
    // `[K: V]` is a dictionary; `[[A]]` and `[A?]` are fine.
    let mut depth = 0i32;
    for c in inner.chars() {
        match c {
            '[' | '(' | '<' => depth += 1,
            ']' | ')' | '>' => depth -= 1,
            ':' if depth == 0 => return None,
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    (!inner.is_empty()).then(|| inner.to_string())
}

/// The name and type of the first `var` in the text, which `@Query` reads.
pub struct Var {
    pub name: String,
    pub ty: Option<String>,
    pub ty_offset: usize,
}

pub fn parse_var(src: &Source) -> Result<Var, Problem> {
    let prefix = src.prefix(0, src.tokens.len());
    let k = prefix.next;
    if src.word(k) != "var" {
        return Err(problem(src.offset(k), "this macro needs a 'var' property"));
    }
    let name = src.word(k + 1).trim_matches('`').to_string();
    let (mut ty, mut ty_offset) = (None, src.offset(k + 1));
    if src.punct(k + 2, ':') {
        let mut i = k + 3;
        let mut depth = 0usize;
        while i < src.tokens.len() {
            let t = &src.tokens[i];
            if depth == 0 && (t.is_punct(src.text, '=') || t.is_punct(src.text, '{')) {
                break;
            }
            if t.kind == Kind::Punct {
                match t.text(src.text) {
                    "(" | "[" => depth += 1,
                    ")" | "]" => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            i += 1;
        }
        ty = Some(src.slice(k + 3, i).to_string());
        ty_offset = src.offset(k + 3);
    }
    Ok(Var {
        name,
        ty,
        ty_offset,
    })
}

/// The attributes written in a piece of attribute syntax (`@Query(…)`).
pub fn attributes_of(text: &str) -> Vec<Attribute> {
    let src = Source::new(text);
    src.prefix(0, src.tokens.len()).attributes
}

/// Identifiers in `text`, for matching protocol names in a conformance list.
pub fn words(text: &str) -> Vec<String> {
    let src = Source::new(text);
    src.tokens
        .iter()
        .filter(|t| t.kind == Kind::Ident)
        .map(|t| t.text(text).to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn persisted(text: &str) -> Property {
        let src = Source::new(text);
        match classify(&src, 0, src.tokens.len()) {
            Member::Persisted(p) => p,
            other => panic!("not persisted: {other:?}"),
        }
    }

    fn skipped(text: &str) -> bool {
        let src = Source::new(text);
        classify(&src, 0, src.tokens.len()) == Member::Skip
    }

    fn rejected(text: &str) -> Problem {
        let src = Source::new(text);
        match classify(&src, 0, src.tokens.len()) {
            Member::Unsupported(p) => p,
            other => panic!("not rejected: {other:?}"),
        }
    }

    #[test]
    fn default_values() {
        assert_eq!(
            persisted("var id: UUID = UUID()").default_value(),
            "(UUID()) as UUID"
        );
        assert_eq!(persisted("var d: Date?").default_value(), "nil");
        assert_eq!(persisted("var n = 0").default_value(), "0");
        assert_eq!(
            persisted("var n: Double = 0").default_value(),
            "(0) as Double"
        );
        let p = persisted("@Relationship(deleteRule: .cascade, inverse: \\B.a) var bs: [B]? = []");
        assert_eq!(p.default_value(), "([]) as [B]?");
        assert_eq!(
            p.meta,
            "SwiftData.Schema.Relationship(deleteRule: .cascade, inverse: \\B.a)"
        );
        assert_eq!(
            persisted("@Attribute(.unique)\n private var k: Int = 1").meta,
            "SwiftData.Schema.Attribute(.unique)"
        );
    }

    #[test]
    fn skips_what_is_not_stored() {
        assert!(skipped("var wordCount: Int {\n return 1 }"));
        assert!(skipped("static let max = 1"));
        assert!(skipped("func f() {}"));
        assert!(skipped("init(a: Int) {}"));
        assert!(skipped("@Transient var t = 0"));
        assert!(skipped("enum Kind: String { case a }"));
        assert!(skipped("static var shared = Foo()"));
    }

    #[test]
    fn rejects_unsupported_forms() {
        let text = "var a = 1 { didSet {} }";
        let p = rejected(text);
        assert!(p.message.starts_with("OpenIOS:") && p.message.contains("didSet"));
        assert_eq!(&text[p.offset..p.offset + 6], "didSet");
        assert!(rejected("let x = 1").message.contains("'let'"));
        assert!(rejected("lazy var x = 1").message.contains("lazy"));
        assert!(rejected("var a = 1, b = 2").message.contains("several"));
        assert!(rejected("var (a, b) = (1, 2)").message.contains("tuple"));
        assert!(
            rejected("@Attribute(.transformable(by: X.self)) var a: Int = 0")
                .message
                .contains("transformable")
        );
        assert!(rejected("#Unique<A>([\\.x])").message.contains("#Unique"));
        assert!(rejected("var x").message.contains("type or an initial"));
    }

    #[test]
    fn splits_members_like_the_compiler() {
        let text = "
    /// doc } comment
    var a: String = \"} // not a comment\"
    // plain
    @Attribute(.unique)
    var b: Int = {
        let x = 1
        return x
    }()
    static let max = 1; var c = 2
    @Relationship(deleteRule: .cascade)
    private(set) var d: [D] = []
    init(a: String) { self.a = a }
    var wordCount: Int {
        a.count
    }
    func f() {
        var inner = 1
    }
";
        let src = Source::new(text);
        let members = src.members(0, src.tokens.len());
        let kinds: Vec<String> = members
            .iter()
            .map(|&(a, b)| match classify(&src, a, b) {
                Member::Persisted(p) => format!("P:{}", p.name),
                Member::Skip => "skip".to_string(),
                Member::Unsupported(_) => "bad".to_string(),
            })
            .collect();
        assert_eq!(
            kinds,
            ["P:a", "P:b", "skip", "P:c", "P:d", "skip", "skip", "skip"]
        );
        let b = persisted(src.slice(members[1].0, members[1].1));
        assert_eq!(b.ty.as_deref(), Some("Int"));
        assert!(b.init.unwrap().ends_with("}()"));
    }

    #[test]
    fn parses_the_class_header() {
        let text = "\n\n@Model\npublic final class Item: Hashable {\n var a = 1\n}";
        let src = Source::new(text);
        let class = parse_class(&src).unwrap();
        assert_eq!((class.name.as_str(), class.access), ("Item", "public "));
        let (from, to) = class.body;
        assert_eq!(src.slice(from, to), "var a = 1");
        let bad = Source::new("@Model struct S { }");
        let e = parse_class(&bad).unwrap_err();
        assert!(e.message.contains("class") && e.offset == 7);
    }

    #[test]
    fn reads_array_types() {
        assert_eq!(array_element("[Take]").as_deref(), Some("Take"));
        assert_eq!(array_element("Array<[A]>").as_deref(), Some("[A]"));
        assert_eq!(array_element("[String: Int]"), None);
        assert_eq!(array_element("Take"), None);
        assert_eq!(array_element("[Take]?"), None);
    }

    #[test]
    fn reads_attributes() {
        let a = attributes_of("\n  @Query(sort: \\B.at, order: .reverse) ");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].base(), "Query");
        assert_eq!(a[0].args.as_deref(), Some("sort: \\B.at, order: .reverse"));
        assert_eq!(attributes_of("@SwiftData.Query")[0].args, None);
    }
}
