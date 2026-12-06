//! The closure of `.alignmentGuide(_:computeValue:)`, for the forms that need
//! no callback: a linear expression of the view's width and height.
//!
//! `{ d in d[.trailing] }`, `{ _ in 10 }`, `{ d in d.width / 2 }`,
//! `{ $0[.trailing] - 8 }`. Anything else is not recognized.

use openios_engine::scene::Axis;

/// `offset + width * w + height * h`, with `w` and `h` the view's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Linear {
    pub offset: f32,
    pub width: f32,
    pub height: f32,
}

impl Linear {
    const ZERO: Linear = Linear {
        offset: 0.0,
        width: 0.0,
        height: 0.0,
    };

    fn constant(value: f32) -> Self {
        Linear {
            offset: value,
            ..Self::ZERO
        }
    }

    fn is_constant(self) -> bool {
        self.width == 0.0 && self.height == 0.0
    }

    fn scaled(self, by: f32) -> Self {
        Linear {
            offset: self.offset * by,
            width: self.width * by,
            height: self.height * by,
        }
    }

    fn plus(self, other: Self, sign: f32) -> Self {
        Linear {
            offset: self.offset + sign * other.offset,
            width: self.width + sign * other.width,
            height: self.height + sign * other.height,
        }
    }
}

/// The parameter name (`None` for `_`) and the body of a closure's text.
fn split_closure(text: &str) -> Option<(Option<String>, String)> {
    let inner = text.trim().strip_prefix('{')?.strip_suffix('}')?.trim();
    let (param, body) = match inner.split_once(" in ") {
        Some((head, body)) => (head.trim().to_string(), body),
        None => match inner.split_once("\nin\n") {
            Some((head, body)) => (head.trim().to_string(), body),
            None => ("$0".to_string(), inner),
        },
    };
    let param = param.trim_start_matches('(').trim_end_matches(')').trim();
    if param.is_empty()
        || !param
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
    {
        return None;
    }
    let body = body.trim();
    let body = body.strip_prefix("return ").unwrap_or(body).trim();
    let param = (param != "_").then(|| param.to_string());
    (!body.is_empty()).then(|| (param, body.to_string()))
}

/// Parses the closure text of a guide on `axis`.
pub(super) fn parse(closure: &str, axis: Axis) -> Option<Linear> {
    let (param, body) = split_closure(closure)?;
    let mut parser = Parser {
        tokens: tokenize(&body)?,
        at: 0,
        param,
        axis,
    };
    let value = parser.expr()?;
    (parser.at == parser.tokens.len()).then_some(value)
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f32),
    Name(String),
    Symbol(char),
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let number: String = chars[start..i].iter().collect();
            tokens.push(Token::Number(number.parse().ok()?));
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            tokens.push(Token::Name(chars[start..i].iter().collect()));
        } else if "+-*/()[].".contains(c) {
            tokens.push(Token::Symbol(c));
            i += 1;
        } else {
            return None;
        }
    }
    Some(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    param: Option<String>,
    axis: Axis,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, symbol: char) -> bool {
        if self.peek() == Some(&Token::Symbol(symbol)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Option<Linear> {
        let mut value = self.term()?;
        loop {
            if self.eat('+') {
                value = value.plus(self.term()?, 1.0);
            } else if self.eat('-') {
                value = value.plus(self.term()?, -1.0);
            } else {
                return Some(value);
            }
        }
    }

    fn term(&mut self) -> Option<Linear> {
        let mut value = self.unary()?;
        loop {
            if self.eat('*') {
                let right = self.unary()?;
                value = match (value.is_constant(), right.is_constant()) {
                    (true, _) => right.scaled(value.offset),
                    (_, true) => value.scaled(right.offset),
                    _ => return None,
                };
            } else if self.eat('/') {
                let right = self.unary()?;
                if !right.is_constant() || right.offset == 0.0 {
                    return None;
                }
                value = value.scaled(1.0 / right.offset);
            } else {
                return Some(value);
            }
        }
    }

    fn unary(&mut self) -> Option<Linear> {
        if self.eat('-') {
            return Some(self.unary()?.scaled(-1.0));
        }
        self.atom()
    }

    fn atom(&mut self) -> Option<Linear> {
        match self.tokens.get(self.at)?.clone() {
            Token::Number(n) => {
                self.at += 1;
                Some(Linear::constant(n))
            }
            Token::Symbol('(') => {
                self.at += 1;
                let value = self.expr()?;
                self.eat(')').then_some(value)
            }
            Token::Name(name) if Some(&name) == self.param.as_ref() => {
                self.at += 1;
                self.dimension()
            }
            _ => None,
        }
    }

    /// What follows the closure parameter: `.width`, `.height` or `[key]`.
    fn dimension(&mut self) -> Option<Linear> {
        if self.eat('.') {
            return match self.tokens.get(self.at)? {
                Token::Name(n) if n == "width" => {
                    self.at += 1;
                    Some(Linear {
                        width: 1.0,
                        ..Linear::ZERO
                    })
                }
                Token::Name(n) if n == "height" => {
                    self.at += 1;
                    Some(Linear {
                        height: 1.0,
                        ..Linear::ZERO
                    })
                }
                _ => None,
            };
        }
        if !self.eat('[') {
            return None;
        }
        // `.trailing`, `HorizontalAlignment.trailing`, `VerticalAlignment.center`.
        let mut owner = None;
        if let Some(Token::Name(n)) = self.peek().cloned() {
            self.at += 1;
            owner = Some(n);
        }
        if !self.eat('.') {
            return None;
        }
        let Some(Token::Name(key)) = self.peek().cloned() else {
            return None;
        };
        self.at += 1;
        if !self.eat(']') {
            return None;
        }
        let vertical = match (owner.as_deref(), key.as_str()) {
            (Some("HorizontalAlignment"), _) => false,
            (Some("VerticalAlignment"), _) => true,
            (Some(_), _) => return None,
            (None, "leading" | "trailing") => false,
            (None, "top" | "bottom") => true,
            // A bare `.center` is ambiguous in Swift; take the guide's own axis.
            (None, "center") => self.axis == Axis::Vertical,
            _ => return None,
        };
        let factor = match key.as_str() {
            "leading" | "top" => 0.0,
            "center" => 0.5,
            "trailing" | "bottom" => 1.0,
            _ => return None, // baselines depend on the text
        };
        Some(if vertical {
            Linear {
                height: factor,
                ..Linear::ZERO
            }
        } else {
            Linear {
                width: factor,
                ..Linear::ZERO
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(offset: f32, width: f32, height: f32) -> Option<Linear> {
        Some(Linear {
            offset,
            width,
            height,
        })
    }

    #[test]
    fn recognizes_constants_and_dimensions() {
        let h = Axis::Horizontal;
        assert_eq!(parse("{ _ in 10 }", h), lin(10.0, 0.0, 0.0));
        assert_eq!(parse("{ d in d[.trailing] }", h), lin(0.0, 1.0, 0.0));
        assert_eq!(parse("{ d in d.width / 2 }", h), lin(0.0, 0.5, 0.0));
        assert_eq!(parse("{ $0[.trailing] - 8 }", h), lin(-8.0, 1.0, 0.0));
        assert_eq!(
            parse("{ d in -d.height * 0.5 + 4 }", h),
            lin(4.0, 0.0, -0.5)
        );
        assert_eq!(
            parse("{ d in return d[VerticalAlignment.bottom] }", h),
            lin(0.0, 0.0, 1.0)
        );
        assert_eq!(
            parse("{ d in d[.center] }", Axis::Vertical),
            lin(0.0, 0.0, 0.5)
        );
        assert_eq!(parse("{ d in d[.center] }", h), lin(0.0, 0.5, 0.0));
    }

    #[test]
    fn rejects_everything_else() {
        let h = Axis::Horizontal;
        for text in [
            "{ d in d[.firstTextBaseline] }",
            "{ d in d.width * d.height }",
            "{ d in d.width / 0 }",
            "{ d in compute(d) }",
            "{ d in d.width > 3 ? 1 : 2 }",
            "{ _ in d.width }",
            "{ d in d[Custom.edge] }",
            "not a closure",
        ] {
            assert_eq!(parse(text, h), None, "{text}");
        }
    }
}
