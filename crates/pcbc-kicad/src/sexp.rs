//! A small, exact S-expression reader for KiCad files: lists, bare atoms and quoted strings (with KiCad's escapes).
//! Quoted and bare atoms stay distinct so a writer can give back what it read.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Sexp {
    List(Vec<Sexp>),
    Atom(String),
    Str(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SexpError {
    pub line: u32,
    pub message: String,
}

impl fmt::Display for SexpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for SexpError {}

impl Sexp {
    /// The head atom of a list (`pin` for `(pin passive line ...)`).
    pub fn head(&self) -> Option<&str> {
        match self {
            Sexp::List(items) => match items.first() {
                Some(Sexp::Atom(a)) => Some(a),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn items(&self) -> &[Sexp] {
        match self {
            Sexp::List(items) => items,
            _ => &[],
        }
    }

    /// The text of an atom or a string.
    pub fn text(&self) -> Option<&str> {
        match self {
            Sexp::Atom(s) | Sexp::Str(s) => Some(s),
            Sexp::List(_) => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Sexp::Atom(s) => s.parse().ok(),
            _ => None,
        }
    }

    /// Direct children that are lists with this head.
    pub fn children<'a>(&'a self, head: &'a str) -> impl Iterator<Item = &'a Sexp> + 'a {
        self.items().iter().filter(move |c| c.head() == Some(head))
    }

    pub fn child(&self, head: &str) -> Option<&Sexp> {
        self.items().iter().find(|c| c.head() == Some(head))
    }

    /// The `i`th item after the head, as text.
    pub fn arg(&self, i: usize) -> Option<&str> {
        self.items().get(i + 1).and_then(Sexp::text)
    }
}

impl fmt::Display for Sexp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Sexp::Atom(a) => f.write_str(a),
            Sexp::Str(s) => {
                f.write_str("\"")?;
                for ch in s.chars() {
                    match ch {
                        '"' => f.write_str("\\\"")?,
                        '\\' => f.write_str("\\\\")?,
                        '\n' => f.write_str("\\n")?,
                        c => write!(f, "{c}")?,
                    }
                }
                f.write_str("\"")
            }
            Sexp::List(items) => {
                f.write_str("(")?;
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str(")")
            }
        }
    }
}

/// Parse one top-level expression (a KiCad file is one list).
pub fn parse(text: &str) -> Result<Sexp, SexpError> {
    let mut p = Parser { chars: text.chars().peekable(), line: 1 };
    p.skip_ws();
    let out = p.expr()?;
    p.skip_ws();
    if p.chars.peek().is_some() {
        return Err(p.err("text after the closing parenthesis"));
    }
    Ok(out)
}

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: u32,
}

impl Parser<'_> {
    fn err(&self, message: &str) -> SexpError {
        SexpError { line: self.line, message: message.to_string() }
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.chars.next();
        if c == Some('\n') {
            self.line += 1;
        }
        c
    }

    fn skip_ws(&mut self) {
        while matches!(self.chars.peek(), Some(c) if c.is_whitespace()) {
            self.bump();
        }
    }

    fn expr(&mut self) -> Result<Sexp, SexpError> {
        match self.chars.peek() {
            None => Err(self.err("unexpected end of file")),
            Some('(') => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    self.skip_ws();
                    match self.chars.peek() {
                        None => return Err(self.err("unclosed parenthesis")),
                        Some(')') => {
                            self.bump();
                            return Ok(Sexp::List(items));
                        }
                        _ => items.push(self.expr()?),
                    }
                }
            }
            Some(')') => Err(self.err("unexpected ')'")),
            Some('"') => {
                self.bump();
                let mut s = String::new();
                loop {
                    match self.bump() {
                        None => return Err(self.err("unclosed string")),
                        Some('"') => return Ok(Sexp::Str(s)),
                        Some('\\') => match self.bump() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(c) => s.push(c),
                            None => return Err(self.err("unclosed string")),
                        },
                        Some(c) => s.push(c),
                    }
                }
            }
            Some(_) => {
                let mut s = String::new();
                while let Some(&c) = self.chars.peek() {
                    if c.is_whitespace() || c == '(' || c == ')' || c == '"' {
                        break;
                    }
                    s.push(c);
                    self.bump();
                }
                Ok(Sexp::Atom(s))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lists_atoms_and_strings() {
        let s = parse("(pin passive line (at 1.27 -2.54 0) (name \"A \\\"x\\\"\") (number \"1\"))").unwrap();
        assert_eq!(s.head(), Some("pin"));
        assert_eq!(s.arg(0), Some("passive"));
        assert_eq!(s.child("name").and_then(|n| n.arg(0)), Some("A \"x\""));
        assert_eq!(s.child("at").and_then(|a| a.items()[1].number()), Some(1.27));
    }

    #[test]
    fn writes_back_what_it_read() {
        let text = "(a b \"c d\" (e \"f\\\"g\"))";
        assert_eq!(parse(text).unwrap().to_string(), text);
    }

    #[test]
    fn reports_the_line_of_an_unclosed_list() {
        let err = parse("(a\n(b\n").unwrap_err();
        assert_eq!(err.line, 3);
    }
}
