//! The commit gate (docs/rust-architecture.md §25.10 `--baseline <rev|file>`): this run against a baseline.
//!
//! - **A revision:** its tree (`Git::archive`) verified as this run is, by the same arbiter and this same binary, in
//!   process, so a difference is the design's, never the tool's.
//! - **A file:** a prior `record.json` of this record's shape (`pcbc.verify/3`); another pcbc build or KiCad version is
//!   `baseline.other_build`.
//! - Either way the gate fails closed: `baseline.unavailable` when the baseline cannot be compared
//!   (`crate::Verified::fails`): a run without the arbiter (`arbiter.no_kicad`), since what only KiCad judges would be
//!   compared on neither side; a revision with no physics file, a record of another shape, or a physics file that does
//!   not load, at the baseline or now.
//!
//! Verdicts are keyed by (requirement id, property), and requirement ids are subject keys, so editing the physics file
//! elsewhere moves nothing. An id maps through a net the sheet renamed (the baseline's net gone, and a net of exactly
//! its pins now named otherwise), so renaming a labelled net removes no requirement. A requirement the baseline judged
//! that is gone now is `baseline.regression` when its subject (a net, a pin or a part) is gone from the sheet with it,
//! else `baseline.requirement_removed` (a warning). `baseline.regression` (an error) is: pass to fail; anything checked to not checked; fail to
//! fail where a measure moved further past its limit on the side it keeps (`Measure::worse`; the record is
//! deterministic, so equal values are no change); and a new error fact, keyed by (code, subject, the uuids of the board
//! items it stands on with their layers, else its items sorted with coordinates stripped), counted, so a fact that only
//! moved is not new. `baseline.improved` (a note) is the other way: fail or not checked to pass, a failing measure nearer
//! its limit with none further, an error fact gone. Not checked to fail is `baseline.newly_judged_fails` (a warning),
//! as a new requirement that fails is: the baseline never judged it.

use crate::verify::{Baseline, Judged, Options};
use pcbc_kicad::circuit::Circuit;
use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Measure, PadRef, Requirement, Status, Subject, Verdict};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The sheet as the baseline reads it: each net's pins (`REF.NUMBER`), and each part's pin numbers and names.
#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub nets: BTreeMap<String, BTreeSet<String>>,
    pub pins: BTreeMap<String, BTreeSet<String>>,
}

impl Sheet {
    pub fn of(c: &Circuit) -> Sheet {
        let nets = c.nets.iter().map(|n| (n.name.clone(), n.pins.iter().map(|(r, p)| format!("{r}.{p}")).collect())).collect();
        let pins = c
            .parts
            .values()
            .map(|p| (p.reference.clone(), p.symbol.iter().flat_map(|(number, pin)| [number.clone(), pin.name.clone()]).filter(|s| !s.is_empty()).collect()))
            .collect();
        Sheet { nets, pins }
    }

    /// The names of a subject not on this sheet: its nets, its parts, its pins.
    fn missing(&self, s: &Subject) -> Vec<String> {
        let (nets, pads, parts) = names(s);
        let mut out: Vec<String> = nets.into_iter().filter(|n| !self.nets.contains_key(n)).collect();
        out.extend(parts.into_iter().filter(|r| !self.pins.contains_key(r)));
        out.extend(pads.into_iter().filter(|p| self.pins.get(&p.part).is_none_or(|ps| !ps.contains(&p.pin))).map(|p| p.to_string()));
        out
    }
}

/// The nets, pins and parts a subject names.
fn names(s: &Subject) -> (Vec<String>, Vec<PadRef>, Vec<String>) {
    match s {
        Subject::Net { net } | Subject::Rail { net } => (vec![net.clone()], vec![], vec![]),
        Subject::Path { net, stations } => (vec![net.clone()], stations.clone(), vec![]),
        Subject::Pair { p, n } => (vec![p.clone(), n.clone()], vec![], vec![]),
        Subject::Bus { nets } => (nets.clone(), vec![], vec![]),
        Subject::Loop { pads } => (vec![], pads.clone(), vec![]),
        Subject::Pad { pad } => (vec![], vec![pad.clone()], vec![]),
        Subject::NetToNet { victim, aggressor } => (vec![victim.clone(), aggressor.clone()], vec![], vec![]),
        Subject::Domains { a, b } => (a.iter().chain(b).cloned().collect(), vec![], vec![]),
        Subject::Grounds { a, b } => (vec![a.clone(), b.clone()], vec![], vec![]),
        Subject::Part { reference } => (vec![], vec![], vec![reference.clone()]),
        Subject::Board | Subject::Library { .. } | Subject::File { .. } | Subject::Spec { .. } => (vec![], vec![], vec![]),
    }
}

/// The subject with each net renamed by `map`.
fn renamed(s: &Subject, map: &BTreeMap<String, String>) -> Subject {
    let r = |n: &String| map.get(n).cloned().unwrap_or_else(|| n.clone());
    match s {
        Subject::Net { net } => Subject::Net { net: r(net) },
        Subject::Rail { net } => Subject::Rail { net: r(net) },
        Subject::Path { net, stations } => Subject::Path { net: r(net), stations: stations.clone() },
        Subject::Pair { p, n } => Subject::Pair { p: r(p), n: r(n) },
        Subject::Bus { nets } => Subject::Bus { nets: nets.iter().map(r).collect() },
        Subject::NetToNet { victim, aggressor } => Subject::NetToNet { victim: r(victim), aggressor: r(aggressor) },
        Subject::Domains { a, b } => Subject::Domains { a: a.iter().map(r).collect(), b: b.iter().map(r).collect() },
        Subject::Grounds { a, b } => Subject::Grounds { a: r(a), b: r(b) },
        other => other.clone(),
    }
}

/// Each requirement as the record carries it for a later baseline: its id, its subject, and the pins of each net the
/// subject names, on the circuit it was judged on.
pub fn requirements(spec: &[Requirement], circuit: Option<&Sheet>) -> Value {
    let rows: Vec<Value> = spec
        .iter()
        .flat_map(|r| r.ids().map(move |id| (id, r)))
        .map(|(id, r)| {
            let nets: BTreeMap<String, Vec<String>> =
                names(&r.subject).0.into_iter().map(|n| (n.clone(), circuit.and_then(|c| c.nets.get(&n)).map(|p| p.iter().cloned().collect()).unwrap_or_default())).collect();
            json!({ "id": id, "subject": r.subject, "nets": nets })
        })
        .collect();
    Value::Array(rows)
}

/// This run, as the baseline is compared with it.
pub struct Now<'a> {
    pub verdicts: &'a [Verdict],
    pub facts: &'a [Fact],
    pub tools: &'a BTreeMap<String, String>,
    /// The sheet judged, when the physics file loaded on a circuit (None: it did not, and nothing is compared).
    pub sheet: Option<&'a Sheet>,
}

/// The baseline, as read: its verdicts, its facts and its requirements.
struct Then {
    verdicts: Vec<Verdict>,
    facts: Vec<Fact>,
    requirements: Vec<Row>,
}

/// One requirement of the baseline's record.
#[derive(serde::Deserialize)]
struct Row {
    id: String,
    subject: Subject,
    nets: BTreeMap<String, Vec<String>>,
}

/// Whether a record's physics file loaded on a circuit: its circuit was read and its record compared.
fn loaded(doc: &Value) -> bool {
    !doc["circuit"].is_null() && !doc["circuit"]["record"].is_null()
}

/// The baseline of a record, or why it cannot be compared.
fn then_of(doc: &Value) -> Result<Then, String> {
    if doc["schema"] != crate::record::SCHEMA {
        return Err(format!("is a record of schema {}, not this build's {}", doc["schema"], crate::record::SCHEMA));
    }
    if !loaded(doc) {
        return Err("judged no physics: its circuit or its physics file did not load".to_string());
    }
    let verdicts = serde_json::from_value(doc["verdicts"].clone()).map_err(|e| format!("holds verdicts pcbc does not read ({e})"))?;
    let facts = serde_json::from_value(doc["facts"].clone()).map_err(|e| format!("holds facts pcbc does not read ({e})"))?;
    let requirements = serde_json::from_value(doc["requirements"].clone()).map_err(|e| format!("holds requirements pcbc does not read ({e})"))?;
    Ok(Then { verdicts, facts, requirements })
}

/// The record's `baseline` when nothing was compared: its shape, every field but `against` null.
fn not_compared(b: &Baseline) -> Value {
    json!({ "against": b.words(), "available": false, "commit": null, "stamp": null, "ok": null, "summary": null })
}

fn unavailable(b: &Baseline, why: String) -> (Vec<Fact>, Value) {
    (
        vec![Fact::error("baseline.unavailable", format!("the baseline {}: {why}; nothing is compared with it", b.words())).items([b.words()])],
        not_compared(b),
    )
}

/// `path` as a path inside `root`, both resolved on disk.
fn inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let full = path.canonicalize().map_err(|e| format!("{} cannot be resolved ({e})", path.display()))?;
    full.strip_prefix(root).map(Path::to_path_buf).map_err(|_| format!("{} is outside the repository {}", full.display(), root.display()))
}

/// Compare this run with the baseline: the baseline facts, and the record's `baseline` part.
pub fn against(b: &Baseline, project: &Path, physics: Option<&Path>, judged: &Judged<'_>, opts: &Options, now: &Now<'_>) -> (Vec<Fact>, Value) {
    let Some(sheet) = now.sheet else {
        return unavailable(b, "this run judged no physics: its circuit or its physics file did not load".to_string());
    };
    if let Judged::NoKicad(_) = judged {
        return unavailable(b, "this run has no arbiter (arbiter.no_kicad): what only KiCad judges would be compared on neither side".to_string());
    }
    match b {
        Baseline::Rev(rev) => {
            // The repository is the physics file's when one is named, else the project's: a project outside it is
            // no revision of the physics.
            let parent = |p: &Path| p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf();
            let dir = match physics {
                Some(f) => parent(f),
                None if project.is_dir() => project.to_path_buf(),
                None => parent(project),
            };
            let git = match pcbc_ext::git::Git::of(&dir) {
                Ok(g) => g,
                Err(f) => return (vec![*f], not_compared(b)),
            };
            let root = match git.repo.canonicalize() {
                Ok(r) => r,
                Err(e) => return unavailable(b, format!("the repository {} cannot be resolved ({e})", git.repo.display())),
            };
            let rel_project = match inside(&root, project) {
                Ok(x) => x,
                Err(e) => return unavailable(b, e),
            };
            let rel_physics = match physics.map(|f| inside(&root, f)).transpose() {
                Ok(x) => x,
                Err(e) => return unavailable(b, e),
            };
            let commit = match git.commit(rev) {
                Ok(c) => c,
                Err(f) => return (vec![*f], not_compared(b)),
            };
            let ws = match git.archive(&commit) {
                Ok(w) => w,
                Err(f) => return (vec![*f], not_compared(b)),
            };
            let then_project = ws.path().join(&rel_project);
            let then_physics = rel_physics.map(|f| ws.path().join(f));
            if let Ok((p, _)) = pcbc_ext::project::read(&then_project) {
                let file = crate::verify::physics_of(&p, then_physics.as_deref());
                if !file.is_file() {
                    let shown = file.strip_prefix(ws.path()).unwrap_or(&file).display().to_string();
                    return unavailable(b, format!("holds no physics file {shown} at {commit}"));
                }
            }
            let then_opts = Options { keep_run: None, baseline: None, board: None, progress: false, ..opts.clone() };
            let then = crate::verify::verify(&then_project, then_physics.as_deref(), judged.clone(), &then_opts);
            let t = match then_of(&then.doc) {
                Ok(t) => t,
                Err(why) => return unavailable(b, format!("at {commit} {why}")),
            };
            let found = regressions(&t, now, sheet);
            let record = json!({
                "against": b.words(), "available": true, "commit": commit, "stamp": then.stamp.sha,
                "ok": then.ok, "summary": then.doc["summary"],
            });
            (found, record)
        }
        Baseline::File(path) => {
            let text = match std::fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) => return unavailable(b, format!("cannot be read ({e})")),
            };
            let doc: Value = match serde_json::from_str(&text) {
                Ok(d) => d,
                Err(e) => return unavailable(b, format!("is not JSON ({e})")),
            };
            let t = match then_of(&doc) {
                Ok(t) => t,
                Err(why) => return unavailable(b, why),
            };
            let mut found = Vec::new();
            let stamp = &doc["stamp"];
            let mine = json!({ "pcbc_version": opts.version, "build": opts.build, "tools": now.tools });
            for key in ["pcbc_version", "build", "tools"] {
                let (then, now) = (&stamp[key], &mine[key]);
                if then != now {
                    found.push(
                        Fact::warning(
                            "baseline.other_build",
                            format!("the baseline {} was made with {key} {then}; this run's is {now}: a difference may be the tool's, not the design's", b.words()),
                        )
                        .items([key.to_string()]),
                    );
                }
            }
            found.extend(regressions(&t, now, sheet));
            let record = json!({
                "against": b.words(), "available": true, "commit": Value::Null, "stamp": stamp["sha"],
                "ok": doc["ok"], "summary": doc["summary"],
            });
            (found, record)
        }
    }
}

/// A fact's identity across two runs: its code, its subject, and the board items it stands on by uuid, each on its layer
/// (a zone's fill on F.Cu is not its fill on B.Cu); a fact on no item with a uuid, by its items sorted, every
/// coordinate stripped from them. A uuid stays with its item when the item moves and when the judge's normalisation
/// chains segments differently.
fn key(f: &Fact) -> String {
    let mut ids: Vec<String> = f.places.iter().filter_map(|p| p.uuid.as_ref().map(|u| format!("{u} on {}", p.layer.as_deref().unwrap_or("")))).collect();
    if ids.is_empty() {
        ids = f.items.iter().map(|i| strip(i)).filter(|i| !i.is_empty()).collect();
    }
    ids.sort();
    ids.dedup();
    json!([f.code, f.subject, ids]).to_string()
}

/// An item with its coordinates taken out: a bracketed list of numbers (`(12.3, 4.5)`, `[1, 2]`), and an item that is
/// a number alone.
fn strip(item: &str) -> String {
    let number = |s: &str| s.trim().parse::<f64>().is_ok();
    let numbers = |s: &str| s.split(',').all(number);
    let mut out = String::new();
    let mut rest = item;
    while let Some(open) = rest.find(['(', '[']) {
        let close = if rest.as_bytes()[open] == b'(' { ')' } else { ']' };
        match rest[open + 1..].find(close) {
            Some(len) if numbers(&rest[open + 1..open + 1 + len]) => {
                out.push_str(&rest[..open]);
                rest = &rest[open + len + 2..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if number(&t) {
        String::new()
    } else {
        t
    }
}

fn q(m: &Measure) -> Option<f64> {
    m.measured.as_ref().map(|x| x.value)
}

/// A measure that moved: its name, its value at the baseline and now.
type Moved = (String, f64, f64);

/// A moved measure as the text says it: its name, its value now and at the baseline, each with its unit.
fn said(v: &Verdict, (name, then, now): &Moved) -> String {
    let unit = unit_of(v, name).map_or("", |q| q.unit.symbol());
    let u = if unit.is_empty() { String::new() } else { format!(" {unit}") };
    format!("{name} {now}{u} now ({then}{u} at the baseline)")
}

/// The measures of a failing verdict that moved further past their limit (`worse`) and nearer it (`better`).
fn moved(then: &Verdict, now: &Verdict) -> (Vec<Moved>, Vec<Moved>) {
    let (mut worse, mut better) = (Vec::new(), Vec::new());
    for m in &now.evidence {
        let (Some(keep), Some(limit), Some(v)) = (m.keep, m.limit.as_ref().map(|l| l.value), q(m)) else { continue };
        let Some(was) = then.evidence.iter().find(|t| t.name == m.name).and_then(q) else { continue };
        if Measure::worse(keep, limit, was, v) {
            worse.push((m.name.clone(), was, v));
        } else if Measure::worse(keep, limit, v, was) {
            better.push((m.name.clone(), was, v));
        }
    }
    (worse, better)
}

fn regression(v: &Verdict, why: String) -> Fact {
    Fact::error("baseline.regression", format!("{} {}: {why}", v.req, v.property)).req(&v.req).items([v.req.clone(), v.property.to_string()])
}

fn improved(v: &Verdict, why: String) -> Fact {
    Fact::note("baseline.improved", format!("{} {}: {why}", v.req, v.property)).req(&v.req).items([v.req.clone(), v.property.to_string()])
}

fn unit_of(v: &Verdict, name: &str) -> Option<Quantity> {
    v.evidence.iter().find(|m| m.name == name).and_then(|m| m.measured)
}

/// The nets of the baseline's requirements the sheet renamed: each gone from it, whose exact pins a net of another
/// name holds now.
fn renames(then: &[Row], sheet: &Sheet) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (net, pins) in then.iter().flat_map(|r| r.nets.iter()) {
        if sheet.nets.contains_key(net) || pins.is_empty() {
            continue;
        }
        let pins: BTreeSet<&String> = pins.iter().collect();
        if let Some((now, _)) = sheet.nets.iter().find(|(_, p)| p.iter().collect::<BTreeSet<_>>() == pins) {
            out.insert(net.clone(), now.clone());
        }
    }
    out
}

/// A baseline requirement id mapped through the renames: its statement over its subject renamed, its `#n` kept.
fn mapped(id: &str, subject: &Subject, map: &BTreeMap<String, String>) -> String {
    let (head, n) = match id.rsplit_once('#') {
        Some((h, n)) if n.chars().all(|c| c.is_ascii_digit()) => (h, Some(n)),
        _ => (id, None),
    };
    let statement = head.split('(').next().unwrap_or(head);
    let new = renamed(subject, map).key();
    match n {
        Some(n) => format!("{statement}({new})#{n}"),
        None => format!("{statement}({new})"),
    }
}

/// The baseline facts of this run against a baseline record (`crate::record::SCHEMA`), or why it cannot be compared:
/// a record of another shape, or one whose physics file did not load.
pub fn against_record(doc: &Value, now: &Now<'_>) -> Result<Vec<Fact>, String> {
    let sheet = now.sheet.ok_or("this run judged no physics: its circuit or its physics file did not load")?;
    Ok(regressions(&then_of(doc)?, now, sheet))
}

/// The baseline facts of this run against the baseline.
fn regressions(t: &Then, now: &Now<'_>, sheet: &Sheet) -> Vec<Fact> {
    let map = renames(&t.requirements, sheet);
    let ids: BTreeMap<&str, (String, &Subject)> = t.requirements.iter().map(|r| (r.id.as_str(), (mapped(&r.id, &r.subject, &map), &r.subject))).collect();
    let then: Vec<Verdict> =
        t.verdicts.iter().map(|v| Verdict { req: ids.get(v.req.as_str()).map_or_else(|| v.req.clone(), |(m, _)| m.clone()), ..v.clone() }).collect();
    let mut out = compare(&then, &t.facts, now.verdicts, now.facts);
    // A requirement gone with its subject.
    let now_reqs: BTreeSet<&str> = now.verdicts.iter().map(|v| v.req.as_str()).collect();
    for v in t.verdicts.iter().filter(|v| ids.get(v.req.as_str()).is_some_and(|(m, _)| !now_reqs.contains(m.as_str()))) {
        let (m, subject) = &ids[v.req.as_str()];
        let gone = sheet.missing(&renamed(subject, &map));
        if gone.is_empty() || out.iter().any(|f| f.code == "baseline.regression" && f.items.first() == Some(m)) {
            continue;
        }
        out.retain(|f| !(f.code == "baseline.requirement_removed" && f.items.first() == Some(m)));
        out.push(
            Fact::error(
                "baseline.regression",
                format!("{m} is judged at the baseline and is gone now with its subject: {} not on the sheet", gone.join(", ")),
            )
            .items([m.clone()]),
        );
    }
    out
}

/// The verdicts and the error facts of `now` against `then`, their requirement ids already one key.
pub fn compare(then: &[Verdict], then_facts: &[Fact], now: &[Verdict], now_facts: &[Fact]) -> Vec<Fact> {
    let mut out = Vec::new();
    let by = |vs: &[Verdict]| -> BTreeMap<(String, String), Verdict> {
        let mut m = BTreeMap::new();
        for v in vs {
            m.entry((v.req.clone(), v.property.to_string())).or_insert_with(|| v.clone());
        }
        m
    };
    let (was, is) = (by(then), by(now));
    for (k, v) in &is {
        let Some(t) = was.get(k) else { continue };
        match (t.status, v.status) {
            (Status::Pass, Status::Fail) => out.push(regression(v, format!("passed at the baseline, fails now: {}", v.reason))),
            (Status::Pass | Status::Fail, Status::NotChecked) => {
                out.push(regression(v, format!("{} at the baseline, not checked now: {}", t.status, v.reason)));
            }
            (Status::Fail, Status::Fail) => {
                let (worse, better) = moved(t, v);
                if !worse.is_empty() {
                    let mut f = regression(
                        v,
                        format!(
                            "fails at both, and further now: {}; now: {}",
                            worse.iter().map(|m| said(v, m)).collect::<Vec<_>>().join("; "),
                            v.reason
                        ),
                    );
                    let (name, a, b) = &worse[0];
                    if let Some(u) = unit_of(v, name) {
                        f = f.number("then", Quantity { value: *a, unit: u.unit }).number("now", Quantity { value: *b, unit: u.unit });
                    }
                    out.push(f);
                } else if !better.is_empty() {
                    out.push(improved(
                        v,
                        format!(
                            "fails at both, and nearer its limit now: {}",
                            better.iter().map(|m| said(v, m)).collect::<Vec<_>>().join("; ")
                        ),
                    ));
                }
            }
            (Status::Fail | Status::NotChecked, Status::Pass) => out.push(improved(v, format!("{} at the baseline, passes now", t.status))),
            (Status::NotChecked, Status::Fail) => out.push(
                Fact::warning("baseline.newly_judged_fails", format!("{} {}: not checked at the baseline, judged now and fails: {}", v.req, v.property, v.reason))
                    .req(&v.req)
                    .items([v.req.clone(), v.property.to_string()]),
            ),
            _ => {}
        }
    }
    let reqs = |m: &BTreeMap<(String, String), Verdict>| -> std::collections::BTreeSet<String> { m.keys().map(|k| k.0.clone()).collect() };
    let (then_reqs, now_reqs) = (reqs(&was), reqs(&is));
    for r in then_reqs.difference(&now_reqs) {
        out.push(Fact::warning("baseline.requirement_removed", format!("{r} is judged at the baseline and is not in the spec now")).items([r.clone()]));
    }
    for ((r, p), v) in is.iter().filter(|((r, _), v)| !then_reqs.contains(r) && v.status == Status::Fail) {
        out.push(
            Fact::warning("baseline.new_requirement_fails", format!("{r} is new since the baseline and its {p} fails: {}", v.reason))
                .req(r)
                .items([r.clone(), p.clone()]),
        );
    }
    let errors = |fs: &[Fact]| -> BTreeMap<String, Vec<Fact>> {
        let mut m: BTreeMap<String, Vec<Fact>> = BTreeMap::new();
        for f in fs.iter().filter(|f| f.is_error() && !f.code.starts_with("baseline.")) {
            m.entry(key(f)).or_default().push(f.clone());
        }
        m
    };
    let (was_f, is_f) = (errors(then_facts), errors(now_facts));
    for (k, fs) in &is_f {
        let before = was_f.get(k).map_or(0, Vec::len);
        for f in fs.iter().skip(before) {
            let mut r = Fact::error("baseline.regression", format!("a new error fact [{}]: {}", f.code, f.message)).items(f.items.iter().cloned());
            r.places = f.places.clone();
            r.subject = f.subject.clone();
            out.push(r);
        }
    }
    for (k, fs) in &was_f {
        let after = is_f.get(k).map_or(0, Vec::len);
        for f in fs.iter().skip(after) {
            out.push(Fact::note("baseline.improved", format!("an error fact of the baseline is gone [{}]: {}", f.code, f.message)).items(f.items.iter().cloned()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Coordinates are stripped from an item; names are kept.
    #[test]
    fn an_items_coordinates_are_stripped() {
        assert_eq!(strip("U1.1 at (12.3, -4.5)"), "U1.1 at");
        assert_eq!(strip("[1, 2] SW"), "SW");
        assert_eq!(strip("7.25"), "");
        assert_eq!(strip("7a562b63-0000 leg 2"), "7a562b63-0000 leg 2");
        assert_eq!(strip("fill of zone x on F.Cu (island 2)"), "fill of zone x on F.Cu (island 2)");
        assert_eq!(strip("C_IN1.1"), "C_IN1.1");
    }
}
