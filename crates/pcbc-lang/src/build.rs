//! Bound statements → the design model. Every number gets its unit from the language table and its source from the
//! statement (`source=`), a standard, the fab profile, or an owner preference — never from a default here.

use crate::ctx::{display_path, eval_part, Ctx, Mode, Ret, Shared, Table, RECORDED};
use crate::lit::{Bound, Lit};
use crate::stdlib;
use crate::table::{Stmt, Ty, FAB_CITABLE};
use crate::values::{ComponentSpec, FabValue, PartValue, StackValue};
use pcbc_model::spec::Insulation;
use pcbc_model::{
    Assembly, Board, Bridge, BridgeKind, Environment, FabLimits, FabProfile, Fact, ImpedanceRow, Instance, JlcLand,
    Model3d, Net, NetKind, Num, Pad, PadRef, PartDef, PartKind, Pin, Plane, Ratings, ReqBody, Requirement, Source,
    Span, StackItem, Structure, Subject, Unit, Via, ViaFill, WidthStandard,
};
use std::collections::BTreeMap;
use std::path::Path;

/// Why a statement did not build: the fact code and its message.
#[derive(Debug)]
pub(crate) struct BuildError {
    pub code: &'static str,
    pub message: String,
}

pub(crate) fn err(code: &'static str, message: impl Into<String>) -> BuildError {
    BuildError { code, message: message.into() }
}

pub(crate) type Built = Result<Ret, BuildError>;

pub(crate) fn statement(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    if ctx.shared.table == Table::Physics {
        return physics(ctx, b, at, trace);
    }
    match b.stmt.name {
        "Net" | "Power" | "Ground" => net(ctx, b, at),
        "part" => Ok(part(ctx, b, at, trace)),
        "Resistor" | "Capacitor" => passive(ctx, b, at, trace),
        "Bridge" => bridge(ctx, b, at),
        "Board" => board(ctx, b, at),
        "Plane" => {
            let plane = Plane { net: text(b, "net"), layer: text(b, "layer"), at };
            ctx.shared.design.borrow_mut().planes.push(plane);
            Ok(Ret::None)
        }
        "Fab" => fab(b, at).map(|f| Ret::Fab(FabValue(Box::new(f)))),
        "Copper" | "Dielectric" => Ok(Ret::Stack(stack_layer(b))),
        "Component" => component(ctx, b, at),
        name if name.starts_with("Sch") => crate::sch::statement(ctx, b, at),
        "Place" | "Keepout" | "Outline" | "Fiducial" | "Ref" | "SilkCircle" | "SilkPoly" | "Track" | "Via" | "Angles" => {
            crate::layout::statement(ctx, b, at)
        }
        _ => requirement(ctx, b, at, trace),
    }
}

/// A string the binder required (so present); trimmed.
fn text(b: &Bound, name: &str) -> String {
    b.str(name).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// A number the binder required (so present and in range).
fn need_num(b: &Bound, name: &str) -> f64 {
    b.num(name).expect("the binder holds required numbers")
}

/// Declare a net (also for a declaration that did not bind, so its uses are not refused a second time).
pub(crate) fn declare(ctx: &Ctx, name: &str, kind: NetKind, at: Span) {
    let mut design = ctx.shared.design.borrow_mut();
    let mut index = ctx.shared.net_index.borrow_mut();
    if let Some(&i) = index.get(name) {
        let fact = Fact::error("net.duplicate", format!("net {name} is declared twice"))
            .at(Some(at))
            .subject(Subject::Net { net: name.to_string() })
            .related(design.nets[i].at.clone());
        design.load_facts.push(fact);
    } else {
        index.insert(name.to_string(), design.nets.len());
        design.nets.push(Net { name: name.to_string(), kind, at });
    }
}

fn net(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let name = text(b, "name");
    let kind = match b.stmt.name {
        "Power" => NetKind::Power,
        "Ground" => NetKind::Ground,
        _ => match b.str("kind") {
            None => NetKind::Signal,
            Some(k) => NetKind::parse(k).ok_or_else(|| err("lang.type", format!("Net(): kind={k:?}")))?,
        },
    };
    declare(ctx, &name, kind, at);
    Ok(Ret::Str(name))
}

fn unit_of(stmt: &Stmt, field: &str) -> Unit {
    stmt.named
        .iter()
        .chain(stmt.positional)
        .find(|f| f.name == field)
        .and_then(|f| match f.ty {
            Ty::Num(u) | Ty::NumZero(u) | Ty::Real(u) | Ty::Pair2(u) => Some(u),
            Ty::Pct | Ty::PctZero => Some(Unit::Pct),
            Ty::Dk => Some(Unit::Dk),
            Ty::AmpsOrDraws => Some(Unit::A),
            _ => None,
        })
        .unwrap_or(Unit::Count)
}

/// A field's number's source: the statement's `source=` where it cites the field (its own segment or the statement's
/// part, `pcbc_model::cite`), else none, so `spec.no_source` names the field.
fn written(b: &Bound, cite: &Option<String>, field: &str) -> Source {
    let fields: Vec<&str> = b.stmt.named.iter().map(|f| f.name).filter(|f| *f != "source").collect();
    let cited = pcbc_model::cite::field(cite.as_deref(), &fields, field).is_cited();
    Source::Written { cite: cite.clone().filter(|_| cited) }
}

/// The numbers of a statement, each with its source.
struct Numbers<'a> {
    b: &'a Bound,
    cite: Option<String>,
}

impl Numbers<'_> {
    fn get(&self, field: &str) -> Option<Num> {
        let unit = unit_of(self.b.stmt, field);
        self.b.num(field).map(|v| Num::new(v, unit, self.written(field)))
    }

    fn written(&self, field: &str) -> Source {
        written(self.b, &self.cite, field)
    }
}

fn pad(text: &str) -> PadRef {
    PadRef::parse(text).unwrap_or_else(|| PadRef { part: text.to_string(), pin: String::new() })
}

fn count(n: &Numbers, field: &str) -> Option<Num> {
    n.b.int(field).map(|i| Num::new(i as f64, Unit::Count, n.written(field)))
}

fn requirement(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    requirements(ctx, b, at, trace).map(|_| Ret::None)
}

/// The requirements one statement states, one per subject, each id `Statement(subject key)` by the statement's own
/// name (`Path(5V:L1.2>C1.1)`, a physics file's `Net(SW)`), with `#n` when a subject is named again: their ids and
/// subjects.
fn requirements(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Result<Vec<(String, Subject)>, BuildError> {
    let cite = b.str("source").map(|s| s.trim().to_string());
    let n = Numbers { b, cite: cite.clone() };
    let rest = b.rest_strs();
    let one = |k: &str| text(b, k);
    let mut out: Vec<(Subject, ReqBody)> = Vec::new();
    match b.stmt.name {
        "NetReq" | "Net" => {
            for net in &rest {
                out.push((
                    Subject::Net { net: net.clone() },
                    ReqBody::NetReq {
                        volts: n.get("volts"),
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
                nominal: n.get("nominal"),
                tol_pct: n.get("tol_pct"),
                peak: n.get("peak"),
                ripple_mv: n.get("ripple_mv"),
                transient_mv: n.get("transient_mv"),
                step_a: n.get("step_a"),
                step_ns: n.get("step_ns"),
            },
        )),
        "Path" => {
            if rest.len() < 2 {
                return Err(err(
                    "path.stations",
                    format!(
                        "Path(\"{}\") names {} station(s); a path runs between two or more \"REF.PIN\" in feed order",
                        one("net"),
                        rest.len()
                    ),
                ));
            }
            let (amps, draws) = match b.lit("amps") {
                Some(Lit::Dict(d)) => {
                    let draws: Vec<(PadRef, Num)> = d
                        .iter()
                        .filter_map(|(k, v)| Some((pad(k), Num::new(v.as_f64()?, Unit::A, n.written("amps")))))
                        .collect();
                    let total = draws.iter().map(|(_, a)| a.value).sum::<f64>();
                    (Some(Num::new(pcbc_model::num::round_to(total, 9), Unit::A, n.written("amps"))), draws)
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
                    vias_max: count(&n, "vias_max"),
                    layers: b.strs("layers"),
                    em_layers: b.strs("em_layers"),
                    reference: b.str("reference").map(str::to_string),
                    z_se_ohm: n.get("z_se_ohm"),
                    z_tol_pct: n.get("z_tol_pct"),
                    length_mm: n.get("length_mm"),
                    sense: b.bool("sense").unwrap_or(false),
                },
            ));
        }
        "Pair" => out.push((
            Subject::Pair { p: one("p"), n: one("n") },
            ReqBody::Pair {
                z_diff_ohm: n.get("z_diff_ohm"),
                z_tol_pct: n.get("z_tol_pct"),
                skew_ps: n.get("skew_ps"),
                uncoupled_mm: n.get("uncoupled_mm"),
                gap_mm: n.get("gap_mm"),
                layers: b.strs("layers"),
                em_layers: b.strs("em_layers"),
                reference: b.str("reference").map(str::to_string),
                length_mm: n.get("length_mm"),
                vias_max: count(&n, "vias_max"),
            },
        )),
        "Bus" => {
            if rest.len() < 2 {
                return Err(err("bus.members", format!("Bus() names {} net(s); a bus times two or more", rest.len())));
            }
            out.push((
                Subject::Bus { nets: rest.clone() },
                ReqBody::Bus { clock_hz: n.get("clock_hz"), skew_ps: n.get("skew_ps"), length_mm: n.get("length_mm") },
            ));
        }
        "Loop" => {
            if rest.len() < 3 {
                return Err(err(
                    "loop.pads",
                    format!("Loop() names {} pad(s); a loop closes through three or more", rest.len()),
                ));
            }
            out.push((
                Subject::Loop { pads: rest.iter().map(|s| pad(s)).collect() },
                ReqBody::Loop { max_nh: n.get("max_nh") },
            ));
        }
        "Thermal" => out.push((
            Subject::Pad { pad: pad(&one("pad")) },
            ReqBody::Thermal { watts: n.get("watts"), rise_c: n.get("rise_c"), tj_max_c: n.get("tj_max_c") },
        )),
        "KeepAway" => out.push((
            Subject::NetToNet { victim: one("victim"), aggressor: one("aggressor") },
            ReqBody::KeepAway { mm: n.get("mm") },
        )),
        "Under" => {
            let routes = b
                .strs("routes")
                .unwrap_or_default()
                .iter()
                .map(|r| r.split('>').map(|s| pad(s.trim())).collect())
                .collect();
            let layers = match b.lit("layers") {
                Some(Lit::Str(s)) if s == "all" => None,
                _ => b.strs("layers"),
            };
            out.push((
                Subject::Part { reference: one("part") },
                ReqBody::Under { nets: b.strs("nets"), routes, layers, body: b.points("body"), region: b.points("region") },
            ));
        }
        "Isolation" => out.push((
            Subject::Domains { a: b.strs("a").unwrap_or_default(), b: b.strs("b").unwrap_or_default() },
            ReqBody::Isolation {
                volts: n.get("volts"),
                volts_rms: n.get("volts_rms"),
                insulation: b.str("insulation").and_then(Insulation::parse),
            },
        )),
        other => return Err(err("load.eval", format!("pcbc: no builder for {other}()"))),
    }
    let mut ids = ctx.shared.ids.borrow_mut();
    let mut design = ctx.shared.design.borrow_mut();
    let mut made = Vec::new();
    for (subject, body) in out {
        let base = format!("{}({})", b.stmt.name, subject.key());
        let taken = ids.entry(base.clone()).or_insert(0);
        *taken += 1;
        let id = if *taken == 1 { base } else { format!("{base}#{taken}") };
        made.push((id.clone(), subject.clone()));
        design.spec.push(Requirement {
            id,
            subject,
            body,
            cite: cite.clone(),
            at: at.clone(),
            trace: trace.clone(),
            merges: Vec::new(),
        });
    }
    Ok(made)
}

/// A physics file's statement (docs/rust-architecture.md §32.2.2): net statements, the record, the board with its fab
/// owed or given, and the requirement statements the board table shares, each `GAP` it writes one `spec.gap` per
/// subject it leaves open.
fn physics(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    match b.stmt.name {
        "Ground" | "Rail" | "Net" => stated(ctx, b, at, trace),
        "Netlist" => record(ctx, b, at),
        "Board" if b.lit("fab") == Some(&Lit::Gap) => {
            owe(ctx, b, "fab", Subject::Board, &at, &trace, None);
            Ok(Ret::None)
        }
        "Board" => board(ctx, b, at),
        "Angles" => angles(ctx, b, at),
        "Bridge" => bridge(ctx, b, at),
        "Plane" => {
            let plane = Plane { net: text(b, "net"), layer: text(b, "layer"), at };
            ctx.shared.design.borrow_mut().planes.push(plane);
            Ok(Ret::None)
        }
        "Fab" => fab(b, at).map(|f| Ret::Fab(FabValue(Box::new(f)))),
        "Copper" | "Dielectric" => Ok(Ret::Stack(stack_layer(b))),
        "Component" => component(ctx, b, at),
        _ => {
            let made = requirements(ctx, b, at.clone(), trace.clone())?;
            for field in owed(b) {
                for (id, subject) in &made {
                    owe(ctx, b, field, subject.clone(), &at, &trace, Some(id));
                }
            }
            Ok(Ret::None)
        }
    }
}

/// The fields a statement writes as `GAP`, in the table's order.
fn owed(b: &Bound) -> Vec<&'static str> {
    b.stmt.named.iter().filter(|f| b.lit(f.name) == Some(&Lit::Gap)).map(|f| f.name).collect()
}

/// One `spec.gap`: the statement, its subject, the field, and what the owed value stops (§32.2.6).
fn owe(ctx: &Ctx, b: &Bound, field: &str, subject: Subject, at: &Span, trace: &[Span], req: Option<&str>) {
    let key = subject.key();
    let stops = match (b.stmt.name, field) {
        ("Net", _) => format!("{key}'s voltage is not derived"),
        ("Rail", "nominal") => format!("{key} has no voltage, and nothing that reads it is judged"),
        ("Rail", _) => match b.num("nominal") {
            Some(v) => format!(
                "{key}'s highest voltage is not derived; ratings are judged at its nominal {v} V, and no clearance is sized from it"
            ),
            None => format!("{key}'s highest voltage is not derived"),
        },
        ("Board", _) => "the board has no fab profile, so compile does not run".to_string(),
        ("Thermal", _) => "the land's heat is not judged".to_string(),
        ("KeepAway", _) => "the separation is not judged".to_string(),
        _ => "the barrier's clearance and creepage are not sized".to_string(),
    };
    let shown = if subject == Subject::Board { String::new() } else { format!("{key:?}") };
    let mut f = Fact::error("spec.gap", format!("{}({shown}) {field} is GAP: {stops}", b.stmt.name))
        .at(Some(at.clone()))
        .trace(trace.to_vec())
        .subject(subject.clone())
        .items([field.to_string()]);
    if let Some(id) = req {
        f = f.req(id);
    }
    ctx.shared.fact(f);
    ctx.shared.physics.borrow_mut().gaps.push(pcbc_model::Gap {
        statement: b.stmt.name.to_string(),
        field: field.to_string(),
        subject,
        at: at.clone(),
    });
}

/// State nets as `statement` does (a refused statement too, so none is unstated a second time): each once, a second
/// statement of one `net.duplicate`. A Net's kind is its word, else owed.
pub(crate) fn state(ctx: &Ctx, statement: &str, nets: &[String], kind: Option<&str>, at: &Span, trace: &[Span]) {
    let kind = match statement {
        "Ground" => NetKind::Ground,
        "Rail" => NetKind::Power,
        _ => kind.and_then(NetKind::parse).unwrap_or(NetKind::Owed),
    };
    for net in nets.iter().filter(|n| !n.is_empty()) {
        let mut state = ctx.shared.physics.borrow_mut();
        if let Some(prev) = state.nets.iter().find(|n| &n.net == net) {
            let f = Fact::error(
                "net.duplicate",
                format!("{net} is stated twice ({}() and {statement}()); each net the sheet names is stated once", prev.statement),
            )
            .at(Some(at.clone()))
            .trace(trace.to_vec())
            .subject(Subject::Net { net: net.clone() })
            .related(prev.at.clone());
            drop(state);
            ctx.shared.fact(f);
            continue;
        }
        state.nets.push(pcbc_model::StatedNet {
            net: net.clone(),
            statement: statement.to_string(),
            kind,
            at: at.clone(),
            trace: trace.to_vec(),
        });
    }
}

/// `Ground(nets…)`, `Rail(net, …)`, `Net(nets…, kind=, …)`: each net stated once. A Rail is a requirement too, and so
/// is a Net that writes a number; a Net that states only a kind is a statement, not an empty requirement.
fn stated(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    let nets = if b.stmt.name == "Rail" { vec![text(b, "net")] } else { b.rest_strs() };
    state(ctx, b.stmt.name, &nets, b.str("kind"), &at, &trace);
    let writes_number = b.stmt.named.iter().any(|f| b.num(f.name).is_some());
    let made = match b.stmt.name {
        "Rail" => requirements(ctx, b, at.clone(), trace.clone())?,
        "Net" if writes_number => requirements(ctx, b, at.clone(), trace.clone())?,
        _ => Vec::new(),
    };
    for field in owed(b) {
        for net in &nets {
            let subject = if b.stmt.name == "Rail" { Subject::Rail { net: net.clone() } } else { Subject::Net { net: net.clone() } };
            let id = made.iter().find(|(_, s)| *s == subject).map(|(id, _)| id.as_str());
            owe(ctx, b, field, subject, &at, &trace, id);
        }
    }
    Ok(Ret::None)
}

/// `Netlist(nets=, parts=, flags=)`: the record, once per physics file.
fn record(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let mut state = ctx.shared.physics.borrow_mut();
    if let Some(prev) = &state.record {
        let line = prev.at.as_ref().map_or(0, |s| s.line);
        return Err(err("load.eval", format!("Netlist() is written twice (line {line} and line {}); a physics file holds one record", at.line)));
    }
    let strs = |l: &Lit| -> Vec<String> {
        match l {
            Lit::List(items) => items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    };
    let dict = |name: &str| -> Vec<(String, Lit)> {
        match b.lit(name) {
            Some(Lit::Dict(d)) => d.clone(),
            _ => Vec::new(),
        }
    };
    let parts: BTreeMap<String, pcbc_model::RecordedPart> = dict("parts")
        .into_iter()
        .map(|(r, row)| {
            let row = strs(&row);
            (r, pcbc_model::RecordedPart { value: row[0].clone(), mpn: row[1].clone(), footprint: row[2].clone() })
        })
        .collect();
    let nets: BTreeMap<String, Vec<String>> = dict("nets").into_iter().map(|(n, pins)| (n, strs(&pins))).collect();
    let flags: BTreeMap<String, Vec<String>> = dict("flags").into_iter().map(|(r, f)| (r, strs(&f))).collect();
    recorded_as_written(&nets, &parts, &flags)?;
    state.record = Some(pcbc_model::Record { nets, parts, flags, at: Some(at) });
    Ok(Ret::None)
}

/// A record as `spec record` writes it: each pin once in its net and each flag once on its part, and every pin and
/// flag on a part the record holds. Anything else is a hand edit no circuit has, refused as `lang.type`.
fn recorded_as_written(
    nets: &BTreeMap<String, Vec<String>>,
    parts: &BTreeMap<String, pcbc_model::RecordedPart>,
    flags: &BTreeMap<String, Vec<String>>,
) -> Result<(), BuildError> {
    let twice =
        |items: &[String]| items.iter().enumerate().find(|(i, x)| items[..*i].contains(x)).map(|(_, x)| x.clone());
    for (net, pins) in nets {
        if let Some(pin) = twice(pins) {
            return Err(err(
                "lang.type",
                format!("Netlist(): net {net} holds {pin} twice; the record holds each pin once"),
            ));
        }
        for pin in pins {
            let reference = pin.split_once('.').map_or(pin.as_str(), |(r, _)| r);
            if !parts.contains_key(reference) {
                return Err(err(
                    "lang.type",
                    format!("Netlist(): net {net} holds {pin}, and parts= does not hold {reference}; the record's pins are its parts'"),
                ));
            }
        }
    }
    for (reference, words) in flags {
        if !parts.contains_key(reference) {
            return Err(err(
                "lang.type",
                format!(
                    "Netlist(): flags name {reference}, which parts= does not hold; the record flags only its parts"
                ),
            ));
        }
        if let Some(word) = twice(words) {
            return Err(err(
                "lang.type",
                format!("Netlist(): flags of {reference} name {word} twice; the record names each flag once"),
            ));
        }
    }
    Ok(())
}

/// `Angles(extra=, source=)` in a physics file: the board's extra directions, declared once.
fn angles(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let mut state = ctx.shared.physics.borrow_mut();
    if let Some(a) = &state.angles {
        return Err(err("copper.duplicate", format!("Angles() is already written at {}:{}; declared once", a.at.file, a.at.line)));
    }
    let extra = match b.lit("extra") {
        Some(Lit::List(items)) => items
            .iter()
            .filter_map(|p| match p {
                Lit::List(ab) => match ab.as_slice() {
                    [Lit::Int(a), Lit::Int(b)] => Some((*a, *b)),
                    _ => None,
                },
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let source = b.str("source").map(str::to_string);
    if source.is_none() {
        drop(state);
        ctx.shared.fact(
            Fact::warning("copper.no_source", "Angles(): the extra directions state no source= (why the board takes them)")
                .at(Some(at.clone())),
        );
        state = ctx.shared.physics.borrow_mut();
    }
    state.angles = Some(pcbc_model::copper::Angles { extra, source, at });
    Ok(Ret::None)
}

fn bridge(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let kind = match b.str("kind") {
        None => BridgeKind::Short,
        Some(k) => BridgeKind::parse(k).ok_or_else(|| err("lang.type", format!("Bridge(): kind={k:?}")))?,
    };
    let bridge = Bridge {
        a: text(b, "a"),
        b: text(b, "b"),
        via: b.strs("at").unwrap_or_default(),
        kind,
        why: b.str("why").unwrap_or_default().into(),
        at,
    };
    ctx.shared.design.borrow_mut().bridges.push(bridge);
    Ok(Ret::None)
}

fn board(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let Some(Lit::Fab(fab)) = b.lit("fab") else { return Err(err("lang.type", "Board(): fab= is not a Fab()")) };
    let cite = b.str("source").map(|s| s.trim().to_string());
    let num = |k: &str, unit: Unit| b.num(k).map(|v| Num::new(v, unit, written(b, &cite, k)));
    let level = |k: &str| b.int(k).map(|v| Num::new(v as f64, Unit::Count, written(b, &cite, k)));
    let environment = Environment {
        ambient_c: num("ambient_c", Unit::C),
        pollution_degree: level("pollution_degree"),
        overvoltage_category: level("overvoltage_category"),
        altitude_m: num("altitude_m", Unit::M),
        coated: b.bool("coated"),
        cite: cite.clone(),
    };
    let mut design = ctx.shared.design.borrow_mut();
    if let Some(prev) = &design.board {
        let fact = Fact::error("board.duplicate", "Board() is written twice; a board has one")
            .at(Some(at))
            .subject(Subject::Board)
            .related(prev.at.clone());
        design.load_facts.push(fact);
        return Ok(Ret::None);
    }
    let mut fab = *fab.clone();
    // Board(width_standard=) names the standard for this board over the profile's (direction §0.4b), with the
    // board's source=; check's board.no_source says when it has none.
    if let Some(w) = b.str("width_standard").and_then(WidthStandard::parse) {
        fab.width_standard = w;
        fab.width_standard_source = written(b, &cite, "width_standard");
    }
    design.board = Some(Board { fab, environment, at });
    Ok(Ret::None)
}

/// A stack layer as written; `Fab()` gives its numbers their profile and citation.
fn stack_layer(b: &Bound) -> StackValue {
    let placeholder = Source::Written { cite: None };
    let mm = |k: &str| Num::new(need_num(b, k), Unit::Mm, placeholder.clone());
    let item = if b.stmt.name == "Copper" {
        StackItem::Copper { layer: text(b, "layer"), thickness: mm("thickness_mm") }
    } else {
        StackItem::Dielectric {
            material: text(b, "material"),
            thickness: mm("thickness_mm"),
            dk: Num::new(need_num(b, "dk"), Unit::Dk, placeholder),
        }
    };
    StackValue { item, cite: b.str("source").map(|s| s.trim().to_string()) }
}

fn fab(b: &Bound, at: Span) -> Result<FabProfile, BuildError> {
    let name = text(b, "name");
    let cite = text(b, "source");
    let overrides: BTreeMap<String, String> = match b.lit("cite") {
        Some(Lit::Dict(d)) => d.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect(),
        _ => BTreeMap::new(),
    };
    debug_assert!(overrides.keys().all(|k| FAB_CITABLE.contains(&k.as_str())), "the binder checks cite= keys");
    let source = |field: &str| Source::Fab {
        profile: name.clone(),
        cite: overrides.get(field).cloned().unwrap_or_else(|| cite.clone()),
    };
    let mm = |field: &str| Num::new(need_num(b, field), Unit::Mm, source(field));
    let ratio = |field: &str| b.num(field).map(|v| Num::new(v, Unit::Ratio, source(field)));
    let layer_source =
        |own: &Option<String>| Source::Fab { profile: name.clone(), cite: own.clone().unwrap_or_else(|| cite.clone()) };
    let stack: Vec<StackItem> = match b.lit("stack") {
        Some(Lit::List(items)) => items
            .iter()
            .filter_map(|i| if let Lit::Stack(s) = i { Some(s) } else { None })
            .map(|s| {
                let src = layer_source(&s.cite);
                let with = |n: &Num| Num::new(n.value, n.unit, src.clone());
                match &s.item {
                    StackItem::Copper { layer, thickness } => {
                        StackItem::Copper { layer: layer.clone(), thickness: with(thickness) }
                    }
                    StackItem::Dielectric { material, thickness, dk } => {
                        StackItem::Dielectric { material: material.clone(), thickness: with(thickness), dk: with(dk) }
                    }
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    check_stack(&name, &stack)?;
    let rows = match b.lit("rows") {
        Some(Lit::List(items)) => items.iter().map(|r| row(&name, r)).collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };
    let assembly = match b.lit("assembly") {
        Some(Lit::Dict(d)) => {
            // The binder checked every key and type and that each is present.
            let get = |k: &str| d.iter().find(|(key, _)| key == k).map(|(_, v)| v);
            Some(Assembly {
                service: get("service").and_then(Lit::as_str).unwrap_or_default().into(),
                requires_lcsc: matches!(get("requires_lcsc"), Some(Lit::Bool(true))),
                cite: get("source").and_then(Lit::as_str).unwrap_or_default().into(),
                fiducials: match get("fiducials") {
                    Some(Lit::Dict(f)) => {
                        let g = |k: &str| f.iter().find(|(key, _)| key == k).map(|(_, v)| v);
                        let n = |k: &str| g(k).and_then(Lit::as_f64).unwrap_or_default();
                        Some(pcbc_model::FiducialRule {
                            copper_mm: n("copper_mm"),
                            mask_mm: n("mask_mm"),
                            count_min: n("count_min") as u32,
                            edge_min_mm: n("edge_min_mm"),
                            cite: g("source").and_then(Lit::as_str).unwrap_or_default().into(),
                        })
                    }
                    _ => None,
                },
            })
        }
        _ => None,
    };
    let via_fill = b.str("via_fill").map(|k| ViaFill { ipc4761: k.to_string(), source: source("via_fill") });
    let via = Via { drill: mm("via_drill_mm"), diameter: mm("via_diameter_mm") };
    check_via(&name, &via, b)?;
    let width_standard =
        b.str("width_standard").and_then(WidthStandard::parse).expect("the binder holds the width standard's word");
    let min_bend = match b.num("min_bend_deg") {
        Some(v) => Num::new(v, Unit::Deg, source("min_bend_deg")),
        None => FabProfile::owner_min_bend(),
    };
    Ok(FabProfile {
        min_bend,
        name: name.clone(),
        manufacturer: text(b, "manufacturer"),
        code: b.str("code").map(str::to_string),
        cite: cite.clone(),
        stack,
        limits: FabLimits {
            track_min: mm("track_min_mm"),
            clearance_min: mm("clearance_min_mm"),
            pad_track_clearance: mm("pad_track_clearance_mm"),
            smd_pad_clearance: mm("smd_pad_clearance_mm"),
            via_drill_min: mm("via_drill_min_mm"),
            via_diameter_min: mm("via_diameter_min_mm"),
            via_annular_min: mm("via_annular_min_mm"),
            pth_annular_min: mm("pth_annular_min_mm"),
            via_hole_clearance: mm("via_hole_clearance_mm"),
            pth_hole_clearance: mm("pth_hole_clearance_mm"),
            via_hole_to_hole: mm("via_hole_to_hole_mm"),
            pad_hole_to_hole: mm("pad_hole_to_hole_mm"),
            edge_clearance: mm("edge_clearance_mm"),
            mask_bridge_min: mm("mask_bridge_min_mm"),
            pour_min: mm("pour_min_mm"),
            silk_text: mm("silk_text_mm"),
            silk_line: mm("silk_line_mm"),
            silk_clearance: mm("silk_clearance_mm"),
            silk_stroke_ratio: Num::new(need_num(b, "silk_stroke_ratio"), Unit::Ratio, source("silk_stroke_ratio")),
            outline_tolerance: mm("outline_tolerance_mm"),
            via_plating: mm("via_plating_mm"),
            npth_hole_clearance: mm("npth_hole_clearance_mm"),
        },
        via,
        width_standard,
        width_standard_source: source("width_standard"),
        z_bias_se: ratio("z_bias_se"),
        z_bias_diff: ratio("z_bias_diff"),
        rows,
        via_fill,
        assembly,
        defined_at: at,
    })
}

/// The via a profile places meets the profile's own limits: hole and pad at least the smallest the fab makes, and a
/// ring at least its narrowest.
fn check_via(name: &str, via: &Via, b: &Bound) -> Result<(), BuildError> {
    let (drill, dia) = (via.drill.value, via.diameter.value);
    let ring = (dia - drill) / 2.0;
    let short: Vec<String> = [
        ("via_drill_mm", drill, "via_drill_min_mm"),
        ("via_diameter_mm", dia, "via_diameter_min_mm"),
        ("its ring (via_diameter_mm - via_drill_mm) / 2", ring, "via_annular_min_mm"),
    ]
    .iter()
    .filter_map(|(what, v, lim)| {
        let l = need_num(b, lim);
        (*v < l - 1e-9).then(|| format!("{what} = {} is under {lim} = {l}", round_mm(*v)))
    })
    .collect();
    if short.is_empty() {
        Ok(())
    } else {
        Err(err("fab.via", format!("Fab({name:?}): the via it places is not one it makes: {}", short.join("; "))))
    }
}

fn round_mm(v: f64) -> f64 {
    pcbc_model::num::round_to(v, 6)
}

/// A stack is copper and dielectric alternating, F.Cu first and B.Cu last.
fn check_stack(name: &str, stack: &[StackItem]) -> Result<(), BuildError> {
    let coppers: Vec<&str> = stack
        .iter()
        .filter_map(|s| if let StackItem::Copper { layer, .. } = s { Some(layer.as_str()) } else { None })
        .collect();
    let alternates = stack.iter().enumerate().all(|(i, s)| matches!(s, StackItem::Copper { .. }) == (i % 2 == 0));
    if !alternates || stack.len().is_multiple_of(2) {
        return Err(err(
            "fab.stack",
            format!("Fab({name:?}): the stack is not copper and dielectric alternating, copper at both ends"),
        ));
    }
    if coppers.first() != Some(&"F.Cu") || coppers.last() != Some(&"B.Cu") || coppers.len() < 2 {
        return Err(err(
            "fab.stack",
            format!(
                "Fab({name:?}): the stack's copper runs {}; it starts at F.Cu and ends at B.Cu",
                coppers.join(", ")
            ),
        ));
    }
    let inner_ok = coppers[1..coppers.len() - 1].iter().enumerate().all(|(i, l)| *l == format!("In{}.Cu", i + 1));
    if !inner_ok {
        return Err(err(
            "fab.stack",
            format!("Fab({name:?}): inner copper must be In1.Cu, In2.Cu, … in order; it is {}", coppers.join(", ")),
        ));
    }
    Ok(())
}

/// One impedance row. The binder checked its keys and types; a pair row names its gap and a single track has none.
fn row(profile: &str, r: &Lit) -> Result<ImpedanceRow, BuildError> {
    let Lit::Dict(d) = r else { return Err(err("lang.type", format!("Fab({profile:?}): a row is not a dict"))) };
    let get = |k: &str| d.iter().find(|(key, _)| key == k).map(|(_, v)| v);
    let gap_mm = get("gap_mm").and_then(Lit::as_f64);
    let z_ohm = get("z_ohm").and_then(Lit::as_f64).unwrap_or_default();
    let structure = match (get("structure").and_then(Lit::as_str), gap_mm) {
        (Some("se"), None) => Structure::Se,
        (Some("diff"), Some(_)) => Structure::Diff,
        (Some("se"), Some(g)) => {
            return Err(err(
                "fab.row",
                format!("Fab({profile:?}): the {z_ohm} ohm se row gives gap_mm={g}; one track has no gap"),
            ))
        }
        (s, _) => {
            return Err(err(
                "fab.row",
                format!(
                    "Fab({profile:?}): the {z_ohm} ohm row is structure {s:?} with no gap_mm; a diff row names its gap"
                ),
            ))
        }
    };
    Ok(ImpedanceRow {
        structure,
        z_ohm,
        width_mm: get("width_mm").and_then(Lit::as_f64).unwrap_or_default(),
        gap_mm,
        ref_h_mm: get("ref_h_mm").and_then(Lit::as_f64).unwrap_or_default(),
        cite: get("source").and_then(Lit::as_str).unwrap_or_default().into(),
    })
}

fn component(ctx: &Ctx, b: &Bound, at: Span) -> Built {
    let symmetric = match b.lit("symmetric") {
        Some(Lit::List(items)) => {
            let turns: Vec<u32> =
                items.iter().filter_map(|i| if let Lit::Int(x) = i { u32::try_from(*x).ok() } else { None }).collect();
            if let Some(t) = turns.iter().find(|t| ![90, 180, 270].contains(*t)) {
                return Err(err(
                    "lang.type",
                    format!("Component(symmetric=): {t} is not a quarter turn (90, 180, 270)"),
                ));
            }
            Some(turns)
        }
        _ => None,
    };
    let body_mm = match b.lit("body_mm") {
        Some(Lit::List(v)) => match (v[0].as_f64(), v[1].as_f64()) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => None,
        },
        _ => None,
    };
    let spec = ComponentSpec {
        name: text(b, "name"),
        prefix: text(b, "prefix"),
        device: b.str("device").and_then(pcbc_model::Device::parse),
        mpn: text(b, "mpn"),
        manufacturer: text(b, "manufacturer"),
        lcsc: b.str("lcsc").map(str::to_string),
        value: b.str("value").map(str::to_string),
        symbol: b.str("symbol").map(str::to_string),
        footprint: b.str("footprint").map(str::to_string),
        body_mm,
        optional_pins: b.strs("optional_pins").unwrap_or_default(),
        symmetric,
        spice_model: b.str("spice_model").map(str::to_string),
        ratings: ratings(b),
        pin_roles: match b.lit("pin_roles") {
            Some(Lit::Dict(d)) => {
                d.iter().filter_map(|(k, v)| Some((k.trim().to_string(), v.as_str()?.to_string()))).collect()
            }
            _ => Vec::new(),
        },
        roles_cite: b.str("pin_roles_source").map(|s| s.trim().to_string()),
        at: Some(at),
    };
    let vendored = |f: &Option<String>| f.as_deref().is_some_and(|f| f.starts_with("@pcbc//"));
    if vendored(&spec.symbol) != vendored(&spec.footprint) {
        return Err(err(
            "lang.type",
            "Component(): symbol= and footprint= name the standard library's vendored files together (a generic passive's @pcbc//symbols/… and @pcbc//footprints/…), or the part directory's together; one of each is no proven pair",
        ));
    }
    let mut slot = ctx.component.borrow_mut();
    if slot.is_some() {
        return Err(err(
            "part.component_twice",
            "part.star declares a second Component(); a part directory is one part",
        ));
    }
    *slot = Some(spec);
    Ok(Ret::None)
}

/// A part's ratings as written, each with `ratings_source=`.
fn ratings(b: &Bound) -> Ratings {
    let cite = b.str("ratings_source").map(|s| s.trim().to_string());
    let written = Source::Written { cite: cite.clone() };
    let n = |k: &str, u: Unit| b.num(k).map(|v| Num::new(v, u, written.clone()));
    let pin_volts_max = match b.lit("pin_volts_max") {
        Some(Lit::Dict(d)) => d
            .iter()
            .filter_map(|(k, v)| Some((k.trim().to_string(), Num::new(v.as_f64()?, Unit::V, written.clone()))))
            .collect(),
        _ => Vec::new(),
    };
    Ratings {
        volts_max: n("volts_max", Unit::V),
        pin_volts_max,
        amps_max: n("amps_max", Unit::A),
        watts_max: n("watts_max", Unit::W),
        tol_pct: n("tol_pct", Unit::Pct),
        cite,
    }
}

/// Every file of this extension in a part directory, sorted; the listing is recorded (a file added changes the stamp).
fn listing(shared: &Shared, dir: &Path, ext: &str) -> Vec<String> {
    let found: Vec<String> = shared
        .list(dir)
        .map(|l| l.iter().filter(|e| e.name.ends_with(ext)).map(|e| e.name.clone()).collect())
        .unwrap_or_default();
    shared.record_listing(dir, ext, &found);
    found
}

/// The 3D models a footprint names, each resolved beside the footprint. A model path that names an environment
/// variable (`${KICAD9_3DMODEL_DIR}/…`) resolves outside the part and is reported unresolved. Whether each is there
/// is recorded, so a model added or removed changes the stamp.
fn models_3d(shared: &Shared, dir: &Path, models: &[String]) -> Vec<Model3d> {
    models
        .iter()
        .map(|m| {
            let local = (!m.contains("${") && !Path::new(m).is_absolute()).then(|| crate::ctx::normalize(&dir.join(m)));
            let found = local.filter(|p| p.is_file());
            let shown = found.as_ref().map(|p| display_path(&shared.root, p));
            let key = format!("{}/{m}?3d", display_path(&shared.root, dir));
            shared.reads.borrow_mut().insert(key, crate::ctx::sha256(if shown.is_some() { b"found" } else { b"absent" }));
            Model3d { path: m.clone(), found: shown }
        })
        .collect()
}

/// A JLC symbol's cathode names: KiCad's `K`, EasyEDA's `-`, Everlight's `C` (the Python tree's `cpl.CATHODE`).
const JLC_CATHODE: &[&str] = &["K", "KA", "CATHODE", "C", "-"];

/// JLC's footprint for `lcsc`: a `.kicad_mod` whose `LCSC Part` is that number, other than the board footprint, in the
/// part's own directory, then anywhere under the board's `components/` (owner, 2026-10-31: the search covers both;
/// `pcbc fetch C… --into components` writes JLC's pair there). Its cathode and `+` pads are the ones the `.kicad_sym`
/// beside it with the same `LCSC Part` names. Every directory listed is recorded, so a land added changes the stamp.
fn jlc_land(shared: &Shared, dir: &Path, board_footprint: Option<&str>, lcsc: &str) -> Option<JlcLand> {
    let lcsc = lcsc.trim().to_uppercase();
    let mut dirs = vec![dir.to_path_buf()];
    let library = shared.root.join("components");
    let mut todo = vec![library];
    while let Some(d) = todo.pop() {
        let Ok(listed) = shared.list(&d) else { continue };
        let names: Vec<String> = listed.iter().filter(|e| e.dir).map(|e| e.name.clone()).collect();
        let subs: Vec<std::path::PathBuf> = names.iter().map(|n| d.join(n)).collect();
        // The subdirectories are a listing too: a directory added under components/ changes the stamp.
        shared.record_listing(&d, "/", &names);
        // Depth first in name order, so the first land found is the same on every machine.
        todo.extend(subs.iter().rev().cloned());
        if crate::ctx::normalize(&d) != crate::ctx::normalize(dir) {
            dirs.push(d);
        }
    }
    dirs.iter().find_map(|d| jlc_land_in(shared, d, if d == dir { board_footprint } else { None }, &lcsc))
}

fn jlc_land_in(shared: &Shared, dir: &Path, board_footprint: Option<&str>, lcsc: &str) -> Option<JlcLand> {
    let file = listing(shared, dir, ".kicad_mod")
        .into_iter()
        .filter(|f| Some(f.as_str()) != board_footprint)
        .find(|f| shared.lcsc_part(&dir.join(f)).as_deref() == Some(lcsc))?;
    let pads = shared.read(&dir.join(&file)).ok().and_then(|t| pcbc_kicad::read_footprint_pads(&t).ok())?;
    let mut land = JlcLand {
        file: display_path(&shared.root, &dir.join(&file)),
        pads,
        cathode_pad: None,
        plus_pad: None,
        symbol: None,
    };
    for sym in listing(shared, dir, ".kicad_sym") {
        if shared.lcsc_part(&dir.join(&sym)).as_deref() != Some(lcsc) {
            continue;
        }
        let Ok(text) = shared.read(&dir.join(&sym)) else { continue };
        let Ok(pins) = pcbc_kicad::read_symbol_pins(&text) else { continue };
        let one = |p: &Pin| (p.pads.len() == 1).then(|| p.pads[0].clone());
        land.cathode_pad =
            pins.pins.iter().find(|p| JLC_CATHODE.contains(&p.name.to_uppercase().as_str())).and_then(one);
        land.plus_pad = pins.pins.iter().find(|p| p.name == "+").and_then(one);
        land.symbol = Some(display_path(&shared.root, &dir.join(&sym)));
        break;
    }
    Some(land)
}

/// The one file of this extension in a part directory, when the part does not name it. The listing is a read: it is
/// recorded, so adding a second file changes the stamp.
fn only_file(shared: &Shared, dir: &Path, ext: &str) -> Result<String, String> {
    let mut found: Vec<String> =
        shared.list(dir)?.iter().filter(|e| e.name.ends_with(ext)).map(|e| e.name.clone()).collect();
    shared.record_listing(dir, ext, &found);
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("no {ext} in the part directory")),
        _ => Err(format!("{} {ext} files ({}) and Component() names none", found.len(), found.join(", "))),
    }
}

/// `part("dir")`. A part that does not load is a fact on this line, and the board goes on: its instances are placed
/// with no library entry, so every later fact is still reported.
fn part(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Ret {
    let shared = &ctx.shared;
    let given = text(b, "path");
    let mut dir = shared.resolve(&given);
    if dir.extension().is_some_and(|e| e == "star") {
        dir.pop();
    }
    let key = display_path(&shared.root, &dir);
    if let Some(p) = shared.part_def(&key) {
        return Ret::Part(PartValue { key, name: p.name });
    }
    match entry(shared, &dir) {
        Ok(name) => Ret::Part(PartValue { key, name }),
        Err(e) => {
            if !e.contains(RECORDED) {
                shared.fact(
                    Fact::error("part.load", format!("part({given:?}): {}", e.trim()))
                        .at(Some(at))
                        .trace(trace)
                        .subject(Subject::Library { part: key.clone() }),
                );
            }
            Ret::Part(PartValue { key, name: given })
        }
    }
}

/// The standard library's vendored file a part names (`@pcbc//symbols/Device_R.kicad_sym`), its read recorded.
fn stdlib_file(shared: &Shared, named: &str) -> Result<String, String> {
    let text = match named.strip_prefix("@pcbc//symbols/") {
        Some(n) => stdlib::symbol(n),
        None => named.strip_prefix("@pcbc//footprints/").and_then(stdlib::footprint),
    }
    .ok_or_else(|| format!("{named}: no such file in pcbc's standard library"))?;
    shared.reads.borrow_mut().insert(named.to_string(), crate::ctx::sha256(text.as_bytes()));
    Ok(text.to_string())
}

/// A part's symbol or footprint file, as reads and facts name it, and its text: the one `Component()` names (in the
/// part directory, or the standard library's under `@pcbc//`), else the only one of its extension in the directory.
fn part_file(shared: &Shared, dir: &Path, named: Option<&str>, ext: &str) -> Result<(String, String), String> {
    if let Some(n) = named.filter(|n| n.starts_with("@pcbc//")) {
        return stdlib_file(shared, n).map(|t| (n.to_string(), t));
    }
    let file = match named {
        Some(n) => n.to_string(),
        None => only_file(shared, dir, ext)?,
    };
    let path = dir.join(&file);
    let text = shared.read(&path)?;
    Ok((display_path(&shared.root, &path), text))
}

/// Load one part directory's entry: evaluate its `part.star`, read and prove its symbol and footprint, and add the
/// entry (its facts on its `Component()` line) to the library. The part's name; Err when `part.star` does not read
/// or evaluate, which the caller reports.
pub(crate) fn entry(shared: &std::rc::Rc<Shared>, dir: &Path) -> Result<String, String> {
    let key = display_path(&shared.root, dir);
    let file = dir.join("part.star");
    let shown = display_path(&shared.root, &file);
    let spec = shared.read(&file).and_then(|text| eval_part(shared, &shown, text).map_err(|e| e.to_string()))?;
    let defined_at = spec.at.clone().unwrap_or_else(|| Span::new(shown.clone(), 0, 0));
    let mut facts = Vec::new();
    // Every fact about the part file is on its Component() line; each call writes its own severity.
    let mut add = |f: Fact| facts.push(f.at(Some(defined_at.clone())).subject(Subject::Library { part: key.clone() }));
    // Both files from the standard library is a generic passive on KiCad's vendored land (Component() refuses one
    // from each); its 3D model is KiCad's library model, outside the part and its proof.
    let vendored = spec.footprint.as_deref().is_some_and(|f| f.starts_with("@pcbc//"));

    let mut pins: Vec<Pin> = Vec::new();
    let mut symbol = None;
    let symbol_file = part_file(shared, dir, spec.symbol.as_deref(), ".kicad_sym");
    match &symbol_file {
        Ok((f, text)) => {
            match pcbc_kicad::read_symbol_def(text) {
                Ok(d) => symbol = Some(d),
                Err(e) => add(Fact::error("part.symbol", format!("{}: symbol {f}: {e}", spec.name))),
            }
            match pcbc_kicad::read_symbol_pins(text) {
                Ok(s) => {
                    if !s.split_names.is_empty() {
                        let names = s.split_names.join(", ");
                        add(Fact::error(
                            "part.pin_name_units",
                            format!("{}: pin names drawn on several units with different pads: {names}", spec.name),
                        ));
                    }
                    pins = s.pins;
                }
                Err(e) => add(Fact::error("part.symbol", format!("{}: symbol {f}: {e}", spec.name))),
            }
        }
        Err(e) => add(Fact::error("part.symbol", format!("{}: {e} (the symbol is the pin map)", spec.name))),
    }
    let mut pads: Vec<Pad> = Vec::new();
    let mut footprint_lcsc = None;
    let mut models = Vec::new();
    let mut geom = None;
    let footprint_file = part_file(shared, dir, spec.footprint.as_deref(), ".kicad_mod");
    match &footprint_file {
        Ok((f, text)) => match pcbc_kicad::read_footprint(text) {
            Ok(fp) => {
                geom = Some(pcbc_model::FootprintGeom {
                    name: fp.name.clone(),
                    text: text.clone(),
                    courtyard: fp.courtyard,
                    body: fp.body,
                    exclude_from_bom: fp.exclude_from_bom,
                });
                pads = fp.pads;
                footprint_lcsc = fp.lcsc_part;
                if !vendored {
                    models = models_3d(shared, dir, &fp.models);
                }
            }
            Err(e) => add(Fact::error("part.footprint", format!("{}: footprint {f}: {e}", spec.name))),
        },
        Err(e) => add(Fact::error("part.footprint", format!("{}: {e}", spec.name))),
    }
    let lcsc = spec.lcsc.as_deref().map(str::trim).filter(|l| !l.is_empty());
    let jlc = match lcsc {
        Some(l) if footprint_lcsc.as_deref() != Some(l.to_uppercase().as_str()) => {
            jlc_land(shared, dir, footprint_file.as_ref().ok().map(|(f, _)| f.rsplit('/').next().unwrap_or(f)), l)
        }
        _ => None,
    };
    let have_pins = !pins.is_empty();
    for name in &spec.optional_pins {
        match pins.iter_mut().find(|p| &p.name == name) {
            Some(p) => p.optional = true,
            None if have_pins => add(Fact::error(
                "part.optional_pin",
                format!("{}: optional_pins names {name}, which is not a pin of its symbol", spec.name),
            )),
            None => {}
        }
    }
    // Each role names a pin of the symbol (the word itself is checked when Component() binds).
    for (name, word) in &spec.pin_roles {
        match (pins.iter_mut().find(|p| &p.name == name), pcbc_model::PinRole::parse(word)) {
            (Some(p), Some(r)) => p.role = Some(r),
            (None, _) if have_pins => add(Fact::error(
                "part.pin_role",
                format!("{}: pin_roles names {name}, which is not a pin of its symbol", spec.name),
            )),
            _ => {}
        }
    }
    for f in land_faults(&spec.name, &pads, &pins) {
        add(f);
    }
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for p in &pins {
        for n in &p.pads {
            if let Some(other) = owner.insert(n, &p.name) {
                if other != p.name {
                    add(Fact::error(
                        "part.pad_two_pins",
                        format!("{}: pad {n} carries pins {other} and {}", spec.name, p.name),
                    ));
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
            add(Fact::error(
                "part.pin_without_pad",
                format!("{}: symbol pins with no pad on the footprint: {}", spec.name, missing.join(", ")),
            ));
        }
    }
    let rel = |r: &Result<(String, String), String>| r.as_ref().ok().map(|(f, _)| f.clone());
    let def = PartDef {
        key: key.clone(),
        kind: if vendored { PartKind::Passive } else { PartKind::Fetched },
        name: spec.name.clone(),
        prefix: spec.prefix.clone(),
        device: spec.device.unwrap_or(pcbc_model::Device::Other),
        mpn: spec.mpn.clone(),
        manufacturer: spec.manufacturer.clone(),
        lcsc: spec.lcsc.clone(),
        package: None,
        value: spec.value.clone(),
        symbol_file: rel(&symbol_file),
        symbol,
        footprint_file: rel(&footprint_file),
        pins,
        pads,
        footprint: geom,
        body_mm: spec.body_mm,
        symmetric: spec.symmetric.clone(),
        spice_model: spec.spice_model.clone(),
        models_3d: models,
        footprint_lcsc,
        jlc_land: jlc,
        ratings: spec.ratings.clone(),
        roles_cite: spec.roles_cite.clone(),
        defined_at,
    };
    let mut design = shared.design.borrow_mut();
    design.load_facts.extend(facts);
    shared.add_part(&mut design, def);
    Ok(spec.name)
}

/// What a land itself gets wrong: a pad with no size, and pads of different pins that overlap (one copper island, so
/// the two nets the netlist puts on them short on the land). Two pads of one pin may overlap: the pin is one net (KiCad's
/// USB-C lands draw a GND contact pair, A1 and B12, as two overlapping pads).
fn land_faults(name: &str, pads: &[Pad], pins: &[Pin]) -> Vec<Fact> {
    let pin_of = |n: &str| pins.iter().position(|p| p.pads.iter().any(|x| x == n));
    let mut out = Vec::new();
    let copper: Vec<&Pad> = pads.iter().filter(|p| p.kind != "np_thru_hole").collect();
    let empty: Vec<&str> =
        copper.iter().filter(|p| p.size.0 <= 0.0 || p.size.1 <= 0.0).map(|p| p.number.as_str()).collect();
    if !empty.is_empty() {
        out.push(Fact::error("part.pad_no_size", format!("{name}: pads with no size: {}", empty.join(", "))));
    }
    let mut touching = Vec::new();
    for (i, a) in copper.iter().enumerate() {
        for b in &copper[i + 1..] {
            if a.number.is_empty() || b.number.is_empty() || a.number == b.number {
                continue;
            }
            if pin_of(&a.number).is_some() && pin_of(&a.number) == pin_of(&b.number) {
                continue;
            }
            // Measured on the copper itself; a superset's overlap (a pad pcbc draws as its hull) proves nothing.
            if a.gap(b) == (0.0, true) {
                touching.push(format!("{}/{}", a.number, b.number));
            }
        }
    }
    if !touching.is_empty() {
        out.push(Fact::error(
            "part.pads_touch",
            format!("{name}: pads of different pins overlap on the land: {}", touching.join(", ")),
        ));
    }
    out
}

/// A reference is a name: non-empty, with no dot (the `REF.PIN` separator) and no white space.
fn reference_fault(reference: &str) -> Option<String> {
    if reference.is_empty() {
        return Some("a reference is empty".into());
    }
    if reference.contains('.') {
        return Some(format!("reference {reference:?} holds a dot, which \"REF.PIN\" splits at"));
    }
    if reference.chars().any(char::is_whitespace) {
        return Some(format!("reference {reference:?} holds white space"));
    }
    None
}

fn passive(ctx: &Ctx, b: &Bound, at: Span, trace: Vec<Span>) -> Built {
    let prefix = if b.stmt.name == "Resistor" { "R" } else { "C" };
    let package = text(b, "package");
    let mpn = text(b, "mpn");
    let lcsc = b.str("lcsc").map(|s| s.trim().to_string());
    let manufacturer = b.str("manufacturer").map(|s| s.trim().to_string()).unwrap_or_default();
    let reference = text(b, "ref");
    if let Some(why) = reference_fault(&reference) {
        return Err(err("instance.reference", format!("{}(): {why}", b.stmt.name)));
    }
    let value = text(b, "value");
    let what =
        if prefix == "R" { "a resistance (10k, 4k7, 100R, 2.2 ohm)" } else { "a capacitance (100nF, 4u7, 10 µF)" };
    let quantity = pcbc_model::num::passive_value(prefix, &value)
        .ok_or_else(|| err("part.value", format!("{}(\"{reference}\"): value {value:?} is not {what}", b.stmt.name)))?;
    // One library entry per distinct declaration: two lines that give one MPN different sourcing are two entries,
    // and `pcbc check` says they disagree; nothing is taken from whichever line came first.
    let rated = ratings(b);
    let rating_key: Vec<String> = rated.numbers().iter().map(|(k, n)| format!("{k}={}", n.value)).collect();
    let key = format!(
        "passive:{prefix}:{package}:{mpn}:{}:{manufacturer}{}",
        lcsc.as_deref().unwrap_or(""),
        if rating_key.is_empty() { String::new() } else { format!(":{}", rating_key.join(",")) }
    );
    let land = stdlib::land(prefix, &package)
        .ok_or_else(|| err("part.footprint", format!("{}(): no vendored land for package {package}", b.stmt.name)))?;
    let sym_file = if prefix == "R" { "Device_R.kicad_sym" } else { "Device_C.kicad_sym" };
    let sym_path = format!("@pcbc//symbols/{sym_file}");
    let sym_text = stdlib::symbol(sym_file).unwrap_or_default();
    ctx.shared.reads.borrow_mut().insert(sym_path.clone(), crate::ctx::sha256(sym_text.as_bytes()));
    let symbol = pcbc_kicad::read_symbol_def(sym_text).map_err(|e| err("part.symbol", format!("{sym_path}: {e}")))?;
    let land_path = format!("@pcbc//footprints/{land}");
    let land_text = stdlib::footprint(&land).unwrap_or_default();
    ctx.shared.reads.borrow_mut().insert(land_path.clone(), crate::ctx::sha256(land_text.as_bytes()));
    let mut design = ctx.shared.design.borrow_mut();
    if !ctx.shared.has_part(&key) {
        let fp =
            pcbc_kicad::read_footprint(land_text).map_err(|e| err("part.footprint", format!("{land_path}: {e}")))?;
        let geom = pcbc_model::FootprintGeom {
            name: fp.name.clone(),
            text: land_text.to_string(),
            courtyard: fp.courtyard,
            body: fp.body,
            exclude_from_bom: fp.exclude_from_bom,
        };
        let pads = fp.pads;
        let pin = |n: &str| Pin {
            name: n.into(),
            pads: vec![n.into()],
            etype: "passive".into(),
            unit: 0,
            optional: false,
            role: None,
            power_undirected: false,
        };
        let def = PartDef {
            key: key.clone(),
            kind: PartKind::Passive,
            name: mpn.clone(),
            prefix: prefix.into(),
            device: if prefix == "R" { pcbc_model::Device::Resistor } else { pcbc_model::Device::Capacitor },
            mpn,
            manufacturer,
            lcsc,
            package: Some(package.clone()),
            value: None,
            symbol_file: Some(sym_path),
            symbol: Some(symbol),
            footprint_file: Some(land_path),
            pins: vec![pin("1"), pin("2")],
            pads,
            footprint: Some(geom),
            body_mm: None,
            symmetric: None,
            spice_model: None,
            models_3d: Vec::new(),
            footprint_lcsc: None,
            jlc_land: None,
            ratings: rated,
            roles_cite: None,
            defined_at: at.clone(),
        };
        ctx.shared.add_part(&mut design, def);
    }
    let pins = BTreeMap::from([("1".to_string(), text(b, "p1")), ("2".to_string(), text(b, "p2"))]);
    let unit = if prefix == "R" { Unit::Ohm } else { Unit::F };
    design.instances.push(Instance {
        reference,
        part: key,
        value: Some(value),
        quantity: Some(Num::new(quantity, unit, Source::Written { cite: None })),
        pins,
        no_connect: Vec::new(),
        refused: Vec::new(),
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
    let error = |code: &str, msg: String| Fact::error(code, msg).at(Some(at.clone())).trace(trace.clone());
    let reference = match positional.as_slice() {
        [Lit::Str(r)] => r.trim().to_string(),
        _ => {
            let f = error(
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
    if let Some(why) = reference_fault(&reference) {
        design.load_facts.push(error("instance.reference", format!("part {key:?}: {why}")));
        return;
    }
    let mut pins = BTreeMap::new();
    let mut no_connect = Vec::new();
    let names: Vec<String> = ctx
        .shared
        .part_index
        .borrow()
        .get(key)
        .map(|&i| design.library[i].pins.iter().map(|x| x.name.clone()).collect())
        .unwrap_or_default();
    let numbered = |pin: &str| -> Option<String> {
        // `p1=` binds the pin named "1": a keyword cannot be a bare number, so this is the one spelling for it.
        let n = pin.strip_prefix('p').filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))?;
        (!names.iter().any(|x| x == pin) && names.iter().any(|x| x == n)).then(|| n.to_string())
    };
    let mut facts = Vec::new();
    let mut refused = Vec::new();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for (written, value) in named {
        if !written.is_empty() && written.chars().all(|c| c.is_ascii_digit()) && names.iter().any(|x| x == &written) {
            refused.push(written.clone());
            facts.push(
                error("instance.pin_spelling", format!("{reference}.{written} is bound as \"{written}\"; a pin named by a bare number is bound as p{written}="))
                    .items([written.clone()]),
            );
            continue;
        }
        let pin = numbered(&written).unwrap_or_else(|| written.clone());
        if let Some(first) = seen.insert(pin.clone(), written.clone()) {
            facts.push(
                error(
                    "instance.pin_twice",
                    format!("{reference}.{pin} is bound twice ({first}= and {written}=); a pin binds one net"),
                )
                .items([pin.clone()]),
            );
            continue;
        }
        match value {
            Lit::Str(net) => {
                pins.insert(pin, net);
            }
            Lit::NoConnect => no_connect.push(pin),
            other => {
                refused.push(pin.clone());
                let why = if other == Lit::None {
                    "None (a statement that failed hands back None; its own fact says why)".to_string()
                } else {
                    other.type_name()
                };
                facts.push(
                    error(
                        "instance.pin_value",
                        format!("{reference}.{pin} is bound to {why}; a pin binds a net or NC"),
                    )
                    .items([pin.clone()]),
                );
            }
        }
    }
    design.load_facts.extend(facts);
    design.instances.push(Instance {
        reference,
        part: key.to_string(),
        value: None,
        quantity: None,
        pins,
        no_connect,
        refused,
        at,
        trace,
    });
}
