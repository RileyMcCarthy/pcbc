//! `layout.core.star` → `LayoutCore` (docs/rust-architecture.md §18.2). The file beside the board holds the placement's
//! decisions only; it is read with its own read log, so editing it re-places the board and never makes the sheet stale.
//! Each statement is checked alone here (one form per line, the 0.05 mm grid, `REF.PIN`, one line per key); what needs
//! the circuit (a reference, a pin, a net) is the place stage's (`pcbc-place`).

use crate::build::{err, BuildError, Built};
use crate::ctx::{display_path, evaluate, normalize, Ctx, Mode, Ret, Shared, RECORDED};
use crate::lit::{Bound, Lit};
use pcbc_model::layout::{
    grid_nearest, mm_text, nm, on_grid, Anchor, BoxTerm, FiducialDecl, Keepout, KeepoutWord, LayoutCore, OutlineDecl,
    Place, Rect, RefDecl, Side, SilkDecl, SilkShape, Turn, GRID_MM,
};
use pcbc_model::copper::{Angles, LinkKey, Track, ViaDecl};
use pcbc_model::{Fact, ReadLog, Span};
use std::path::Path;
use std::rc::Rc;

/// The layout core file's name, beside the board file.
pub const CORE_FILE: &str = "layout.core.star";

/// What the place stage reads beside the design: the core's decisions, the facts its lines give, its own read log.
#[derive(Clone, Debug)]
pub struct LayoutLoad {
    pub core: LayoutCore,
    pub facts: Vec<Fact>,
    pub reads: ReadLog,
}

fn twice(what: &str, line: u32) -> BuildError {
    err(
        "place.duplicate",
        format!("{what} is already written at {CORE_FILE}:{line}; one line per key, and pcbc does not pick between them"),
    )
}

/// A point that must be on the 0.05 mm grid: off it is `place.grid`, naming the nearest point on it.
fn grid_point(b: &Bound, name: &str, what: &str) -> Result<Option<(i64, i64)>, BuildError> {
    let Some(Lit::List(items)) = b.lit(name) else { return Ok(None) };
    let (x, y) = (items[0].as_f64().unwrap_or(0.0), items[1].as_f64().unwrap_or(0.0));
    let (xn, yn) = (nm(x), nm(y));
    if on_grid(xn) && on_grid(yn) {
        return Ok(Some((xn, yn)));
    }
    let (gx, gy) = (grid_nearest(xn), grid_nearest(yn));
    Err(err(
        "place.grid",
        format!(
            "{what}: {name}=({x}, {y}) is off the {GRID_MM} mm placement grid; the nearest point on it is ({}, {}), {:+} mm in x and {:+} mm in y from there. Every origin sits on the grid (direction §5d) and pcbc never moves a written one onto it: this line is refused, and the part is drafted as if it were not written (layout.gen.star says where it stands)",
            mm_text(gx),
            mm_text(gy),
            (gx - xn) as f64 / 1e6,
            (gy - yn) as f64 / 1e6
        ),
    ))
}

fn grid_length(b: &Bound, name: &str, what: &str) -> Result<i64, BuildError> {
    let v = b.num(name).unwrap_or(0.0);
    let n = nm(v);
    if on_grid(n) {
        Ok(n)
    } else {
        Err(err(
            "place.grid",
            format!(
                "{what}: {name}={v} is no whole number of {GRID_MM} mm steps (the nearest is {})",
                mm_text(grid_nearest(n))
            ),
        ))
    }
}

/// A point in mm (any position: a silk drawing is no origin, §5d's grid is for parts).
fn point(b: &Bound, name: &str) -> Option<(i64, i64)> {
    let Some(Lit::List(items)) = b.lit(name) else { return None };
    Some((nm(items[0].as_f64().unwrap_or(0.0)), nm(items[1].as_f64().unwrap_or(0.0))))
}

/// `REF.PIN`, each part non-empty.
fn pin_ref(what: &str, v: &str) -> Result<String, BuildError> {
    let v = v.trim();
    match v.split_once('.') {
        Some((k, p)) if !k.is_empty() && !p.is_empty() => Ok(v.to_string()),
        _ => Err(err("place.pin_ref", format!("{what}: to={v:?} is not REF.PIN (\"U1.VIN\", \"J1.3\")"))),
    }
}

fn place(core: &LayoutCore, b: &Bound, at: Span) -> Result<Place, BuildError> {
    let key = b.str("key").map(|s| s.trim().to_string()).unwrap_or_default();
    let what = format!("Place({key:?})");
    if let Some(o) = core.places.iter().find(|p| p.key == key) {
        return Err(twice(&what, o.at.line));
    }
    let has = |k: &str| b.lit(k).is_some();
    let terms: Vec<&str> = ["left", "right", "top", "bottom"].into_iter().filter(|k| has(k)).collect();
    let forms: Vec<&str> = [("at", has("at")), ("box terms", !terms.is_empty() && !has("edge")), ("edge", has("edge")), ("to", has("to"))]
        .into_iter()
        .filter(|(_, on)| *on)
        .map(|(n, _)| n)
        .collect();
    let anchors = |m: String| err("place.anchors", format!("{what}: {m}"));
    if forms.len() > 1 {
        return Err(anchors(format!(
            "{} are {} forms of place; a Place takes one (at=, box terms, edge=, or to=)",
            forms.join(" and "),
            forms.len()
        )));
    }
    if has("side") && !has("to") {
        return Err(anchors("side= belongs to to= (the side of the target the part stands on)".into()));
    }
    let term = |k: &str| -> BoxTerm {
        BoxTerm { side: Side::parse(k).unwrap_or(Side::Left), at: nm(b.num(k).unwrap_or(0.0)) }
    };
    let rotate = b.int("rotate").and_then(Turn::of_degrees);
    let anchor = match forms.first().copied() {
        Some("at") => {
            let (x, y) = grid_point(b, "at", &what)?.unwrap_or_default();
            Anchor::At { x, y }
        }
        Some("edge") => {
            let side = b.str("edge").and_then(Side::parse).unwrap_or(Side::Left);
            let along_words: &[&str] =
                if matches!(side, Side::Top | Side::Bottom) { &["left", "right"] } else { &["top", "bottom"] };
            if terms.len() > 1 || terms.iter().any(|t| !along_words.contains(t)) {
                return Err(anchors(format!(
                    "edge={:?} takes at most one along-edge term ({}), and this line writes {}",
                    side.word(),
                    along_words.iter().map(|w| format!("{w}=")).collect::<Vec<_>>().join(" or "),
                    terms.iter().map(|t| format!("{t}=")).collect::<Vec<_>>().join(", ")
                )));
            }
            Anchor::Edge { side, along: terms.first().map(|t| term(t)) }
        }
        Some("to") => {
            let target = pin_ref(&what, b.str("to").unwrap_or_default())?;
            Anchor::To { target, side: b.str("side").and_then(Side::parse) }
        }
        Some(_) => {
            let x: Vec<&&str> = terms.iter().filter(|t| matches!(**t, "left" | "right")).collect();
            let y: Vec<&&str> = terms.iter().filter(|t| matches!(**t, "top" | "bottom")).collect();
            if x.len() != 1 || y.len() != 1 {
                return Err(anchors(format!(
                    "box terms take one per axis, left= or right= and top= or bottom=; this line writes {}",
                    terms.iter().map(|t| format!("{t}=")).collect::<Vec<_>>().join(", ")
                )));
            }
            Anchor::Box { x: term(x[0]), y: term(y[0]) }
        }
        None => {
            return Err(anchors(
                "names no place: write at=, box terms (left=/right= and top=/bottom=), edge=, or to= (a part with no line is the generator's draft)"
                    .into(),
            ))
        }
    };
    Ok(Place { key, anchor, rotate, at })
}


/// A frame coordinate written in mm, as integer nanometres: at most six decimals (KiCad's nanometre), else
/// `copper.point` (the board would carry a value the line does not say).
fn nm_exact(v: f64, what: &str) -> Result<i64, BuildError> {
    let n = nm(v);
    if ((n as f64) / 1e6 - v).abs() > 1e-9 * v.abs().max(1.0) {
        return Err(err(
            "copper.point",
            format!("{what}: {v} mm is finer than a nanometre (six decimals of a mm); KiCad's board holds {}", mm_text(n)),
        ));
    }
    Ok(n)
}

fn xy(lit: &Lit, what: &str) -> Result<(i64, i64), BuildError> {
    let Lit::List(xy) = lit else { return Err(err("copper.point", format!("{what}: not (x, y)"))) };
    Ok((nm_exact(xy[0].as_f64().unwrap_or(0.0), what)?, nm_exact(xy[1].as_f64().unwrap_or(0.0), what)?))
}

/// A copper line's id: unique among the file's Track and Via lines.
fn copper_id(core: &LayoutCore, id: &str, what: &str) -> Result<(), BuildError> {
    let line = core.tracks.iter().find(|t| t.id == id).map(|t| t.at.line).or_else(|| core.vias.iter().find(|v| v.id == id).map(|v| v.at.line));
    match line {
        Some(l) => Err(err(
            "copper.duplicate",
            format!("{what}: id={id:?} is already written at {CORE_FILE}:{l}; one copper line per id"),
        )),
        None => Ok(()),
    }
}

fn link_of(b: &Bound, what: &str) -> Result<Option<LinkKey>, BuildError> {
    match b.str("link") {
        None => Ok(None),
        Some(t) => LinkKey::parse(t).map(Some).ok_or_else(|| {
            err("copper.link", format!("{what}: link={t:?} is not FROM->TO, a compiled link's key (`pcbc compile` lists them)"))
        }),
    }
}

fn mm_opt(b: &Bound, name: &str, what: &str) -> Result<Option<i64>, BuildError> {
    b.num(name).map(|v| nm_exact(v, &format!("{what} {name}="))).transpose()
}

fn copper(core: &mut LayoutCore, b: &Bound, at: Span) -> Result<(), BuildError> {
    let net = b.str("net").map(|s| s.trim().to_string()).unwrap_or_default();
    let id = b.str("id").map(|s| s.trim().to_string()).unwrap_or_default();
    match b.stmt.name {
        "Track" => {
            let what = format!("Track({net:?}, id={id:?})");
            copper_id(core, &id, &what)?;
            let Some(Lit::List(items)) = b.lit("pts") else { return Err(err("lang.missing_argument", format!("{what}: pts="))) };
            let pts = items.iter().map(|p| xy(p, &what)).collect::<Result<Vec<_>, _>>()?;
            if let Some(k) = (1..pts.len()).find(|&k| pts[k] == pts[k - 1]) {
                return Err(err(
                    "copper.point",
                    format!("{what}: point {} repeats point {} ({}, {}): a leg of no length has no direction", k + 1, k, mm_text(pts[k].0), mm_text(pts[k].1)),
                ));
            }
            let width = mm_opt(b, "width", &what)?;
            let link = link_of(b, &what)?;
            let layer = b.str("layer").map(|s| s.trim().to_string()).unwrap_or_default();
            core.tracks.push(Track { net, id, layer, pts, width, link, at });
        }
        "Via" => {
            let what = format!("Via({net:?}, id={id:?})");
            copper_id(core, &id, &what)?;
            let at_nm = xy(b.lit("at").unwrap_or(&Lit::None), &what)?;
            let (drill, diameter) = (mm_opt(b, "drill", &what)?, mm_opt(b, "diameter", &what)?);
            if let (Some(d), Some(p)) = (drill, diameter) {
                if d >= p {
                    return Err(err(
                        "copper.via",
                        format!("{what}: drill={} mm is not inside diameter={} mm: a via's land rings its hole", mm_text(d), mm_text(p)),
                    ));
                }
            }
            let link = link_of(b, &what)?;
            core.vias.push(ViaDecl { net, id, at_nm, drill, diameter, link, at });
        }
        _ => {
            if let Some(a) = &core.angles {
                return Err(err("copper.duplicate", format!("Angles() is already written at {CORE_FILE}:{}; declared once", a.at.line)));
            }
            let extra = match b.lit("extra") {
                Some(Lit::List(items)) => items
                    .iter()
                    .filter_map(|p| match p {
                        Lit::List(ab) => Some((ab[0].as_f64().unwrap_or(0.0) as i64, ab[1].as_f64().unwrap_or(0.0) as i64)),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            core.angles = Some(Angles { extra, source: b.str("source").map(str::to_string), at });
        }
    }
    Ok(())
}

pub(crate) fn statement(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    if ctx.mode != Mode::LayoutCore {
        return Err(err("lang.layout_in_board", format!("{}() belongs in {CORE_FILE}", b.stmt.name)));
    }
    let mut core = ctx.shared.layout.borrow_mut();
    let text = |n: &str| b.str(n).map(|s| s.trim().to_string()).unwrap_or_default();
    match b.stmt.name {
        "Place" => {
            let p = place(&core, b, at)?;
            core.places.push(p);
        }
        "Keepout" => {
            let name = text("name");
            let what = format!("Keepout({name:?})");
            if let Some(o) = core.keepouts.iter().find(|k| k.name == name) {
                return Err(twice(&what, o.at.line));
            }
            let words = b.strs("no").unwrap_or_default();
            let mut no: Vec<KeepoutWord> = Vec::new();
            for w in &words {
                match KeepoutWord::parse(w.trim()) {
                    Some(k) if !no.contains(&k) => no.push(k),
                    Some(_) => return Err(err("place.keepout", format!("{what}: no= names {w} twice"))),
                    None => {
                        return Err(err(
                            "place.keepout",
                            format!("{what}: no= names {w:?}; KiCad's rule-area words are {}", KeepoutWord::WORDS.join(", ")),
                        ))
                    }
                }
            }
            if no.is_empty() {
                return Err(err("place.keepout", format!("{what}: no= is empty; a rule area forbids something")));
            }
            no.sort();
            let layers = match b.lit("layers") {
                Some(Lit::List(items)) => items.iter().filter_map(Lit::as_str).map(|s| s.trim().to_string()).collect(),
                _ => Vec::new(),
            };
            let Some(Lit::List(bx)) = b.lit("box") else { return Err(err("lang.missing_argument", format!("{what}: box="))) };
            let v: Vec<f64> = bx.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
            // The table holds the word to the four sides.
            let edge = b.str("edge").and_then(|w| Side::parse(w.trim()));
            core.keepouts.push(Keepout { name, rect: Rect::of_mm(v[0], v[1], v[2], v[3]), no, layers, edge, at });
        }
        "Outline" => {
            if let Some(o) = &core.outline {
                return Err(err(
                    "place.outline_twice",
                    format!("Outline() is already declared at {CORE_FILE}:{}; a board has one outline", o.at.line),
                ));
            }
            let (x, y) = grid_point(b, "at", "Outline()")?.unwrap_or_default();
            let w = grid_length(b, "width", "Outline()")?;
            let h = grid_length(b, "height", "Outline()")?;
            core.outline = Some(OutlineDecl { rect: Rect::new(x, y, x + w, y + h), at });
        }
        "Fiducial" => {
            let name = text("name");
            let what = format!("Fiducial({name:?})");
            if let Some(o) = core.fiducials.iter().find(|f| f.name == name) {
                return Err(twice(&what, o.at.line));
            }
            if let Some(o) = core.places.iter().find(|p| p.key == name) {
                return Err(twice(&what, o.at.line));
            }
            let at_nm = grid_point(b, "at", &what)?.unwrap_or_default();
            core.fiducials.push(FiducialDecl { name, at_nm, at });
        }
        "Ref" => {
            let key = text("key");
            let what = format!("Ref({key:?})");
            if let Some(o) = core.refs.iter().find(|r| r.key == key) {
                return Err(twice(&what, o.at.line));
            }
            let at_nm = point(b, "at").unwrap_or_default();
            let rotate = b.int("rotate").unwrap_or(0) as u32;
            core.refs.push(RefDecl { key, at_nm, rotate, at });
        }
        "SilkCircle" | "SilkPoly" => {
            let shape = if b.stmt.name == "SilkCircle" {
                SilkShape::Circle { center: point(b, "at").unwrap_or_default(), diameter: nm(b.num("diameter").unwrap_or(0.0)) }
            } else {
                let pts = match b.lit("pts") {
                    Some(Lit::List(items)) => items
                        .iter()
                        .filter_map(|p| match p {
                            Lit::List(xy) => Some((nm(xy[0].as_f64().unwrap_or(0.0)), nm(xy[1].as_f64().unwrap_or(0.0)))),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                SilkShape::Poly { pts }
            };
            if let Some(o) = core.silk.iter().find(|s| s.shape == shape) {
                return Err(twice(&format!("{}()", b.stmt.name), o.at.line));
            }
            core.silk.push(SilkDecl { shape, at });
        }
        "Track" | "Via" | "Angles" => {
            let no_source = b.stmt.name == "Angles" && b.str("source").is_none();
            copper(&mut core, b, at.clone())?;
            if no_source {
                drop(core);
                ctx.shared.design.borrow_mut().load_facts.push(
                    Fact::warning("copper.no_source", "Angles(): the extra directions state no source= (why the board takes them)").at(Some(at)),
                );
            }
        }
        other => return Err(err("lang.type", format!("{other}() is no layout statement"))),
    }
    Ok(Ret::None)
}

/// Read `layout.core.star` beside `board` (when it is there), with its own read log.
pub fn load_layout(board: &Path) -> LayoutLoad {
    let full = if board.is_absolute() {
        board.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(board)).unwrap_or_else(|_| board.to_path_buf())
    };
    let full = normalize(&full);
    let root = full.parent().map(Path::to_path_buf).unwrap_or_default();
    let shared: Rc<Shared> = crate::shared(&root, board.display().to_string());
    let mut facts = Vec::new();
    let core_path = root.join(CORE_FILE);
    let mut file = None;
    if core_path.is_file() {
        let name = display_path(&root, &core_path);
        file = Some(name.clone());
        match shared.read(&core_path) {
            Err(e) => facts.push(Fact::error("load.read", e)),
            Ok(text) => {
                if let Err(e) = evaluate(&shared, &name, text, Mode::LayoutCore, |_, _| Ok(())) {
                    if !e.to_string().contains(RECORDED) {
                        facts.push(crate::starlark_fact(&e, &name));
                    }
                }
            }
        }
    }
    facts.append(&mut shared.design.borrow_mut().load_facts);
    let mut core = shared.layout.replace(LayoutCore::default());
    core.file = file;
    let reads = shared.reads.borrow().clone();
    LayoutLoad { core, facts, reads }
}

/// Load a layout core from text (a test, or the move engine's edited core), as if it were the file beside a board in
/// `root`.
pub fn layout_from_text(root: &Path, text: &str) -> LayoutLoad {
    let shared: Rc<Shared> = crate::shared(root, CORE_FILE.to_string());
    let mut facts = Vec::new();
    if let Err(e) = evaluate(&shared, CORE_FILE, text.to_string(), Mode::LayoutCore, |_, _| Ok(())) {
        if !e.to_string().contains(RECORDED) {
            facts.push(crate::starlark_fact(&e, CORE_FILE));
        }
    }
    facts.append(&mut shared.design.borrow_mut().load_facts);
    let mut core = shared.layout.replace(LayoutCore::default());
    core.file = Some(CORE_FILE.to_string());
    let reads = shared.reads.borrow().clone();
    LayoutLoad { core, facts, reads }
}
