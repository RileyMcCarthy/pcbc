//! The schematic sheet: `pcbc_model::prim` values ⇄ `.kicad_sch` text, and ⇄ the primitive lines of
//! `schematic.gen.star`. One writer (`sheet_text`) writes every sheet pcbc makes, in KiCad 10's order and layout
//! (rectangles, texts, junctions, no-connect marks, wires, labels, symbols, each kind by uuid), so `kicad-cli sch
//! upgrade` saves the body back unchanged. `decompile` reads a sheet back into the same values and refuses any token it
//! has no field for (`Unmapped`): a value pcbc cannot carry is a defect, never a silent loss. `prim_line` and
//! `parse_prim_line` are the gen file's one line per primitive, every field explicit.

use crate::sexp::{parse, Sexp};
use pcbc_model::prim::{
    Prim, SheetField, SheetHeader, SheetJunction, SheetLabel, SheetNoConnect, SheetRect, SheetSymbol, SheetText,
    SheetWire,
};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Unmapped(pub String);

impl fmt::Display for Unmapped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unmapped {}

/// A schematic coordinate as KiCad 10 writes it: at most 4 decimals (the sheet's 100 nm unit), no trailing zeros.
pub fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// A value rounded to what the file holds (4 decimals).
pub fn q4(v: f64) -> f64 {
    let r = (v * 10_000.0).round() / 10_000.0;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

fn quote(s: &str) -> String {
    Sexp::Str(s.to_string()).to_string()
}

fn yn(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

fn effects(out: &mut Vec<String>, ind: &str, size: f64, justify: &[String]) {
    out.push(format!("{ind}(effects"));
    out.push(format!("{ind}\t(font"));
    out.push(format!("{ind}\t\t(size {} {})", num(size), num(size)));
    out.push(format!("{ind}\t)"));
    if !justify.is_empty() {
        out.push(format!("{ind}\t(justify {})", justify.join(" ")));
    }
    out.push(format!("{ind})"));
}

/// One primitive, in the layout KiCad 10 saves it with.
pub fn write_prim(p: &Prim) -> String {
    let mut l: Vec<String> = Vec::new();
    match p {
        Prim::Rect(r) => {
            l.push("\t(rectangle".into());
            l.push(format!("\t\t(start {} {})", num(r.start.0), num(r.start.1)));
            l.push(format!("\t\t(end {} {})", num(r.end.0), num(r.end.1)));
            l.push("\t\t(stroke".into());
            l.push(format!("\t\t\t(width {})", num(r.width)));
            l.push(format!("\t\t\t(type {})", r.style));
            l.push("\t\t)".into());
            l.push("\t\t(fill".into());
            l.push("\t\t\t(type none)".into());
            l.push("\t\t)".into());
            l.push(format!("\t\t(uuid {})", quote(&r.uuid)));
            l.push("\t)".into());
        }
        Prim::Text(t) => {
            l.push(format!("\t(text {}", quote(&t.text)));
            l.push("\t\t(exclude_from_sim no)".into());
            l.push(format!("\t\t(at {} {} {})", num(t.at.0), num(t.at.1), num(t.angle)));
            effects(&mut l, "\t\t", t.size, &t.justify);
            l.push(format!("\t\t(uuid {})", quote(&t.uuid)));
            l.push("\t)".into());
        }
        Prim::Junction(j) => {
            l.push("\t(junction".into());
            l.push(format!("\t\t(at {} {})", num(j.at.0), num(j.at.1)));
            l.push("\t\t(diameter 0)".into());
            l.push("\t\t(color 0 0 0 0)".into());
            l.push(format!("\t\t(uuid {})", quote(&j.uuid)));
            l.push("\t)".into());
        }
        Prim::NoConnect(n) => {
            l.push("\t(no_connect".into());
            l.push(format!("\t\t(at {} {})", num(n.at.0), num(n.at.1)));
            l.push(format!("\t\t(uuid {})", quote(&n.uuid)));
            l.push("\t)".into());
        }
        Prim::Wire(w) => {
            l.push("\t(wire".into());
            l.push("\t\t(pts".into());
            l.push(format!("\t\t\t(xy {} {}) (xy {} {})", num(w.a.0), num(w.a.1), num(w.b.0), num(w.b.1)));
            l.push("\t\t)".into());
            l.push("\t\t(stroke".into());
            l.push("\t\t\t(width 0)".into());
            l.push("\t\t\t(type default)".into());
            l.push("\t\t)".into());
            l.push(format!("\t\t(uuid {})", quote(&w.uuid)));
            l.push("\t)".into());
        }
        Prim::Label(lb) => {
            l.push(format!("\t(label {}", quote(&lb.text)));
            l.push(format!("\t\t(at {} {} {})", num(lb.at.0), num(lb.at.1), num(lb.angle)));
            effects(&mut l, "\t\t", lb.size, &lb.justify);
            l.push(format!("\t\t(uuid {})", quote(&lb.uuid)));
            l.push("\t)".into());
        }
        Prim::Symbol(s) => {
            l.push("\t(symbol".into());
            l.push(format!("\t\t(lib_id {})", quote(&s.lib_id)));
            l.push(format!("\t\t(at {} {} {})", num(s.at.0), num(s.at.1), num(s.angle)));
            if !s.mirror.is_empty() {
                l.push(format!("\t\t(mirror {})", s.mirror));
            }
            l.push(format!("\t\t(unit {})", s.unit));
            l.push("\t\t(body_style 1)".into());
            l.push("\t\t(exclude_from_sim no)".into());
            l.push(format!("\t\t(in_bom {})", yn(s.in_bom)));
            l.push(format!("\t\t(on_board {})", yn(s.on_board)));
            l.push(format!("\t\t(in_pos_files {})", yn(s.on_board)));
            l.push("\t\t(dnp no)".into());
            l.push(format!("\t\t(uuid {})", quote(&s.uuid)));
            for f in &s.fields {
                l.push(format!("\t\t(property {} {}", quote(&f.name), quote(&f.value)));
                l.push(format!("\t\t\t(at {} {} {})", num(f.at.0), num(f.at.1), num(f.angle)));
                if f.hide {
                    l.push("\t\t\t(hide yes)".into());
                }
                l.push("\t\t\t(show_name no)".into());
                l.push("\t\t\t(do_not_autoplace no)".into());
                effects(&mut l, "\t\t\t", f.size, &f.justify);
                l.push("\t\t)".into());
            }
            for (n, u) in &s.pins {
                l.push(format!("\t\t(pin {}", quote(n)));
                l.push(format!("\t\t\t(uuid {})", quote(u)));
                l.push("\t\t)".into());
            }
            l.push("\t)".into());
        }
    }
    l.join("\n") + "\n"
}

/// The primitives in KiCad's order: by kind, then by uuid.
pub fn sorted(prims: &[Prim]) -> Vec<&Prim> {
    let mut v: Vec<&Prim> = prims.iter().collect();
    v.sort_by(|a, b| (a.kind_rank(), a.uuid()).cmp(&(b.kind_rank(), b.uuid())));
    v
}

/// The one writer of `schematic.kicad_sch`. `libs` is the sheet's library: each symbol's text, as the sheet names it
/// (`(symbol "pcbc:R" …)`), one per entry.
pub fn sheet_text(header: &SheetHeader, libs: &[String], prims: &[Prim]) -> String {
    let mut out = String::new();
    out.push_str("(kicad_sch\n");
    out.push_str(&format!("\t(version {})\n", header.version));
    out.push_str("\t(generator \"pcbc\")\n");
    out.push_str(&format!("\t(generator_version {})\n", quote(env!("CARGO_PKG_VERSION"))));
    out.push_str(&format!("\t(uuid {})\n", quote(&header.uuid)));
    out.push_str(&format!("\t(paper {})\n", quote(&header.paper)));
    out.push_str("\t(title_block\n");
    out.push_str(&format!("\t\t(title {})\n", quote(&header.title)));
    out.push_str("\t)\n");
    out.push_str("\t(lib_symbols\n");
    for lib in libs {
        out.push_str(&indent(lib, 2));
        out.push('\n');
    }
    out.push_str("\t)\n");
    for p in sorted(prims) {
        out.push_str(&write_prim(p));
    }
    out.push_str("\t(sheet_instances\n\t\t(path \"/\"\n\t\t\t(page \"1\")\n\t\t)\n\t)\n\t(embedded_fonts no)\n)\n");
    out
}

/// A project symbol library holding `libs` (each a `(symbol …)` text, named without a library nickname).
pub fn library_text(libs: &[String]) -> String {
    let mut out = String::from("(kicad_symbol_lib\n\t(version 20251024)\n\t(generator \"pcbc\")\n");
    out.push_str(&format!("\t(generator_version {})\n", quote(env!("CARGO_PKG_VERSION"))));
    for lib in libs {
        out.push_str(&indent(lib, 1));
        out.push('\n');
    }
    out.push_str(")\n");
    out
}

fn indent(text: &str, tabs: usize) -> String {
    let pad = "\t".repeat(tabs);
    text.lines().map(|l| format!("{pad}{l}")).collect::<Vec<_>>().join("\n")
}

// ------------------------------------------------------------------ decompile

fn kids<'a>(node: &'a Sexp, where_: &str, allowed: &[&str]) -> Result<Vec<&'a Sexp>, Unmapped> {
    let mut out = Vec::new();
    for c in node.items().iter().skip(1) {
        if let Sexp::List(_) = c {
            let h = c.head().unwrap_or("");
            if !allowed.contains(&h) {
                return Err(Unmapped(format!("{where_}: ({h} …) has no field in pcbc's sheet primitives")));
            }
            out.push(c);
        }
    }
    Ok(out)
}

fn one<'a>(ks: &[&'a Sexp], head: &str, where_: &str) -> Result<&'a Sexp, Unmapped> {
    ks.iter().find(|k| k.head() == Some(head)).copied().ok_or_else(|| Unmapped(format!("{where_}: no ({head} …)")))
}

fn f(node: &Sexp, i: usize, where_: &str) -> Result<f64, Unmapped> {
    node.items().get(i).and_then(Sexp::number).ok_or_else(|| Unmapped(format!("{where_}: item {i} is not a number")))
}

fn xy(node: &Sexp, where_: &str) -> Result<(f64, f64), Unmapped> {
    Ok((f(node, 1, where_)?, f(node, 2, where_)?))
}

fn word<'a>(node: &'a Sexp, i: usize, where_: &str) -> Result<&'a str, Unmapped> {
    node.items().get(i).and_then(Sexp::text).ok_or_else(|| Unmapped(format!("{where_}: item {i} is missing")))
}

fn must(node: &Sexp, i: usize, want: &str, where_: &str) -> Result<(), Unmapped> {
    let got = word(node, i, where_)?;
    if got != want {
        return Err(Unmapped(format!("{where_}: {got} where pcbc writes {want}; no field carries it")));
    }
    Ok(())
}

fn flag(node: &Sexp, where_: &str) -> Result<bool, Unmapped> {
    match word(node, 1, where_)? {
        "yes" => Ok(true),
        "no" => Ok(false),
        other => Err(Unmapped(format!("{where_}: {other} is neither yes nor no"))),
    }
}

fn effects_of(node: &Sexp, where_: &str) -> Result<(f64, Vec<String>), Unmapped> {
    let k = kids(node, where_, &["font", "justify"])?;
    let font = one(&k, "font", where_)?;
    let fk = kids(font, where_, &["size"])?;
    let size = f(one(&fk, "size", where_)?, 1, where_)?;
    let just = match k.iter().find(|c| c.head() == Some("justify")) {
        Some(j) => j.items()[1..].iter().filter_map(Sexp::text).map(str::to_string).collect(),
        None => Vec::new(),
    };
    Ok((size, just))
}

fn at3(node: &Sexp, where_: &str) -> Result<((f64, f64), f64), Unmapped> {
    let angle = node.items().get(3).and_then(Sexp::number).unwrap_or(0.0);
    Ok((xy(node, where_)?, angle))
}

fn prim(node: &Sexp) -> Result<Prim, Unmapped> {
    let h = node.head().unwrap_or("");
    let w = format!("({h})");
    let w = w.as_str();
    let uuid = |k: &[&Sexp]| -> Result<String, Unmapped> { Ok(word(one(k, "uuid", w)?, 1, w)?.to_string()) };
    Ok(match h {
        "rectangle" => {
            let k = kids(node, w, &["start", "end", "stroke", "fill", "uuid"])?;
            let st = kids(one(&k, "stroke", w)?, w, &["width", "type"])?;
            let fl = kids(one(&k, "fill", w)?, w, &["type"])?;
            must(one(&fl, "type", w)?, 1, "none", w)?;
            Prim::Rect(SheetRect {
                start: xy(one(&k, "start", w)?, w)?,
                end: xy(one(&k, "end", w)?, w)?,
                width: f(one(&st, "width", w)?, 1, w)?,
                style: word(one(&st, "type", w)?, 1, w)?.to_string(),
                uuid: uuid(&k)?,
            })
        }
        "text" => {
            let k = kids(node, w, &["exclude_from_sim", "at", "effects", "uuid"])?;
            if let Some(e) = k.iter().find(|c| c.head() == Some("exclude_from_sim")) {
                must(e, 1, "no", w)?;
            }
            let (at, angle) = at3(one(&k, "at", w)?, w)?;
            let (size, justify) = effects_of(one(&k, "effects", w)?, w)?;
            Prim::Text(SheetText { text: word(node, 1, w)?.to_string(), at, angle, size, justify, uuid: uuid(&k)? })
        }
        "junction" => {
            let k = kids(node, w, &["at", "diameter", "color", "uuid"])?;
            must(one(&k, "diameter", w)?, 1, "0", w)?;
            for i in 1..5 {
                must(one(&k, "color", w)?, i, "0", w)?;
            }
            Prim::Junction(SheetJunction { at: xy(one(&k, "at", w)?, w)?, uuid: uuid(&k)? })
        }
        "no_connect" => {
            let k = kids(node, w, &["at", "uuid"])?;
            Prim::NoConnect(SheetNoConnect { at: xy(one(&k, "at", w)?, w)?, uuid: uuid(&k)? })
        }
        "wire" => {
            let k = kids(node, w, &["pts", "stroke", "uuid"])?;
            let pts: Vec<&Sexp> = one(&k, "pts", w)?.children("xy").collect();
            if pts.len() != 2 || one(&k, "pts", w)?.items().len() != 3 {
                return Err(Unmapped(format!("{w}: a wire of {} points; pcbc carries a wire of two", pts.len())));
            }
            let st = kids(one(&k, "stroke", w)?, w, &["width", "type"])?;
            must(one(&st, "width", w)?, 1, "0", w)?;
            must(one(&st, "type", w)?, 1, "default", w)?;
            Prim::Wire(SheetWire { a: xy(pts[0], w)?, b: xy(pts[1], w)?, uuid: uuid(&k)? })
        }
        "label" => {
            let k = kids(node, w, &["at", "effects", "uuid"])?;
            let (at, angle) = at3(one(&k, "at", w)?, w)?;
            let (size, justify) = effects_of(one(&k, "effects", w)?, w)?;
            Prim::Label(SheetLabel { text: word(node, 1, w)?.to_string(), at, angle, size, justify, uuid: uuid(&k)? })
        }
        "symbol" => {
            let k = kids(
                node,
                w,
                &[
                    "lib_id",
                    "at",
                    "mirror",
                    "unit",
                    "body_style",
                    "exclude_from_sim",
                    "in_bom",
                    "on_board",
                    "in_pos_files",
                    "dnp",
                    "uuid",
                    "property",
                    "pin",
                ],
            )?;
            for (head, want) in [("body_style", "1"), ("exclude_from_sim", "no"), ("dnp", "no")] {
                if let Some(c) = k.iter().find(|c| c.head() == Some(head)) {
                    must(c, 1, want, w)?;
                }
            }
            let (at, angle) = at3(one(&k, "at", w)?, w)?;
            let on_board = flag(one(&k, "on_board", w)?, w)?;
            if let Some(c) = k.iter().find(|c| c.head() == Some("in_pos_files")) {
                if flag(c, w)? != on_board {
                    return Err(Unmapped(format!("{w}: in_pos_files differs from on_board; pcbc writes them alike")));
                }
            }
            let mut fields = Vec::new();
            for pr in k.iter().filter(|c| c.head() == Some("property")) {
                let pw = "(symbol (property))";
                let pk = kids(pr, pw, &["at", "hide", "show_name", "do_not_autoplace", "effects"])?;
                for head in ["show_name", "do_not_autoplace"] {
                    if let Some(c) = pk.iter().find(|c| c.head() == Some(head)) {
                        must(c, 1, "no", pw)?;
                    }
                }
                let (pat, pang) = at3(one(&pk, "at", pw)?, pw)?;
                let (size, justify) = effects_of(one(&pk, "effects", pw)?, pw)?;
                let hide = match pk.iter().find(|c| c.head() == Some("hide")) {
                    Some(c) => flag(c, pw)?,
                    None => false,
                };
                fields.push(SheetField {
                    name: word(pr, 1, pw)?.to_string(),
                    value: word(pr, 2, pw)?.to_string(),
                    at: pat,
                    angle: pang,
                    hide,
                    size,
                    justify,
                });
            }
            let mut pins = Vec::new();
            for pn in k.iter().filter(|c| c.head() == Some("pin")) {
                let pk = kids(pn, "(symbol (pin))", &["uuid"])?;
                pins.push((word(pn, 1, w)?.to_string(), word(one(&pk, "uuid", w)?, 1, w)?.to_string()));
            }
            let mirror = match k.iter().find(|c| c.head() == Some("mirror")) {
                Some(m) => word(m, 1, w)?.to_string(),
                None => String::new(),
            };
            Prim::Symbol(SheetSymbol {
                lib_id: word(one(&k, "lib_id", w)?, 1, w)?.to_string(),
                at,
                angle,
                mirror,
                unit: f(one(&k, "unit", w)?, 1, w)? as u32,
                in_bom: flag(one(&k, "in_bom", w)?, w)?,
                on_board,
                uuid: uuid(&k)?,
                fields,
                pins,
            })
        }
        other => return Err(Unmapped(format!("({other} …) at the sheet's top level is no primitive pcbc carries"))),
    })
}

/// A `.kicad_sch` as its header, its library (each symbol as text) and its primitives, field for field.
pub fn decompile(text: &str) -> Result<(SheetHeader, Vec<String>, Vec<Prim>), Unmapped> {
    let tree = parse(text).map_err(|e| Unmapped(format!("not an S-expression: {e}")))?;
    if tree.head() != Some("kicad_sch") {
        return Err(Unmapped("not a kicad_sch".into()));
    }
    let mut header =
        SheetHeader { version: String::new(), uuid: String::new(), paper: String::new(), title: String::new() };
    let mut libs = Vec::new();
    let mut prims = Vec::new();
    for node in tree.items().iter().skip(1) {
        match node.head() {
            Some("version") => header.version = word(node, 1, "(version)")?.to_string(),
            Some("uuid") => header.uuid = word(node, 1, "(uuid)")?.to_string(),
            Some("paper") => header.paper = word(node, 1, "(paper)")?.to_string(),
            Some("title_block") => {
                if let Some(t) = node.child("title") {
                    header.title = word(t, 1, "(title)")?.to_string();
                }
            }
            Some("lib_symbols") => {
                libs = node.children("symbol").map(|s| s.pretty(0)).collect();
            }
            Some("generator" | "generator_version" | "sheet_instances" | "embedded_fonts") => {}
            Some(_) => prims.push(prim(node)?),
            None => return Err(Unmapped("an atom at the sheet's top level".into())),
        }
    }
    Ok((header, libs, prims))
}

// ------------------------------------------------------------------ gen lines

fn lit_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn lit_pt(p: (f64, f64)) -> String {
    format!("({}, {})", num(p.0), num(p.1))
}

fn lit_bool(b: bool) -> &'static str {
    if b {
        "True"
    } else {
        "False"
    }
}

fn lit_words(w: &[String]) -> String {
    format!("[{}]", w.iter().map(|s| lit_str(s)).collect::<Vec<_>>().join(", "))
}

fn field_line(fl: &SheetField) -> String {
    format!(
        "SheetField({}, {}, at={}, angle={}, hide={}, size={}, justify={})",
        lit_str(&fl.name),
        lit_str(&fl.value),
        lit_pt(fl.at),
        num(fl.angle),
        lit_bool(fl.hide),
        num(fl.size),
        lit_words(&fl.justify)
    )
}

/// A primitive as one gen line: every field explicit, in a fixed order.
pub fn prim_line(p: &Prim) -> String {
    match p {
        Prim::Rect(r) => format!(
            "SheetRect({}, {}, width={}, style={}, uuid={})",
            lit_pt(r.start),
            lit_pt(r.end),
            num(r.width),
            lit_str(&r.style),
            lit_str(&r.uuid)
        ),
        Prim::Text(t) => format!(
            "SheetText({}, at={}, angle={}, size={}, justify={}, uuid={})",
            lit_str(&t.text),
            lit_pt(t.at),
            num(t.angle),
            num(t.size),
            lit_words(&t.justify),
            lit_str(&t.uuid)
        ),
        Prim::Junction(j) => format!("SheetJunction({}, uuid={})", lit_pt(j.at), lit_str(&j.uuid)),
        Prim::NoConnect(n) => format!("SheetNoConnect({}, uuid={})", lit_pt(n.at), lit_str(&n.uuid)),
        Prim::Wire(w) => format!("SheetWire({}, {}, uuid={})", lit_pt(w.a), lit_pt(w.b), lit_str(&w.uuid)),
        Prim::Label(l) => format!(
            "SheetLabel({}, at={}, angle={}, size={}, justify={}, uuid={})",
            lit_str(&l.text),
            lit_pt(l.at),
            num(l.angle),
            num(l.size),
            lit_words(&l.justify),
            lit_str(&l.uuid)
        ),
        Prim::Symbol(s) => format!(
            "SheetSymbol({}, at={}, angle={}, mirror={}, unit={}, in_bom={}, on_board={}, uuid={}, fields=[{}], pins=[{}])",
            lit_str(&s.lib_id),
            lit_pt(s.at),
            num(s.angle),
            lit_str(&s.mirror),
            s.unit,
            lit_bool(s.in_bom),
            lit_bool(s.on_board),
            lit_str(&s.uuid),
            s.fields.iter().map(field_line).collect::<Vec<_>>().join(", "),
            s.pins.iter().map(|(n, u)| format!("({}, {})", lit_str(n), lit_str(u))).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// The names of the primitive constructors a gen line may start with.
pub const PRIM_NAMES: &[&str] = &[
    "SheetRect",
    "SheetText",
    "SheetJunction",
    "SheetNoConnect",
    "SheetWire",
    "SheetLabel",
    "SheetSymbol",
    "SheetField",
];

#[derive(Clone, Debug, PartialEq)]
enum V {
    Num(f64),
    Str(String),
    Bool(bool),
    Seq(Vec<V>),
    Call(String, Vec<V>, Vec<(String, V)>),
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn err(&self, m: &str) -> Unmapped {
        Unmapped(format!("column {}: {m}", self.i + 1))
    }

    fn ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_whitespace() {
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

    fn ident(&mut self) -> String {
        self.ws();
        let start = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
    }

    fn value(&mut self) -> Result<V, Unmapped> {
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

struct Args {
    name: String,
    pos: Vec<V>,
    kw: Vec<(String, V)>,
}

impl Args {
    fn take(&mut self, key: &str, i: Option<usize>) -> Result<V, Unmapped> {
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

    fn done(&self) -> Result<(), Unmapped> {
        if let Some((k, _)) = self.kw.first() {
            return Err(Unmapped(format!("{}() takes no {k}=", self.name)));
        }
        Ok(())
    }
}

fn as_num(v: V, what: &str) -> Result<f64, Unmapped> {
    match v {
        V::Num(n) => Ok(n),
        _ => Err(Unmapped(format!("{what} is not a number"))),
    }
}

fn as_str(v: V, what: &str) -> Result<String, Unmapped> {
    match v {
        V::Str(s) => Ok(s),
        _ => Err(Unmapped(format!("{what} is not a string"))),
    }
}

fn as_bool(v: V, what: &str) -> Result<bool, Unmapped> {
    match v {
        V::Bool(b) => Ok(b),
        _ => Err(Unmapped(format!("{what} is not True or False"))),
    }
}

fn as_pt(v: V, what: &str) -> Result<(f64, f64), Unmapped> {
    match v {
        V::Seq(items) if items.len() == 2 => {
            let mut it = items.into_iter();
            Ok((as_num(it.next().unwrap_or(V::Bool(false)), what)?, as_num(it.next().unwrap_or(V::Bool(false)), what)?))
        }
        _ => Err(Unmapped(format!("{what} is not a point (x, y)"))),
    }
}

fn as_words(v: V, what: &str) -> Result<Vec<String>, Unmapped> {
    match v {
        V::Seq(items) => items.into_iter().map(|i| as_str(i, what)).collect(),
        _ => Err(Unmapped(format!("{what} is not a list of words"))),
    }
}

fn args(v: V, want: &str) -> Result<Args, Unmapped> {
    match v {
        V::Call(name, pos, kw) if name == want => Ok(Args { name, pos, kw }),
        V::Call(name, ..) => Err(Unmapped(format!("{name}() where {want}() belongs"))),
        _ => Err(Unmapped(format!("{want}() expected"))),
    }
}

fn field_of(v: V) -> Result<SheetField, Unmapped> {
    let mut a = args(v, "SheetField")?;
    let out = SheetField {
        name: as_str(a.take("name", Some(0))?, "name")?,
        value: as_str(a.take("value", Some(1))?, "value")?,
        at: as_pt(a.take("at", None)?, "at")?,
        angle: as_num(a.take("angle", None)?, "angle")?,
        hide: as_bool(a.take("hide", None)?, "hide")?,
        size: as_num(a.take("size", None)?, "size")?,
        justify: as_words(a.take("justify", None)?, "justify")?,
    };
    a.done()?;
    Ok(out)
}

/// A gen line written by `prim_line`, read back.
pub fn parse_prim_line(line: &str) -> Result<Prim, Unmapped> {
    let mut p = P { s: line.trim().as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err("text after the primitive"));
    }
    let V::Call(name, _, _) = &v else { return Err(Unmapped("a gen primitive line is one call".into())) };
    let name = name.clone();
    let mut a = args(v, &name)?;
    let uuid = |a: &mut Args| -> Result<String, Unmapped> { as_str(a.take("uuid", None)?, "uuid") };
    let out = match name.as_str() {
        "SheetRect" => Prim::Rect(SheetRect {
            start: as_pt(a.take("start", Some(0))?, "start")?,
            end: as_pt(a.take("end", Some(1))?, "end")?,
            width: as_num(a.take("width", None)?, "width")?,
            style: as_str(a.take("style", None)?, "style")?,
            uuid: uuid(&mut a)?,
        }),
        "SheetText" => Prim::Text(SheetText {
            text: as_str(a.take("text", Some(0))?, "text")?,
            at: as_pt(a.take("at", None)?, "at")?,
            angle: as_num(a.take("angle", None)?, "angle")?,
            size: as_num(a.take("size", None)?, "size")?,
            justify: as_words(a.take("justify", None)?, "justify")?,
            uuid: uuid(&mut a)?,
        }),
        "SheetJunction" => {
            Prim::Junction(SheetJunction { at: as_pt(a.take("at", Some(0))?, "at")?, uuid: uuid(&mut a)? })
        }
        "SheetNoConnect" => {
            Prim::NoConnect(SheetNoConnect { at: as_pt(a.take("at", Some(0))?, "at")?, uuid: uuid(&mut a)? })
        }
        "SheetWire" => Prim::Wire(SheetWire {
            a: as_pt(a.take("a", Some(0))?, "a")?,
            b: as_pt(a.take("b", Some(1))?, "b")?,
            uuid: uuid(&mut a)?,
        }),
        "SheetLabel" => Prim::Label(SheetLabel {
            text: as_str(a.take("text", Some(0))?, "text")?,
            at: as_pt(a.take("at", None)?, "at")?,
            angle: as_num(a.take("angle", None)?, "angle")?,
            size: as_num(a.take("size", None)?, "size")?,
            justify: as_words(a.take("justify", None)?, "justify")?,
            uuid: uuid(&mut a)?,
        }),
        "SheetSymbol" => {
            let fields = match a.take("fields", None)? {
                V::Seq(items) => items.into_iter().map(field_of).collect::<Result<Vec<_>, _>>()?,
                _ => return Err(Unmapped("fields is not a list".into())),
            };
            let pins = match a.take("pins", None)? {
                V::Seq(items) => items
                    .into_iter()
                    .map(|i| match i {
                        V::Seq(pair) if pair.len() == 2 => {
                            let mut it = pair.into_iter();
                            Ok((
                                as_str(it.next().unwrap_or(V::Bool(false)), "pin")?,
                                as_str(it.next().unwrap_or(V::Bool(false)), "pin uuid")?,
                            ))
                        }
                        _ => Err(Unmapped("a pin is (number, uuid)".into())),
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                _ => return Err(Unmapped("pins is not a list".into())),
            };
            Prim::Symbol(SheetSymbol {
                lib_id: as_str(a.take("lib_id", Some(0))?, "lib_id")?,
                at: as_pt(a.take("at", None)?, "at")?,
                angle: as_num(a.take("angle", None)?, "angle")?,
                mirror: as_str(a.take("mirror", None)?, "mirror")?,
                unit: as_num(a.take("unit", None)?, "unit")? as u32,
                in_bom: as_bool(a.take("in_bom", None)?, "in_bom")?,
                on_board: as_bool(a.take("on_board", None)?, "on_board")?,
                uuid: uuid(&mut a)?,
                fields,
                pins,
            })
        }
        other => return Err(Unmapped(format!("{other}() is no sheet primitive"))),
    };
    a.done()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Prim> {
        vec![
            Prim::Wire(SheetWire { a: (10.16, 5.08), b: (20.32, 5.08), uuid: "b".into() }),
            Prim::Junction(SheetJunction { at: (20.32, 5.08), uuid: "c".into() }),
            Prim::NoConnect(SheetNoConnect { at: (1.27, -2.54), uuid: "d".into() }),
            Prim::Label(SheetLabel {
                text: "EN \"x\"".into(),
                at: (3.81, 7.62),
                angle: 180.0,
                size: 1.27,
                justify: vec!["right".into(), "bottom".into()],
                uuid: "e".into(),
            }),
            Prim::Rect(SheetRect {
                start: (0.0, 0.0),
                end: (50.8, 25.4),
                width: 0.254,
                style: "dash".into(),
                uuid: "f".into(),
            }),
            Prim::Text(SheetText {
                text: "MCU".into(),
                at: (1.27, 1.27),
                angle: 0.0,
                size: 2.54,
                justify: vec!["left".into(), "top".into()],
                uuid: "g".into(),
            }),
            Prim::Symbol(SheetSymbol {
                lib_id: "pcbc:R".into(),
                at: (12.7, 25.4),
                angle: 90.0,
                mirror: "y".into(),
                unit: 1,
                in_bom: true,
                on_board: true,
                uuid: "a".into(),
                fields: vec![SheetField {
                    name: "Reference".into(),
                    value: "R1".into(),
                    at: (15.24, 25.4),
                    angle: 0.0,
                    hide: false,
                    size: 1.27,
                    justify: vec!["left".into()],
                }],
                pins: vec![("1".into(), "p1".into()), ("2".into(), "p2".into())],
            }),
        ]
    }

    #[test]
    fn a_sheet_decompiles_to_the_primitives_it_was_written_from() {
        let header =
            SheetHeader { version: "20260306".into(), uuid: "u".into(), paper: "A4".into(), title: "t".into() };
        let prims = sample();
        let text = sheet_text(&header, &[], &prims);
        let (h, libs, back) = decompile(&text).unwrap();
        assert_eq!(h, header);
        assert!(libs.is_empty());
        let want: Vec<Prim> = sorted(&prims).into_iter().cloned().collect();
        assert_eq!(back, want);
        assert_eq!(sheet_text(&h, &libs, &back), text);
    }

    #[test]
    fn a_gen_line_reads_back_to_its_primitive() {
        for p in sample() {
            let line = prim_line(&p);
            assert_eq!(parse_prim_line(&line).unwrap(), p, "{line}");
        }
    }

    #[test]
    fn a_token_pcbc_has_no_field_for_is_refused() {
        let text = "(kicad_sch (version 1) (uuid \"u\") (paper \"A4\") (wire (pts (xy 0 0) (xy 1 0)) (stroke (width 0.5) (type default)) (uuid \"w\")))";
        assert!(decompile(text).unwrap_err().0.contains("0.5"));
        let text = "(kicad_sch (bus (pts (xy 0 0) (xy 1 0))))";
        assert!(decompile(text).is_err());
    }

    #[test]
    fn numbers_are_written_as_kicad_writes_them() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(2.54), "2.54");
        assert_eq!(num(12.700000001), "12.7");
        assert_eq!(q4(1.23456), 1.2346);
    }
}
