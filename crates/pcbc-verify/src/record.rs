//! The record a model reads, `pcbc.verify/3` (docs/rust-architecture.md §25.11, §32.8), its text output, and where it
//! is written.
//!
//! - `physics` names the physics file and `closure` the sha-256 of every file its load and its part library read;
//!   `board` the board judged (the file read and its sha-256: the project's board, or the file `--board` named);
//!   `circuit` the circuit it was judged on (the sheets, the counts, the record's state against it, the KiCad that
//!   exported it, whether the project's cache gave it).
//! - `open` is the to-do list: every error fact and every failing verdict, an error fact with a requirement merged into
//!   that requirement's failing verdicts. Each item names its `places` (on the board, or on the sheet) and its
//!   `physics` line, and says what is wrong and where, never what to do. An item's `numbers.limit` carries its
//!   `source`: the requirement's citation, or the part entry's `ratings_source`. Groups in order: the physics and the
//!   project (parity, the reader); the board's own findings (the judge's rules, hygiene); the requirements; KiCad's
//!   answers; drift; the baseline. Within a group, by file, then line, then the order the facts sort in.
//! - `unchecked` is every verdict not checked, with the fact that blocks it and what was measured all the same.
//! - Two runs give one record byte for byte but for `timing_ms`.

use crate::places::Places;
use pcbc_model::{Design, Fact, Measure, Place, Severity, Span, Stamp, Status, Subject, Verdict};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The record's shape.
pub const SCHEMA: &str = "pcbc.verify/3";

/// What the record is made of.
pub struct Parts<'a> {
    pub ok: bool,
    /// The physics file's name.
    pub physics: &'a str,
    /// The physics closure's sha-256 (`pcbc_check::closure`), null when the physics file was not loaded: what a
    /// verdict was judged against, so a reader tells a verdict of other physics as stale (§34.3.3).
    pub closure: Value,
    pub project: &'a str,
    /// The board judged (`crate::verify::BoardRecord`), null when none was read.
    pub board: Value,
    /// The circuit (`crate::verify::CircuitRecord`), null when none was read.
    pub circuit: Value,
    pub design: &'a Design,
    /// Each requirement's id, subject and its nets' pins, for a later baseline (`crate::baseline::requirements`).
    pub requirements: Value,
    pub facts: &'a [Fact],
    pub verdicts: &'a [Verdict],
    /// The read board's items, when the board was read.
    pub places: Option<&'a Places>,
    pub arbiter: Value,
    /// The names of the owner's rules outside pcbc's block of the project's `.kicad_dru` (§34.5): his, never compared.
    pub rules_outside: &'a [String],
    /// Each verdict KiCad moved, with its cause (`crate::verify::KicadMoved`).
    pub kicad_moved: Value,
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

/// The measure that fails a verdict: the first that breaks its limit on the side it keeps. A verdict failed by a rule
/// and not by a number (a tee, an order) has none, and its item states the reason.
fn deciding(v: &Verdict) -> Option<&Measure> {
    v.evidence.iter().find(|m| m.breaks())
}

/// A limit as an item carries it: its number and unit, and where the number comes from.
fn limit(q: &pcbc_model::num::Quantity, source: Option<&str>) -> Value {
    json!({ "value": q.value, "unit": q.unit, "source": source })
}

/// A verdict's numbers: the deciding measure, its value and interval, and its limit with the requirement's citation.
fn numbers_of(m: Option<&Measure>, source: Option<&str>) -> Value {
    match m {
        None => json!({}),
        Some(m) => json!({
            "measure": m.name,
            "measured": m.measured.as_ref().map(|q| json!({ "value": q.value, "lo": m.lo, "hi": m.hi, "unit": q.unit })),
            "limit": m.limit.as_ref().map(|q| limit(q, source)),
            "keep": m.keep,
        }),
    }
}

/// A fact's numbers, and the limit it was held to with its source: a rating's number with the part entry's
/// `ratings_source`; a `required` number with the source the stage that held the fact to it set (the fab profile's
/// cite, an owner's decision, a derivation's standard), else, on a fact about a requirement, the requirement's
/// citation.
fn fact_numbers(design: &Design, f: &Fact) -> Value {
    let mut out = json!(f.numbers);
    let held = if let (Some(q), Some(source)) = (f.numbers.get("required"), &f.limit_source) {
        Some((q, Some(source.as_str())))
    } else if f.code.starts_with("part.rating") {
        let entry = match &f.subject {
            Some(Subject::Part { reference }) => design.instances.iter().find(|i| &i.reference == reference).and_then(|i| design.part(&i.part)),
            _ => None,
        };
        f.numbers.iter().find(|(k, _)| k.as_str() != "circuit").map(|(_, q)| (q, entry.and_then(|e| e.ratings.cite.as_deref())))
    } else {
        let req = f.req.as_deref().and_then(|r| requirement(design, r));
        f.numbers.get("required").filter(|_| req.is_some()).map(|q| (q, req.and_then(|r| r.cite.as_deref())))
    };
    if let (Some((q, source)), Some(m)) = (held, out.as_object_mut()) {
        m.insert("limit".into(), limit(q, source));
    }
    out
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
        let req = requirement(p.design, &v.req);
        let at = req.map(|r| r.at.clone());
        out.push(Open {
            group: REQUIREMENT,
            key: position(&[], at.as_ref(), i),
            item: json!({
                "kind": "verdict", "code": Value::Null, "req": v.req, "property": v.property, "fact": v.reason,
                "numbers": numbers_of(m, req.and_then(|r| r.cite.as_deref())), "places": places, "physics": at.as_ref().map(span_json), "facts": merged,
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
        let at = match (req, &f.at) {
            (Some(r), _) => Some(r.at.clone()),
            (None, Some(a)) if f.places.is_empty() => Some(a.clone()),
            _ => None,
        };
        let group = if req.is_some() && own != BASELINE { REQUIREMENT } else { own };
        let key = if group == REQUIREMENT { position(&[], at.as_ref(), base + i) } else { position(&f.places, at.as_ref(), base + i) };
        out.push(Open {
            group,
            key,
            item: json!({
                "kind": "fact", "code": f.code, "req": f.req, "property": Value::Null, "fact": f.message,
                "numbers": fact_numbers(p.design, f), "places": f.places, "physics": at.as_ref().map(span_json), "facts": [i],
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
        "physics": p.physics,
        "closure": p.closure,
        "project": p.project,
        "board": p.board,
        "circuit": p.circuit,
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
        "requirements": p.requirements,
        "verdicts": p.verdicts,
        "facts": p.facts,
        "arbiter": p.arbiter,
        "rules_outside": p.rules_outside,
        "kicad_moved": p.kicad_moved,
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
                    let unit = l["unit"].as_str().unwrap_or("");
                    let against = match (n["keep"].as_str(), n["keep"].get("within")) {
                        (Some("at_most"), _) => format!("> {} {unit}", number(&l["value"])),
                        (Some("at_least"), _) => format!("< {} {unit}", number(&l["value"])),
                        (_, Some(b)) => format!("outside {}-{} {unit}", number(&b["lo"]), number(&b["hi"])),
                        _ => format!("vs {} {unit}", number(&l["value"])),
                    };
                    line.push_str(&format!(" {} {} {against}", number(&m["value"]), m["unit"].as_str().unwrap_or("")));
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
        if let Some(s) = item["physics"].as_object() {
            line.push_str(&format!(" [{}:{}]", s["file"].as_str().unwrap_or(""), s["line"]));
        }
        out.push_str(&line);
        out.push('\n');
    }
    let s = &doc["summary"];
    out.push_str(&format!(
        "{}: {} requirement(s), {} pass, {} fail, {} not checked; {} error(s), {} warning(s), {} note(s){}; stamp {}\n",
        if doc["ok"] == true { "ok" } else { "failed" },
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

/// Where a record goes unless `--record-dir` says otherwise, relative to the project's directory: the model's runs.
pub const RECORD_DIR: &str = ".pcbc/verify";

/// Where the KiCad plugin's runs put their records (§34.6: Verify physics on the live board), so they never replace the
/// model's, which it may be using as a `--baseline <file>`.
pub const LIVE_RECORD_DIR: &str = ".pcbc/verify/live";

/// The record's file in its record directory.
pub const RECORD_FILE: &str = "record.json";

/// A record directory as `--record-dir` gives it: a relative path inside the project's directory, its components
/// plain names (§34.6: the plugin's `.pcbc/verify/live`), and none of a stage's own working directories
/// (`.pcbc/<stage>/staging`, `prev`, `ok`, `lock`: the stage's next run clears them, so a record there would be lost).
/// None for an absolute path, one that climbs out, or one in a working directory.
pub fn record_dir(given: &str) -> Option<String> {
    let parts: Vec<&str> = given.split('/').filter(|c| !c.is_empty() && *c != ".").collect();
    let plain = !given.starts_with('/') && !parts.is_empty() && parts.iter().all(|c| *c != "..");
    let working = parts.len() > 2 && parts[0] == ".pcbc" && pcbc_ext::record::WORKING.contains(&parts[2]);
    (plain && !working).then(|| parts.join("/"))
}

/// Write the record and the review lens into the project, replaced whole under the lock: `<dir>/record.json`
/// (`RECORD_FILE`) and `<dir>/board.lines`, `dir` a record directory inside the project's (`record_dir`; `RECORD_DIR`
/// by default).
pub fn write(project_dir: &Path, dir: &str, doc: &Value, lens: Option<&str>) -> Result<Vec<PathBuf>, Box<Fact>> {
    let name = format!("{dir}/{RECORD_FILE}");
    let lines = format!("{dir}/board.lines");
    let text = json_text(doc);
    let mut files: Vec<(&str, &[u8])> = vec![(name.as_str(), text.as_bytes())];
    if let Some(l) = lens {
        files.push((lines.as_str(), l.as_bytes()));
    }
    pcbc_ext::record::replace_whole(project_dir, "verify", &files)
}
