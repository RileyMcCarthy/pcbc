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
pub use pcbc_physics as physics;
mod pins;
mod ratings;
mod stack;
mod voltage;
mod widths;

use pcbc_model::compiled::{Compiled, Outcome};
use pcbc_model::num::Quantity;
use pcbc_model::verdict::Measure;
use pcbc_model::{Design, Fact, Keep, Property, ReqBody, Requirement, Stage, Status, Subject, Verdict};
use std::collections::BTreeSet;

/// What check could not judge: requirements that do not resolve, and (requirement, property) pairs check stopped at
/// stage `spec` (a missing input such as a current's temperature rise).
pub struct Blocked {
    unresolved: BTreeSet<String>,
    at_spec: BTreeSet<(String, Property)>,
}

impl Blocked {
    pub fn new(verdicts: &[Verdict], unresolved: &[String]) -> Self {
        Blocked {
            unresolved: unresolved.iter().cloned().collect(),
            at_spec: verdicts.iter().filter(|v| v.stage == Stage::Spec).map(|v| (v.req.clone(), v.property)).collect(),
        }
    }

    pub(crate) fn any(&self, r: &Requirement) -> bool {
        self.unresolved.contains(&r.id)
    }

    pub(crate) fn property(&self, r: &Requirement, property: Property) -> bool {
        self.at_spec.contains(&(r.id.clone(), property))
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
    let clearances = clearances::derive(design, &stack, &volts, &mut facts);
    let p = paths::derive(design, &stack, &merged, &blocked, &mut facts);
    let mut lines = p.lines;
    lines.extend(lines::pairs(&stack, &board.environment, &merged, &blocked, &volts, &mut facts));
    let timing = lines::timing(&stack, &merged, &blocked, &lines);
    let ratings = ratings::check(design, &volts, &p.paths, &mut facts);
    let pin_spacing = pins::check(design, &volts, &mut facts);
    let rails = rail_budgets(&merged);
    facts.extend(kicad_pairs(&merged));
    let compiled = Compiled {
        width_standard: board.fab.width_standard,
        width_standard_source: board.fab.width_standard_source.clone(),
        nets: volts.nets.clone(),
        clearances,
        paths: p.paths,
        lines,
        timing,
        ratings,
        pin_spacing,
        rails,
    };
    let verdicts = refine(&merged, verdicts, &compiled);
    Some(Output { compiled, facts, verdicts })
}

/// `pair.kicad_unrecognised` for each Pair whose nets KiCad would not read as one pair, in either order
/// (`pcbc_model::pairs::dp_member`, KiCad's `MatchDpSuffix`).
pub fn kicad_pairs(merged: &[Requirement]) -> Vec<Fact> {
    let reads = |a: &str, b: &str| pcbc_model::pairs::dp_member(a).is_some_and(|(_, partner)| partner == b);
    merged
        .iter()
        .filter_map(|r| match (&r.subject, &r.body) {
            (Subject::Pair { p, n }, ReqBody::Pair { .. }) if !(reads(p, n) && reads(n, p)) => Some(
                Fact::warning(
                    "pair.kicad_unrecognised",
                    format!("{}: KiCad does not read {p} and {n} as one differential pair, so its pair router and pair checks do not see it; verify judges the pair either way", r.id),
                )
                .req(&r.id)
                .at(Some(r.at.clone()))
                .items([p.clone(), n.clone()]),
            ),
            _ => None,
        })
        .collect()
}

/// Each rail's decoupling-loop budget, L <= dV dt / dI: `transient_mv · step_ns / (1000 · step_a)` nH (mV · ns / A is
/// 1e-12 H = 1e-3 nH). The voltage is the transient's one-sided excursion during the load step, never the steady
/// ripple (refutation round 4: V = L di/dt is the step's droop). A field the rail does not give leaves it not derived,
/// naming it (`rail.partial` warned at check).
pub fn rail_budgets(merged: &[Requirement]) -> Vec<pcbc_model::compiled::CompiledRail> {
    use pcbc_model::compiled::{CompiledRail, Derived, Input};
    let mut out = Vec::new();
    for r in merged {
        let (ReqBody::Rail { transient_mv, step_a, step_ns, .. }, Subject::Rail { net }) = (&r.body, &r.subject) else {
            continue;
        };
        let missing: Vec<&str> = [("Rail(transient_mv=)", transient_mv), ("Rail(step_a=)", step_a), ("Rail(step_ns=)", step_ns)]
            .into_iter()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k)
            .collect();
        let loop_max_nh = match (transient_mv, step_a, step_ns) {
            (Some(v), Some(i), Some(t)) => {
                let from = |n: &pcbc_model::Num| match &n.source {
                    pcbc_model::Source::Written { cite } => format!("{}: {}", r.id, cite.clone().unwrap_or_default()),
                    other => format!("{other:?}"),
                };
                Outcome::Derived(Derived::new(
                    v.value * t.value / (1000.0 * i.value),
                    pcbc_model::Unit::NH,
                    "L <= dV dt / dI (V = L di/dt): transient_mv · step_ns / (1000 · step_a)",
                    vec![
                        Input::new("transient_mv", v.value, pcbc_model::Unit::MV, from(v)),
                        Input::new("step_ns", t.value, pcbc_model::Unit::Ns, from(t)),
                        Input::new("step_a", i.value, pcbc_model::Unit::A, from(i)),
                    ],
                ).note("the whole step is held to each loop: a load pin's share of it is not declared"))
            }
            _ => Outcome::missing(&missing, "the decoupling-loop budget needs the rail's transient excursion and its load step"),
        };
        out.push(CompiledRail { req: r.id.clone(), net: net.clone(), loop_max_nh });
    }
    out
}

fn q(value: f64, unit: pcbc_model::Unit) -> Option<Quantity> {
    Some(Quantity { value, unit })
}

/// A limit compile derives, kept on the side its property keeps.
fn measure(name: String, limit: Option<Quantity>, keep: Keep) -> Measure {
    Measure::new(name, None, limit).keeps(keep)
}

fn missing_text<'a>(outcomes: impl IntoIterator<Item = &'a Outcome>) -> Option<String> {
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

/// What compile adds to one verdict: the limits it derived, and what it could not derive. Both can be present: a
/// requirement with some of its numbers derived is not judged on those alone, so `missing` still stops it.
#[derive(Default)]
struct Refined {
    evidence: Vec<Measure>,
    missing: Option<String>,
    /// What the verdict must also say (the layers only openEMS judges).
    also: Option<String>,
}

/// The largest of the derived outcomes, named; " of those derived" when some are not.
fn largest(what: &str, all: &[&Outcome]) -> Option<Measure> {
    let worst =
        all.iter().filter_map(|o| o.derived()).map(|d| (d.value, d.unit)).reduce(|a, b| if b.0 > a.0 { b } else { a });
    let not = all.iter().filter(|o| o.derived().is_none()).count();
    worst.map(|(w, unit)| {
        let name = if not == 0 {
            what.to_string()
        } else {
            format!("{what}, of those derived ({not} of {} not derived)", all.len())
        };
        measure(name, q(w, unit), Keep::AtLeast)
    })
}

/// The clearance compile derives for a net (§37.18: no verdict carries it, KiCad's DRC holds it by the rules Sync
/// writes): the largest to another net on external and on internal copper, each a measure with its limit, and why any
/// is not derived.
pub fn clearance_limits(net: &str, c: &Compiled) -> (Vec<Measure>, Option<String>) {
    let r = clearance(net, c);
    (r.evidence, r.missing)
}

fn clearance(net: &str, c: &Compiled) -> Refined {
    let rows: Vec<_> = c.clearances.iter().filter(|r| r.a.iter().chain(&r.b).any(|n| n == net)).collect();
    if rows.is_empty() {
        return Refined { missing: Some(format!("{net} has no other net to keep clear of")), ..Refined::default() };
    }
    let external: Vec<&Outcome> = rows.iter().map(|r| &r.external).collect();
    let internal: Vec<&Outcome> = rows.iter().filter_map(|r| r.internal.as_ref()).collect();
    let mut out = Refined::default();
    out.evidence.extend(largest("largest clearance to another net, external copper", &external));
    out.evidence.extend(largest("largest clearance to another net, internal copper", &internal));
    out.missing = missing_text(external.iter().chain(&internal).copied());
    out
}

fn current(req: &Requirement, c: &Compiled) -> Option<Refined> {
    let p = c.paths.iter().find(|p| p.req == req.id)?;
    let mut out = Refined::default();
    let mut outs: Vec<&Outcome> = Vec::new();
    for l in &p.links {
        for lw in &l.layers {
            if let Some(w) = lw.width.as_ref() {
                match w {
                    Outcome::Derived(w) => out.evidence.push(measure(
                        format!("{}{} -> {} width on {}", if l.lead { "lead " } else { "" }, l.from, l.to, lw.layer),
                        q(w.value, w.unit),
                        Keep::AtLeast,
                    )),
                    o => outs.push(o),
                }
            }
            outs.extend(lw.current.iter());
        }
        if let Some(n) = &l.vias_per_change {
            out.evidence.push(measure(format!("{} -> {} vias per layer change", l.from, l.to), q(n.value, n.unit), Keep::AtLeast));
        }
    }
    out.missing = missing_text(outs);
    Some(out)
}

fn impedance(req: &Requirement, c: &Compiled) -> Refined {
    let (em, ls): (Vec<&pcbc_model::compiled::CompiledLine>, Vec<_>) =
        c.lines.iter().filter(|l| l.req == req.id).partition(|l| l.em_check);
    let mut out = Refined::default();
    for l in &ls {
        if let Some(d) = l.width.derived() {
            out.evidence
                .push(measure(format!("{} width on {} ({})", l.structure, l.layer, l.z_target), q(d.value, d.unit), Keep::Near));
        }
    }
    out.missing = missing_text(ls.iter().map(|l| &l.width));
    if out.evidence.is_empty() && out.missing.is_none() && em.is_empty() {
        out.missing = Some("no layer it may run on has a closed form".into());
    }
    if !em.is_empty() {
        out.also = Some(format!(
            "openEMS must judge it on {} at validation (em_layers=: pcbc derives no width there)",
            em.iter().map(|l| l.layer.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    out
}

/// Check's verdicts, each with what compile derived for it. The match is on every property, so a property check's
/// plan adds is a compile error here until this says what compile does for it.
fn refine(merged: &[Requirement], verdicts: &[Verdict], c: &Compiled) -> Vec<Verdict> {
    verdicts
        .iter()
        .map(|v| {
            let mut v = v.clone();
            // Stopped by check (spec), already not derived (compile), or judged: nothing for compile to add.
            if matches!(v.stage, Stage::Spec | Stage::Compile) || v.status != Status::NotChecked {
                return v;
            }
            let Some(req) = merged.iter().find(|r| r.id == v.req) else { return v };
            let refined = match v.property {
                Property::Current => {
                    if let Some(p) = c.paths.iter().find(|p| p.req == req.id) {
                        if let Some(layer) = &p.pour {
                            v.reason = format!("the {} pour on {layer} is the copper between its stations: no width is derived; its DC drop is judged at verify by padne", p.net);
                            return v;
                        }
                    }
                    match current(req, c) {
                        Some(r) => r,
                        None => return v,
                    }
                }
                Property::Impedance => impedance(req, c),
                Property::Skew => match c.timing.iter().find(|t| t.req == req.id) {
                    Some(t) => match &t.length {
                        Outcome::Derived(d) if t.one_velocity => Refined {
                            evidence: vec![measure(format!("skew {} ps as length", t.skew_ps), q(d.value, d.unit), Keep::AtMost)],
                            ..Refined::default()
                        },
                        Outcome::Derived(d) => {
                            v.reason = format!(
                                "{}; the members may differ in velocity (another layer or width), so the skew is judged as time at verify, the length only where they share one",
                                v.reason
                            );
                            Refined {
                                evidence: vec![measure(
                                    format!("skew {} ps as length, for members of one velocity", t.skew_ps),
                                    q(d.value, d.unit),
                                    Keep::AtMost,
                                )],
                                ..Refined::default()
                            }
                        }
                        o => Refined { missing: missing_text([o]), ..Refined::default() },
                    },
                    None => return v,
                },
                // Check stops this at stage compile itself (the limit is not derived yet); it never reaches here.
                Property::Capacitance => return v,
                // What KiCad's DRC holds (`pcbc_check::drc_holds`): check gives it no verdict (§37.18).
                Property::Clearance | Property::Creepage | Property::Separation => return v,
                // The requirement's own number is the limit the later stage holds: compile derives nothing for it.
                Property::Edge
                | Property::Span
                | Property::Noise
                | Property::Tolerance
                | Property::Ripple
                | Property::Transient
                | Property::Topology
                | Property::Length
                | Property::Vias
                | Property::Uncoupled
                | Property::Inductance
                | Property::Thermal
                | Property::Under
                | Property::Statement => return v,
            };
            let had = !refined.evidence.is_empty();
            v.evidence = refined.evidence;
            match refined.missing {
                Some(why) => {
                    v.stage = Stage::Compile;
                    v.reason = if had {
                        format!("not derived: {why}; the evidence is only the limits compile did derive")
                    } else {
                        format!("not derived: {why}")
                    };
                }
                None if had => v.reason = format!("{}; compile derived the limits (evidence)", v.reason),
                None => {}
            }
            if let Some(also) = refined.also {
                v.reason = format!("{}; {also}", v.reason);
            }
            v
        })
        .collect()
}
