//! The netlist record and drift (docs/rust-architecture.md §32.5): the circuit as the physics file's `Netlist()`
//! records it, the record written as `pcbc spec record` writes it, and the sheet held to the record. Every change is
//! an error until `spec record` puts it into the diff the owner reviews.

use pcbc_kicad::circuit::{natural_cmp, Circuit, NetBy};
use pcbc_model::{Fact, Physics, Record, RecordedPart, Span, Subject};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// The record of a circuit: every net but KiCad's single-pin `unconnected-(…)` nets, its pins `REF.NUMBER` naturally
/// sorted; every part as (Value, MPN, footprint name); each part's flags that take it out of the fitted circuit or
/// the BOM.
pub fn of(circuit: &Circuit) -> Record {
    let mut nets = BTreeMap::new();
    for n in circuit.nets.iter().filter(|n| !(n.by == NetBy::Unconnected && n.pins.len() == 1)) {
        let mut pins: Vec<String> = n.pins.iter().map(|(r, p)| format!("{r}.{p}")).collect();
        pins.sort_by(|a, b| natural_cmp(a, b));
        nets.insert(n.name.clone(), pins);
    }
    let mut parts = BTreeMap::new();
    let mut flags = BTreeMap::new();
    for p in circuit.parts.values() {
        parts.insert(
            p.reference.clone(),
            RecordedPart {
                value: p.value.clone(),
                mpn: p.fields.get("MPN").cloned().unwrap_or_default(),
                footprint: crate::assemble::footprint_name(&p.footprint).to_string(),
            },
        );
        let words: Vec<String> = [("dnp", p.dnp), ("not_in_bom", !p.in_bom)]
            .iter()
            .filter(|(_, on)| *on)
            .map(|(w, _)| w.to_string())
            .collect();
        if !words.is_empty() {
            flags.insert(p.reference.clone(), words);
        }
    }
    Record { nets, parts, flags, at: None }
}

fn quoted(s: &str) -> String {
    format!("{s:?}")
}

/// The record as `spec init` and `spec record` write it: one `Netlist(…)` statement, one net, part or flag a line.
pub fn text(r: &Record) -> String {
    let mut out = String::from("Netlist(\n    nets = {\n");
    for (name, pins) in &r.nets {
        let pins: Vec<String> = pins.iter().map(|p| quoted(p)).collect();
        let _ = writeln!(out, "        {}: [{}],", quoted(name), pins.join(", "));
    }
    out.push_str("    },\n    parts = {\n");
    for (reference, p) in &r.parts {
        let _ = writeln!(
            out,
            "        {}: ({}, {}, {}),",
            quoted(reference),
            quoted(&p.value),
            quoted(&p.mpn),
            quoted(&p.footprint)
        );
    }
    if r.flags.is_empty() {
        out.push_str("    },\n    flags = {},\n)\n");
    } else {
        out.push_str("    },\n    flags = {\n");
        for (reference, words) in &r.flags {
            let words: Vec<String> = words.iter().map(|w| quoted(w)).collect();
            let _ = writeln!(out, "        {}: [{}],", quoted(reference), words.join(", "));
        }
        out.push_str("    },\n)\n");
    }
    out
}

fn list(items: &BTreeSet<&str>) -> String {
    let mut v: Vec<&str> = items.iter().copied().collect();
    v.sort_by(|a, b| natural_cmp(a, b));
    v.join(", ")
}

/// The record beside the sheet, as check reports it (`pcbc.check/2`'s `circuit.record`, §32.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The record holds the sheet's circuit.
    Equal,
    /// The sheet differs from it: a `spec.netlist_changed` or `spec.net_renamed` fact.
    Changed,
    /// The physics file states no record: `spec.no_record`.
    Absent,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Equal => "equal",
            Status::Changed => "changed",
            Status::Absent => "absent",
        }
    }
}

/// Whether check compares the physics file's record with the sheet: not when the file stopped loading, which is a
/// prefix of itself and reports only what stopped it, even when its `Netlist()` was read before the stop.
pub fn compared(physics: &Physics) -> bool {
    !physics.stopped
}

/// The record's status among check's facts; None when it was not compared.
pub fn status(physics: &Physics, facts: &[Fact]) -> Option<Status> {
    if !compared(physics) {
        return None;
    }
    let drift = facts.iter().any(|f| f.code == "spec.netlist_changed" || f.code == "spec.net_renamed");
    Some(match &physics.record {
        None => Status::Absent,
        Some(_) if drift => Status::Changed,
        Some(_) => Status::Equal,
    })
}

/// The sheet held to the physics file's record: `spec.no_record` when it has none, else one `spec.net_renamed` per
/// recorded net whose exact pins now carry another name, and one `spec.netlist_changed` per other net, part or flag
/// that differs. A redraw with the same netlist gives nothing.
pub fn compare(physics: &Physics, circuit: &Circuit) -> Vec<Fact> {
    let Some(rec) = &physics.record else {
        return vec![Fact::error(
            "spec.no_record",
            format!("{} has no Netlist() record of the circuit it was accepted against; `pcbc spec record` writes it from the sheet", physics.file),
        )
        .at(Some(Span::new(physics.file.clone(), 1, 1)))
        .subject(Subject::File { path: physics.file.clone() })];
    };
    let now = of(circuit);
    let at = rec.at.clone().or_else(|| Some(Span::new(physics.file.clone(), 1, 1)));
    let mut out = Vec::new();
    let mut changed = |subject: Subject, message: String, items: Vec<String>| {
        out.push(Fact::error("spec.netlist_changed", message).at(at.clone()).subject(subject).items(items));
    };
    let pins = |m: &BTreeMap<String, Vec<String>>| -> BTreeMap<String, BTreeSet<String>> {
        m.iter().map(|(k, v)| (k.clone(), v.iter().cloned().collect())).collect()
    };
    let (was, is) = (pins(&rec.nets), pins(&now.nets));
    let mut new: BTreeSet<&str> = is.keys().filter(|k| !was.contains_key(*k)).map(String::as_str).collect();
    let mut renamed = Vec::new();
    for (name, set) in was.iter().filter(|(k, _)| !is.contains_key(*k)) {
        let to = new.iter().copied().find(|n| is.get(*n) == Some(set));
        match to {
            Some(to) => {
                new.remove(to);
                renamed.push((name.clone(), to.to_string()));
            }
            None => {
                let gone: BTreeSet<&str> = set.iter().map(String::as_str).collect();
                changed(
                    Subject::Net { net: name.clone() },
                    format!("net {name} is gone from the sheet: the record holds it on {}", list(&gone)),
                    gone.iter().map(|s| s.to_string()).collect(),
                );
            }
        }
    }
    for name in new {
        let set: BTreeSet<&str> = is[name].iter().map(String::as_str).collect();
        changed(
            Subject::Net { net: name.to_string() },
            format!("net {name} is new on the sheet: {}", list(&set)),
            set.iter().map(|s| s.to_string()).collect(),
        );
    }
    for (name, set) in was.iter().filter_map(|(k, v)| is.get(k).filter(|now| *now != v).map(|now| (k, (v, now)))) {
        let (before, after) = set;
        let gains: BTreeSet<&str> = after.difference(before).map(String::as_str).collect();
        let loses: BTreeSet<&str> = before.difference(after).map(String::as_str).collect();
        let mut what = Vec::new();
        if !gains.is_empty() {
            what.push(format!("gains {}", list(&gains)));
        }
        if !loses.is_empty() {
            what.push(format!("loses {}", list(&loses)));
        }
        changed(
            Subject::Net { net: name.clone() },
            format!("net {name} {}", what.join(" and ")),
            gains.iter().chain(&loses).map(|s| s.to_string()).collect(),
        );
    }
    let row = |p: &RecordedPart| format!("({:?}, {:?}, {:?})", p.value, p.mpn, p.footprint);
    let references: BTreeSet<&String> = rec.parts.keys().chain(now.parts.keys()).collect();
    for r in references {
        let subject = Subject::Part { reference: r.clone() };
        let flags = |f: &BTreeMap<String, Vec<String>>| f.get(r).map_or_else(|| "none".to_string(), |w| w.join(", "));
        match (rec.parts.get(r), now.parts.get(r)) {
            (Some(a), None) => changed(
                subject,
                format!("part {r} is gone from the sheet: the record holds it as {}", row(a)),
                vec![r.clone()],
            ),
            (None, Some(b)) => changed(
                subject,
                format!("part {r} is new on the sheet: {}, flags {}", row(b), flags(&now.flags)),
                vec![r.clone()],
            ),
            (Some(a), Some(b)) => {
                let fields =
                    [("Value", &a.value, &b.value), ("MPN", &a.mpn, &b.mpn), ("footprint", &a.footprint, &b.footprint)];
                let mut what: Vec<String> = fields
                    .iter()
                    .filter(|(_, x, y)| x != y)
                    .map(|(f, x, y)| format!("its {f} {x:?} is {y:?}"))
                    .collect();
                // Flags are a set: the binder refuses one written twice, and their order is no change.
                let set = |f: &BTreeMap<String, Vec<String>>| -> BTreeSet<String> {
                    f.get(r).map(|w| w.iter().cloned().collect()).unwrap_or_default()
                };
                if set(&rec.flags) != set(&now.flags) {
                    what.push(format!("its flags {} are {}", flags(&rec.flags), flags(&now.flags)));
                }
                if !what.is_empty() {
                    changed(subject, format!("part {r}: {} on the sheet", what.join(", ")), vec![r.clone()]);
                }
            }
            (None, None) => {}
        }
    }
    for (from, to) in renamed {
        out.push(
            Fact::error(
                "spec.net_renamed",
                format!("net {from} is now {to} on the sheet: its exact pins carry the new name; a statement naming {from} names no net"),
            )
            .at(at.clone())
            .subject(Subject::Net { net: to.clone() })
            .items([from, to]),
        );
    }
    out
}
