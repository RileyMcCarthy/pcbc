//! Grounds and bridges, asked of the netlist alone (moved here from the route gate: audit-checks G5).
//!
//! A tie between two grounds is a two-pin part with one pad on each: a part the current goes *through*. An IC that
//! binds both grounds is what makes the split matter, not what closes it.

use pcbc_model::{BridgeKind, Design, Fact, NetKind, Subject};

fn two_pin_ties(design: &Design, a: &str, b: &str) -> Vec<String> {
    let mut out: Vec<String> = design
        .instances
        .iter()
        .filter(|i| design.part(&i.part).is_some_and(|p| p.pins.len() == 2))
        .filter(|i| i.pins.values().any(|n| n == a) && i.pins.values().any(|n| n == b))
        .map(|i| i.reference.clone())
        .collect();
    out.sort();
    out
}

fn pads_on(design: &Design, net: &str) -> Vec<String> {
    let mut out = Vec::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        for (pin, bound) in &inst.pins {
            if bound != net {
                continue;
            }
            for pad in part.pin(pin).map(|p| p.pads.clone()).unwrap_or_else(|| vec![pin.clone()]) {
                out.push(format!("{}.{pad}", inst.reference));
            }
        }
    }
    out
}

pub(crate) fn check(design: &Design, facts: &mut Vec<Fact>) {
    let grounds: Vec<&str> =
        design.nets.iter().filter(|n| n.kind == NetKind::Ground).map(|n| n.name.as_str()).collect();
    for br in &design.bridges {
        let subject = Subject::Grounds { a: br.a.clone(), b: br.b.clone() };
        let who = format!("Bridge(\"{}\", \"{}\")", br.a, br.b);
        let mut f = |code: &str, msg: String| {
            facts.push(Fact::error(code, msg).at(Some(br.at.clone())).subject(subject.clone()))
        };
        if br.a == br.b {
            f("bridge.same_net", format!("{who}: both sides name one net"));
            continue;
        }
        if let Some(n) = [&br.a, &br.b].into_iter().find(|n| !grounds.contains(&n.as_str())) {
            f("bridge.not_ground", format!("{who}: {n} is not a Ground()"));
            continue;
        }
        if br.kind == BridgeKind::OffBoard {
            if br.via.len() != 2 || br.why.trim().is_empty() {
                f("bridge.off_board", format!("{who}: kind=\"off_board\" names the two REF.PAD that leave the board, one per ground, and why= where the tie is made"));
                continue;
            }
            for (pad, net) in br.via.iter().zip([&br.a, &br.b]) {
                if !pads_on(design, net).contains(pad) {
                    f("bridge.off_board_pad", format!("{who}: {pad} is not a pad of {net}"));
                }
            }
            continue;
        }
        let [tie] = br.via.as_slice() else {
            f("bridge.at", format!("{who}: at= names one part (only kind=\"off_board\" takes two pads)"));
            continue;
        };
        let Some(inst) = design.instance(tie) else {
            f("bridge.no_part", format!("{who}: no part {tie} on this board"));
            continue;
        };
        let pins = design.part(&inst.part).map_or(0, |p| p.pins.len());
        if pins != 2 {
            f("bridge.not_two_pin", format!("{who}: {tie} has {pins} pins; a tie is a part the current goes through"));
            continue;
        }
        let ties = two_pin_ties(design, &br.a, &br.b);
        if !ties.contains(tie) {
            f("bridge.not_across", format!("{who}: {tie} is not one pad on {} and one on {}", br.a, br.b));
            continue;
        }
        let others: Vec<&String> = ties.iter().filter(|r| *r != tie).collect();
        if !others.is_empty() {
            f(
                "bridge.not_one_point",
                format!(
                    "{who}: {} also join {} to {}, so the tie is not one point",
                    others.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
                    br.a,
                    br.b
                ),
            );
            continue;
        }
        if br.kind == BridgeKind::Cap || design.part(&inst.part).is_some_and(|p| p.prefix == "C") {
            facts.push(
                Fact::note("bridge.ac", format!("{who}: {tie} is a capacitor, so the tie is AC only; {} and {} have no DC reference between them", br.a, br.b))
                    .at(Some(br.at.clone()))
                    .subject(subject),
            );
        }
    }
    for (i, a) in grounds.iter().enumerate() {
        for b in &grounds[i + 1..] {
            if !two_pin_ties(design, a, b).is_empty()
                || design.bridges.iter().any(|br| [&br.a, &br.b].iter().all(|n| n.as_str() == *a || n.as_str() == *b))
            {
                continue;
            }
            facts.push(
                Fact::note("grounds.untied", format!("grounds {a} and {b}: no two-pin part has one pad on each and no Bridge() ties them; their potentials are not defined against each other"))
                    .subject(Subject::Grounds { a: a.to_string(), b: b.to_string() }),
            );
        }
    }
}
