//! Call arguments as plain Rust values, and the binder that checks them against the language table.

use crate::table::{Field, Stmt, Ty};
use pcbc_model::{FabProfile, StackItem};
use std::collections::BTreeMap;

/// A Starlark value, copied out of the interpreter.
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Lit>),
    Dict(Vec<(String, Lit)>),
    Fab(Box<FabProfile>),
    Stack(StackItem),
    Part(String),
    /// Anything else (a function, a component outside part.star): its Starlark type.
    Other(String),
}

impl Lit {
    pub fn type_name(&self) -> String {
        match self {
            Lit::None => "None".into(),
            Lit::Bool(_) => "bool".into(),
            Lit::Int(_) => "int".into(),
            Lit::Float(_) => "float".into(),
            Lit::Str(_) => "string".into(),
            Lit::List(_) => "list".into(),
            Lit::Dict(_) => "dict".into(),
            Lit::Fab(_) => "Fab".into(),
            Lit::Stack(_) => "Copper/Dielectric".into(),
            Lit::Part(_) => "part".into(),
            Lit::Other(t) => t.clone(),
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Lit::Int(i) => Some(*i as f64),
            Lit::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Lit::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn from_json(v: &serde_json::Value) -> Lit {
        match v {
            serde_json::Value::Null => Lit::None,
            serde_json::Value::Bool(b) => Lit::Bool(*b),
            serde_json::Value::Number(n) => match n.as_i64() {
                Some(i) => Lit::Int(i),
                None => Lit::Float(n.as_f64().unwrap_or(f64::NAN)),
            },
            serde_json::Value::String(s) => Lit::Str(s.clone()),
            serde_json::Value::Array(a) => Lit::List(a.iter().map(Lit::from_json).collect()),
            serde_json::Value::Object(o) => Lit::Dict(o.iter().map(|(k, v)| (k.clone(), Lit::from_json(v))).collect()),
        }
    }
}

/// Why a call did not bind. `code` is the fact code.
#[derive(Debug)]
pub struct BindError {
    pub code: &'static str,
    pub message: String,
}

/// A call bound to its statement: every given value checked against its field's type.
#[derive(Debug)]
pub struct Bound {
    pub stmt: &'static Stmt,
    pub vals: BTreeMap<&'static str, Lit>,
    pub rest: Vec<Lit>,
}

impl Bound {
    pub fn lit(&self, name: &str) -> Option<&Lit> {
        self.vals.get(name)
    }

    pub fn num(&self, name: &str) -> Option<f64> {
        self.lit(name).and_then(Lit::as_f64)
    }

    pub fn str(&self, name: &str) -> Option<&str> {
        self.lit(name).and_then(Lit::as_str)
    }

    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.lit(name) {
            Some(Lit::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn count(&self, name: &str) -> Option<u32> {
        match self.lit(name) {
            Some(Lit::Int(i)) => u32::try_from(*i).ok(),
            _ => None,
        }
    }

    /// A list of strings (a single string is a list of one).
    pub fn strs(&self, name: &str) -> Option<Vec<String>> {
        match self.lit(name)? {
            Lit::Str(s) => Some(vec![s.clone()]),
            Lit::List(items) => Some(items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect()),
            _ => None,
        }
    }

    pub fn rest_strs(&self) -> Vec<String> {
        self.rest.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()
    }
}

fn check(stmt: &Stmt, f: &Field, v: &Lit) -> Result<(), BindError> {
    let bad = |want: String| BindError {
        code: "lang.type",
        message: format!("{}(): {}= is {} ({}), and it takes {}", stmt.name, f.name, short(v), v.type_name(), want),
    };
    let ok = match f.ty {
        Ty::Num(_) => v.as_f64().is_some_and(|x| x.is_finite() && x > 0.0),
        Ty::NumZero(_) => v.as_f64().is_some_and(|x| x.is_finite() && x >= 0.0),
        Ty::Count => matches!(v, Lit::Int(i) if *i >= 0),
        Ty::Bool => matches!(v, Lit::Bool(_)),
        Ty::Str | Ty::Net => matches!(v, Lit::Str(_)),
        Ty::Pad => v.as_str().is_some_and(|s| pcbc_model::PadRef::parse(s).is_some()),
        Ty::Word(words) => v.as_str().is_some_and(|s| words.contains(&s)),
        Ty::Strs => match v {
            Lit::Str(_) => true,
            Lit::List(items) => items.iter().all(|i| matches!(i, Lit::Str(_))),
            _ => false,
        },
        Ty::AmpsOrDraws => match v {
            Lit::Dict(d) => {
                !d.is_empty()
                    && d.iter().all(|(k, x)| {
                        pcbc_model::PadRef::parse(k).is_some() && x.as_f64().is_some_and(|a| a.is_finite() && a > 0.0)
                    })
            }
            _ => v.as_f64().is_some_and(|x| x.is_finite() && x > 0.0),
        },
        Ty::Standard | Ty::Dict => matches!(v, Lit::Dict(_)),
        Ty::Fab => matches!(v, Lit::Fab(_)),
        Ty::Stack => {
            matches!(v, Lit::List(items) if !items.is_empty() && items.iter().all(|i| matches!(i, Lit::Stack(_))))
        }
        Ty::Dicts => matches!(v, Lit::List(items) if items.iter().all(|i| matches!(i, Lit::Dict(_)))),
        Ty::Pair2(_) => {
            matches!(v, Lit::List(items) if items.len() == 2 && items.iter().all(|i| i.as_f64().is_some_and(|x| x.is_finite() && x > 0.0)))
        }
        Ty::Counts => matches!(v, Lit::List(items) if items.iter().all(|i| matches!(i, Lit::Int(x) if *x >= 0))),
    };
    if ok {
        Ok(())
    } else {
        Err(bad(f.ty.describe()))
    }
}

fn short(v: &Lit) -> String {
    let s = match v {
        Lit::Str(s) => format!("{s:?}"),
        Lit::Int(i) => i.to_string(),
        Lit::Float(f) => f.to_string(),
        Lit::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        other => other.type_name(),
    };
    if s.len() > 40 {
        format!("{}…", &s[..s.char_indices().nth(40).map_or(s.len(), |(i, _)| i)])
    } else {
        s
    }
}

/// Bind positional and named arguments to a statement. A `None` value is an absent one.
pub fn bind(stmt: &'static Stmt, positional: Vec<Lit>, named: Vec<(String, Lit)>) -> Result<Bound, BindError> {
    let mut vals = BTreeMap::new();
    let mut rest = Vec::new();
    let mut pos = positional.into_iter();
    for f in stmt.positional {
        match pos.next() {
            Some(Lit::None) | None => {}
            Some(v) => {
                check(stmt, f, &v)?;
                vals.insert(f.name, v);
            }
        }
    }
    for v in pos {
        let Some(var) = &stmt.variadic else {
            return Err(BindError {
                code: "lang.arguments",
                message: format!(
                    "{}() takes {} positional argument(s) ({}), and more were given",
                    stmt.name,
                    stmt.positional.len(),
                    names(stmt.positional)
                ),
            });
        };
        check(stmt, var, &v)?;
        rest.push(v);
    }
    for (k, v) in named {
        let Some(f) = stmt.named.iter().chain(stmt.positional.iter()).find(|f| f.name == k) else {
            if let Some((_, lives)) = stmt.elsewhere.iter().find(|(kw, _)| *kw == k) {
                return Err(BindError {
                    code: "lang.keyword_elsewhere",
                    message: format!("{}() takes no {k}=: {lives}", stmt.name),
                });
            }
            return Err(BindError {
                code: "lang.unknown_keyword",
                message: format!("{}() takes no {k}=; it takes {}", stmt.name, names(stmt.named)),
            });
        };
        if vals.contains_key(f.name) {
            return Err(BindError {
                code: "lang.arguments",
                message: format!("{}(): {}= is given twice", stmt.name, f.name),
            });
        }
        if v == Lit::None {
            continue;
        }
        check(stmt, f, &v)?;
        vals.insert(f.name, v);
    }
    for f in stmt.positional.iter().chain(stmt.named.iter()) {
        if f.required && !vals.contains_key(f.name) {
            return Err(BindError {
                code: "lang.missing_argument",
                message: format!("{}() needs {}= ({})", stmt.name, f.name, f.doc),
            });
        }
    }
    if let Some(var) = &stmt.variadic {
        if var.required && rest.is_empty() {
            return Err(BindError {
                code: "lang.missing_argument",
                message: format!("{}() needs {} ({})", stmt.name, var.name, var.doc),
            });
        }
    }
    Ok(Bound { stmt, vals, rest })
}

fn names(fields: &[Field]) -> String {
    fields.iter().map(|f| format!("{}=", f.name)).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::statement;

    #[test]
    fn a_moved_keyword_names_where_it_lives() {
        let err =
            bind(statement("NetReq"), vec![Lit::Str("VIN".into())], vec![("amps".into(), Lit::Int(2))]).unwrap_err();
        assert_eq!(err.code, "lang.keyword_elsewhere");
        assert!(err.message.contains("Path"), "{}", err.message);
    }

    #[test]
    fn a_negative_current_is_a_type_fact() {
        let err = bind(
            statement("Path"),
            vec![Lit::Str("V".into()), Lit::Str("A.1".into()), Lit::Str("B.1".into())],
            vec![("amps".into(), Lit::Float(-1.0))],
        )
        .unwrap_err();
        assert_eq!(err.code, "lang.type");
    }

    #[test]
    fn none_is_absent() {
        let b = bind(
            statement("Pair"),
            vec![Lit::Str("P".into()), Lit::Str("N".into())],
            vec![("z_diff_ohm".into(), Lit::None)],
        )
        .unwrap();
        assert!(b.num("z_diff_ohm").is_none());
    }

    #[test]
    fn a_station_must_be_ref_dot_pin() {
        let err =
            bind(statement("Path"), vec![Lit::Str("V".into()), Lit::Str("A1".into()), Lit::Str("B.1".into())], vec![])
                .unwrap_err();
        assert_eq!(err.code, "lang.type");
    }
}
