//! The record a model reads, `pcbc.verify/1` (docs/rust-architecture.md §25.11), its text output, and where it is
//! written.
//!
//! - `open` is the to-do list: every error fact and every failing verdict, an error fact with a requirement merged into
//!   that requirement's failing verdicts. Each item names its `places` on the board and its `spec` line, and says what
//!   is wrong and where, never what to do. Groups in order: the spec and the project (parity, the reader); the board's
//!   own findings (the judge's rules, hygiene); the requirements; KiCad's answers; drift; the baseline. Within a group,
//!   by file, then line, then the order the facts sort in.
//! - `unchecked` is every verdict not checked, with the fact that blocks it and what was measured all the same.
//! - Two runs give one record byte for byte but for `timing_ms`.

use crate::places::Places;
use pcbc_model::{Design, Fact, Keep, Measure, Place, Severity, Span, Stamp, Status, Subject, Verdict};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The record's shape.
pub const SCHEMA: &str = "pcbc.verify/1";

/// What the record is made of.
pub struct Parts<'a> {
    pub ok: bool,
    pub mode: &'a str,
    pub spec: &'a str,
    pub project: &'a str,
    pub design: &'a Design,
    pub facts: &'a [Fact],
    pub verdicts: &'a [Verdict],
    /// The read board's items, when the board was read.
    pub places: Option<&'a Places>,
    pub arbiter: Value,
    pub fast_full: Value,
    pub baseline: Value,
    pub stamp: &'a Stamp,
    pub timing: &'a BTreeMap<String, f64>,
}

/// The groups of `open`, in order.
const SPEC: u8 = 0;
const BOARD: u8 = 1;
const REQUIREMENT: u8 = 2;
const KICAD: u8 = 3;
const DRIFT: u8 = 4;
const BASELINE: u8 = 5;

/// The group a fact without a requirement stands in.
fn group(code: &str) -> u8 {
    let family = code.split('.').next().unwrap_or("");
    match (family, code) {
        ("baseline", _) => BASELINE,
        (_, "verify.drc" | "verify.sch_pcb" | "verify.unconnected" | "verify.erc" | "verify.rules_dropped" | "arbiter.no_kicad" | "arbiter.tool_older") => KICAD,
        ("ext", _) => KICAD,
        ("arbiter", _) => DRIFT,
        ("judge" | "hygiene" | "copper" | "link", _) => BOARD,
        _ => SPEC,
    }
}

/// The requirement a fact or verdict names.
fn requirement<'a>(design: &'a Design, id: &str) -> Option<&'a pcbc_model::Requirement> {
    design.spec.iter().find(|r| r.ids().any(|i| i == id))
}

fn span_json(s: &Span) -> Value {
    json!({ "file": s.file, "line": s.line, "col": s.col })
}

/// A measure that breaks its own limit on the side it keeps.
fn breaks(m: &Measure) -> bool {
    match (m.keep, &m.measured, &m.limit) {
        (Some(Keep::AtMost), Some(v), Some(l)) => v.value > l.value,
        (Some(Keep::AtLeast), Some(v), Some(l)) => v.value < l.value,
        _ => false,
    }
}

/// The measure that fails a verdict: the first that breaks its limit on the side it keeps. A verdict failed by a rule
/// and not by a number (a tee, an order) has none, and its item states the reason.
fn deciding(v: &Verdict) -> Option<&Measure> {
    v.evidence.iter().find(|m| breaks(m))
}

fn numbers_of(m: Option<&Measure>) -> Value {
    match m {
        None => json!({}),
        Some(m) => json!({
            "measure": m.name,
            "measured": m.measured.as_ref().map(|q| json!({ "value": q.value, "lo": m.lo, "hi": m.hi, "unit": q.unit })),
            "limit": m.limit,
            "keep": m.keep,
        }),
    }
}

/// The board's pads a requirement's subject names, as places: a Path's or Loop's stations, a net's pads, a Pair's
/// members' pads, a part's footprint.
fn subject_places(design: &Design, places: &Places, s: &Subject) -> Vec<Place> {
    let stations = |pads: &[pcbc_model::PadRef]| -> Vec<String> { pads.iter().flat_map(|p| design.station_pads(p)).collect() };
    let names: Vec<String> = match s {
        Subject::Path { stations: st, .. } => stations(st),
        Subject::Loop { pads } => stations(pads),
        Subject::Pad { pad } => design.station_pads(pad),
        Subject::Net { net } | Subject::Rail { net } => places.pads_on(net),
        Subject::Pair { p, n } => places.pads_on(p).into_iter().chain(places.pads_on(n)).collect(),
        Subject::Part { reference } => vec![reference.clone()],
        _ => Vec::new(),
    };
    places.of_all(&names)
}

fn merge(into: &mut Vec<Place>, more: &[Place]) {
    for p in more {
        if !into.contains(p) {
            into.push(p.clone());
        }
    }
}

/// One item of `open`, before its rank.
struct Open {
    group: u8,
    key: (String, u32, u32, usize),
    item: Value,
}

/// Where an item sorts within its group: a place's file and line, else a span's; none last.
fn position(places: &[Place], span: Option<&Span>, i: usize) -> (String, u32, u32, usize) {
    match (places.first(), span) {
        (_, Some(s)) if places.is_empty() => (s.file.clone(), s.line, s.col, i),
        (Some(p), _) => (p.file.clone(), p.line.unwrap_or(0) as u32, 0, i),
        _ => ("\u{10ffff}".into(), 0, 0, i),
    }
}

/// The to-do list.
fn open(p: &Parts<'_>) -> Vec<Value> {
    let mut out: Vec<Open> = Vec::new();
    let failing: BTreeSet<&str> = p.verdicts.iter().filter(|v| v.status == Status::Fail).map(|v| v.req.as_str()).collect();
    for (i, v) in p.verdicts.iter().enumerate().filter(|(_, v)| v.status == Status::Fail) {
        let merged: Vec<usize> = p
            .facts
            .iter()
            .enumerate()
            .filter(|(_, f)| f.is_error() && group(&f.code) != BASELINE && f.req.as_deref() == Some(v.req.as_str()))
            .map(|(k, _)| k)
            .collect();
        let m = deciding(v);
        let mut places: Vec<Place> = Vec::new();
        if let Some(pl) = p.places {
            if let Some(m) = m {
                merge(&mut places, &pl.of_all(&m.items));
            }
            for k in &merged {
                merge(&mut places, &p.facts[*k].places);
            }
            if places.is_empty() {
                if let Some(r) = requirement(p.design, &v.req) {
                    places = subject_places(p.design, pl, &r.subject);
                }
            }
        }
        let spec = requirement(p.design, &v.req).map(|r| r.at.clone());
        out.push(Open {
            group: REQUIREMENT,
            key: position(&[], spec.as_ref(), i),
            item: json!({
                "kind": "verdict", "code": Value::Null, "req": v.req, "property": v.property, "fact": v.reason,
                "numbers": numbers_of(m), "places": places, "spec": spec.as_ref().map(span_json), "facts": merged,
            }),
        });
    }
    let base = p.verdicts.len();
    for (i, f) in p.facts.iter().enumerate().filter(|(_, f)| f.is_error()) {
        let req = f.req.as_deref().and_then(|r| requirement(p.design, r));
        let own = group(&f.code);
        if own != BASELINE && f.req.as_deref().is_some_and(|r| failing.contains(r)) {
            continue;
        }
        let spec = match (req, &f.at) {
            (Some(r), _) => Some(r.at.clone()),
            (None, Some(a)) if f.places.is_empty() => Some(a.clone()),
            _ => None,
        };
        let group = if req.is_some() && own != BASELINE { REQUIREMENT } else { own };
        let key = if group == REQUIREMENT { position(&[], spec.as_ref(), base + i) } else { position(&f.places, spec.as_ref(), base + i) };
        out.push(Open {
            group,
            key,
            item: json!({
                "kind": "fact", "code": f.code, "req": f.req, "property": Value::Null, "fact": f.message,
                "numbers": f.numbers, "places": f.places, "spec": spec.as_ref().map(span_json), "facts": [i],
            }),
        });
    }
    out.sort_by(|a, b| (a.group, &a.key).cmp(&(b.group, &b.key)));
    out.into_iter()
        .enumerate()
        .map(|(r, o)| {
            let mut v = json!({ "rank": r + 1 });
            v.as_object_mut().into_iter().for_each(|m| m.extend(o.item.as_object().cloned().unwrap_or_default()));
            v
        })
        .collect()
}

/// The code of the fact that stopped a verdict at the spec (`not judged: [code] …`, as check writes it).
fn stopped_by(v: &Verdict) -> Option<String> {
    v.reason.strip_prefix("not judged: [")?.split(']').next().map(str::to_string)
}

/// Every verdict not checked: why, the fact that blocks it, and what was measured all the same.
fn unchecked(p: &Parts<'_>) -> Vec<Value> {
    p.verdicts
        .iter()
        .filter(|v| v.status == Status::NotChecked)
        .map(|v| {
            let mine = |s: Severity| p.facts.iter().find(|f| f.severity == s && f.req.as_deref() == Some(v.req.as_str())).map(|f| f.code.clone());
            let blocker = stopped_by(v).or_else(|| mine(Severity::Error)).or_else(|| mine(Severity::Warning));
            let evidence: Vec<&Measure> = v.evidence.iter().filter(|m| m.measured.is_some()).collect();
            json!({ "req": v.req, "property": v.property, "stage": v.stage, "reason": v.reason, "blocker": blocker, "evidence": evidence })
        })
        .collect()
}

/// The record.
pub fn document(p: &Parts<'_>) -> Value {
    let count = |s: Severity| p.facts.iter().filter(|f| f.severity == s).count();
    let by = |s: Status| p.verdicts.iter().filter(|v| v.status == s).count();
    json!({
        "schema": SCHEMA,
        "ok": p.ok,
        "mode": p.mode,
        "spec": p.spec,
        "project": p.project,
        "summary": {
            "requirements": p.verdicts.iter().map(|v| v.req.as_str()).collect::<BTreeSet<_>>().len(),
            "pass": by(Status::Pass),
            "fail": by(Status::Fail),
            "not_checked": by(Status::NotChecked),
            "errors": count(Severity::Error),
            "warnings": count(Severity::Warning),
            "notes": count(Severity::Note),
            "regressions": p.facts.iter().filter(|f| f.code == "baseline.regression").count(),
            "improvements": p.facts.iter().filter(|f| f.code == "baseline.improved").count(),
        },
        "open": open(p),
        "unchecked": unchecked(p),
        "verdicts": p.verdicts,
        "facts": p.facts,
        "arbiter": p.arbiter,
        "fast_full": p.fast_full,
        "baseline": p.baseline,
        "stamp": p.stamp,
        "timing_ms": p.timing,
    })
}

/// A place as the text output names it: `L1.1 (12.30, 8.10)`.
fn place_words(p: &Value) -> String {
    let item = p["item"].as_str().unwrap_or("");
    let short = match item.strip_prefix("Footprint ") {
        Some(rest) => match rest.split_once(" pad ") {
            Some((r, n)) => format!("{r}.{n}"),
            None => rest.to_string(),
        },
        None => item.to_string(),
    };
    match p["at_mm"].as_array() {
        Some(a) if a.len() == 2 => format!("{short} ({:.2}, {:.2})", a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)),
        _ => short,
    }
}

fn number(v: &Value) -> String {
    let x = v.as_f64().unwrap_or(0.0);
    let t = format!("{x:.6}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The text output: one line per open item, then the summary.
pub fn text(doc: &Value) -> String {
    let mut out = String::new();
    for item in doc["open"].as_array().into_iter().flatten() {
        let mut line = String::from("error ");
        let n = &item["numbers"];
        if item["kind"] == "verdict" {
            line.push_str(&format!("{} {}", item["req"].as_str().unwrap_or(""), item["property"].as_str().unwrap_or("")));
            match (n.get("measured").filter(|m| !m.is_null()), n.get("limit").filter(|l| !l.is_null())) {
                (Some(m), Some(l)) => {
                    let op = match n["keep"].as_str() {
                        Some("at_most") => ">",
                        Some("at_least") => "<",
                        _ => "vs",
                    };
                    line.push_str(&format!(" {} {} {op} {} {}", number(&m["value"]), m["unit"].as_str().unwrap_or(""), number(&l["value"]), l["unit"].as_str().unwrap_or("")));
                }
                _ => line.push_str(&format!(": {}", item["fact"].as_str().unwrap_or(""))),
            }
        } else {
            line.push_str(&format!("{}: {}", item["code"].as_str().unwrap_or(""), item["fact"].as_str().unwrap_or("")));
        }
        let places: Vec<&Value> = item["places"].as_array().into_iter().flatten().collect();
        if let Some(first) = places.first() {
            line.push_str(&format!(" at {} {}", first["file"].as_str().unwrap_or(""), places.iter().map(|p| place_words(p)).collect::<Vec<_>>().join(", ")));
        }
        if let Some(s) = item["spec"].as_object() {
            line.push_str(&format!(" [{}:{}]", s["file"].as_str().unwrap_or(""), s["line"]));
        }
        out.push_str(&line);
        out.push('\n');
    }
    let s = &doc["summary"];
    out.push_str(&format!(
        "{} ({}): {} requirement(s), {} pass, {} fail, {} not checked; {} error(s), {} warning(s), {} note(s){}; stamp {}\n",
        if doc["ok"] == true { "ok" } else { "failed" },
        doc["mode"].as_str().unwrap_or(""),
        s["requirements"],
        s["pass"],
        s["fail"],
        s["not_checked"],
        s["errors"],
        s["warnings"],
        s["notes"],
        if doc["baseline"].is_null() { String::new() } else { format!(", {} regression(s), {} improvement(s)", s["regressions"], s["improvements"]) },
        doc["stamp"]["sha"].as_str().map_or("", |x| &x[..x.len().min(12)])
    ));
    out
}

/// The record's file text: the document, `timing_ms` and all, as pretty JSON with a final newline.
pub fn json_text(doc: &Value) -> String {
    serde_json::to_string_pretty(doc).unwrap_or_default() + "\n"
}

/// Write the record and the review lens into the project, replaced whole under the lock:
/// `<project>/.pcbc/verify/<mode>.json` and `<project>/.pcbc/verify/board.lines`.
pub fn write(project_dir: &Path, mode: &str, doc: &Value, lens: Option<&str>) -> Result<Vec<PathBuf>, Box<Fact>> {
    let name = format!(".pcbc/verify/{mode}.json");
    let text = json_text(doc);
    let mut files: Vec<(&str, &[u8])> = vec![(name.as_str(), text.as_bytes())];
    if let Some(l) = lens {
        files.push((".pcbc/verify/board.lines", l.as_bytes()));
    }
    pcbc_ext::record::replace_whole(project_dir, "verify", &files)
}
