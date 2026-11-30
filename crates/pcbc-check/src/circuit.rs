//! The circuit and the part library's use: every required pin bound (or left `NC` on purpose), every bound pin real,
//! references unique, every net declared, the board and its planes, generic passives declared one way, and the
//! assembly numbers the fab profile asks for.

use crate::Index;
use pcbc_model::{Fact, NetKind, PartKind, Subject};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    board(idx, facts);
    instances(idx, facts);
    passives(idx, facts);
    unused_nets(idx, facts);
}

/// The circuit family of a design made of the sheet: the board and its planes, and the assembly numbers of each
/// fitted part (binding, references and open pins are `assemble`'s).
pub(crate) fn check_sheet(idx: &Index, facts: &mut Vec<Fact>) {
    board(idx, facts);
    let assembly = idx.design.board.as_ref().and_then(|b| b.fab.assembly.as_ref());
    let mut reported: BTreeSet<&str> = BTreeSet::new();
    for inst in &idx.design.instances {
        let Some(part) = idx.part(&inst.part) else { continue };
        if let Some(f) = assembly.and_then(|a| lcsc_note(idx, inst, part, a, &mut reported)) {
            facts.push(f);
        }
    }
}

/// `part.lcsc`: a placed SMT part with no LCSC number, once per part, when the fab's assembly service needs one.
fn lcsc_note<'d>(
    idx: &Index<'d>,
    inst: &pcbc_model::Instance,
    part: &'d pcbc_model::PartDef,
    a: &pcbc_model::Assembly,
    reported: &mut BTreeSet<&'d str>,
) -> Option<Fact> {
    // A through-hole-only part is not an SMT line (read off its pads).
    if !a.requires_lcsc || part.through_hole() || !part.lcsc.as_deref().is_none_or(str::is_empty) || !reported.insert(part.key.as_str()) {
        return None;
    }
    let at = if part.kind == PartKind::Fetched { Some(part.defined_at.clone()) } else { Some(inst.at.clone()) };
    // Every instance of the part: one lcsc= on one line would make two declarations of one MPN.
    let refs: Vec<String> = idx.design.instances.iter().filter(|i| i.part == part.key).map(|i| i.reference.clone()).collect();
    Some(
        Fact::note(
            "part.lcsc",
            format!(
                "{} ({}): no lcsc=, so {} does not place {} ({}); an LCSC number is optional per part (direction §0.7), and is given on every line that declares it",
                refs.join(", "),
                part.name,
                a.service,
                if refs.len() == 1 { "it" } else { "them" },
                a.cite
            ),
        )
        .items(refs.iter().cloned())
        .at(at)
        .trace(if part.kind == PartKind::Fetched { Vec::new() } else { inst.trace.clone() })
        .subject(Subject::Library { part: part.key.clone() }),
    )
}

fn board(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let Some(board) = &design.board else {
        // A Board() that was written and refused has its own fact; it is not missing.
        if design.load_facts.iter().any(|f| f.subject == Some(Subject::Board)) {
            return;
        }
        facts.push(
            Fact::error(
                "board.missing",
                "no Board(): the fab profile is a requirement (Board(fab=…)), and nothing is sized without it",
            )
            .subject(Subject::Board)
            .at(Some(pcbc_model::Span::new(
                design.source.rsplit('/').next().unwrap_or(&design.source),
                1,
                1,
            ))),
        );
        return;
    };
    let layers = board.fab.copper_layers();
    let mut seen: BTreeMap<&str, &pcbc_model::Plane> = BTreeMap::new();
    for plane in &design.planes {
        let subject = Subject::Net { net: plane.net.clone() };
        // A sheet's design resolved its planes' nets in `assemble`.
        if !idx.sheet && idx.net(&plane.net).is_none() {
            facts.push(
                Fact::error("plane.unknown_net", format!("Plane(\"{}\"): no net {} is declared", plane.net, plane.net))
                    .at(Some(plane.at.clone()))
                    .subject(subject.clone()),
            );
        }
        if !layers.contains(&plane.layer.as_str()) {
            facts.push(
                Fact::error(
                    "plane.layer",
                    format!(
                        "Plane(\"{}\", \"{}\"): fab profile {} has no copper layer {}; it has {}",
                        plane.net,
                        plane.layer,
                        board.fab.name,
                        plane.layer,
                        layers.join(", ")
                    ),
                )
                .at(Some(plane.at.clone()))
                .subject(subject.clone())
                .items(layers.iter().map(|s| s.to_string())),
            );
        }
        if let Some(prev) = seen.insert(plane.layer.as_str(), plane) {
            facts.push(
                Fact::error(
                    "plane.layer_taken",
                    format!("{} is poured twice: {} and {}", plane.layer, prev.net, plane.net),
                )
                .at(Some(plane.at.clone()))
                .subject(subject)
                .related(prev.at.clone()),
            );
        }
    }
}

fn instances(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let mut refs: BTreeMap<&str, &pcbc_model::Instance> = BTreeMap::new();
    let assembly = design.board.as_ref().and_then(|b| b.fab.assembly.as_ref());
    let mut lcsc_reported: BTreeSet<&str> = BTreeSet::new();
    for inst in &design.instances {
        let subject = Subject::Part { reference: inst.reference.clone() };
        let at = Some(inst.at.clone());
        let fact = |f: Fact| f.at(at.clone()).subject(subject.clone()).trace(inst.trace.clone());
        if let Some(prev) = refs.insert(inst.reference.as_str(), inst) {
            facts.push(
                fact(Fact::error("part.duplicate_ref", format!("reference {} is used twice", inst.reference)))
                    .related(prev.at.clone()),
            );
        }
        let Some(part) = idx.part(&inst.part) else { continue };
        if !prefix_fits(&inst.reference, &part.prefix) {
            facts.push(fact(
                Fact::error(
                    "instance.prefix",
                    format!(
                        "reference {} does not start with {}'s prefix {} (the prefix, then a number, an underscore or nothing)",
                        inst.reference, part.name, part.prefix
                    ),
                )
                .items([part.prefix.clone()]),
            ));
        }
        let names: Vec<&str> = part.pins.iter().map(|p| p.name.as_str()).collect();
        let bound = inst.pins.iter().map(|(p, n)| (p, Some(n))).chain(inst.no_connect.iter().map(|p| (p, None)));
        for (pin, net) in bound {
            if part.pin(pin).is_none() && !part.pins.is_empty() {
                facts.push(
                    fact(Fact::error(
                        "pin.unknown",
                        format!(
                            "{}.{pin} is not a pin of {} (its symbol's pins: {})",
                            inst.reference,
                            part.name,
                            names.join(", ")
                        ),
                    ))
                    .items(names.iter().map(|s| s.to_string())),
                );
            }
            if let Some(net) = net {
                if idx.net(net).is_none() {
                    facts.push(
                        Fact::error(
                            "net.undeclared",
                            format!(
                                "{}.{pin} is bound to {net:?}, which no Net()/Power()/Ground() declares",
                                inst.reference
                            ),
                        )
                        .at(at.clone())
                        .trace(inst.trace.clone())
                        .subject(Subject::Net { net: net.clone() }),
                    );
                }
            }
        }
        let unbound: Vec<&str> = part
            .pins
            .iter()
            .filter(|p| {
                !p.optional
                    && !inst.pins.contains_key(&p.name)
                    && !inst.no_connect.contains(&p.name)
                    && !inst.refused.contains(&p.name)
            })
            .map(|p| p.name.as_str())
            .collect();
        if !unbound.is_empty() {
            facts.push(
                fact(Fact::error(
                    "pin.unbound",
                    format!(
                        "{} ({}): pins bound to no net: {} (bind each to a net, or to NC to leave it unconnected)",
                        inst.reference,
                        part.name,
                        unbound.join(", ")
                    ),
                ))
                .items(unbound.iter().map(|s| s.to_string())),
            );
        }
        if let Some(f) = assembly.and_then(|a| lcsc_note(idx, inst, part, a, &mut lcsc_reported)) {
            facts.push(f);
        }
    }
}

/// A reference names its part's kind: the part's prefix, then nothing, a digit or an underscore (`R1`, `R_FB_TOP`,
/// `SW_RST` for prefix `SW`; not `U7` for a capacitor, nor `RST1` for a resistor).
pub(crate) fn prefix_fits(reference: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    match reference.strip_prefix(prefix) {
        None => false,
        Some(rest) => rest.chars().next().is_none_or(|c| c.is_ascii_digit() || c == '_'),
    }
}

/// One MPN in one package is one part: two generic passive lines that give it different sourcing disagree.
fn passives(idx: &Index, facts: &mut Vec<Fact>) {
    let mut by_mpn: BTreeMap<(&str, Option<&str>, &str), Vec<&pcbc_model::PartDef>> = BTreeMap::new();
    for p in idx.design.library.iter().filter(|p| p.kind == PartKind::Passive) {
        by_mpn.entry((p.prefix.as_str(), p.package.as_deref(), p.mpn.as_str())).or_default().push(p);
    }
    for ((prefix, package, mpn), defs) in by_mpn.into_iter().filter(|(_, d)| d.len() > 1) {
        let ways: Vec<String> = defs
            .iter()
            .map(|d| {
                let refs: Vec<&str> =
                    idx.design.instances.iter().filter(|i| i.part == d.key).map(|i| i.reference.as_str()).collect();
                let ratings: Vec<String> =
                    d.ratings.numbers().iter().map(|(k, n)| format!(", {k}={}", n.value)).collect();
                format!(
                    "{} (lcsc={}, manufacturer={}{})",
                    refs.join(", "),
                    d.lcsc.as_deref().unwrap_or("none"),
                    if d.manufacturer.is_empty() { "none" } else { &d.manufacturer },
                    ratings.join("")
                )
            })
            .collect();
        let mut f = Fact::error(
            "part.passive_mismatch",
            format!(
                "{prefix} {} mpn {mpn:?} is declared {} ways: {}; one MPN is one part, with one LCSC number, one manufacturer and one set of ratings",
                package.unwrap_or(""),
                defs.len(),
                ways.join("; ")
            ),
        )
        .at(Some(defs[1].defined_at.clone()))
        .subject(Subject::Library { part: defs[0].key.clone() })
        .items(defs.iter().map(|d| d.key.clone()));
        for d in &defs[..] {
            if d.defined_at != defs[1].defined_at {
                f = f.related(d.defined_at.clone());
            }
        }
        facts.push(f);
    }
}

fn unused_nets(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let bound: BTreeSet<&str> = design.instances.iter().flat_map(|i| i.pins.values().map(String::as_str)).collect();
    for net in &design.nets {
        if !bound.contains(net.name.as_str()) {
            let kind = if net.kind == NetKind::Ground { "ground" } else { "net" };
            facts.push(
                Fact::warning("net.unused", format!("{kind} {} is declared and no pin is bound to it", net.name))
                    .at(Some(net.at.clone()))
                    .subject(Subject::Net { net: net.name.clone() }),
            );
        }
    }
}
