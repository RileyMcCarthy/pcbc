//! KiCad's answers read back as facts (§25.9.6): the DRC report (the canary first, then each violation at the compiled
//! severity, KiCad's schematic parity, unconnected items), the ERC report, the netlist, and the refilled board's fills,
//! compared with the saved ones.

use crate::severities::never_counted;
use pcbc_kicad::pcb::Island;
use pcbc_kicad::KicadBoard;
use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Unit};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// One item a finding names: KiCad's description of it, its position (mm) and its uuid.
pub type FindingItem = (String, Option<(f64, f64)>, Option<String>);

/// A board's fills by zone uuid.
pub type Fills = BTreeMap<String, Vec<Island>>;

/// One finding as KiCad reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: String,
    pub severity: String,
    pub description: String,
    pub items: Vec<FindingItem>,
}

/// The severities KiCad writes in a report.
const SEVERITIES: [&str; 3] = ["error", "warning", "info"];

impl Finding {
    /// A finding of KiCad's report `what`: its type, severity and description are KiCad's always, and its severity one
    /// of KiCad's; a finding without them is not KiCad's form, and the report is not read.
    fn of(v: &Value, what: &str) -> Result<Finding, Box<Fact>> {
        let s = |k: &str| -> Result<String, Box<Fact>> {
            v.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| {
                Box::new(Fact::error("ext.failed", format!("kicad-cli's {what} report has a finding with no {k}: it is not KiCad's report form, and is not read")))
            })
        };
        let (kind, severity, description) = (s("type")?, s("severity")?, s("description")?);
        if !SEVERITIES.contains(&severity.as_str()) {
            return Err(Box::new(Fact::error(
                "ext.failed",
                format!("kicad-cli's {what} report has a finding of severity {severity:?}, none of KiCad's ({}): it is not read", SEVERITIES.join(", ")),
            )));
        }
        let items = v
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|i| {
                let pos = i.get("pos").and_then(|p| Some((p.get("x")?.as_f64()?, p.get("y")?.as_f64()?)));
                (
                    i.get("description").and_then(Value::as_str).unwrap_or_default().to_string(),
                    pos,
                    i.get("uuid").and_then(Value::as_str).map(str::to_string),
                )
            })
            .collect::<Vec<_>>();
        // KiCad names a finding's items in an order that changes from run to run (measured: a clearance's two items
        // swapped between two runs of c3_usb kicad-r2): they are held in one order.
        let mut items = items;
        items.sort_by(|a, b| (&a.0, &a.2).cmp(&(&b.0, &b.2)).then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)));
        Ok(Finding { kind, severity, description, items })
    }

    pub fn words(&self) -> String {
        let items: Vec<String> = self
            .items
            .iter()
            .map(|(d, p, _)| match p {
                Some((x, y)) => format!("{d} at ({x}, {y})"),
                None => d.clone(),
            })
            .collect();
        format!("{} {}: {} [{}]", self.severity, self.kind, self.description, items.join("; "))
    }

    fn uuids(&self) -> Vec<String> {
        self.items.iter().filter_map(|(_, _, u)| u.clone()).collect()
    }
}

/// What KiCad said, counted (the record's `arbiter.kicad`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    /// `severity:type` → count, the canary left out.
    pub drc: BTreeMap<String, usize>,
    pub erc: BTreeMap<String, usize>,
    pub sch_pcb: BTreeMap<String, usize>,
    pub unconnected: usize,
    /// KiCad read the compiled rules file.
    pub canary: bool,
}

/// The DRC report read back: the canary, the violations at the compiled severity, parity, unconnected items.
pub struct Drc {
    pub facts: Vec<Fact>,
    /// KiCad's schematic parity findings, which fast parity is held to (`crate::parity::differs`).
    pub parity: Vec<Finding>,
    pub counts: Counts,
    /// The nets (KiCad's names) a clearance or short names: what the clearance verdicts read.
    pub clearance_nets: BTreeSet<String>,
    /// Each clearance or short, with its numbers and items (its nets KiCad's names).
    pub clearances: Vec<pcbc_judge::verdicts::Clearance>,
    /// KiCad's DRC judged under the compiled rules (the canary is there).
    pub judged: bool,
}

/// A report's findings under `key`, in one order (KiCad's DRC runs its checks on several threads, so the order it
/// writes them in changes from run to run): by their JSON text.
fn array<'a>(doc: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut v: Vec<&Value> = doc.get(key).and_then(Value::as_array).into_iter().flatten().collect();
    v.sort_by_cached_key(|x| x.to_string());
    v
}

/// Findings, and each finding's items, in one order: by their JSON text.
fn sort_findings(a: &mut [Value]) {
    for f in a.iter_mut() {
        if let Some(Value::Array(items)) = f.get_mut("items") {
            items.sort_by_cached_key(|x| x.to_string());
        }
    }
    a.sort_by_cached_key(|x| x.to_string());
}

/// The report with its findings, and each finding's items, in that one order and its `date` removed.
fn ordered(mut doc: Value) -> Value {
    if let Value::Object(m) = &mut doc {
        m.remove("date");
        for key in ["violations", "unconnected_items", "schematic_parity"] {
            if let Some(Value::Array(a)) = m.get_mut(key) {
                sort_findings(a);
            }
        }
        if let Some(Value::Array(sheets)) = m.get_mut("sheets") {
            for s in sheets {
                if let Some(Value::Array(a)) = s.get_mut("violations") {
                    sort_findings(a);
                }
            }
        }
    }
    doc
}

/// `[net]` in a KiCad description, as `[SW]` or `(net SW)`: the nets a clearance finding names.
fn nets_named(f: &Finding) -> Vec<String> {
    let mut out = Vec::new();
    for (d, _, _) in &f.items {
        if let (Some(a), Some(b)) = (d.find('['), d.rfind(']')) {
            if a < b {
                out.push(d[a + 1..b].to_string());
            }
        }
    }
    out
}

/// The number before " mm" after the last `word` in a KiCad description ("clearance 0.1300 mm; actual 0.1000 mm"):
/// the last, since KiCad writes its numbers after the rule's name, whose text is pcbc's and may hold the word.
fn mm_after(d: &str, word: &str) -> Option<f64> {
    let rest = &d[d.rfind(word)? + word.len()..];
    rest[..rest.find(" mm")?].trim().parse().ok()
}

/// The DRC report of the arbiter's copy as facts.
pub fn drc(bytes: &[u8], file: &str) -> Result<Drc, Box<Fact>> {
    let doc: Value =
        serde_json::from_slice(bytes).map_err(|e| Box::new(Fact::error("ext.failed", format!("kicad-cli's DRC report is not JSON: {e}"))))?;
    let doc = ordered(doc);
    let canary_word = format!("rule '{}", crate::canary::PREFIX);
    let mut facts = Vec::new();
    let mut counts = Counts::default();
    let mut clearance_nets = BTreeSet::new();
    let mut clearances = Vec::new();
    let read = |key: &str| -> Result<Vec<Finding>, Box<Fact>> { array(&doc, key).into_iter().map(|v| Finding::of(v, "DRC")).collect() };
    let violations = read("violations")?;
    counts.canary = violations.iter().any(|v| v.description.contains(&canary_word));
    if !counts.canary {
        facts.push(Fact::error(
            "verify.rules_dropped",
            format!("KiCad's DRC report lacks the canary rule: it did not read {file}'s compiled .kicad_dru, so its DRC counts as not run"),
        ));
    }
    for v in violations.iter().filter(|v| !v.description.contains(&canary_word)) {
        *counts.drc.entry(format!("{}:{}", v.severity, v.kind)).or_default() += 1;
        if matches!(v.kind.as_str(), "clearance" | "shorting_items") {
            clearance_nets.extend(nets_named(v));
            clearances.push(pcbc_judge::verdicts::Clearance {
                nets: nets_named(v),
                required_mm: mm_after(&v.description, "clearance "),
                actual_mm: if v.kind == "shorting_items" { Some(0.0) } else { mm_after(&v.description, "actual ") },
                uuids: v.uuids(),
                words: v.words(),
            });
        }
        let m = format!("KiCad DRC {}", v.words());
        let f = if v.severity == "error" && !never_counted(&v.kind) {
            Fact::error("verify.drc", m)
        } else {
            Fact::warning("verify.drc", m)
        };
        facts.push(f.items(v.uuids()));
    }
    let parity = read("schematic_parity")?;
    for p in &parity {
        *counts.sch_pcb.entry(p.kind.clone()).or_default() += 1;
        let m = format!("KiCad schematic parity {}", p.words());
        let f = if p.severity == "error" { Fact::error("verify.sch_pcb", m) } else { Fact::warning("verify.sch_pcb", m) };
        facts.push(f.items(p.uuids()));
    }
    for u in read("unconnected_items")? {
        counts.unconnected += 1;
        facts.push(Fact::error("verify.unconnected", format!("KiCad {}", u.words())).items(u.uuids()));
    }
    Ok(Drc { facts, parity, counts: counts.clone(), clearance_nets, clearances, judged: counts.canary })
}

/// The ERC report as facts, at KiCad's severity.
pub fn erc(bytes: &[u8], counts: &mut Counts) -> Result<Vec<Fact>, Box<Fact>> {
    let doc: Value =
        serde_json::from_slice(bytes).map_err(|e| Box::new(Fact::error("ext.failed", format!("kicad-cli's ERC report is not JSON: {e}"))))?;
    let doc = ordered(doc);
    let mut facts = Vec::new();
    for sheet in array(&doc, "sheets") {
        for v in array(sheet, "violations").into_iter().map(|v| Finding::of(v, "ERC")).collect::<Result<Vec<_>, _>>()? {
            *counts.erc.entry(format!("{}:{}", v.severity, v.kind)).or_default() += 1;
            let m = format!("KiCad ERC {}", v.words());
            facts.push(if v.severity == "error" { Fact::error("verify.erc", m) } else { Fact::warning("verify.erc", m) }.items(v.uuids()));
        }
    }
    Ok(facts)
}

/// An output's bytes as the record hashes them: a report without its `date` and its findings in one order, a netlist
/// without its `(source …)` (the run directory) and `(date …)`, and the refilled board as `fills_only` (what verify
/// reads of it). Two runs give one record, and a recording gives the record KiCad's live answers give. An output that
/// does not read in its form is an error, and has no stable form.
pub fn stable(name: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if name.ends_with(".kicad_pcb") {
        return fills_only(&String::from_utf8_lossy(bytes)).map(String::into_bytes);
    }
    if name.ends_with(".json") {
        let doc = serde_json::from_slice::<Value>(bytes).map_err(|e| e.to_string())?;
        return serde_json::to_vec(&ordered(doc)).map_err(|e| e.to_string());
    }
    if name.ends_with(".net") {
        let text = String::from_utf8_lossy(bytes);
        let tree = pcbc_kicad::parse(&text).map_err(|e| e.to_string())?;
        let spans = pcbc_kicad::sexp::spans(&text).map_err(|e| e.to_string())?;
        let mut edits = Vec::new();
        for (i, c) in tree.indexed_children(0) {
            if c.head() == Some("design") {
                for (j, d) in c.indexed_children(i) {
                    if matches!(d.head(), Some("source") | Some("date")) {
                        edits.push(pcbc_kicad::patch::Edit::delete(spans[j].clone()));
                    }
                }
            }
        }
        return pcbc_kicad::patch::apply(&text, &edits).map(String::into_bytes).map_err(|e| e.to_string());
    }
    Err(format!("{name} is no output kicad-cli gives"))
}

/// A board's text reduced to what the refilled fills need (its header, layers, setup, nets and zones): what a
/// recording keeps of the board KiCad saved.
pub fn fills_only(text: &str) -> Result<String, String> {
    const KEEP: &[&str] = &["version", "generator", "generator_version", "general", "paper", "layers", "setup", "net", "zone"];
    let tree = pcbc_kicad::parse(text).map_err(|e| e.to_string())?;
    let spans = pcbc_kicad::sexp::spans(text).map_err(|e| e.to_string())?;
    let edits: Vec<pcbc_kicad::patch::Edit> = tree
        .indexed_children(0)
        .into_iter()
        .filter(|(_, c)| !c.head().is_some_and(|h| KEEP.contains(&h)))
        .map(|(i, _)| {
            let r = &spans[i];
            let start = text[..r.start].rfind('\n').filter(|s| text[*s..r.start].trim().is_empty()).unwrap_or(r.start);
            pcbc_kicad::patch::Edit::delete(start..r.end)
        })
        .collect();
    pcbc_kicad::patch::apply(text, &edits).map_err(|e| e.to_string())
}

/// The refilled board's fills, by zone uuid, and what the reader says of them. The board is read as `fills_only`
/// gives it, what a recording keeps, so a live run and its replay read one text, and only the zones' fills are taken
/// (everything else comes from the project's own file, since KiCad's save also changes formatting and order). Each
/// fact the reader gives there is the refill's (a zone it does not read keeps no copper in `with_fills`), so each is
/// given back, said of KiCad's refilled board, with the uuid of the zone it stands in and no span (a line its message
/// names is of the reduced text, a recording's `refilled.fills`); but the open outline, which `fills_only`, keeping no drawing, makes on every board (the outline is
/// the project's board's).
pub fn refilled(text: &str) -> Result<(Fills, Vec<Fact>), Box<Fact>> {
    let of_refill = |f: Fact| Fact { message: format!("KiCad's refilled board: {}", f.message), at: None, ..f };
    let reduced = fills_only(text).map_err(|e| Box::new(Fact::error("kicad.malformed", format!("KiCad's refilled board: {e}"))))?;
    let k = pcbc_kicad::pcb::read(&reduced, "refilled.kicad_pcb").map_err(|f| Box::new(of_refill(*f)))?;
    let tree = pcbc_kicad::parse(&reduced).map_err(|e| Box::new(Fact::error("kicad.malformed", e.to_string())))?;
    let spans = pcbc_kicad::sexp::spans(&reduced).map_err(|e| Box::new(Fact::error("kicad.malformed", e.to_string())))?;
    let line = |at: usize| 1 + reduced[..at].matches('\n').count() as u32;
    let zones: Vec<(u32, u32, String)> = tree
        .indexed_children(0)
        .into_iter()
        .filter(|(_, c)| c.head() == Some("zone"))
        .map(|(i, z)| (line(spans[i].start), line(spans[i].end), z.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string()))
        .collect();
    let facts = k
        .facts
        .into_iter()
        .filter(|f| f.code != "kicad.outline_open")
        .map(|mut f| {
            let at = f.at.as_ref().map_or(0, |s| s.line);
            if let Some((_, _, uuid)) = zones.iter().find(|(a, b, _)| (*a..=*b).contains(&at)) {
                f.message = format!("{} (zone {uuid})", f.message);
                f.items.push(uuid.clone());
            }
            of_refill(f)
        })
        .collect();
    let fills = k.zones.into_iter().filter(|z| z.rule_area.is_none()).filter_map(|z| Some((z.uuid?, z.fills))).collect();
    Ok((fills, facts))
}

/// The board with its zones' fills replaced by the refilled ones (a zone KiCad's board does not name keeps nothing:
/// KiCad's refill is the copper).
pub fn with_fills(k: &KicadBoard, fills: &Fills) -> KicadBoard {
    let mut out = k.clone();
    for z in out.zones.iter_mut().filter(|z| z.rule_area.is_none()) {
        z.fills = z.uuid.as_ref().and_then(|u| fills.get(u)).cloned().unwrap_or_default();
        z.filled = true;
    }
    out
}

/// The area of an island, mm² (the shoelace on nm, in i128).
pub fn area_mm2(pts: &[(i64, i64)]) -> f64 {
    let mut a: i128 = 0;
    for i in 0..pts.len() {
        let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
        a += p.0 as i128 * q.1 as i128 - q.0 as i128 * p.1 as i128;
    }
    (a.abs() as f64) / 2.0 / 1e12
}

/// One (net, layer)'s fill, saved and refilled.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FillRecord {
    pub net: String,
    pub layer: String,
    pub saved_mm2: f64,
    pub refilled_mm2: f64,
    pub stale: bool,
}

/// To 0.001, with no negative zero (an empty sum of f64 is -0.0).
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

/// Per (net, layer): the saved fill against KiCad's refill, compared exactly as multisets of nm point lists; a
/// difference is `arbiter.fill_stale`, with both areas.
pub fn fills(k: &KicadBoard, refilled: &Fills) -> (Vec<FillRecord>, Vec<Fact>) {
    type Key = (String, String);
    let mut saved: BTreeMap<Key, Vec<Vec<(i64, i64)>>> = BTreeMap::new();
    let mut fresh: BTreeMap<Key, Vec<Vec<(i64, i64)>>> = BTreeMap::new();
    for z in k.zones.iter().filter(|z| z.rule_area.is_none()) {
        let net = z.net.clone().unwrap_or_default();
        for f in &z.fills {
            saved.entry((net.clone(), f.layer.clone())).or_default().push(f.pts.clone());
        }
        for f in z.uuid.as_ref().and_then(|u| refilled.get(u)).into_iter().flatten() {
            fresh.entry((net.clone(), f.layer.clone())).or_default().push(f.pts.clone());
        }
    }
    let keys: BTreeSet<Key> = saved.keys().chain(fresh.keys()).cloned().collect();
    let (mut records, mut facts) = (Vec::new(), Vec::new());
    for key in keys {
        let mut a = saved.get(&key).cloned().unwrap_or_default();
        let mut b = fresh.get(&key).cloned().unwrap_or_default();
        a.sort();
        b.sort();
        let area = |v: &[Vec<(i64, i64)>]| v.iter().map(|p| area_mm2(p)).sum::<f64>();
        let (sa, ra) = (area(&a), area(&b));
        let stale = a != b;
        if stale {
            facts.push(
                Fact::warning(
                    "arbiter.fill_stale",
                    format!(
                        "the saved fill of {} on {} ({:.3} mm² in {} island(s)) is not KiCad's refill of the board under the compiled rules ({:.3} mm² in {})",
                        key.0,
                        key.1,
                        sa,
                        a.len(),
                        ra,
                        b.len()
                    ),
                )
                .items([key.0.clone(), key.1.clone()])
                .number("saved", Quantity { value: round3(sa), unit: Unit::Mm2 })
                .number("refilled", Quantity { value: round3(ra), unit: Unit::Mm2 }),
            );
        }
        records.push(FillRecord { net: key.0, layer: key.1, saved_mm2: round3(sa), refilled_mm2: round3(ra), stale });
    }
    (records, facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report whose canary is absent means KiCad dropped the rules file; with it, every other violation is a fact at
    /// KiCad's (the compiled) severity, the canary none.
    #[test]
    fn a_missing_canary_means_kicad_did_not_judge() {
        let without = br#"{"violations":[{"type":"clearance","severity":"error","description":"Clearance violation (rule 'x'; 0.1 mm)","items":[{"description":"Track [SW] on F.Cu","pos":{"x":1,"y":2},"uuid":"u1"},{"description":"Pad 1 [GND] of C1","pos":{"x":1.1,"y":2},"uuid":"u2"}]}],"unconnected_items":[],"schematic_parity":[]}"#;
        let d = drc(without, "b.kicad_pcb").unwrap();
        assert!(!d.judged && !d.counts.canary);
        assert_eq!(d.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["verify.rules_dropped", "verify.drc"]);
        let with = br#"{"violations":[{"type":"assertion_failure","severity":"warning","description":"Assertion failure (rule 'pcbc canary: KiCad checks 8 of 16 physics requirements here (0 are GAP); 8, and part proving, ratings and circuit needs, are judged only by Verify physics [physics 0123456789ab]')","items":[{"description":"Footprint C1","uuid":"c"}]},{"type":"clearance","severity":"error","description":"Clearance violation","items":[{"description":"Track [SW] on F.Cu","uuid":"u1"},{"description":"Pad 1 [GND] of C1","uuid":"u2"}]},{"type":"track_dangling","severity":"warning","description":"Track has unconnected end","items":[{"description":"Track [SW]","uuid":"u3"}]}],"unconnected_items":[{"type":"unconnected_items","severity":"error","description":"Missing connection","items":[{"description":"Pad 1 [SW]","uuid":"u4"}]}],"schematic_parity":[{"type":"net_conflict","severity":"error","description":"Pad net (SW) doesn't match net given by schematic (SWX)","items":[{"description":"Pad 1 [SW] of L1","uuid":"u5"}]}]}"#;
        let d = drc(with, "b.kicad_pcb").unwrap();
        assert!(d.judged);
        let got: Vec<(&str, bool)> = d.facts.iter().map(|f| (f.code.as_str(), f.is_error())).collect();
        assert_eq!(
            got,
            [("verify.drc", true), ("verify.drc", false), ("verify.sch_pcb", true), ("verify.unconnected", true)]
        );
        // A finding's items in one order, by their description: KiCad's own order changes from run to run.
        assert_eq!(d.facts[0].items, ["u2", "u1"]);
        assert_eq!(d.clearance_nets, BTreeSet::from(["GND".to_string(), "SW".to_string()]));
        assert_eq!(d.counts.drc, BTreeMap::from([("error:clearance".to_string(), 1), ("warning:track_dangling".to_string(), 1)]));
        assert_eq!(d.counts.sch_pcb["net_conflict"], 1);
    }

    /// A clearance item keeps its numbers and items, as KiCad writes them on c3_usb's J1 under the gate's rules:
    /// "clearance 0.1300 mm; actual 0.1000 mm" between B1A12 (GND) and B4A9 (VBUS), read after the rule's name, whose
    /// source text holds the words "clearance" and "actual" itself.
    #[test]
    fn a_clearance_item_keeps_its_numbers_and_items() {
        let r = br#"{"violations":[{"type":"assertion_failure","severity":"warning","description":"Assertion failure (rule 'pcbc canary: KiCad checks 8 of 16 physics requirements here (0 are GAP); 8, and part proving, ratings and circuit needs, are judged only by Verify physics [physics 0123456789ab]')","items":[{"description":"Footprint C1","uuid":"c"}]},{"type":"clearance","severity":"error","description":"Clearance violation (rule 'pcbc pins of one part on GND and VBUS: clearance>=0.13mm [IPC-2221C Table 6-1 A7, a clearance 0.13 mm; actual voltage 5 V]' clearance 0.1300 mm; actual 0.1000 mm)","items":[{"description":"Pad B1A12 [GND] of J1 on F.Cu","uuid":"p1"},{"description":"Pad B4A9 [VBUS] of J1 on F.Cu","uuid":"p2"}]}],"unconnected_items":[],"schematic_parity":[]}"#;
        let d = drc(r, "b.kicad_pcb").unwrap();
        assert_eq!(d.clearances.len(), 1);
        let c = &d.clearances[0];
        assert_eq!((c.nets.clone(), c.required_mm, c.actual_mm, c.uuids.clone()), (vec!["GND".to_string(), "VBUS".to_string()], Some(0.13), Some(0.1), vec!["p1".to_string(), "p2".to_string()]));
    }

    #[test]
    fn a_stable_output_drops_the_runs_time_and_directory() {
        let a = br#"{"date":"2026-11-12T01:00:00","violations":[]}"#;
        let b = br#"{"date":"2026-11-12T02:00:00","violations":[]}"#;
        assert_eq!(stable("drc.json", a).unwrap(), stable("drc.json", b).unwrap());
        let n1 = "(export (version \"E\")\n\t(design\n\t\t(source \"/tmp/a/x.kicad_sch\")\n\t\t(date \"1\")\n\t\t(tool \"Eeschema 10.0.6\"))\n\t(nets))\n";
        let n2 = n1.replace("/tmp/a/", "/tmp/b/").replace("\"1\"", "\"2\"");
        assert_eq!(stable("netlist.net", n1.as_bytes()).unwrap(), stable("netlist.net", n2.as_bytes()).unwrap());
        assert!(String::from_utf8(stable("netlist.net", n1.as_bytes()).unwrap()).unwrap().contains("Eeschema 10.0.6"));
    }

    /// A finding without KiCad's type, severity or description, or of a severity KiCad does not write, means the report
    /// is not KiCad's form: the report is an error and is not read, so no finding is ever read at a milder severity.
    #[test]
    fn a_report_not_in_kicads_form_is_not_read() {
        let canary = r#"{"type":"assertion_failure","severity":"warning","description":"Assertion failure (rule 'pcbc canary: KiCad checks 8 of 16 physics requirements here (0 are GAP); 8, and part proving, ratings and circuit needs, are judged only by Verify physics [physics 0123456789ab]')","items":[]}"#;
        for bad in [
            r#"{"type":"clearance","description":"Clearance violation","items":[]}"#,
            r#"{"severity":"error","description":"Clearance violation","items":[]}"#,
            r#"{"type":"clearance","severity":"error","items":[]}"#,
            r#"{"type":"clearance","severity":"fatal","description":"Clearance violation","items":[]}"#,
        ] {
            let report = format!(r#"{{"violations":[{canary},{bad}],"unconnected_items":[],"schematic_parity":[]}}"#);
            let f = drc(report.as_bytes(), "b.kicad_pcb").err().unwrap_or_else(|| panic!("{bad}: read"));
            assert_eq!(f.code, "ext.failed", "{bad}");
            let erc_report = format!(r#"{{"sheets":[{{"violations":[{bad}]}}]}}"#);
            assert_eq!(erc(erc_report.as_bytes(), &mut Counts::default()).err().unwrap().code, "ext.failed", "{bad}");
        }
        assert_eq!(drc(br#"{"violations":[],"schematic_parity":[{"type":"net_conflict","severity":"error","description":"x"}]}"#, "b").unwrap().facts.len(), 2);
    }

    /// An output that does not read in its form has no stable form: its hash is never of the raw bytes.
    #[test]
    fn an_output_that_does_not_read_has_no_stable_form() {
        assert!(stable("drc.json", b"{not json").is_err());
        assert!(stable("netlist.net", b"(export (design").is_err());
        assert!(stable("refilled.kicad_pcb", b"(kicad_pcb (zone").is_err());
        assert!(fills_only("(kicad_pcb (zone").is_err());
        assert!(stable("notes.txt", b"x").is_err());
    }

    #[test]
    fn an_area_is_the_shoelace_on_nm() {
        assert_eq!(area_mm2(&[(0, 0), (2_000_000, 0), (2_000_000, 1_500_000), (0, 1_500_000)]), 3.0);
    }
}
