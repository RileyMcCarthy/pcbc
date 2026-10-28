//! Spec rules that need the netlist: what a loop, a land or a pair member is, asked of pins and nets alone
//! (docs/net-path-physics.md, docs/physics-subjects.md KD8; carried from the Python compiler's refusals). The Path
//! rules are `paths.rs`.

use crate::{on, Index};
use pcbc_model::{Fact, PartKind, ReqBody, Requirement, Subject};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    loops(idx, facts);
    thermals(idx, facts);
    timed_members(idx, facts);
    bridges_once(idx, facts);
}

/// A loop passes each pad once; each step stays on one net or crosses one part; it crosses two parts at least.
fn loops(idx: &Index, facts: &mut Vec<Fact>) {
    let mut seen: Vec<(BTreeSet<String>, &Requirement)> = Vec::new();
    for req in &idx.design.spec {
        let Subject::Loop { pads } = &req.subject else { continue };
        let resolved: Vec<_> = pads.iter().map(|p| idx.resolve(p).ok()).collect();
        if resolved.iter().any(Option::is_none) {
            continue; // spec.unknown_pad already says which
        }
        let resolved: Vec<_> = resolved.into_iter().flatten().collect();
        let mut stop = false;
        for (i, r) in resolved.iter().enumerate() {
            if r.pin.pads.len() > 1 && !r.by_pad {
                facts.push(on(
                    req,
                    Fact::error(
                        "loop.station_many_pads",
                        format!(
                            "{}: {} is {} pads of {} ({}); a loop's station is one pad",
                            req.id,
                            pads[i],
                            r.pin.pads.len(),
                            r.inst.reference,
                            r.pin.pads.join(", ")
                        ),
                    ),
                ));
                stop = true;
            }
        }
        let keys: Vec<String> = resolved
            .iter()
            .zip(pads)
            .map(|(r, p)| {
                format!("{}.{}", r.inst.reference, if r.by_pad { p.pin.clone() } else { r.pin.pads[0].clone() })
            })
            .collect();
        if let Some((j, k)) = keys.iter().enumerate().find_map(|(j, k)| keys[..j].contains(k).then_some((j, k))) {
            facts.push(on(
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
            let (a, b) = (&resolved[i], &resolved[(i + 1) % n]);
            let na = a.inst.pins.get(&a.pin.name).map(String::as_str);
            let nb = b.inst.pins.get(&b.pin.name).map(String::as_str);
            nets.extend(na);
            if na.is_some() && na == nb {
                continue;
            }
            if a.inst.reference == b.inst.reference {
                crossings += 1;
                continue;
            }
            facts.push(on(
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
            facts.push(on(
                req,
                Fact::error("loop.shape", format!("{}: it crosses {crossings} part(s) and stays on {}; a loop goes out through one part and back through another", req.id, nets.into_iter().collect::<Vec<_>>().join(", "))),
            ));
        }
        let set: BTreeSet<String> = keys.into_iter().collect();
        if let Some((_, first)) = seen.iter().find(|(s, _)| *s == set) {
            facts.push(
                on(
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
///
/// These carry the Python tree's thermal array (a via-in-pad array to a pour, docs/router-plan.md §3 and R-M4) into
/// the requirement; whether a heat requirement should name its solution is an open question for the owner
/// (docs/rust-architecture.md §11).
fn thermals(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let mut seen: BTreeMap<String, &Requirement> = BTreeMap::new();
    for req in &design.spec {
        let (Subject::Pad { pad }, ReqBody::Thermal { .. }) = (&req.subject, &req.body) else { continue };
        let Ok(r) = idx.resolve(pad) else { continue };
        let land = if r.by_pad { pad.pin.clone() } else { r.pin.pads[0].clone() };
        let key = format!("{}.{land}", r.inst.reference);
        if let Some(first) = seen.get(&key) {
            facts.push(
                on(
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
        if r.part.kind == PartKind::Passive {
            facts.push(on(
                req,
                Fact::error(
                    "thermal.passive",
                    format!(
                        "{}: {} is a two-terminal passive, and the thermal array is via-in-pad, which pcbc refuses on a passive's pad (docs/router-plan.md §3, R-M4)",
                        req.id, r.inst.reference
                    ),
                ),
            ));
        }
        if let Some(net) = r.inst.pins.get(&r.pin.name) {
            if idx.plane(net).is_none() {
                facts.push(on(
                    req,
                    Fact::error(
                        "thermal.no_plane",
                        format!("{}: {net} is poured on no layer, so the array's heat has no copper to reach", req.id),
                    ),
                ));
            }
        }
        if let Some(board) = &design.board {
            if !board.fab.via_fill.as_ref().is_some_and(|f| f.filled_and_capped()) {
                let has = board.fab.via_fill.as_ref().map_or("none", |f| f.ipc4761.as_str());
                facts.push(on(
                    req,
                    Fact::error(
                        "thermal.via_fill",
                        format!(
                            "{}: a thermal array is via-in-pad, which needs IPC-4761 Type VII (filled and capped), and fab profile {} offers {has}",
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
fn timed_members(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let mut timed: BTreeMap<&str, &Requirement> = BTreeMap::new();
    // Two statements of one kind on one subject are one requirement (`pcbc_model::merged`), timed once.
    let mut seen: std::collections::BTreeSet<(String, &str)> = std::collections::BTreeSet::new();
    for req in &design.spec {
        if matches!(req.subject, Subject::Pair { .. } | Subject::Bus { .. })
            && !seen.insert((req.subject.key(), req.body.statement()))
        {
            continue;
        }
        let members: Vec<&str> = match &req.subject {
            Subject::Pair { p, n } => {
                if !kicad_pairs(p, n) {
                    // The pair is valid physics; KiCad's DRC cannot see it as a pair (§0.2: a tool that cannot
                    // express a requirement is a fact, and the verdicts it would give are not_checked).
                    facts.push(on(
                        req,
                        Fact::warning("pair.kicad_names", format!("{}: KiCad pairs nets whose names end P/N, _P/_N or +/-, and {p}/{n} are not such a pair, so its DRC cannot judge the pair's skew or uncoupled length", req.id)),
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
                    on(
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
            let pads = idx.pads_on(m);
            let paths =
                design.spec.iter().filter(|r| matches!(&r.subject, Subject::Path { net, .. } if net == m)).count();
            if pads.len() > 2 && paths != 1 {
                facts.push(on(
                    req,
                    Fact::error(
                        "timing.member_path",
                        format!("{}: {m} has {} pads ({}) and {paths} Path(s) name its stations, so the length compared is not defined", req.id, pads.len(), pads.join(", ")),
                    )
                    .items(pads.iter().cloned()),
                ));
            }
        }
    }
}

/// Two grounds are tied at one point: one Bridge per pair of grounds.
fn bridges_once(idx: &Index, facts: &mut Vec<Fact>) {
    let mut seen: BTreeMap<(String, String), &pcbc_model::Bridge> = BTreeMap::new();
    for br in &idx.design.bridges {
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
