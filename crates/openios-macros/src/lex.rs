//! A small Swift tokenizer: enough to find declarations and balanced groups.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ident,
    Number,
    Str,
    /// One ASCII punctuation character.
    Punct,
}

#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// A line break lies between this token and the previous one.
    pub newline_before: bool,
}

impl Token {
    pub fn text<'a>(&self, src: &'a str) -> &'a str {
        &src[self.start..self.end]
    }

    pub fn is_punct(&self, src: &str, c: char) -> bool {
        self.kind == Kind::Punct && self.text(src).starts_with(c)
    }

    pub fn is_ident(&self, src: &str, name: &str) -> bool {
        self.kind == Kind::Ident && self.text(src) == name
    }
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Splits Swift source into tokens. Comments and whitespace are dropped.
/// Text that does not look like Swift never fails: unknown bytes become
/// punctuation or part of an identifier.
pub fn tokenize(src: &str) -> Vec<Token> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut newline = false;
    while i < b.len() {
        let c = b[i];
        if c == b'\n' || c == b'\r' {
            newline = true;
            i += 1;
        } else if c.is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            let end = block_comment_end(b, i);
            if b[i..end].contains(&b'\n') {
                newline = true;
            }
            i = end;
        } else {
            let (kind, end) = scan(b, i);
            out.push(Token {
                kind,
                start: i,
                end,
                newline_before: newline,
            });
            newline = false;
            i = end;
        }
    }
    out
}

fn block_comment_end(b: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while i < b.len() {
        if b[i..].starts_with(b"/*") {
            depth += 1;
            i += 2;
        } else if b[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    b.len()
}

fn scan(b: &[u8], i: usize) -> (Kind, usize) {
    let c = b[i];
    if c == b'"' {
        return (Kind::Str, string_end(b, i, 0));
    }
    if c == b'#' {
        let mut hashes = 0;
        while b.get(i + hashes) == Some(&b'#') {
            hashes += 1;
        }
        if b.get(i + hashes) == Some(&b'"') {
            return (Kind::Str, string_end(b, i + hashes, hashes));
        }
        return (Kind::Punct, i + 1);
    }
    if c == b'`' {
        let mut j = i + 1;
        while j < b.len() && b[j] != b'`' && b[j] != b'\n' {
            j += 1;
        }
        return (Kind::Ident, (j + 1).min(b.len()));
    }
    if c == b'$' && b.get(i + 1).is_some_and(|&n| is_ident_byte(n)) {
        let mut j = i + 1;
        while j < b.len() && is_ident_byte(b[j]) {
            j += 1;
        }
        return (Kind::Ident, j);
    }
    if c.is_ascii_digit() {
        let mut j = i + 1;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
            j += 1;
        }
        // A fraction, but not `1.foo` or the range `1...2`.
        if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
            j += 1;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                j += 1;
            }
        }
        return (Kind::Number, j);
    }
    if is_ident_byte(c) {
        let mut j = i + 1;
        while j < b.len() && is_ident_byte(b[j]) {
            j += 1;
        }
        return (Kind::Ident, j);
    }
    (Kind::Punct, i + 1)
}

/// End of the string literal whose opening quote is at `quote`. `hashes` is
/// the number of `#` before it (a raw string).
fn string_end(b: &[u8], quote: usize, hashes: usize) -> usize {
    let multiline = b[quote..].starts_with(b"\"\"\"");
    let open = if multiline { 3 } else { 1 };
    let mut closer = vec![b'"'; open];
    closer.extend(std::iter::repeat_n(b'#', hashes));
    let mut escape = vec![b'\\'];
    escape.extend(std::iter::repeat_n(b'#', hashes));
    let mut i = quote + open;
    while i < b.len() {
        if b[i..].starts_with(&closer) {
            return i + closer.len();
        }
        if b[i..].starts_with(&escape) {
            i += escape.len();
            if b.get(i) == Some(&b'(') {
                i = interpolation_end(b, i);
            } else {
                i += 1;
            }
        } else if b[i] == b'\n' && !multiline {
            // Unterminated: stop at the line end, the compiler reports it.
            return i;
        } else {
            i += 1;
        }
    }
    b.len()
}

/// End of the `( … )` of a string interpolation that opens at `open`.
fn interpolation_end(b: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return i;
                }
            }
            b'"' => i = string_end(b, i, 0),
            _ => i += 1,
        }
    }
    b.len()
}

/// The index of the token that closes the group opened at `open`, or the
/// last index if it never closes.
pub fn matching(tokens: &[Token], src: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, t) in tokens.iter().enumerate().skip(open) {
        if t.kind != Kind::Punct {
            continue;
        }
        match t.text(src) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    tokens.len().saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(src: &str) -> Vec<&str> {
        tokenize(src).iter().map(|t| t.text(src)).collect()
    }

    #[test]
    fn skips_comments_and_keeps_strings_whole() {
        let src = "var a = \"x } // y\" // tail }\n/* a /* b */ } */ var b";
        assert_eq!(texts(src), ["var", "a", "=", "\"x } // y\"", "var", "b"]);
    }

    #[test]
    fn handles_interpolation_raw_and_multiline_strings() {
        let src = "\"a \\(f(\"}\")) b\" #\"raw \" }\"# \"\"\"\n x \" } \n\"\"\" z";
        assert_eq!(
            texts(src),
            [
                "\"a \\(f(\"}\")) b\"",
                "#\"raw \" }\"#",
                "\"\"\"\n x \" } \n\"\"\"",
                "z"
            ]
        );
    }

    #[test]
    fn tracks_line_breaks_and_idents() {
        let src = "a `b c` $0\n@Foo // c\n#if";
        let tokens = tokenize(src);
        let flags: Vec<bool> = tokens.iter().map(|t| t.newline_before).collect();
        assert_eq!(texts(src), ["a", "`b c`", "$0", "@", "Foo", "#", "if"]);
        assert_eq!(flags, [false, false, false, true, false, true, false]);
    }

    #[test]
    fn numbers_keep_fractions_but_not_member_access() {
        assert_eq!(
            texts("1.5 2.foo 3...4"),
            ["1.5", "2", ".", "foo", "3", ".", ".", ".", "4"]
        );
    }

    #[test]
    fn matches_groups() {
        let src = "f(a, [b]) { c }";
        let t = tokenize(src);
        assert_eq!(t[matching(&t, src, 1)].text(src), ")");
        assert_eq!(matching(&t, src, 1), 7);
        let last = t.len() - 1;
        assert_eq!(matching(&t, src, 8), last);
    }
}
