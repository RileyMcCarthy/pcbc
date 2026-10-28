//! `pcbc compile`: the requirements and the fab profile → every number the later stages need, each with its
//! derivation (docs/rust-architecture.md §2, §12). Pure: a function of the design and of check's verdicts.
//!
//! What it derives: every net's voltage range (`voltage`), the clearance between every pair of voltage classes
//! (`clearances`), each Path link's width per layer and its vias, and the tee leads of multi-pad stations (`paths`),
//! single-ended and differential impedance geometry (`widths`, `lines`), skew budgets as lengths (`lines`), and each
//! part's ratings against the circuit (`ratings`). A number it cannot derive is `Outcome::NotDerived`, naming the
//! missing input, and the requirement's verdict says `not_checked` at stage `compile` with it.

mod clearances;
mod lines;
mod paths;
pub mod physics;
mod ratings;
mod stack;
mod voltage;
mod widths;

use pcbc_model::compiled::{Compiled, Outcome};
use pcbc_model::num::Quantity;
use pcbc_model::verdict::Measure;
use pcbc_model::{Design, Fact, ReqBody, Requirement, Status, Subject, Verdict};
use std::collections::BTreeSet;

/// What check could not judge: requirements that do not resolve, and (requirement, property) pairs check stopped at
/// stage `spec` (a missing input such as a current's temperature rise).
pub struct Blocked {
    unresolved: BTreeSet<String>,
    at_spec: BTreeSet<(String, String)>,
}

impl Blocked {
    pub fn new(verdicts: &[Verdict], unresolved: &[String]) -> Self {
        Blocked {
            unresolved: unresolved.iter().cloned().collect(),
            at_spec: verdicts
                .iter()
                .filter(|v| v.stage == "spec")
                .map(|v| (v.req.clone(), v.property.clone()))
                .collect(),
        }
    }

    pub(crate) fn any(&self, r: &Requirement) -> bool {
        self.unresolved.contains(&r.id)
    }

    pub(crate) fn property(&self, r: &Requirement, property: &str) -> bool {
        self.at_spec.contains(&(r.id.clone(), property.to_string()))
    }
}

/// A fact about one requirement: its line, subject, call chain and id.
pub(crate) fn on(req: &Requirement, f: Fact) -> Fact {
    f.at(Some(req.at.clone())).subject(req.subject.clone()).trace(req.trace.clone()).req(&req.id)
}

pub struct Output {
    pub compiled: Compiled,
    /// What compile found: nets with no voltage, a current an impedance width cannot carry, a rating exceeded.
    pub facts: Vec<Fact>,
    /// Check's verdicts with what compile derived for each: the limits as evidence, or `not_checked` at stage
    /// `compile` naming the missing input.
    pub verdicts: Vec<Verdict>,
}

/// Compile a design. None when it has no `Board()` (check's `board.missing` says so): nothing is sized without a fab.
pub fn compile(design: &Design, verdicts: &[Verdict], unresolved: &[String]) -> Option<Output> {
    let board = design.board.as_ref()?;
    let merged = pcbc_model::merged(&design.spec);
    let blocked = Blocked::new(verdicts, unresolved);
    let stack = stack::Stack::new(&board.fab, &design.planes);
    let mut facts = Vec::new();
    let volts = voltage::derive(design, &merged, &mut facts);
    let clearances = clearances::derive(design, &stack, &volts.ranges);
    let p = paths::derive(design, &stack, &merged, &blocked, &mut facts);
    let mut lines = p.lines;
    lines.extend(lines::pairs(&stack, &merged, &blocked, &volts.ranges, &mut facts));
    let timing = lines::timing(&stack, &merged, &blocked);
    let ratings = ratings::check(design, &volts.certain, &volts.ranges, &p.paths, &mut facts);
    let compiled = Compiled {
        width_standard: board.fab.width_standard,
        width_standard_source: board.fab.width_standard_source.clone(),
        nets: volts.nets,
        clearances,
        paths: p.paths,
        lines,
        timing,
        ratings,
    };
    let verdicts = refine(&merged, verdicts, &compiled);
    Some(Output { compiled, facts, verdicts })
}

fn q(value: f64, unit: pcbc_model::Unit) -> Option<Quantity> {
    Some(Quantity { value, unit })
}

fn measure(name: String, limit: Option<Quantity>) -> Measure {
    Measure { name, measured: None, limit, at: None }
}

fn missing_text(outcomes: &[&Outcome]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for o in outcomes {
        if let Outcome::NotDerived { missing, reason } = o {
            let m =
                if missing.is_empty() { reason.clone() } else { format!("missing {} ({reason})", missing.join(", ")) };
            if !parts.contains(&m) {
                parts.push(m);
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Check's verdicts, each with what compile derived for it.
fn refine(merged: &[Requirement], verdicts: &[Verdict], c: &Compiled) -> Vec<Verdict> {
    verdicts
        .iter()
        .map(|v| {
            let mut v = v.clone();
            if v.stage == "spec" || v.status != Status::NotChecked {
                return v;
            }
            let Some(req) = merged.iter().find(|r| r.id == v.req) else { return v };
            let mut evidence: Vec<Measure> = Vec::new();
            let mut not_derived: Option<String> = None;
            match (&req.body, v.property.as_str()) {
                (ReqBody::NetReq { .. } | ReqBody::Rail { .. }, "clearance") => {
                    let net = match &req.subject {
                        Subject::Net { net } | Subject::Rail { net } => net.as_str(),
                        _ => "",
                    };
                    let rows: Vec<_> =
                        c.clearances.iter().filter(|r| r.a.iter().chain(&r.b).any(|n| n == net)).collect();
                    let mut outcomes: Vec<&Outcome> = Vec::new();
                    for (side, pick) in [("external", 0), ("internal", 1)] {
                        let all: Vec<&Outcome> = rows
                            .iter()
                            .filter_map(|r| if pick == 0 { Some(&r.external) } else { r.internal.as_ref() })
                            .collect();
                        let worst = all.iter().filter_map(|o| o.derived()).map(|d| d.value).reduce(f64::max);
                        if let Some(w) = worst {
                            evidence.push(measure(format!("largest clearance to another net, {side} copper"), q(w, pcbc_model::Unit::Mm)));
                        }
                        outcomes.extend(all);
                    }
                    if evidence.is_empty() {
                        not_derived = missing_text(&outcomes).or_else(|| Some(format!("{net} has no other net to keep clear of")));
                    }
                }
                (ReqBody::Path { .. }, "current") => {
                    if let Some(p) = c.paths.iter().find(|p| p.req == req.id) {
                        if let Some(layer) = &p.pour {
                            v.reason = format!("the {} pour on {layer} is the copper between its stations: no width is derived; its DC drop is judged at verify by padne", p.net);
                            return v;
                        }
                        let mut outs: Vec<&Outcome> = Vec::new();
                        for l in &p.links {
                            for lw in &l.layers {
                                if let Some(w) = &lw.width {
                                    evidence.push(measure(
                                        format!("{}{} -> {} width on {}", if l.lead { "lead " } else { "" }, l.from, l.to, lw.layer),
                                        q(w.value, w.unit),
                                    ));
                                }
                                outs.extend(lw.current.iter());
                            }
                            if let Some(n) = &l.vias_per_change {
                                evidence.push(measure(format!("{} -> {} vias per layer change", l.from, l.to), q(n.value, n.unit)));
                            }
                        }
                        if evidence.is_empty() {
                            not_derived = missing_text(&outs);
                        }
                    }
                }
                (ReqBody::Path { .. } | ReqBody::Pair { .. }, "impedance") => {
                    let ls: Vec<_> = c.lines.iter().filter(|l| l.req == req.id).collect();
                    for l in &ls {
                        if let Some(d) = l.width.derived() {
                            evidence.push(measure(format!("{} width on {} ({})", l.structure, l.layer, l.z_target), q(d.value, d.unit)));
                        }
                    }
                    if evidence.is_empty() {
                        not_derived = missing_text(&ls.iter().map(|l| &l.width).collect::<Vec<_>>())
                            .or_else(|| Some("no layer it may run on has a closed form".into()));
                    }
                }
                (ReqBody::Pair { .. } | ReqBody::Bus { .. }, "skew") => {
                    if let Some(t) = c.timing.iter().find(|t| t.req == req.id) {
                        match &t.length {
                            Outcome::Derived(d) => evidence.push(measure(format!("skew {} ps as length", t.skew_ps), q(d.value, d.unit))),
                            o => not_derived = missing_text(&[o]),
                        }
                    }
                }
                _ => return v,
            }
            if let Some(why) = not_derived {
                v.stage = "compile".into();
                v.reason = format!("not derived: {why}");
            } else if !evidence.is_empty() {
                v.reason = format!("{}; compile derived the limits (evidence)", v.reason);
                v.evidence = evidence;
            }
            v
        })
        .collect()
}
