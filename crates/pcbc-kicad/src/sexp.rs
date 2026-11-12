//! A small S-expression reader for KiCad files: lists, bare atoms and quoted strings (with KiCad's escapes). Quoted and
//! bare atoms stay distinct, so the writer gives back the same *values* it read: the text it writes parses to an equal
//! `Sexp`. It does not keep formatting (white space, line breaks, the spelling of an escape); a writer that must keep a
//! file byte for byte is not this one.
//!
//! The reader is iterative, so nesting depth is bounded by memory, not by the stack: a fetched file is untrusted text
//! (direction §4d), and a deeply nested one is an error, never an abort.
//!
//! `spans` gives the byte range of every list, in the order a pre-order walk of the tree meets them, so an object read
//! from the tree knows its file line and its bytes (a fact's place, a `patch` edit) while `Sexp` stays a plain value.

use crate::dec::{Dec, DecError};
use std::fmt;
use std::ops::Range;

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

    /// An atom's exact decimal value.
    pub fn dec(&self) -> Result<Dec, DecError> {
        match self {
            Sexp::Atom(s) => Dec::parse(s),
            _ => Err(DecError::NotDecimal),
        }
    }

    /// An atom of millimetres as exact nanometres: KiCad's decimal text, never through f64.
    pub fn nm(&self) -> Result<i64, DecError> {
        self.dec()?.nm()
    }

    /// How many lists this value holds, itself included: the number of `spans` entries its subtree takes.
    pub fn list_count(&self) -> usize {
        let mut n = 0;
        let mut stack = vec![self];
        while let Some(s) = stack.pop() {
            if let Sexp::List(items) = s {
                n += 1;
                stack.extend(items.iter());
            }
        }
        n
    }

    /// The list children of a list with their indices into `spans`, given the list's own index.
    pub fn indexed_children(&self, own: usize) -> Vec<(usize, &Sexp)> {
        let mut next = own + 1;
        let mut out = Vec::new();
        for c in self.items() {
            if let Sexp::List(_) = c {
                out.push((next, c));
                next += c.list_count();
            }
        }
        out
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
                        '\t' => f.write_str("\\t")?,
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

impl Sexp {
    /// The text in KiCad's own layout: one list per line, tab-indented, a list of atoms alone on one line. Reads back
    /// to an equal value.
    pub fn pretty(&self, indent: usize) -> String {
        let mut out = String::new();
        self.pretty_into(indent, &mut out);
        out
    }

    fn pretty_into(&self, indent: usize, out: &mut String) {
        let tabs = "\t".repeat(indent);
        match self {
            Sexp::List(items) if items.iter().any(|i| matches!(i, Sexp::List(_))) => {
                out.push_str(&tabs);
                out.push('(');
                let mut first = true;
                let mut lists = Vec::new();
                for item in items {
                    if let Sexp::List(_) = item {
                        lists.push(item);
                    } else if lists.is_empty() {
                        if !first {
                            out.push(' ');
                        }
                        out.push_str(&item.to_string());
                        first = false;
                    } else {
                        lists.push(item);
                    }
                }
                for l in lists {
                    out.push('\n');
                    match l {
                        Sexp::List(_) => l.pretty_into(indent + 1, out),
                        _ => {
                            out.push_str(&"\t".repeat(indent + 1));
                            out.push_str(&l.to_string());
                        }
                    }
                }
                out.push('\n');
                out.push_str(&tabs);
                out.push(')');
            }
            other => {
                out.push_str(&tabs);
                out.push_str(&other.to_string());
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

    /// One expression. Lists are built on an explicit stack of open lists, never by recursion.
    fn expr(&mut self) -> Result<Sexp, SexpError> {
        let mut open: Vec<Vec<Sexp>> = Vec::new();
        loop {
            self.skip_ws();
            let item = match self.chars.peek() {
                None => {
                    return Err(self.err(if open.is_empty() {
                        "unexpected end of file"
                    } else {
                        "unclosed parenthesis"
                    }))
                }
                Some('(') => {
                    self.bump();
                    if open.len() >= MAX_DEPTH {
                        return Err(self.err(&format!("lists nested deeper than {MAX_DEPTH}")));
                    }
                    open.push(Vec::new());
                    continue;
                }
                Some(')') => {
                    let Some(items) = open.pop() else { return Err(self.err("unexpected ')'")) };
                    self.bump();
                    Sexp::List(items)
                }
                Some('"') => self.string()?,
                Some(_) => self.atom(),
            };
            match open.last_mut() {
                Some(parent) => parent.push(item),
                None => return Ok(item),
            }
        }
    }

    fn string(&mut self) -> Result<Sexp, SexpError> {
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

    fn atom(&mut self) -> Sexp {
        let mut s = String::new();
        while let Some(&c) = self.chars.peek() {
            if c.is_whitespace() || c == '(' || c == ')' || c == '"' {
                break;
            }
            s.push(c);
            self.bump();
        }
        Sexp::Atom(s)
    }
}

/// The byte range of every list in `text`, from its `(` to just past its `)`, in the order a pre-order walk of
/// `parse(text)` meets the lists: entry 0 is the whole file's list. The scan reads strings and escapes as `parse`
/// does, so a parenthesis inside a string is no list.
pub fn spans(text: &str) -> Result<Vec<Range<usize>>, SexpError> {
    let bytes = text.as_bytes();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut line = 1u32;
    let mut i = 0;
    let err = |line: u32, m: &str| SexpError { line, message: m.to_string() };
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => line += 1,
            b'(' => {
                if open.len() >= MAX_DEPTH {
                    return Err(err(line, &format!("lists nested deeper than {MAX_DEPTH}")));
                }
                open.push(out.len());
                out.push(i..i);
            }
            b')' => {
                let k = open.pop().ok_or_else(|| err(line, "unexpected ')'"))?;
                out[k].end = i + 1;
            }
            b'"' => {
                i += 1;
                loop {
                    match bytes.get(i) {
                        None => return Err(err(line, "unclosed string")),
                        Some(b'"') => break,
                        Some(b'\\') => i += 1,
                        Some(b'\n') => line += 1,
                        Some(_) => {}
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if !open.is_empty() {
        return Err(err(line, "unclosed parenthesis"));
    }
    Ok(out)
}

/// The 1-based line of a byte offset, by binary search over the line starts.
pub struct Lines(Vec<usize>);

impl Lines {
    pub fn new(text: &str) -> Lines {
        Lines(std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect())
    }

    pub fn line(&self, byte: usize) -> u32 {
        self.0.partition_point(|&start| start <= byte) as u32
    }
}

/// Deeper than any KiCad file nests (a board is under 20); a deeper file is refused, not walked.
const MAX_DEPTH: usize = 1_000;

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
    fn pretty_text_reads_back_to_the_same_value() {
        let s = parse("(symbol \"R\" (pin passive line (at 0 3.81 270) (length 1.27)) (in_bom yes) \"tail\")").unwrap();
        let text = s.pretty(1);
        assert!(text.starts_with("\t(symbol \"R\""), "{text}");
        assert_eq!(parse(&text).unwrap(), s);
    }

    #[test]
    fn writes_back_what_it_read() {
        let text = "(a b \"c d\" (e \"f\\\"g\"))";
        assert_eq!(parse(text).unwrap().to_string(), text);
    }

    #[test]
    fn writes_back_the_values_it_read_tab_included() {
        let s = parse("(a \"x\\ty\")").unwrap();
        assert_eq!(parse(&s.to_string()).unwrap(), s);
        assert_eq!(s.to_string(), "(a \"x\\ty\")");
    }

    #[test]
    fn deep_nesting_is_an_error_not_an_abort() {
        let deep = format!("(footprint \"X\" {}{})", "(".repeat(200_000), ")".repeat(200_000));
        let err = parse(&deep).unwrap_err();
        assert!(err.message.contains("nested deeper"), "{}", err.message);
        let ok = format!("{}{}", "(".repeat(1_000), ")".repeat(1_000));
        assert!(parse(&ok).is_ok(), "a deep but bounded file parses without recursion");
    }

    /// Each list's bytes, cut from the text, parse to the list a pre-order walk of the tree meets at that index.
    #[test]
    fn a_spanned_parse_gives_each_list_its_bytes() {
        let text = "(kicad_pcb (version 20260206)\n\t(net \"a(b\\\")\")\n\t(footprint \"X\" (pad \"1\" (at 1 2)) (pad \"2\"))\n\t(segment (start 0 0)))";
        let tree = parse(text).unwrap();
        let sp = spans(text).unwrap();
        let mut walk = Vec::new();
        let mut stack = vec![&tree];
        while let Some(s) = stack.pop() {
            if let Sexp::List(items) = s {
                walk.push(s);
                stack.extend(items.iter().rev());
            }
        }
        assert_eq!(sp.len(), walk.len());
        assert_eq!(sp.len(), tree.list_count());
        for (r, s) in sp.iter().zip(&walk) {
            assert_eq!(&parse(&text[r.clone()]).unwrap(), *s, "{:?}", &text[r.clone()]);
        }
        assert_eq!(sp[0], 0..text.len());
        let lines = Lines::new(text);
        let fp = tree.indexed_children(0).into_iter().find(|(_, c)| c.head() == Some("footprint")).unwrap();
        assert_eq!(lines.line(sp[fp.0].start), 3);
        let pads = fp.1.indexed_children(fp.0);
        assert_eq!(&text[sp[pads[1].0].clone()], "(pad \"2\")");
        assert_eq!(&text[sp[pads[0].1.indexed_children(pads[0].0)[0].0].clone()], "(at 1 2)");
        assert!(spans("(a \"(\"").is_err());
        assert!(spans("(a))").is_err());
    }

    #[test]
    fn reports_the_line_of_an_unclosed_list() {
        let err = parse("(a\n(b\n").unwrap_err();
        assert_eq!(err.line, 3);
    }
}
