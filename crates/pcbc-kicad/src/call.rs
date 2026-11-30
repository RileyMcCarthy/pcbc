//! The gen files' one-call-per-line syntax read back (`SheetWire((0, 0), (1, 0), uuid="…")`): numbers, strings,
//! True/False, lists and tuples, and calls with positional and keyword arguments. A Starlark subset, parsed here so a
//! gen line reads back without evaluating anything. Shared by the sheet's and the board's gen lines.

use crate::sheet::Unmapped;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum V {
    Num(f64),
    Str(String),
    Bool(bool),
    Seq(Vec<V>),
    Call(String, Vec<V>, Vec<(String, V)>),
}

pub(crate) struct P<'a> {
    pub s: &'a [u8],
    pub i: usize,
}

impl P<'_> {
    pub fn err(&self, m: &str) -> Unmapped {
        Unmapped(format!("column {}: {m}", self.i + 1))
    }

    pub fn ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_whitespace() {
            self.i += 1;
        }
    }

    pub fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    pub fn ident(&mut self) -> String {
        self.ws();
        let start = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
    }

    pub fn value(&mut self) -> Result<V, Unmapped> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'"') => {
                self.i += 1;
                let mut out = Vec::new();
                loop {
                    match self.s.get(self.i) {
                        None => return Err(self.err("unclosed string")),
                        Some(b'"') => {
                            self.i += 1;
                            break;
                        }
                        Some(b'\\') => {
                            let c = *self.s.get(self.i + 1).ok_or_else(|| self.err("unclosed string"))?;
                            out.push(match c {
                                b'n' => b'\n',
                                b't' => b'\t',
                                other => other,
                            });
                            self.i += 2;
                        }
                        Some(&c) => {
                            out.push(c);
                            self.i += 1;
                        }
                    }
                }
                Ok(V::Str(String::from_utf8(out).map_err(|_| self.err("not UTF-8"))?))
            }
            Some(b'(') | Some(b'[') => {
                let close = if self.s[self.i] == b'(' { b')' } else { b']' };
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    if self.eat(close) {
                        break;
                    }
                    items.push(self.value()?);
                    if !self.eat(b',') {
                        if self.eat(close) {
                            break;
                        }
                        return Err(self.err("expected , or a closing bracket"));
                    }
                }
                Ok(V::Seq(items))
            }
            Some(c) if c.is_ascii_digit() || *c == b'-' || *c == b'.' => {
                let start = self.i;
                self.i += 1;
                while self.i < self.s.len()
                    && (self.s[self.i].is_ascii_digit() || matches!(self.s[self.i], b'.' | b'e' | b'E' | b'-' | b'+'))
                {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.s[start..self.i]).unwrap_or("");
                t.parse().map(V::Num).map_err(|_| self.err(&format!("{t} is not a number")))
            }
            Some(_) => {
                let id = self.ident();
                match id.as_str() {
                    "True" => Ok(V::Bool(true)),
                    "False" => Ok(V::Bool(false)),
                    "" => Err(self.err("expected a value")),
                    _ => {
                        if !self.eat(b'(') {
                            return Err(self.err(&format!("{id} is not a value")));
                        }
                        self.call_args(id)
                    }
                }
            }
            None => Err(self.err("expected a value")),
        }
    }

    fn call_args(&mut self, name: String) -> Result<V, Unmapped> {
        let mut pos = Vec::new();
        let mut kw = Vec::new();
        loop {
            if self.eat(b')') {
                break;
            }
            let save = self.i;
            let id = self.ident();
            if !id.is_empty() && self.eat(b'=') {
                kw.push((id, self.value()?));
            } else {
                self.i = save;
                pos.push(self.value()?);
            }
            if !self.eat(b',') {
                if self.eat(b')') {
                    break;
                }
                return Err(self.err("expected , or )"));
            }
        }
        Ok(V::Call(name, pos, kw))
    }
}

pub(crate) struct Args {
    pub name: String,
    pub pos: Vec<V>,
    pub kw: Vec<(String, V)>,
}

impl Args {
    pub fn take(&mut self, key: &str, i: Option<usize>) -> Result<V, Unmapped> {
        if let Some(k) = self.kw.iter().position(|(k, _)| k == key) {
            return Ok(self.kw.remove(k).1);
        }
        if let Some(i) = i {
            if let Some(v) = self.pos.get_mut(i) {
                return Ok(std::mem::replace(v, V::Bool(false)));
            }
        }
        Err(Unmapped(format!("{}(): {key} is missing", self.name)))
    }

    pub fn done(&self) -> Result<(), Unmapped> {
        if let Some((k, _)) = self.kw.first() {
            return Err(Unmapped(format!("{}() takes no {k}=", self.name)));
        }
        Ok(())
    }
}

pub(crate) fn as_num(v: V, what: &str) -> Result<f64, Unmapped> {
    match v {
        V::Num(n) => Ok(n),
        _ => Err(Unmapped(format!("{what} is not a number"))),
    }
}

pub(crate) fn as_str(v: V, what: &str) -> Result<String, Unmapped> {
    match v {
        V::Str(s) => Ok(s),
        _ => Err(Unmapped(format!("{what} is not a string"))),
    }
}

pub(crate) fn as_bool(v: V, what: &str) -> Result<bool, Unmapped> {
    match v {
        V::Bool(b) => Ok(b),
        _ => Err(Unmapped(format!("{what} is not True or False"))),
    }
}

pub(crate) fn as_pt(v: V, what: &str) -> Result<(f64, f64), Unmapped> {
    match v {
        V::Seq(items) if items.len() == 2 => {
            let mut it = items.into_iter();
            Ok((as_num(it.next().unwrap_or(V::Bool(false)), what)?, as_num(it.next().unwrap_or(V::Bool(false)), what)?))
        }
        _ => Err(Unmapped(format!("{what} is not a point (x, y)"))),
    }
}

pub(crate) fn as_words(v: V, what: &str) -> Result<Vec<String>, Unmapped> {
    match v {
        V::Seq(items) => items.into_iter().map(|i| as_str(i, what)).collect(),
        _ => Err(Unmapped(format!("{what} is not a list of words"))),
    }
}

pub(crate) fn args(v: V, want: &str) -> Result<Args, Unmapped> {
    match v {
        V::Call(name, pos, kw) if name == want => Ok(Args { name, pos, kw }),
        V::Call(name, ..) => Err(Unmapped(format!("{name}() where {want}() belongs"))),
        _ => Err(Unmapped(format!("{want}() expected"))),
    }
}
