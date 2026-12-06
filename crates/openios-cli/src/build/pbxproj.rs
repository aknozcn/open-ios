//! A reader for the old-style (OpenStep) property list that is `project.pbxproj`.

use std::collections::BTreeMap;

/// A value of the file: Xcode writes only strings, arrays and dictionaries.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Array(Vec<Value>),
    Dict(Dict),
}

pub type Dict = BTreeMap<String, Value>;

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Self::Dict(dict) => Some(dict),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("line {line}: {what}")]
pub struct Error {
    line: usize,
    what: &'static str,
}

/// Containers nest a handful of levels in real projects.
const MAX_DEPTH: usize = 64;

pub fn parse(text: &str) -> Result<Dict, Error> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        at: 0,
    };
    parser.skip();
    match parser.value(0)? {
        Value::Dict(dict) => Ok(dict),
        _ => Err(parser.error("the top level is not a dictionary")),
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn error(&self, what: &'static str) -> Error {
        let line = 1 + self.bytes[..self.at.min(self.bytes.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        Error { line, what }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    /// Skips white space and comments.
    fn skip(&mut self) {
        while let Some(byte) = self.peek() {
            let rest = &self.bytes[self.at..];
            if byte.is_ascii_whitespace() {
                self.at += 1;
            } else if rest.starts_with(b"//") {
                self.at += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                let end = rest.windows(2).position(|w| w == b"*/");
                self.at += end.map_or(rest.len(), |e| e + 2);
            } else {
                return;
            }
        }
    }

    fn expect(&mut self, byte: u8, what: &'static str) -> Result<(), Error> {
        self.skip();
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            Err(self.error(what))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(self.error("nested too deeply"));
        }
        self.skip();
        match self.peek() {
            Some(b'{') => self.dict(depth).map(Value::Dict),
            Some(b'(') => self.array(depth).map(Value::Array),
            Some(b'"') => self.quoted().map(Value::Str),
            Some(_) => self.bare().map(Value::Str),
            None => Err(self.error("unexpected end of file")),
        }
    }

    fn dict(&mut self, depth: usize) -> Result<Dict, Error> {
        self.at += 1;
        let mut dict = Dict::new();
        loop {
            self.skip();
            if self.peek() == Some(b'}') {
                self.at += 1;
                return Ok(dict);
            }
            let key = match self.peek() {
                Some(b'"') => self.quoted()?,
                Some(_) => self.bare()?,
                None => return Err(self.error("unexpected end of file")),
            };
            self.expect(b'=', "expected '='")?;
            let value = self.value(depth + 1)?;
            self.expect(b';', "expected ';'")?;
            dict.insert(key, value);
        }
    }

    fn array(&mut self, depth: usize) -> Result<Vec<Value>, Error> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.skip();
            match self.peek() {
                Some(b')') => {
                    self.at += 1;
                    return Ok(items);
                }
                Some(b',') => self.at += 1,
                _ => items.push(self.value(depth + 1)?),
            }
        }
    }

    fn quoted(&mut self) -> Result<String, Error> {
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let Some(byte) = self.peek() else {
                return Err(self.error("unterminated string"));
            };
            self.at += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escaped = self
                        .peek()
                        .ok_or_else(|| self.error("unterminated string"))?;
                    self.at += 1;
                    out.push(match escaped {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        other => other,
                    });
                }
                other => out.push(other),
            }
        }
        String::from_utf8(out).map_err(|_| self.error("not UTF-8"))
    }

    fn bare(&mut self) -> Result<String, Error> {
        let start = self.at;
        while let Some(byte) = self.peek() {
            if byte.is_ascii_whitespace() || b";,=(){}\"".contains(&byte) {
                break;
            }
            self.at += 1;
        }
        if self.at == start {
            return Err(self.error("unexpected character"));
        }
        String::from_utf8(self.bytes[start..self.at].to_vec()).map_err(|_| self.error("not UTF-8"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_comments_strings_arrays_and_dicts() {
        let text = "// !$*UTF8*$!\n{\n a = b; /* note */ \"c d\" = \"e\\\"f\\n\";\n\
                    list = ( x, \"y z\", /* c */ w, );\n nested = { k = App/Res.swift; }; }";
        let dict = parse(text).unwrap();
        assert_eq!(dict["a"].as_str(), Some("b"));
        assert_eq!(dict["c d"].as_str(), Some("e\"f\n"));
        let list: Vec<_> = dict["list"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(list, ["x", "y z", "w"]);
        assert_eq!(
            dict["nested"].as_dict().unwrap()["k"].as_str(),
            Some("App/Res.swift")
        );
    }

    #[test]
    fn reports_the_line_of_a_syntax_error() {
        let error = parse("{\n a = b\n}").unwrap_err();
        assert_eq!(error.line, 3);
        assert!(parse("{ a = \"x; }").is_err());
        assert!(parse("(a)").is_err());
        assert!(parse(&format!("{}x{}", "(".repeat(200), ")".repeat(200))).is_err());
    }
}
