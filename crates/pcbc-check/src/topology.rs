//! Spec rules that need the netlist: what a link, a loop, a land or a pair member is, asked of pins and nets alone
//! (docs/net-path-physics.md, docs/physics-subjects.md KD8; carried from the Python compiler's refusals).

use crate::resolve;
use pcbc_model::{Design, Fact, PartKind, ReqBody, Requirement, Subject};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn check(design: &Design, facts: &mut Vec<Fact>) {
    links(design, facts);
    loops(design, facts);
    thermals(design, facts);
    timed_members(design, facts);
    bridges_once(design, facts);
}

fn fact(req: &Requirement, f: Fact) -> Fact {
    f.at(Some(req.at.clone())).subject(req.subject.clone()).trace(req.trace.clone())
}

/// Every pad on a net, as `REF.PAD`.
fn pads_on(design: &Design, net: &str) -> Vec<String> {
    let mut out = Vec::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        for (pin, bound) in &inst.pins {
            if bound == net {
                if let Some(p) = part.pin(pin) {
                    out.extend(p.pads.iter().map(|n| format!("{}.{n}", inst.reference)));
                }
            }
        }
    }
    out
}

/// A link (two consecutive stations) carries one width: two Paths may not both name it.
fn links(design: &Design, facts: &mut Vec<Fact>) {
    let mut seen: BTreeMap<(String, String, String), &Requirement> = BTreeMap::new();
    for req in &design.spec {
        let (Subject::Path { net, stations }, ReqBody::Path { sense, .. }) = (&req.subject, &req.body) else {
            continue;
        };
        for w in stations.windows(2) {
            let (a, b) = (w[0].to_string(), w[1].to_string());
            let key = if a < b { (net.clone(), a.clone(), b.clone()) } else { (net.clone(), b.clone(), a.clone()) };
            if let Some(first) = seen.get(&key) {
                facts.push(
                    fact(
                        req,
                        Fact::error(
                            "path.link_twice",
                            format!("{}: the link {a} -> {b} is also {}'s; a link carries one width", req.id, first.id),
                        ),
                    )
                    .related(first.at.clone()),
                );
            } else {
                seen.insert(key, req);
            }
        }
        if *sense {
            if design.planes.iter().any(|p| &p.net == net) {
                facts.push(fact(
                    req,
                    Fact::error("path.sense_on_plane", format!("{}: a sense path on {net}, which is poured; the pour joins its far pad, so it is not Kelvin", req.id)),
                ));
            }
            let all = pads_on(design, net);
            let named: BTreeSet<String> = stations
                .iter()
                .filter_map(|s| {
                    resolve(design, s)
                        .ok()
                        .map(|(i, p)| p.pads.iter().map(|n| format!("{}.{n}", i.reference)).collect::<Vec<_>>())
                })
                .flatten()
                .collect();
            if !all.is_empty() && all.iter().all(|p| named.contains(p)) {
                facts.push(fact(
                    req,
                    Fact::error("path.sense_every_pad", format!("{}: a sense path names every pad of {net}; a sense branch leaves a rail, and nothing is left to be the rail", req.id)),
                ));
            }
        }
    }
}

/// A loop passes each pad once; each step stays on one net or crosses one part; it crosses two parts at least.
fn loops(design: &Design, facts: &mut Vec<Fact>) {
    let mut seen: Vec<(BTreeSet<String>, &Requirement)> = Vec::new();
    for req in &design.spec {
        let Subject::Loop { pads } = &req.subject else { continue };
        let resolved: Vec<_> = pads.iter().map(|p| resolve(design, p).ok()).collect();
        if resolved.iter().any(Option::is_none) {
            continue; // spec.unknown_pad already says which
        }
        let resolved: Vec<_> = resolved.into_iter().flatten().collect();
        let mut stop = false;
        for (i, (inst, pin)) in resolved.iter().enumerate() {
            if pin.pads.len() > 1 && !pin.pads.contains(&pads[i].pin) {
                facts.push(fact(
                    req,
                    Fact::error(
                        "loop.station_many_pads",
                        format!(
                            "{}: {} is {} pads of {} ({}); a loop's station is one pad",
                            req.id,
                            pads[i],
                            pin.pads.len(),
                            inst.reference,
                            pin.pads.join(", ")
                        ),
                    ),
                ));
                stop = true;
            }
        }
        let keys: Vec<String> = resolved
            .iter()
            .zip(pads)
            .map(|((inst, pin), p)| {
                format!(
                    "{}.{}",
                    inst.reference,
                    if pin.pads.contains(&p.pin) { p.pin.clone() } else { pin.pads[0].clone() }
                )
            })
            .collect();
        if let Some((j, k)) = keys.iter().enumerate().find_map(|(j, k)| keys[..j].contains(k).then_some((j, k))) {
            facts.push(fact(
                req,
                Fact::error(
                    "loop.pad_twice",
                    format!("{}: {} is pad {k} again; a loop passes each pad once", req.id, pads[j]),
                ),
            ));
            stop = true;
        }
        if stop {
            continue;
        }
        let n = resolved.len();
        let mut crossings = 0;
        let mut nets: BTreeSet<&str> = BTreeSet::new();
        for i in 0..n {
            let (ia, pa) = &resolved[i];
            let (ib, pb) = &resolved[(i + 1) % n];
            let na = ia.pins.get(&pa.name).map(String::as_str);
            let nb = ib.pins.get(&pb.name).map(String::as_str);
            nets.extend(na);
            if na.is_some() && na == nb {
                continue;
            }
            if ia.reference == ib.reference {
                crossings += 1;
                continue;
            }
            facts.push(fact(
                req,
                Fact::error(
                    "loop.step",
                    format!(
                        "{}: {} -> {} is neither one net ({} on {}, {} on {}) nor one part",
                        req.id,
                        pads[i],
                        pads[(i + 1) % n],
                        pads[i],
                        na.unwrap_or("no net"),
                        pads[(i + 1) % n],
                        nb.unwrap_or("no net")
                    ),
                ),
            ));
            stop = true;
        }
        if !stop && (crossings < 2 || nets.len() < 2) {
            facts.push(fact(
                req,
                Fact::error("loop.shape", format!("{}: it crosses {crossings} part(s) and stays on {}; a loop goes out through one part and back through another", req.id, nets.into_iter().collect::<Vec<_>>().join(", "))),
            ));
        }
        let set: BTreeSet<String> = keys.into_iter().collect();
        if let Some((_, first)) = seen.iter().find(|(s, _)| *s == set) {
            facts.push(
                fact(
                    req,
                    Fact::error(
                        "loop.twice",
                        format!("{}: the same pads as {}; one loop, one budget", req.id, first.id),
                    ),
                )
                .related(first.at.clone()),
            );
        } else {
            seen.push((set, req));
        }
    }
}

/// One land per Thermal; never a passive's pad; a land with a plane of its net to reach; a fab that fills vias.
fn thermals(design: &Design, facts: &mut Vec<Fact>) {
    let mut seen: BTreeMap<String, &Requirement> = BTreeMap::new();
    for req in &design.spec {
        let (Subject::Pad { pad }, ReqBody::Thermal { .. }) = (&req.subject, &req.body) else { continue };
        let Ok((inst, pin)) = resolve(design, pad) else { continue };
        let land = if pin.pads.contains(&pad.pin) { pad.pin.clone() } else { pin.pads[0].clone() };
        let key = format!("{}.{land}", inst.reference);
        if let Some(first) = seen.get(&key) {
            facts.push(
                fact(
                    req,
                    Fact::error(
                        "thermal.twice",
                        format!("{}: {key} already has {}; one land, one array", req.id, first.id),
                    ),
                )
                .related(first.at.clone()),
            );
            continue;
        }
        seen.insert(key.clone(), req);
        if design.part(&inst.part).is_some_and(|p| p.kind == PartKind::Passive) {
            facts.push(fact(
                req,
                Fact::error(
                    "thermal.passive",
                    format!(
                        "{}: {} is a two-terminal passive; a via inside its pad wicks the joint whatever fills it",
                        req.id, inst.reference
                    ),
                ),
            ));
        }
        let net = inst.pins.get(&pin.name);
        if let Some(net) = net {
            if !design.planes.iter().any(|p| &p.net == net) {
                facts.push(fact(
                    req,
                    Fact::error(
                        "thermal.no_plane",
                        format!("{}: {net} is poured on no layer, so the array's heat has no copper to reach", req.id),
                    ),
                ));
            }
        }
        if let Some(board) = &design.board {
            if board.fab.via_fill.as_deref().is_none_or(|f| f == "none") {
                facts.push(fact(
                    req,
                    Fact::error(
                        "thermal.via_fill",
                        format!(
                            "{}: a thermal array is via-in-pad, and fab profile {} offers no via fill",
                            req.id, board.fab.name
                        ),
                    ),
                ));
            }
        }
    }
}

/// KiCad pairs nets whose names differ by a P/N, _P/_N or +/- suffix (either order).
fn kicad_pairs(p: &str, n: &str) -> bool {
    let (Some(a), Some(b)) = (p.chars().last(), n.chars().last()) else { return false };
    p.len() >= 2
        && n.len() >= 2
        && p[..p.len() - a.len_utf8()] == n[..n.len() - b.len_utf8()]
        && matches!((a, b), ('P', 'N') | ('N', 'P') | ('+', '-') | ('-', '+'))
}

/// A Pair's or a Bus's member net with more than two pads needs exactly one Path naming the stations compared, and a
/// net's skew budget is one Pair's or one Bus's.
fn timed_members(design: &Design, facts: &mut Vec<Fact>) {
    let mut timed: BTreeMap<&str, &Requirement> = BTreeMap::new();
    for req in &design.spec {
        let members: Vec<&str> = match &req.subject {
            Subject::Pair { p, n } => {
                if !kicad_pairs(p, n) {
                    facts.push(fact(
                        req,
                        Fact::error("pair.kicad_names", format!("{}: KiCad pairs nets whose names end P/N, _P/_N or +/-, and {p}/{n} are not such a pair", req.id)),
                    ));
                }
                vec![p, n]
            }
            Subject::Bus { nets } => nets.iter().map(String::as_str).collect(),
            _ => continue,
        };
        for m in members {
            if let Some(first) = timed.get(m) {
                facts.push(
                    fact(
                        req,
                        Fact::error(
                            "timing.twice",
                            format!(
                                "{}: {m} is already timed by {}; a net's skew budget is one Pair's or one Bus's",
                                req.id, first.id
                            ),
                        ),
                    )
                    .related(first.at.clone()),
                );
            } else {
                timed.insert(m, req);
            }
            let pads = pads_on(design, m);
            let paths =
                design.spec.iter().filter(|r| matches!(&r.subject, Subject::Path { net, .. } if net == m)).count();
            if pads.len() > 2 && paths != 1 {
                facts.push(fact(
                    req,
                    Fact::error(
                        "timing.member_path",
                        format!("{}: {m} has {} pads ({}) and {paths} Path(s) name its stations, so the length compared is not defined", req.id, pads.len(), pads.join(", ")),
                    ),
                ));
            }
        }
    }
}

/// Two grounds are tied at one point: one Bridge per pair of grounds.
fn bridges_once(design: &Design, facts: &mut Vec<Fact>) {
    let mut seen: BTreeMap<(String, String), &pcbc_model::Bridge> = BTreeMap::new();
    for br in &design.bridges {
        let key = if br.a < br.b { (br.a.clone(), br.b.clone()) } else { (br.b.clone(), br.a.clone()) };
        if let Some(first) = seen.get(&key) {
            facts.push(
                Fact::error(
                    "bridge.twice",
                    format!("Bridge(\"{}\", \"{}\"): already bridged; two grounds are tied at one point", br.a, br.b),
                )
                .at(Some(br.at.clone()))
                .subject(Subject::Grounds { a: br.a.clone(), b: br.b.clone() })
                .related(first.at.clone()),
            );
        } else {
            seen.insert(key, br);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn kicad_pairs_by_suffix() {
        assert!(super::kicad_pairs("USB_DP", "USB_DN"));
        assert!(super::kicad_pairs("CLK-", "CLK+"));
        assert!(!super::kicad_pairs("DP", "DM"));
    }
}
