//! Bound statements → the design model. Every number gets its unit from the language table and its source from the
//! statement (`source=`), a standard, the fab profile, or an owner preference — never from a default here.

use crate::ctx::{display_path, eval_part, Ctx, Mode, Ret};
use crate::lit::{Bound, Lit};
use crate::table::{Ty, STATEMENTS};
use crate::values::{ComponentSpec, FabValue, PartValue, StackValue};
use pcbc_model::spec::Insulation;
use pcbc_model::{
    Assembly, Board, Bridge, BridgeKind, Environment, FabLimits, FabProfile, Fact, ImpedanceRow, Instance, Net,
    NetKind, Num, Pad, PadRef, PartDef, PartKind, Pin, Plane, ReqBody, Requirement, Source, Span, StackItem, Subject,
    Unit, WidthStandard,
};
use std::collections::BTreeMap;
use std::path::Path;

type Built = Result<Ret, String>;

pub(crate) fn statement(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    match b.stmt.name {
        "Net" | "Power" | "Ground" => net(ctx, b, at),
        "part" => part(ctx, b),
        "Resistor" | "Capacitor" => passive(ctx, b, at, trace),
        "Bridge" => bridge(ctx, b, at),
        "Board" => board(ctx, b, at),
        "Plane" => {
            let plane = Plane {
                net: b.str("net").unwrap_or_default().into(),
                layer: b.str("layer").unwrap_or_default().into(),
                at,
            };
            ctx.shared.design.borrow_mut().planes.push(plane);
            Ok(Ret::None)
        }
        "Fab" => fab(b, at).map(|f| Ret::Fab(FabValue(Box::new(f)))),
        "Copper" => Ok(Ret::Stack(StackValue(StackItem::Copper {
            layer: b.str("layer").unwrap_or_default().into(),
            thickness_mm: b.num("thickness_mm").unwrap_or_default(),
        }))),
        "Dielectric" => Ok(Ret::Stack(StackValue(StackItem::Dielectric {
            material: b.str("material").unwrap_or_default().into(),
            thickness_mm: b.num("thickness_mm").unwrap_or_default(),
            dk: b.num("dk").unwrap_or_default(),
        }))),
        "Component" => component(ctx, b, at),
        _ => requirement(ctx, b, at, trace),
    }
}

fn net(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let name = b.str("name").unwrap_or_default().trim().to_string();
    if name.is_empty() {
        return Err(format!("{}(): a net needs a name", b.stmt.name));
    }
    let kind = match b.stmt.name {
        "Power" => NetKind::Power,
        "Ground" => NetKind::Ground,
        _ => b.str("kind").and_then(NetKind::parse).unwrap_or(NetKind::Signal),
    };
    let mut design = ctx.shared.design.borrow_mut();
    if let Some(prev) = design.net(&name) {
        let fact = Fact::error("net.duplicate", format!("net {name} is declared twice"))
            .at(Some(at))
            .subject(Subject::Net { net: name.clone() })
            .related(prev.at.clone());
        design.load_facts.push(fact);
    } else {
        design.nets.push(Net { name: name.clone(), kind, at });
    }
    Ok(Ret::Str(name))
}

fn unit_of(stmt: &str, field: &str) -> Unit {
    STATEMENTS
        .iter()
        .find(|s| s.name == stmt)
        .and_then(|s| s.named.iter().chain(s.positional).find(|f| f.name == field))
        .and_then(|f| match f.ty {
            Ty::Num(u) | Ty::NumZero(u) | Ty::Pair2(u) => Some(u),
            Ty::AmpsOrDraws => Some(Unit::A),
            _ => None,
        })
        .unwrap_or(Unit::Count)
}

/// A `standard=` dict: its name, its citation and the numbers it gives.
struct Standard {
    name: String,
    cite: String,
    vals: Vec<(String, Lit)>,
}

/// The numbers of a statement: the line's own, else a standard's.
struct Numbers<'a> {
    b: &'a Bound,
    written: Source,
    standard: Option<Standard>,
}

impl Numbers<'_> {
    fn get(&self, field: &str) -> Option<Num> {
        let unit = unit_of(self.b.stmt.name, field);
        if let Some(v) = self.b.num(field) {
            return Some(Num::new(v, unit, self.written.clone()));
        }
        let std = self.standard.as_ref()?;
        let v = std.vals.iter().find(|(k, _)| k == field)?.1.as_f64()?;
        Some(Num::new(v, unit, Source::Standard { standard: std.name.clone(), cite: std.cite.clone() }))
    }
}

fn standard(b: &Bound) -> Result<Option<Standard>, String> {
    let Some(Lit::Dict(d)) = b.lit("standard") else { return Ok(None) };
    let text = |k: &str| d.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.as_str()).map(str::to_string);
    let name = text("name").ok_or_else(|| format!("{}(standard=): the standard has no \"name\"", b.stmt.name))?;
    let cite =
        text("source").ok_or_else(|| format!("{}(standard=): standard {name:?} has no \"source\"", b.stmt.name))?;
    let stmt = b.stmt;
    let mut vals = Vec::new();
    for (k, v) in d {
        if k == "name" || k == "source" {
            continue;
        }
        let field = stmt.named.iter().find(|f| f.name == k && matches!(f.ty, Ty::Num(_) | Ty::NumZero(_)));
        if field.is_none() || v.as_f64().is_none() {
            return Err(format!(
                "{}(standard=): standard {name:?} gives {k}={v:?}, which is not a number {}() takes",
                stmt.name, stmt.name
            ));
        }
        vals.push((k.clone(), v.clone()));
    }
    Ok(Some(Standard { name, cite, vals }))
}

fn pad(text: &str) -> PadRef {
    PadRef::parse(text).unwrap_or_else(|| PadRef { part: text.to_string(), pin: String::new() })
}

fn requirement(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    let cite = b.str("source").map(str::to_string);
    let std = standard(b);
    let fail = |code: &str, msg: String| {
        ctx.shared.fact(Fact::error(code, msg).at(Some(at.clone())).trace(trace.clone()));
        Ok(Ret::None)
    };
    let std = match std {
        Ok(s) => s,
        Err(e) => return fail("lang.standard", e),
    };
    let standard_name = std.as_ref().map(|s| s.name.clone());
    let n = Numbers { b, written: Source::Written { cite: cite.clone() }, standard: std };
    let rest = b.rest_strs();
    let one = |k: &str| b.str(k).unwrap_or_default().to_string();
    let mut out: Vec<(Subject, ReqBody)> = Vec::new();
    match b.stmt.name {
        "NetReq" => {
            for net in &rest {
                out.push((
                    Subject::Net { net: net.clone() },
                    ReqBody::NetReq {
                        volts: n.get("volts"),
                        volts_rms: n.get("volts_rms"),
                        rise_ps: n.get("rise_ps"),
                        pf_max: n.get("pf_max"),
                        span_mm: n.get("span_mm"),
                        noise_mv: n.get("noise_mv"),
                    },
                ));
            }
        }
        "Rail" => out.push((
            Subject::Rail { net: one("net") },
            ReqBody::Rail {
                tol_pct: n.get("tol_pct"),
                ripple_mv: n.get("ripple_mv"),
                step_a: n.get("step_a"),
                step_ns: n.get("step_ns"),
            },
        )),
        "Path" => {
            if rest.len() < 2 {
                return fail(
                    "path.stations",
                    format!(
                        "Path(\"{}\") names {} station(s); a path runs between two or more \"REF.PIN\" in feed order",
                        one("net"),
                        rest.len()
                    ),
                );
            }
            let (amps, draws) = match b.lit("amps") {
                Some(Lit::Dict(d)) => {
                    let draws: Vec<(PadRef, Num)> = d
                        .iter()
                        .map(|(k, v)| (pad(k), Num::new(v.as_f64().unwrap_or_default(), Unit::A, n.written.clone())))
                        .collect();
                    let total = draws.iter().map(|(_, a)| a.value).sum::<f64>();
                    (Some(Num::new((total * 1e9).round() / 1e9, Unit::A, n.written.clone())), draws)
                }
                _ => (n.get("amps"), Vec::new()),
            };
            out.push((
                Subject::Path { net: one("net"), stations: rest.iter().map(|s| pad(s)).collect() },
                ReqBody::Path {
                    amps,
                    draws,
                    temp_rise_c: n.get("temp_rise_c"),
                    vias: b.bool("vias"),
                    vias_max: b.count("vias_max"),
                    layers: b.strs("layers"),
                    reference: b.str("reference").map(str::to_string),
                    z_se_ohm: n.get("z_se_ohm"),
                    length_mm: n.get("length_mm"),
                    sense: b.bool("sense").unwrap_or(false),
                },
            ));
        }
        "Pair" => out.push((
            Subject::Pair { p: one("p"), n: one("n") },
            ReqBody::Pair {
                standard: standard_name,
                z_diff_ohm: n.get("z_diff_ohm"),
                z_tol_pct: n.get("z_tol_pct"),
                skew_ps: n.get("skew_ps"),
                uncoupled_mm: n.get("uncoupled_mm"),
                gap_mm: n.get("gap_mm"),
                layers: b.strs("layers"),
                reference: b.str("reference").map(str::to_string),
                length_mm: n.get("length_mm"),
                vias_max: b.count("vias_max"),
            },
        )),
        "Bus" => {
            if rest.len() < 2 {
                return fail("bus.members", format!("Bus() names {} net(s); a bus times two or more", rest.len()));
            }
            out.push((
                Subject::Bus { nets: rest.clone() },
                ReqBody::Bus {
                    standard: standard_name,
                    clock_hz: n.get("clock_hz"),
                    skew_ps: n.get("skew_ps"),
                    length_mm: n.get("length_mm"),
                },
            ));
        }
        "Loop" => {
            if rest.len() < 3 {
                return fail(
                    "loop.pads",
                    format!("Loop() names {} pad(s); a loop closes through three or more", rest.len()),
                );
            }
            out.push((
                Subject::Loop { pads: rest.iter().map(|s| pad(s)).collect() },
                ReqBody::Loop { max_nh: n.get("max_nh") },
            ));
        }
        "Thermal" => out.push((
            Subject::Pad { pad: pad(&one("pad")) },
            ReqBody::Thermal { watts: n.get("watts"), rise_c: n.get("rise_c") },
        )),
        "KeepAway" => out.push((
            Subject::NetToNet { victim: one("victim"), aggressor: one("aggressor") },
            ReqBody::KeepAway { mm: n.get("mm") },
        )),
        "Isolation" => out.push((
            Subject::Domains { a: b.strs("a").unwrap_or_default(), b: b.strs("b").unwrap_or_default() },
            ReqBody::Isolation { volts: n.get("volts"), insulation: b.str("insulation").and_then(Insulation::parse) },
        )),
        other => return Err(format!("pcbc: no builder for {other}()")),
    }
    let mut design = ctx.shared.design.borrow_mut();
    for (subject, body) in out {
        let base = format!("{}({})", body.statement(), subject.key());
        let taken = design.spec.iter().filter(|r| r.id == base || r.id.starts_with(&format!("{base}#"))).count();
        let id = if taken == 0 { base } else { format!("{base}#{}", taken + 1) };
        design.spec.push(Requirement { id, subject, body, cite: cite.clone(), at: at.clone(), trace: trace.clone() });
    }
    Ok(Ret::None)
}

fn bridge(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let bridge = Bridge {
        a: b.str("a").unwrap_or_default().into(),
        b: b.str("b").unwrap_or_default().into(),
        via: b.strs("at").unwrap_or_default(),
        kind: b.str("kind").and_then(BridgeKind::parse).unwrap_or(BridgeKind::Short),
        why: b.str("why").unwrap_or_default().into(),
        at,
    };
    ctx.shared.design.borrow_mut().bridges.push(bridge);
    Ok(Ret::None)
}

fn board(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let Some(Lit::Fab(fab)) = b.lit("fab") else { return Err("Board(): fab= is not a Fab()".into()) };
    let written = Source::Written { cite: None };
    let (width_standard, width_standard_source) = match b.str("width_standard") {
        Some("ipc2221") => (WidthStandard::Ipc2221, written.clone()),
        Some("ipc2152") => (WidthStandard::Ipc2152, written.clone()),
        Some(_) => (WidthStandard::Max, written.clone()),
        None => (
            WidthStandard::Max,
            Source::Owner {
                cite: "docs/direction.md §0.4b: the larger of IPC-2221 and IPC-2152 until a board names one".into(),
            },
        ),
    };
    let environment = Environment {
        ambient_c: b.num("ambient_c").map(|v| Num::new(v, Unit::C, written.clone())),
        pollution_degree: b.count("pollution_degree"),
        overvoltage_category: b.count("overvoltage_category"),
        altitude_m: b.num("altitude_m").map(|v| Num::new(v, Unit::M, written.clone())),
        coated: b.bool("coated"),
    };
    let mut design = ctx.shared.design.borrow_mut();
    if let Some(prev) = &design.board {
        let fact = Fact::error("board.duplicate", "Board() is written twice; a board has one")
            .at(Some(at))
            .related(prev.at.clone());
        design.load_facts.push(fact);
        return Ok(Ret::None);
    }
    design.board = Some(Board { fab: *fab.clone(), environment, width_standard, width_standard_source, at });
    Ok(Ret::None)
}

fn fab(b: &Bound, at: Span) -> Result<FabProfile, String> {
    let name = b.str("name").unwrap_or_default().to_string();
    let cite = b.str("source").unwrap_or_default().to_string();
    let overrides: BTreeMap<String, String> = match b.lit("cite") {
        Some(Lit::Dict(d)) => d
            .iter()
            .map(|(k, v)| {
                v.as_str()
                    .map(|s| (k.clone(), s.to_string()))
                    .ok_or_else(|| format!("Fab({name:?}): cite[{k:?}] is not a string"))
            })
            .collect::<Result<_, _>>()?,
        _ => BTreeMap::new(),
    };
    let known: Vec<&str> = FabLimits::FIELDS.iter().copied().chain(["z_bias_se", "z_bias_diff"]).collect();
    if let Some(k) = overrides.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(format!("Fab({name:?}): cite names {k:?}, which is not a limit of a Fab()"));
    }
    let num = |field: &str, unit: Unit| {
        let cite = overrides.get(field).cloned().unwrap_or_else(|| cite.clone());
        Num::new(b.num(field).unwrap_or_default(), unit, Source::Fab { profile: name.clone(), cite })
    };
    let mm = |field: &str| num(field, Unit::Mm);
    let stack: Vec<StackItem> = match b.lit("stack") {
        Some(Lit::List(items)) => {
            items.iter().filter_map(|i| if let Lit::Stack(s) = i { Some(s.clone()) } else { None }).collect()
        }
        _ => Vec::new(),
    };
    check_stack(&name, &stack)?;
    let rows = match b.lit("rows") {
        Some(Lit::List(items)) => items.iter().map(|r| row(&name, r)).collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };
    let assembly = match b.lit("assembly") {
        Some(Lit::Dict(d)) => {
            let get = |k: &str| d.iter().find(|(key, _)| key == k).map(|(_, v)| v);
            Some(Assembly {
                service: get("service")
                    .and_then(Lit::as_str)
                    .ok_or_else(|| format!("Fab({name:?}): assembly has no \"service\""))?
                    .into(),
                requires_lcsc: matches!(get("requires_lcsc"), Some(Lit::Bool(true))),
                cite: get("source")
                    .and_then(Lit::as_str)
                    .ok_or_else(|| format!("Fab({name:?}): assembly has no \"source\""))?
                    .into(),
            })
        }
        _ => None,
    };
    Ok(FabProfile {
        name: name.clone(),
        manufacturer: b.str("manufacturer").unwrap_or_default().into(),
        code: b.str("code").map(str::to_string),
        cite: cite.clone(),
        stack,
        limits: FabLimits {
            track_min: mm("track_min_mm"),
            clearance_min: mm("clearance_min_mm"),
            via_drill: mm("via_drill_mm"),
            via_diameter: mm("via_diameter_mm"),
            annular_min: mm("annular_min_mm"),
            hole_clearance: mm("hole_clearance_mm"),
            hole_to_hole: mm("hole_to_hole_mm"),
            edge_clearance: mm("edge_clearance_mm"),
            mask_bridge_min: mm("mask_bridge_min_mm"),
            pour_min: mm("pour_min_mm"),
            silk_text: mm("silk_text_mm"),
            silk_line: mm("silk_line_mm"),
            silk_clearance: mm("silk_clearance_mm"),
            via_plating: mm("via_plating_mm"),
        },
        z_bias_se: num("z_bias_se", Unit::Ratio),
        z_bias_diff: num("z_bias_diff", Unit::Ratio),
        rows,
        via_fill: b.str("via_fill").map(str::to_string),
        assembly,
        defined_at: at,
    })
}

/// A stack is copper and dielectric alternating, F.Cu first and B.Cu last.
fn check_stack(name: &str, stack: &[StackItem]) -> Result<(), String> {
    let coppers: Vec<&str> = stack
        .iter()
        .filter_map(|s| if let StackItem::Copper { layer, .. } = s { Some(layer.as_str()) } else { None })
        .collect();
    let alternates = stack.iter().enumerate().all(|(i, s)| matches!(s, StackItem::Copper { .. }) == (i % 2 == 0));
    if !alternates || stack.len().is_multiple_of(2) {
        return Err(format!("Fab({name:?}): the stack is not copper and dielectric alternating, copper at both ends"));
    }
    if coppers.first() != Some(&"F.Cu") || coppers.last() != Some(&"B.Cu") || coppers.len() < 2 {
        return Err(format!(
            "Fab({name:?}): the stack's copper runs {}; it starts at F.Cu and ends at B.Cu",
            coppers.join(", ")
        ));
    }
    let inner_ok = coppers[1..coppers.len() - 1].iter().enumerate().all(|(i, l)| *l == format!("In{}.Cu", i + 1));
    if !inner_ok {
        return Err(format!(
            "Fab({name:?}): inner copper must be In1.Cu, In2.Cu, … in order; it is {}",
            coppers.join(", ")
        ));
    }
    Ok(())
}

fn row(profile: &str, r: &Lit) -> Result<ImpedanceRow, String> {
    let Lit::Dict(d) = r else { return Err(format!("Fab({profile:?}): a row is not a dict")) };
    let get = |k: &str| d.iter().find(|(key, _)| key == k).map(|(_, v)| v);
    let need = |k: &str| {
        get(k).and_then(Lit::as_f64).ok_or_else(|| format!("Fab({profile:?}): an impedance row has no number {k}"))
    };
    Ok(ImpedanceRow {
        structure: get("structure")
            .and_then(Lit::as_str)
            .ok_or_else(|| format!("Fab({profile:?}): an impedance row has no structure"))?
            .into(),
        z_ohm: need("z_ohm")?,
        width_mm: need("width_mm")?,
        gap_mm: get("gap_mm").and_then(Lit::as_f64),
        cite: get("source")
            .and_then(Lit::as_str)
            .ok_or_else(|| format!("Fab({profile:?}): an impedance row has no source"))?
            .into(),
    })
}

fn component(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let symmetric = match b.lit("symmetric") {
        Some(Lit::List(items)) => {
            let turns: Vec<u32> =
                items.iter().filter_map(|i| if let Lit::Int(x) = i { u32::try_from(*x).ok() } else { None }).collect();
            if let Some(t) = turns.iter().find(|t| ![90, 180, 270].contains(*t)) {
                return Err(format!("Component(symmetric=): {t} is not a quarter turn (90, 180, 270)"));
            }
            Some(turns)
        }
        _ => None,
    };
    let body_mm = match b.lit("body_mm") {
        Some(Lit::List(v)) => Some((v[0].as_f64().unwrap_or_default(), v[1].as_f64().unwrap_or_default())),
        _ => None,
    };
    let spec = ComponentSpec {
        name: b.str("name").unwrap_or_default().into(),
        prefix: b.str("prefix").unwrap_or_default().into(),
        mpn: b.str("mpn").unwrap_or_default().into(),
        manufacturer: b.str("manufacturer").unwrap_or_default().into(),
        lcsc: b.str("lcsc").map(str::to_string),
        value: b.str("value").map(str::to_string),
        symbol: b.str("symbol").map(str::to_string),
        footprint: b.str("footprint").map(str::to_string),
        body_mm,
        optional_pins: b.strs("optional_pins").unwrap_or_default(),
        symmetric,
        spice_model: b.str("spice_model").map(str::to_string),
        at: Some(at),
    };
    let mut slot = ctx.component.borrow_mut();
    if slot.is_some() {
        return Err("part.star declares a second Component(); a part directory is one part".into());
    }
    *slot = Some(spec);
    Ok(Ret::None)
}

/// The one file of this extension in a part directory, when the part does not name it.
fn only_file(dir: &Path, ext: &str) -> Result<String, String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(ext))
        .collect();
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("no {ext} in the part directory")),
        _ => Err(format!("{} {ext} files ({}) and Component() names none", found.len(), found.join(", "))),
    }
}

fn part(ctx: &Ctx, b: &Bound) -> Built {
    let shared = &ctx.shared;
    let given = b.str("path").unwrap_or_default();
    let mut dir = shared.resolve(given);
    if dir.extension().is_some_and(|e| e == "star") {
        dir.pop();
    }
    let key = display_path(&shared.root, &dir);
    if let Some(p) = shared.design.borrow().part(&key) {
        return Ok(Ret::Part(PartValue { key, name: p.name.clone() }));
    }
    let file = dir.join("part.star");
    let shown = display_path(&shared.root, &file);
    let text = shared.read(&file).map_err(|e| format!("part({given:?}): {e}"))?;
    let spec = eval_part(shared, &shown, text).map_err(|e| format!("part({given:?}): {e}"))?;
    let defined_at = spec.at.clone().unwrap_or_else(|| Span::new(shown.clone(), 0, 0));
    let mut facts = Vec::new();
    let mut fact = |code: &str, msg: String| {
        facts.push(Fact::error(code, msg).at(Some(defined_at.clone())).subject(Subject::Library { part: key.clone() }))
    };

    let mut pins: Vec<Pin> = Vec::new();
    let symbol_file = spec.symbol.clone().map(Ok).unwrap_or_else(|| only_file(&dir, ".kicad_sym"));
    match &symbol_file {
        Ok(f) => match shared
            .read(&dir.join(f))
            .map_err(|e| e.to_string())
            .and_then(|t| pcbc_kicad::read_symbol_pins(&t).map_err(|e| e.to_string()))
        {
            Ok(s) => {
                if !s.split_names.is_empty() {
                    let names = s.split_names.join(", ");
                    fact(
                        "part.pin_name_units",
                        format!("{}: pin names drawn on several units with different pads: {names}", spec.name),
                    );
                }
                pins = s.pins;
            }
            Err(e) => fact("part.symbol", format!("{}: symbol {f}: {e}", spec.name)),
        },
        Err(e) => fact("part.symbol", format!("{}: {e} (the symbol is the pin map)", spec.name)),
    }
    let mut pads: Vec<Pad> = Vec::new();
    let footprint_file = spec.footprint.clone().map(Ok).unwrap_or_else(|| only_file(&dir, ".kicad_mod"));
    match &footprint_file {
        Ok(f) => match shared
            .read(&dir.join(f))
            .map_err(|e| e.to_string())
            .and_then(|t| pcbc_kicad::read_footprint_pads(&t).map_err(|e| e.to_string()))
        {
            Ok(p) => pads = p,
            Err(e) => fact("part.footprint", format!("{}: footprint {f}: {e}", spec.name)),
        },
        Err(e) => fact("part.footprint", format!("{}: {e}", spec.name)),
    }
    let have_pins = !pins.is_empty();
    for name in &spec.optional_pins {
        match pins.iter_mut().find(|p| &p.name == name) {
            Some(p) => p.optional = true,
            None if have_pins => fact(
                "part.optional_pin",
                format!("{}: optional_pins names {name}, which is not a pin of its symbol", spec.name),
            ),
            None => {}
        }
    }
    for (code, msg) in land_faults(&pads) {
        fact(code, format!("{}: {msg}", spec.name));
    }
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for p in &pins {
        for n in &p.pads {
            if let Some(other) = owner.insert(n, &p.name) {
                if other != p.name {
                    fact("part.pad_two_pins", format!("{}: pad {n} carries pins {other} and {}", spec.name, p.name));
                }
            }
        }
    }
    if !pins.is_empty() && !pads.is_empty() {
        // The pin → pad map, proven when the part loads (direction §4d).
        let missing: Vec<String> = pins
            .iter()
            .flat_map(|p| p.pads.iter().map(move |n| (p, n)))
            .filter(|(_, n)| !pads.iter().any(|pad| &pad.number == *n))
            .map(|(p, n)| format!("{} (pad {n})", p.name))
            .collect();
        if !missing.is_empty() {
            fact(
                "part.pin_without_pad",
                format!("{}: symbol pins with no pad on the footprint: {}", spec.name, missing.join(", ")),
            );
        }
    }
    let rel = |r: &Result<String, String>| r.as_ref().ok().map(|f| display_path(&shared.root, &dir.join(f)));
    let def = PartDef {
        key: key.clone(),
        kind: PartKind::Fetched,
        name: spec.name.clone(),
        prefix: spec.prefix.clone(),
        mpn: spec.mpn.clone(),
        manufacturer: spec.manufacturer.clone(),
        lcsc: spec.lcsc.clone(),
        package: None,
        value: spec.value.clone(),
        symbol_file: rel(&symbol_file),
        footprint_file: rel(&footprint_file),
        pins,
        pads,
        body_mm: spec.body_mm,
        symmetric: spec.symmetric.clone(),
        spice_model: spec.spice_model.clone(),
        defined_at,
    };
    let mut design = shared.design.borrow_mut();
    design.load_facts.extend(facts);
    design.library.push(def);
    Ok(Ret::Part(PartValue { key, name: spec.name }))
}

/// What a land itself gets wrong: a pad with no size, and pads of different numbers that overlap (one copper island,
/// so the two nets the netlist puts on them short on the land).
fn land_faults(pads: &[Pad]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let copper: Vec<&Pad> = pads.iter().filter(|p| p.kind != "np_thru_hole").collect();
    let empty: Vec<&str> =
        copper.iter().filter(|p| p.size.0 <= 0.0 || p.size.1 <= 0.0).map(|p| p.number.as_str()).collect();
    if !empty.is_empty() {
        out.push(("part.pad_no_size", format!("pads with no size: {}", empty.join(", "))));
    }
    let mut touching = Vec::new();
    for (i, a) in copper.iter().enumerate() {
        for b in &copper[i + 1..] {
            if a.number.is_empty() || b.number.is_empty() || a.number == b.number {
                continue;
            }
            let gap_x = (a.at.0 - b.at.0).abs() - (a.size.0 + b.size.0) / 2.0;
            let gap_y = (a.at.1 - b.at.1).abs() - (a.size.1 + b.size.1) / 2.0;
            if gap_x < 0.0 && gap_y < 0.0 {
                touching.push(format!("{}/{}", a.number, b.number));
            }
        }
    }
    if !touching.is_empty() {
        out.push((
            "part.pads_touch",
            format!("pads of different numbers overlap on the land: {}", touching.join(", ")),
        ));
    }
    out
}

/// KiCad's own land for a generic chip part (vendored from KiCad's library).
fn land(prefix: &str, package: &str) -> String {
    let metric = match package {
        "0402" => "1005Metric",
        "0603" => "1608Metric",
        "0805" => "2012Metric",
        _ => "3216Metric",
    };
    format!("@pcbc//footprints/{prefix}_{package}_{metric}.kicad_mod")
}

fn passive(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    let prefix = if b.stmt.name == "Resistor" { "R" } else { "C" };
    let package = b.str("package").unwrap_or_default().to_string();
    let mpn = b.str("mpn").unwrap_or_default().to_string();
    let key = format!("passive:{prefix}:{package}:{mpn}");
    let reference = b.str("ref").unwrap_or_default().to_string();
    let mut design = ctx.shared.design.borrow_mut();
    if design.part(&key).is_none() {
        let pin =
            |n: &str| Pin { name: n.into(), pads: vec![n.into()], etype: "passive".into(), unit: 0, optional: false };
        let pad = |n: &str| Pad { number: n.into(), kind: "smd".into(), at: (0.0, 0.0), size: (0.0, 0.0) };
        design.library.push(PartDef {
            key: key.clone(),
            kind: PartKind::Passive,
            name: if mpn.is_empty() { format!("{prefix}_{package}") } else { mpn.clone() },
            prefix: prefix.into(),
            mpn,
            manufacturer: b.str("manufacturer").unwrap_or_default().into(),
            lcsc: b.str("lcsc").map(str::to_string),
            package: Some(package.clone()),
            value: None,
            symbol_file: None,
            footprint_file: Some(land(prefix, &package)),
            pins: vec![pin("1"), pin("2")],
            pads: vec![pad("1"), pad("2")],
            body_mm: None,
            symmetric: None,
            spice_model: None,
            defined_at: at.clone(),
        });
    }
    let pins = BTreeMap::from([
        ("1".to_string(), b.str("p1").unwrap_or_default().to_string()),
        ("2".to_string(), b.str("p2").unwrap_or_default().to_string()),
    ]);
    design.instances.push(Instance {
        reference,
        part: key,
        value: b.str("value").map(str::to_string),
        pins,
        at,
        trace,
    });
    Ok(Ret::None)
}

/// `U1("U1", VIN=VIN, ...)`.
pub(crate) fn instance(
    ctx: &Ctx,
    key: &str,
    positional: Vec<Lit>,
    named: Vec<(String, Lit)>,
    at: Span,
    trace: Vec<Span>,
) {
    debug_assert_eq!(ctx.mode, Mode::Board);
    let mut design = ctx.shared.design.borrow_mut();
    let fact = |code: &str, msg: String| Fact::error(code, msg).at(Some(at.clone())).trace(trace.clone());
    let reference = match positional.as_slice() {
        [Lit::Str(r)] if !r.trim().is_empty() => r.trim().to_string(),
        _ => {
            let f = fact(
                "instance.reference",
                format!(
                    "part {key:?} placed with {} positional argument(s); it takes one, the reference (\"U1\")",
                    positional.len()
                ),
            );
            design.load_facts.push(f);
            return;
        }
    };
    let mut pins = BTreeMap::new();
    let names: Vec<String> =
        design.part(key).map(|p| p.pins.iter().map(|x| x.name.clone()).collect()).unwrap_or_default();
    let numbered = |pin: &str| -> Option<String> {
        // `p1=` binds the pin named "1": a keyword cannot be a bare number, so this is the one spelling for it.
        let n = pin.strip_prefix('p').filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))?;
        (!names.iter().any(|x| x == pin) && names.iter().any(|x| x == n)).then(|| n.to_string())
    };
    for (pin, value) in named {
        let pin = numbered(&pin).unwrap_or(pin);
        match value {
            Lit::Str(net) => {
                pins.insert(pin, net);
            }
            other => {
                let f = fact(
                    "instance.pin_value",
                    format!(
                        "{reference}.{pin} is bound to {} ({}); a pin binds a net",
                        other.type_name(),
                        other.type_name()
                    ),
                );
                design.load_facts.push(f);
            }
        }
    }
    design.instances.push(Instance { reference, part: key.to_string(), value: None, pins, at, trace });
}
