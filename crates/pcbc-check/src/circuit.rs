//! The circuit and the part library: every required pin bound, every bound pin real, references unique, every net
//! declared, the board and its planes, and the assembly numbers the fab profile asks for.

use pcbc_model::{Design, Fact, NetKind, PartKind, Subject};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn check(design: &Design, facts: &mut Vec<Fact>) {
    board(design, facts);
    instances(design, facts);
    unused_nets(design, facts);
}

fn board(design: &Design, facts: &mut Vec<Fact>) {
    let Some(board) = &design.board else {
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
        if design.net(&plane.net).is_none() {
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
                .subject(subject.clone()),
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

fn instances(design: &Design, facts: &mut Vec<Fact>) {
    let mut refs: BTreeMap<&str, &pcbc_model::Instance> = BTreeMap::new();
    let assembly = design.board.as_ref().and_then(|b| b.fab.assembly.as_ref());
    let mut lcsc_reported: BTreeSet<&str> = BTreeSet::new();
    for inst in &design.instances {
        let subject = Subject::Part { reference: inst.reference.clone() };
        let at = Some(inst.at.clone());
        if let Some(prev) = refs.insert(inst.reference.as_str(), inst) {
            facts.push(
                Fact::error("part.duplicate_ref", format!("reference {} is used twice", inst.reference))
                    .at(at.clone())
                    .subject(subject.clone())
                    .related(prev.at.clone()),
            );
        }
        let Some(part) = design.part(&inst.part) else { continue };
        for (pin, net) in &inst.pins {
            if part.pin(pin).is_none() && !part.pins.is_empty() {
                let names: Vec<&str> = part.pins.iter().map(|p| p.name.as_str()).collect();
                facts.push(
                    Fact::error(
                        "pin.unknown",
                        format!(
                            "{}.{pin} is not a pin of {} (its symbol's pins: {})",
                            inst.reference,
                            part.name,
                            names.join(", ")
                        ),
                    )
                    .at(at.clone())
                    .subject(subject.clone()),
                );
            }
            if design.net(net).is_none() {
                facts.push(
                    Fact::error(
                        "net.undeclared",
                        format!(
                            "{}.{pin} is bound to {net:?}, which no Net()/Power()/Ground() declares",
                            inst.reference
                        ),
                    )
                    .at(at.clone())
                    .subject(Subject::Net { net: net.clone() }),
                );
            }
        }
        let unbound: Vec<&str> = part
            .pins
            .iter()
            .filter(|p| !p.optional && !inst.pins.contains_key(&p.name))
            .map(|p| p.name.as_str())
            .collect();
        if !unbound.is_empty() {
            facts.push(
                Fact::error(
                    "pin.unbound",
                    format!("{} ({}): pins bound to no net: {}", inst.reference, part.name, unbound.join(", ")),
                )
                .at(at.clone())
                .subject(subject.clone()),
            );
        }
        if let Some(a) = assembly {
            // A through-hole-only part is not an SMT line (read off its pads).
            if a.requires_lcsc
                && !part.through_hole()
                && part.lcsc.as_deref().is_none_or(str::is_empty)
                && lcsc_reported.insert(part.key.as_str())
            {
                let at = if part.kind == PartKind::Fetched { Some(part.defined_at.clone()) } else { at.clone() };
                facts.push(
                    Fact::error(
                        "part.lcsc",
                        format!(
                            "{} ({}): no lcsc=, and {} needs an LCSC number on every placed part ({})",
                            inst.reference, part.name, a.service, a.cite
                        ),
                    )
                    .at(at)
                    .subject(Subject::Library { part: part.key.clone() }),
                );
            }
        }
    }
}

fn unused_nets(design: &Design, facts: &mut Vec<Fact>) {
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
