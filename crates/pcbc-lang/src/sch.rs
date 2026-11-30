//! `schematic.core.star` → `SchCore` (docs/rust-architecture.md §15). The file beside the board holds the sheet's
//! decisions only; it is read with its own read log, so editing it redraws the sheet and never makes the board's other
//! stages stale. Each statement is checked alone here (one anchor per line, the 1.27 mm grid, one line per key); what
//! needs the circuit (a reference, a pin, a net, membership) is the sheet stage's (`pcbc-sch`).

use crate::build::{err, BuildError, Built};
use crate::ctx::{display_path, evaluate, normalize, Ctx, Mode, Ret, Shared, RECORDED};
use crate::lit::Bound;
use pcbc_model::sch::{
    FieldName, Justify, Mirror, Paper, PlaceAnchor, SchCore, SchLabel, SchNet, SchPlace, SchPower, SchRegion, SchSheet,
    SchText, Side, Turn, GRID_MM,
};
use pcbc_model::{Fact, ReadLog, Span, SymbolDef};
use std::path::Path;
use std::rc::Rc;

/// The schematic core file's name, beside the board file.
pub const CORE_FILE: &str = "schematic.core.star";

/// The power symbols the sheet draws, read from pcbc's standard library (KiCad's own, vendored).
#[derive(Clone, Debug)]
pub struct PowerSymbols {
    pub ground: SymbolDef,
    pub supply: SymbolDef,
    pub flag: SymbolDef,
}

/// What the sheet stage reads beside the design: the core's decisions, the facts its lines give, its own read log,
/// and the power symbols.
#[derive(Clone, Debug)]
pub struct SchLoad {
    pub core: SchCore,
    pub facts: Vec<Fact>,
    pub reads: ReadLog,
    pub power: Option<PowerSymbols>,
}

fn on_grid(v: f64) -> bool {
    let k = v / GRID_MM;
    (k - k.round()).abs() < 1e-6
}

fn grid(what: &str, v: f64) -> Result<f64, BuildError> {
    if on_grid(v) {
        Ok(v)
    } else {
        Err(err("sch.grid", format!("{what} {v} is off the {GRID_MM} mm schematic grid")))
    }
}

fn point(b: &Bound, name: &str, what: &str) -> Result<Option<(f64, f64)>, BuildError> {
    let Some(crate::lit::Lit::List(items)) = b.lit(name) else { return Ok(None) };
    let x = items[0].as_f64().unwrap_or(0.0);
    let y = items[1].as_f64().unwrap_or(0.0);
    grid(&format!("{what}: {name}=({x}, {y}):"), x)?;
    grid(&format!("{what}: {name}=({x}, {y}):"), y)?;
    Ok(Some((x, y)))
}

/// `KEY.PIN`: a sheet symbol key and a pin, each non-empty.
fn pin_ref(what: &str, name: &str, v: &str) -> Result<String, BuildError> {
    let v = v.trim();
    match v.split_once('.') {
        Some((k, p)) if !k.is_empty() && !p.is_empty() => Ok(v.to_string()),
        _ => Err(err("sch.pin_ref", format!("{what}: {name}={v:?} is not KEY.PIN (\"U1.EN\", \"U1:B.OUTB\")"))),
    }
}

fn side(b: &Bound) -> Option<Side> {
    b.str("side").and_then(Side::parse)
}

/// A stub's `turn=` and `run=`: both or neither, the turn across `side`, the run on the grid.
fn turn(b: &Bound, what: &str, side: Side) -> Result<Option<Turn>, BuildError> {
    let word = b.str("turn");
    let run = b.num("run");
    let (word, run) = match (word, run) {
        (None, None) => return Ok(None),
        (Some(w), Some(r)) => (w, r),
        _ => {
            return Err(err(
                "sch.anchors",
                format!("{what}: turn= and run= go together (the side the stub turns toward, and how far it runs on)"),
            ))
        }
    };
    let Some(t) = Side::parse(word) else {
        return Err(err("sch.anchors", format!("{what}: turn={word:?} is not a side")));
    };
    if !side.across().contains(&t) {
        return Err(err(
            "sch.anchors",
            format!(
                "{what}: turn={:?} is not across side={:?}; a stub turns across its first leg",
                t.word(),
                side.word()
            ),
        ));
    }
    // The table holds run= above zero.
    Ok(Some(Turn { side: t, mm: grid(&format!("{what}: run="), run)? }))
}

fn twice(what: &str, line: u32) -> BuildError {
    err(
        "sch.duplicate",
        format!(
            "{what} is already written at {CORE_FILE}:{line}; one line per key, and pcbc does not pick between them"
        ),
    )
}

pub(crate) fn statement(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    if ctx.mode != Mode::SchCore {
        // The mode gate refuses a schematic statement anywhere else before it binds.
        return Err(err("lang.schematic_in_board", format!("{}() belongs in {CORE_FILE}", b.stmt.name)));
    }
    let mut core = ctx.shared.sch.borrow_mut();
    let text = |n: &str| b.str(n).map(|s| s.trim().to_string()).unwrap_or_default();
    match b.stmt.name {
        "SchSheet" => {
            if let Some(o) = &core.sheet {
                return Err(twice("SchSheet()", o.at.line));
            }
            let wire_mm = b.num("wire_mm");
            core.sheet = Some(SchSheet { paper: b.str("paper").and_then(Paper::parse), wire_mm, at });
        }
        "SchNet" => {
            let net = text("net");
            if let Some(o) = core.nets.iter().find(|n| n.net == net) {
                return Err(twice(&format!("SchNet({net:?})"), o.at.line));
            }
            core.nets.push(SchNet { net, wire_mm: b.num("wire_mm").unwrap_or(0.0), at });
        }
        "SchRegion" => {
            let name = text("name");
            let what = format!("SchRegion({name:?})");
            if let Some(o) = core.regions.iter().find(|r| r.name == name) {
                return Err(twice(&what, o.at.line));
            }
            let members: Vec<String> =
                b.strs("members").unwrap_or_default().iter().map(|m| m.trim().to_string()).collect();
            let mut seen = std::collections::BTreeSet::new();
            let dup: Vec<&String> = members.iter().filter(|m| !seen.insert(m.as_str())).collect();
            if !dup.is_empty() {
                return Err(err("sch.duplicate", format!("{what}: members names {} twice", dup[0])));
            }
            let origin = point(b, "at", &what)?;
            let (row, col) = (b.int("row").map(|v| v as u32), b.int("col").map(|v| v as u32));
            if origin.is_some() && (row.is_some() || col.is_some()) {
                return Err(err(
                    "sch.anchors",
                    format!("{what}: at= and row=/col= are two anchors for its origin; a region takes one"),
                ));
            }
            if let Some(lead) = name.strip_prefix("auto-") {
                if !members.iter().any(|m| m == lead) {
                    return Err(err(
                        "sch.region_name",
                        format!(
                            "{what}: a region named auto-… is named by its anchor, and {lead} is not among its members"
                        ),
                    ));
                }
            }
            core.regions.push(SchRegion {
                name,
                members,
                title: b.str("title").map(str::to_string),
                origin,
                row,
                col,
                outline: b.bool("outline"),
                at,
            });
        }
        "SchPlace" => {
            let key = text("key");
            let what = format!("SchPlace({key:?})");
            if let Some(o) = core.places.iter().find(|p| p.key == key) {
                return Err(twice(&what, o.at.line));
            }
            let given: Vec<&str> = ["at", "to", "along", "below"].into_iter().filter(|k| b.lit(k).is_some()).collect();
            if given.len() > 1 {
                let names: Vec<String> = given.iter().map(|k| format!("{k}=")).collect();
                return Err(err(
                    "sch.anchors",
                    format!("{what}: {} are {} anchors; a SchPlace takes one", names.join(" and "), given.len()),
                ));
            }
            for (k, needs) in [("pin", &["to"][..]), ("side", &["to", "along"][..]), ("gap", &["to", "along"][..])] {
                if b.lit(k).is_some() && !needs.iter().any(|n| b.lit(n).is_some()) {
                    let ns: Vec<String> = needs.iter().map(|n| format!("{n}=")).collect();
                    return Err(err(
                        "sch.anchors",
                        format!("{what}: {k}= belongs to {}, and this line has none", ns.join(" or ")),
                    ));
                }
            }
            let anchor = if let Some((x, y)) = point(b, "at", &what)? {
                PlaceAnchor::Pose { x, y }
            } else if let Some(t) = b.str("to") {
                PlaceAnchor::To {
                    target: pin_ref(&what, "to", t)?,
                    pin: b.str("pin").map(|p| p.trim().to_string()),
                    side: side(b),
                    gap: b.num("gap"),
                }
            } else if let Some(t) = b.str("along") {
                PlaceAnchor::Along { target: pin_ref(&what, "along", t)?, side: side(b), gap: b.num("gap") }
            } else if let Some(t) = b.str("below") {
                PlaceAnchor::Below { target: t.trim().to_string() }
            } else {
                PlaceAnchor::Region
            };
            core.places.push(SchPlace {
                key,
                anchor,
                rotate: b.int("rotate").map(|r| r as u32),
                mirror: b.str("mirror").and_then(Mirror::parse),
                at,
            });
        }
        "SchText" => {
            let key = text("key");
            let field = b.str("field").and_then(FieldName::parse).unwrap_or(FieldName::Reference);
            let what = format!("SchText({key:?}, {:?})", field.word());
            if let Some(o) = core.texts.iter().find(|t| t.key == key && t.field == field) {
                return Err(twice(&what, o.at.line));
            }
            let Some(crate::lit::Lit::List(items)) = b.lit("at") else {
                return Err(err("lang.missing_argument", format!("{what}: at= is where the text is")));
            };
            let offset = (items[0].as_f64().unwrap_or(0.0), items[1].as_f64().unwrap_or(0.0));
            core.texts.push(SchText {
                key,
                field,
                offset,
                rotate: b.int("rotate").unwrap_or(0) as u32,
                justify: b.str("justify").and_then(Justify::parse),
                hide: b.bool("hide").unwrap_or(false),
                at,
            });
        }
        "SchLabel" | "SchPower" => {
            let net = text("net");
            let name = b.stmt.name;
            let what = format!("{name}({net:?})");
            let pin = pin_ref(&what, "pin", b.str("pin").unwrap_or_default())?;
            let stub = grid(&format!("{what}: stub="), b.num("stub").unwrap_or(0.0))?;
            let side = side(b).unwrap_or(Side::Left);
            let turn = turn(b, &what, side)?;
            if name == "SchLabel" {
                if let Some(o) = core.labels.iter().find(|l| l.pin == pin) {
                    return Err(twice(&format!("{what} at {pin}"), o.at.line));
                }
                let on_wire = match b.lit("at") {
                    Some(crate::lit::Lit::List(items)) => {
                        if b.lit("stub").is_some() || turn.is_some() {
                            return Err(err(
                                "sch.anchors",
                                format!(
                                    "{what}: stub= (or turn=) and at= are two places for one label; a label takes one"
                                ),
                            ));
                        }
                        Some((items[0].as_f64().unwrap_or(0.0), items[1].as_f64().unwrap_or(0.0)))
                    }
                    _ => None,
                };
                core.labels.push(SchLabel { net, pin, side, stub, turn, on_wire, at });
            } else {
                if let Some(o) = core.powers.iter().find(|l| l.pin == pin) {
                    return Err(twice(&format!("{what} at {pin}"), o.at.line));
                }
                let rotate = b.int("rotate").unwrap_or(0) as u32;
                core.powers.push(SchPower { net, pin, side, stub, turn, rotate, at });
            }
        }
        other => return Err(err("lang.type", format!("{other}() is no schematic statement"))),
    }
    Ok(Ret::None)
}

fn power_symbols(shared: &Shared, facts: &mut Vec<Fact>) -> Option<PowerSymbols> {
    let mut one = |file: &str| -> Option<SymbolDef> {
        let path = format!("@pcbc//symbols/{file}");
        let text = crate::stdlib::symbol(file)?;
        shared.reads.borrow_mut().insert(path.clone(), crate::ctx::sha256(text.as_bytes()));
        match pcbc_kicad::read_symbol_def(text) {
            Ok(d) => Some(d),
            Err(e) => {
                facts.push(Fact::error("part.symbol", format!("{path}: {e}")));
                None
            }
        }
    };
    Some(PowerSymbols {
        ground: one("power_GND.kicad_sym")?,
        supply: one("power_VCC.kicad_sym")?,
        flag: one("power_PWR_FLAG.kicad_sym")?,
    })
}

/// Read `schematic.core.star` beside `board` (when it is there) and the power symbols, with their own read log.
pub fn load_schematic(board: &Path) -> SchLoad {
    let full = if board.is_absolute() {
        board.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(board)).unwrap_or_else(|_| board.to_path_buf())
    };
    let full = normalize(&full);
    let root = full.parent().map(Path::to_path_buf).unwrap_or_default();
    let shared: Rc<Shared> = crate::shared(&root, board.display().to_string());
    let mut facts = Vec::new();
    let power = power_symbols(&shared, &mut facts);
    let core_path = root.join(CORE_FILE);
    let mut file = None;
    if core_path.is_file() {
        let name = display_path(&root, &core_path);
        file = Some(name.clone());
        match shared.read(&core_path) {
            Err(e) => facts.push(Fact::error("load.read", e)),
            Ok(text) => {
                if let Err(e) = evaluate(&shared, &name, text, Mode::SchCore, |_, _| Ok(())) {
                    if !e.to_string().contains(RECORDED) {
                        facts.push(crate::starlark_fact(&e, &name));
                    }
                }
            }
        }
    }
    facts.append(&mut shared.design.borrow_mut().load_facts);
    let mut core = shared.sch.replace(SchCore::default());
    core.file = file;
    let reads = shared.reads.borrow().clone();
    SchLoad { core, facts, reads, power }
}
