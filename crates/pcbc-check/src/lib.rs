//! `pcbc check`: what is wrong with a design before anything is placed (docs/rust-architecture.md §10).
//!
//! Four families, each a pure function of the design: the circuit (bindings, references, nets), the part library
//! (the pin → pad map, assembly numbers), the spec (subjects resolve; one home per property; every input a physics
//! number needs is present, direction §0.3), and grounds (the netlist-only bridge rules). Then every requirement
//! property gets its verdict: `not_checked` naming the stage that will judge it, or the input that is missing.

mod circuit;
mod codes;
mod grounds;
mod spec;
mod topology;
mod verdicts;

pub use codes::{explain, CODES};
use pcbc_model::{Design, Fact, Severity, Verdict};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Summary {
    pub parts: usize,
    pub instances: usize,
    pub nets: usize,
    pub requirements: usize,
    pub errors: usize,
    pub warnings: usize,
    pub notes: usize,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub ok: bool,
    pub summary: Summary,
    pub facts: Vec<Fact>,
    pub verdicts: Vec<Verdict>,
}

pub fn check(design: &Design) -> Report {
    let mut facts: Vec<Fact> = design.load_facts.clone();
    // A board that stopped loading is a prefix of itself: what it has not reached yet is not missing, so only the
    // fact that stopped it (and what was recorded before it) is reported.
    let finished = !facts.iter().any(|f| f.code.starts_with("load."));
    let verdicts = if finished {
        circuit::check(design, &mut facts);
        spec::check(design, &mut facts);
        topology::check(design, &mut facts);
        grounds::check(design, &mut facts);
        verdicts::of(design, &facts)
    } else {
        Vec::new()
    };
    facts.sort_by(|a, b| {
        (a.severity, a.at.as_ref().map(|s| (&s.file, s.line)), &a.code).cmp(&(
            b.severity,
            b.at.as_ref().map(|s| (&s.file, s.line)),
            &b.code,
        ))
    });
    let count = |s: Severity| facts.iter().filter(|f| f.severity == s).count();
    let summary = Summary {
        parts: design.library.len(),
        instances: design.instances.len(),
        nets: design.nets.len(),
        requirements: design.spec.len(),
        errors: count(Severity::Error),
        warnings: count(Severity::Warning),
        notes: count(Severity::Note),
    };
    Report { ok: summary.errors == 0, summary, facts, verdicts }
}

/// The net a `REF.PIN` lands on, and the pin it resolved to: by pin name first, else by pad number.
pub(crate) fn resolve<'d>(
    design: &'d Design,
    pad: &pcbc_model::PadRef,
) -> Result<(&'d pcbc_model::Instance, &'d pcbc_model::Pin), String> {
    let inst = design.instance(&pad.part).ok_or_else(|| format!("{pad}: no part {} on this board", pad.part))?;
    let part = design.part(&inst.part).ok_or_else(|| format!("{pad}: part {} has no library entry", pad.part))?;
    let pin = part
        .resolve(&pad.pin)
        .ok_or_else(|| format!("{pad}: {} ({}) has no pin or pad {}", pad.part, part.name, pad.pin))?;
    Ok((inst, pin))
}

#[cfg(test)]
mod tests;
