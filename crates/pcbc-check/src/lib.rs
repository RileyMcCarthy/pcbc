//! `pcbc check`: what is wrong with a design before anything is placed (docs/rust-architecture.md §10).
//!
//! Five families, each a pure function of the design: the circuit (bindings, references, nets), the part library
//! (the pin → pad map, assembly numbers, declared symmetry), the spec (subjects resolve; one home per property; every
//! input a physics number needs is present, direction §0.3), the netlist rules of paths, loops, lands and pairs, and
//! grounds (the netlist-only bridge rules). Then every requirement gets its verdicts: `not_checked` naming the stage
//! that will judge each property, or the fact (a missing input, a subject that does not resolve) that blocks it.

pub mod assemble;
mod circuit;
pub mod closure;
mod grounds;
pub mod init;
mod library;
mod paths;
pub mod record;
mod spec;
mod topology;
mod verdicts;

pub use pcbc_model::codes::{explain, CODES};
pub use verdicts::drc_holds;
use pcbc_model::{Design, Fact, Instance, Net, PadRef, PartDef, Pin, Plane, Requirement, Severity, Verdict};
use serde::Serialize;
use std::collections::BTreeMap;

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
    /// Each part's registration against JLC's footprint for its LCSC number (direction §4d), in library order.
    pub registrations: Vec<pcbc_model::Registration>,
    /// Requirements whose subject does not resolve, that name a part with no entry, or that say what they may not:
    /// nothing is derived for them.
    pub unresolved: Vec<String>,
}

/// The design, looked up by name: built once per check, so every rule is a map lookup and not a scan of the design
/// (a check is linear in the board, not quadratic).
pub(crate) struct Index<'d> {
    pub design: &'d Design,
    nets: BTreeMap<&'d str, &'d Net>,
    parts: BTreeMap<&'d str, &'d PartDef>,
    instances: BTreeMap<&'d str, &'d Instance>,
    /// Every pad bound to a net, as `REF.PAD`, in instance order.
    pads_on: BTreeMap<&'d str, Vec<String>>,
    planes: BTreeMap<&'d str, &'d Plane>,
    /// Each net's NetReq statements, in file order, and the nets a Rail() names.
    netreqs: BTreeMap<&'d str, Vec<&'d Requirement>>,
    rails: std::collections::BTreeSet<&'d str>,
    /// The spec with the statements of one kind on one subject merged (`pcbc_model::merged`): what completeness and
    /// verdicts judge.
    pub merged: Vec<Requirement>,
    /// The design is the sheet's (`assemble`): its statements were resolved against the sheet there, so check does
    /// not resolve them again, and every library entry is the project's.
    pub sheet: bool,
}

impl<'d> Index<'d> {
    pub fn new(design: &'d Design) -> Self {
        let mut parts = BTreeMap::new();
        for p in &design.library {
            parts.entry(p.key.as_str()).or_insert(p);
        }
        let mut instances = BTreeMap::new();
        let mut pads_on: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for inst in &design.instances {
            instances.entry(inst.reference.as_str()).or_insert(inst);
            let Some(part) = parts.get(inst.part.as_str()) else { continue };
            for (pin, net) in &inst.pins {
                if let Some(p) = part.pin(pin) {
                    pads_on
                        .entry(net.as_str())
                        .or_default()
                        .extend(p.pads.iter().map(|n| format!("{}.{n}", inst.reference)));
                }
            }
        }
        let mut nets = BTreeMap::new();
        for n in &design.nets {
            nets.entry(n.name.as_str()).or_insert(n);
        }
        let mut planes = BTreeMap::new();
        for p in &design.planes {
            planes.entry(p.net.as_str()).or_insert(p);
        }
        let mut netreqs: BTreeMap<&str, Vec<&Requirement>> = BTreeMap::new();
        let mut rails = std::collections::BTreeSet::new();
        for r in &design.spec {
            match &r.subject {
                pcbc_model::Subject::Net { net } => netreqs.entry(net.as_str()).or_default().push(r),
                pcbc_model::Subject::Rail { net } => {
                    rails.insert(net.as_str());
                }
                _ => {}
            }
        }
        let merged = pcbc_model::merged(&design.spec);
        Index { design, nets, parts, instances, pads_on, planes, netreqs, rails, merged, sheet: false }
    }

    /// The index of a design `assemble` made of the sheet.
    pub fn of_sheet(design: &'d Design) -> Self {
        Index { sheet: true, ..Index::new(design) }
    }

    pub fn net(&self, name: &str) -> Option<&'d Net> {
        self.nets.get(name).copied()
    }

    pub fn part(&self, key: &str) -> Option<&'d PartDef> {
        self.parts.get(key).copied()
    }

    pub fn instance(&self, reference: &str) -> Option<&'d Instance> {
        self.instances.get(reference).copied()
    }

    pub fn pads_on(&self, net: &str) -> &[String] {
        self.pads_on.get(net).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn netreqs(&self, net: &str) -> &[&'d Requirement] {
        self.netreqs.get(net).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn has_rail(&self, net: &str) -> bool {
        self.rails.contains(net)
    }

    /// The layer a net is poured on, if it is.
    pub fn plane(&self, net: &str) -> Option<&'d Plane> {
        self.planes.get(net).copied()
    }

    /// The instance, part and pin a `REF.X` names: `X` a pin name, else the pin that owns pad number `X`. A token
    /// that is one pin's name and another pin's pad number is refused: the two readings land on different pins.
    pub fn resolve(&self, pad: &PadRef) -> Result<Resolved<'d>, Box<Fact>> {
        let unknown = |m: String| Box::new(Fact::error("spec.unknown_pad", m));
        let inst =
            self.instance(&pad.part).ok_or_else(|| unknown(format!("{pad}: no part {} on this board", pad.part)))?;
        let part =
            self.part(&inst.part).ok_or_else(|| unknown(format!("{pad}: part {} has no library entry", pad.part)))?;
        let by_name = part.pin(&pad.pin);
        let by_pad = part.pins.iter().find(|p| p.pads.iter().any(|n| n == &pad.pin));
        match (by_name, by_pad) {
            (Some(a), Some(b)) if a.name != b.name => Err(Box::new(Fact::error(
                "spec.ambiguous_pin",
                format!(
                    "{pad}: {} is the name of pin {} (pads {}) and the number of a pad of pin {}; name the pin, or the pad by a name no pin has",
                    pad.pin,
                    a.name,
                    a.pads.join(", "),
                    b.name
                ),
            ))),
            (Some(pin), _) | (None, Some(pin)) => Ok(Resolved { inst, pin, by_pad: by_name.is_none() }),
            (None, None) => Err(unknown(format!("{pad}: {} ({}) has no pin or pad {}", pad.part, part.name, pad.pin))),
        }
    }

    /// The pads one station names, as `REF.PAD`, sorted (`Design::station_pads`, which compile reads too).
    pub fn station_pads(&self, pad: &PadRef) -> Vec<String> {
        self.design.station_pads(pad)
    }
}

/// What a `REF.X` resolved to.
pub(crate) struct Resolved<'d> {
    pub inst: &'d Instance,
    pub pin: &'d Pin,
    /// `X` was a pad number, not a pin name.
    pub by_pad: bool,
}

/// Sort facts into the one order every report uses: severity, then file and line, then code.
pub fn sort_facts(facts: &mut [Fact]) {
    facts.sort_by(|a, b| {
        (a.severity, a.at.as_ref().map(|s| (&s.file, s.line)), &a.code).cmp(&(
            b.severity,
            b.at.as_ref().map(|s| (&s.file, s.line)),
            &b.code,
        ))
    });
}

/// A fact about one requirement: its line, subject, call chain and id.
pub(crate) fn on(req: &Requirement, f: Fact) -> Fact {
    f.at(Some(req.at.clone())).subject(req.subject.clone()).trace(req.trace.clone()).req(&req.id)
}

/// The facts about what the schematic draws: loading, the circuit (bindings, references, nets) and the part library
/// (each symbol and footprint, the pin → pad map). The sheet stage stops on an error among these, and on nothing else:
/// a missing physics input is the spec's, and the sheet is the netlist's.
pub fn circuit_facts(design: &Design) -> Vec<Fact> {
    let mut facts: Vec<Fact> = design
        .load_facts
        .iter()
        .filter(|f| !matches!(f.subject, Some(pcbc_model::Subject::Spec { .. })))
        .cloned()
        .collect();
    if !design.stopped {
        let idx = Index::new(design);
        circuit::check(&idx, &mut facts);
        library::check(&idx, &mut facts);
    }
    sort_facts(&mut facts);
    facts
}

/// Check a board.star design.
pub fn check(design: &Design) -> Report {
    run(design, false)
}

/// Check a project: its circuit (KiCad's export of the sheet), its physics file and its part library (§32.4).
/// `assemble` builds the design of the fitted circuit and resolves every statement against the sheet; the record is
/// compared; then the design is checked as any design is. The design is returned beside its report.
pub fn check_project(
    circuit: &pcbc_kicad::circuit::Circuit,
    physics: &pcbc_model::Physics,
    library: &pcbc_model::Library,
) -> (Design, Report) {
    let mut design = assemble::assemble(circuit, physics, library);
    if record::compared(physics) {
        design.load_facts.extend(record::compare(physics, circuit));
    }
    let report = run(&design, true);
    (design, report)
}

fn run(design: &Design, sheet: bool) -> Report {
    let mut facts: Vec<Fact> = design.load_facts.clone();
    let mut registrations = Vec::new();
    let mut unresolved = Vec::new();
    // A board that stopped loading is a prefix of itself: what it has not reached yet is not missing, so only the
    // fact that stopped it (and what was recorded before it) is reported.
    let verdicts = if design.stopped {
        Vec::new()
    } else {
        let idx = if sheet { Index::of_sheet(design) } else { Index::new(design) };
        if sheet {
            circuit::check_sheet(&idx, &mut facts);
        } else {
            circuit::check(&idx, &mut facts);
        }
        library::check(&idx, &mut facts);
        spec::check(&idx, &mut facts);
        topology::check(&idx, &mut facts);
        paths::check(&idx, &mut facts);
        grounds::check(&idx, &mut facts);
        registrations = library::registrations(&idx, &mut facts);
        let (v, u) = verdicts::of(design, &idx.merged, &facts);
        unresolved = u;
        v
    };
    sort_facts(&mut facts);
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
    Report { ok: summary.errors == 0, summary, facts, verdicts, registrations, unresolved }
}

#[cfg(test)]
mod tests;
