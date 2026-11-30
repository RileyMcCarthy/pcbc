//! Grounds and bridges, asked of the netlist alone (moved here from the route gate: audit-checks G5).
//!
//! A tie between two grounds is a two-pin part with one pad on each: a part the current goes *through*. An IC that
//! binds both grounds is what makes the split matter, not what closes it.

use crate::Index;
use pcbc_model::{BridgeKind, Fact, NetKind, Severity, Subject};

fn two_pin_ties(idx: &Index, a: &str, b: &str) -> Vec<String> {
    let mut out: Vec<String> = idx
        .design
        .instances
        .iter()
        .filter(|i| idx.part(&i.part).is_some_and(|p| p.pins.len() == 2))
        .filter(|i| i.pins.values().any(|n| n == a) && i.pins.values().any(|n| n == b))
        .map(|i| i.reference.clone())
        .collect();
    out.sort();
    out
}

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let grounds: Vec<&str> =
        design.nets.iter().filter(|n| n.kind == NetKind::Ground).map(|n| n.name.as_str()).collect();
    for br in &design.bridges {
        let subject = Subject::Grounds { a: br.a.clone(), b: br.b.clone() };
        // A bridge whose grounds or part `assemble` could not resolve against the sheet is judged no further.
        let refused = |f: &Fact| {
            f.severity == Severity::Error && f.subject.as_ref() == Some(&subject) && f.at.as_ref() == Some(&br.at)
        };
        if idx.sheet && design.load_facts.iter().any(refused) {
            continue;
        }
        let who = format!("Bridge(\"{}\", \"{}\")", br.a, br.b);
        let mut error = |code: &str, msg: String| {
            facts.push(Fact::error(code, msg).at(Some(br.at.clone())).subject(subject.clone()))
        };
        if br.a == br.b {
            error("bridge.same_net", format!("{who}: both sides name one net"));
            continue;
        }
        if let Some(n) = [&br.a, &br.b].into_iter().find(|n| !grounds.contains(&n.as_str())) {
            error("bridge.not_ground", format!("{who}: {n} is not a Ground()"));
            continue;
        }
        if br.kind == BridgeKind::OffBoard {
            if br.via.len() != 2 || br.why.trim().is_empty() {
                error("bridge.off_board", format!("{who}: kind=\"off_board\" names the two REF.PAD that leave the board, one per ground, and why= where the tie is made"));
                continue;
            }
            for (pad, net) in br.via.iter().zip([&br.a, &br.b]) {
                if !idx.pads_on(net).contains(pad) {
                    error("bridge.off_board_pad", format!("{who}: {pad} is not a pad of {net}"));
                }
            }
            continue;
        }
        let [tie] = br.via.as_slice() else {
            error("bridge.at", format!("{who}: at= names one part (only kind=\"off_board\" takes two pads)"));
            continue;
        };
        let Some(inst) = idx.instance(tie) else {
            error("bridge.no_part", format!("{who}: no part {tie} on this board"));
            continue;
        };
        let pins = idx.part(&inst.part).map_or(0, |p| p.pins.len());
        if pins != 2 {
            error(
                "bridge.not_two_pin",
                format!("{who}: {tie} has {pins} pins; a tie is a part the current goes through"),
            );
            continue;
        }
        let ties = two_pin_ties(idx, &br.a, &br.b);
        if !ties.contains(tie) {
            error("bridge.not_across", format!("{who}: {tie} is not one pad on {} and one on {}", br.a, br.b));
            continue;
        }
        let others: Vec<&String> = ties.iter().filter(|r| *r != tie).collect();
        if !others.is_empty() {
            error(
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
        if br.kind == BridgeKind::Cap || idx.part(&inst.part).is_some_and(|p| p.device == pcbc_model::Device::Capacitor)
        {
            facts.push(
                Fact::note("bridge.ac", format!("{who}: {tie} is a capacitor, so the tie is AC only; {} and {} have no DC reference between them", br.a, br.b))
                    .at(Some(br.at.clone()))
                    .subject(subject),
            );
        }
    }
    for (i, a) in grounds.iter().enumerate() {
        for b in &grounds[i + 1..] {
            if !two_pin_ties(idx, a, b).is_empty()
                || design.bridges.iter().any(|br| [&br.a, &br.b].iter().all(|n| n.as_str() == *a || n.as_str() == *b))
            {
                continue;
            }
            facts.push(untied(idx, a, b));
        }
    }
}

/// The evidence for two untied grounds: the parts that bind both (what makes the split matter) and the two-pin parts
/// on each side.
fn untied(idx: &Index, a: &str, b: &str) -> Fact {
    let design = idx.design;
    let mut both = Vec::new();
    let mut related = Vec::new();
    let (mut on_a, mut on_b) = (Vec::new(), Vec::new());
    for inst in &design.instances {
        let pins_on =
            |g: &str| inst.pins.iter().filter(|(_, n)| n.as_str() == g).map(|(p, _)| p.clone()).collect::<Vec<_>>();
        let (pa, pb) = (pins_on(a), pins_on(b));
        let part = idx.part(&inst.part);
        let two_pin = part.is_some_and(|p| p.pins.len() == 2);
        let pads = |pins: &[String]| -> usize {
            pins.iter().map(|n| part.and_then(|p| p.pin(n)).map_or(1, |p| p.pads.len())).sum()
        };
        if !pa.is_empty() && !pb.is_empty() {
            both.push(format!(
                "{} binds both on {} pads ({} on {a}; {} on {b})",
                inst.reference,
                pads(&pa) + pads(&pb),
                pa.join(", "),
                pb.join(", ")
            ));
            related.push(inst.at.clone());
        } else if two_pin && !pa.is_empty() {
            on_a.push(inst.reference.clone());
        } else if two_pin && !pb.is_empty() {
            on_b.push(inst.reference.clone());
        }
    }
    let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join(", ") };
    let mut message = format!("grounds {a} and {b}: no two-pin part has one pad on each and no Bridge() ties them");
    if !both.is_empty() {
        message.push_str(&format!("; {}, which is not a tie", both.join("; ")));
    }
    message.push_str(&format!(
        "; the two-pin parts are on one side or the other ({a}: {}; {b}: {}); their potentials are not defined against each other",
        list(&on_a),
        list(&on_b)
    ));
    let mut f = Fact::note("grounds.untied", message)
        .subject(Subject::Grounds { a: a.to_string(), b: b.to_string() })
        .items(both.iter().map(|s| s.split(' ').next().unwrap_or("").to_string()));
    for r in related {
        f = f.related(r);
    }
    f
}
