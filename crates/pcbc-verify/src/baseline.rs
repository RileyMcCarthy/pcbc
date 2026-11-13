//! The commit gate (docs/rust-architecture.md §25.10 `--baseline <rev|file>`): this run against a baseline.
//!
//! - **A revision:** its tree (`Git::archive`) verified in the same mode by this same binary, in process, so a
//!   difference is the design's, never the tool's.
//! - **A file:** a prior `fast.json` or `full.json`; another pcbc build or KiCad version is `baseline.other_build`.
//! - Either way the gate fails closed: `baseline.unavailable` when the baseline cannot be compared
//!   (`crate::Verified::fails`).
//!
//! Verdicts are keyed by (requirement id, property), and requirement ids are subject keys, so editing board.star
//! elsewhere moves nothing. `baseline.regression` (an error) is: pass to fail; anything checked to not checked; fail to
//! fail where a measure moved further past its limit on the side it keeps (`Measure::worse`; the record is
//! deterministic, so equal values are no change); and a new error fact, keyed by (code, subject, the uuids of the board
//! items it stands on with their layers, else its items sorted with coordinates stripped), counted, so a fact that only
//! moved is not new. `baseline.improved` (a note) is the other way: fail or not checked to pass, a failing measure nearer
//! its limit with none further, an error fact gone. Not checked to fail is `baseline.newly_judged_fails` (a warning),
//! as a new requirement that fails is: the baseline never judged it.

use crate::full::{Baseline, Judged, Options};
use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Measure, Status, Verdict};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The record's `baseline` when nothing was compared: its shape, every field but `against` null.
fn not_compared(b: &Baseline) -> Value {
    json!({ "against": b.words(), "available": false, "commit": null, "mode": null, "stamp": null, "ok": null, "summary": null })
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

/// Compare this run (its verdicts, facts and the tools it ran) with the baseline: the baseline facts, and the
/// record's `baseline` part.
#[allow(clippy::too_many_arguments)]
pub fn against(
    b: &Baseline,
    board: &Path,
    project: &Path,
    judged: &Judged<'_>,
    opts: &Options,
    verdicts: &[Verdict],
    facts: &[Fact],
    tools: &BTreeMap<String, String>,
) -> (Vec<Fact>, Value) {
    match b {
        Baseline::Rev(rev) => {
            let dir = board.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let git = match pcbc_ext::git::Git::of(dir) {
                Ok(g) => g,
                Err(f) => return (vec![*f], not_compared(b)),
            };
            let root = match git.repo.canonicalize() {
                Ok(r) => r,
                Err(e) => return unavailable(b, format!("the repository {} cannot be resolved ({e})", git.repo.display())),
            };
            let (rel_board, rel_project) = match (inside(&root, board), inside(&root, project)) {
                (Ok(x), Ok(y)) => (x, y),
                (Err(e), _) | (_, Err(e)) => return unavailable(b, e),
            };
            let commit = match git.commit(rev) {
                Ok(c) => c,
                Err(f) => return (vec![*f], not_compared(b)),
            };
            let ws = match git.archive(&commit) {
                Ok(w) => w,
                Err(f) => return (vec![*f], not_compared(b)),
            };
            let then_opts = Options { keep_run: None, version: opts.version.clone(), build: opts.build.clone(), baseline: None };
            let then = crate::full::verify(&ws.path().join(&rel_board), &ws.path().join(&rel_project), judged.clone(), &then_opts);
            let found = compare(&then.verdicts, &then.facts, verdicts, facts);
            let record = json!({
                "against": b.words(), "available": true, "commit": commit, "mode": then.mode.word(), "stamp": then.stamp.sha,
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
            if doc["schema"] != crate::record::SCHEMA {
                return unavailable(b, format!("is not a {} record (its schema is {})", crate::record::SCHEMA, doc["schema"]));
            }
            let then_v: Vec<Verdict> = match serde_json::from_value(doc["verdicts"].clone()) {
                Ok(v) => v,
                Err(e) => return unavailable(b, format!("holds verdicts pcbc does not read ({e})")),
            };
            let then_f: Vec<Fact> = match serde_json::from_value(doc["facts"].clone()) {
                Ok(v) => v,
                Err(e) => return unavailable(b, format!("holds facts pcbc does not read ({e})")),
            };
            let mut found = Vec::new();
            let stamp = &doc["stamp"];
            let mine = json!({ "pcbc_version": opts.version, "build": opts.build, "tools": tools });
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
            found.extend(compare(&then_v, &then_f, verdicts, facts));
            let record = json!({
                "against": b.words(), "available": true, "commit": Value::Null, "mode": doc["mode"], "stamp": stamp["sha"],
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

/// The baseline facts of `now` against `then`.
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
                            "fails at both, and further now: {}",
                            worse.iter().map(|(n, a, b)| format!("{n} {a} then, {b} now")).collect::<Vec<_>>().join("; ")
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
                            better.iter().map(|(n, a, b)| format!("{n} {a} then, {b} now")).collect::<Vec<_>>().join("; ")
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
