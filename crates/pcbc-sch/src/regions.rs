//! Regions: the declared ones (`SchRegion(members=)`, closed) and those inferred for every other symbol from the
//! netlist (docs/schematic-layout.md §2.2's rules, which the Python tree measured against the hand-drawn sheets), and
//! their cells on the sheet's grid (§2.4).
//!
//! **Anchors** are symbols of more than two pins, and connectors that carry a signal. **Passive units** (two-pin parts
//! joined by signal nets) join one anchor whole: a connector on their nets, else the anchor of fewest pins.
//! **Banks** (two-pin parts on supplies only) join the anchor a `Path()` names beside them, else their rail's
//! regulator, else (several ICs on the rail) the IC the board declares last before the part, else the IC of most pins
//! on the rail, else an anchor on it. A **power-only connector** joins its rail's
//! region. The anchor graph (two anchors joined by a signal net) is split at its **hubs**: a component of more than
//! two anchors loses its most connected anchor, a region alone, until none has.
//!
//! **Grid**: regulators that are not hubs in row 0; hubs in row 1, the most connected in the middle; a region beside
//! a hub on the side most of the hub pins it reaches are drawn on (a tie goes left), ordered down that column by the
//! mean height of those pins. A declared `row=`/`col=` is the cell.

use crate::net::{Board, Kind};
use pcbc_model::sch::{SchCore, SchRegion};
use std::collections::{BTreeMap, BTreeSet};

pub const AUTO: &str = "auto-";

#[derive(Clone, Debug)]
pub struct Region {
    pub name: String,
    pub title: String,
    /// Symbols, in board order.
    pub members: Vec<usize>,
    /// The region's anchors, its lead first.
    pub anchors: Vec<usize>,
    /// The core line that declares it (closed, or an `auto-…` line equal to the inference).
    pub declared: Option<usize>,
    pub hub: bool,
    pub regulator: bool,
    pub outline: bool,
    pub row: u32,
    pub col: u32,
    /// Its place down its cell.
    pub stack: u32,
    /// How the layout chose its cell, for gen's comment.
    pub note: String,
    /// The side its pins should face: toward the hub it stands beside.
    pub face: Option<pcbc_model::sch::Side>,
    /// It shares a cell with no hub: the packer flows it into rows under the grid.
    pub alone: bool,
}

fn sig(board: &Board, n: Option<u32>) -> bool {
    n.is_some_and(|n| board.net(n).kind == Kind::Signal)
}

fn power_rails(board: &Board, s: usize) -> BTreeSet<u32> {
    board.syms[s].pins.iter().filter_map(|p| p.net).filter(|&n| board.net(n).kind == Kind::Power).collect()
}

fn is_anchor(board: &Board, s: usize) -> bool {
    let sym = &board.syms[s];
    sym.pins.len() > 2 || (sym.connector() && sym.pins.iter().any(|p| sig(board, p.net)))
}

/// The anchor a region is built from: a connector (its entry), else the one of most pins, the first of equals.
fn lead(board: &Board, anchors: &[usize]) -> usize {
    if let Some(&c) = anchors.iter().find(|&&a| board.syms[a].connector()) {
        return c;
    }
    let mut best = anchors[0];
    for &a in anchors {
        if board.syms[a].pins.len() > board.syms[best].pins.len() {
            best = a;
        }
    }
    best
}

/// The symbols a core relation line hangs off another member (they follow it).
fn relation_target(board: &Board, core: &SchCore, s: usize) -> Option<usize> {
    let key = &board.syms[s].key;
    let line = core.places.iter().find(|p| &p.key == key)?;
    let target = match &line.anchor {
        pcbc_model::sch::PlaceAnchor::To { target, .. } | pcbc_model::sch::PlaceAnchor::Along { target, .. } => {
            board.pin_ref(target).map(|(t, _)| t)
        }
        pcbc_model::sch::PlaceAnchor::Below { target } => board.sym(target),
        _ => None,
    }?;
    (target != s).then_some(target)
}

/// The symbol a core line hangs a part off (`to=`, `along=`); one standing `below=` another is not hung.
fn hung_target(board: &Board, core: &SchCore, s: usize) -> Option<usize> {
    let below = core
        .places
        .iter()
        .any(|p| p.key == board.syms[s].key && matches!(p.anchor, pcbc_model::sch::PlaceAnchor::Below { .. }));
    relation_target(board, core, s).filter(|_| !below)
}

/// Station pads of every `Path()`, as symbol sequences (adjacent stations name adjacent parts).
pub fn path_chains(board: &Board, design: &pcbc_model::Design) -> Vec<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    for r in &design.spec {
        if let pcbc_model::Subject::Path { stations, .. } = &r.subject {
            let chain: Vec<(usize, usize)> =
                stations.iter().filter_map(|st| board.pin_ref(&format!("{}.{}", st.part, st.pin))).collect();
            out.push(chain);
        }
    }
    out
}

fn infer(board: &Board, core: &SchCore, parts: &[usize], chains: &[Vec<(usize, usize)>]) -> Vec<Region> {
    if parts.is_empty() {
        return Vec::new();
    }
    let pos: BTreeMap<usize, usize> = parts.iter().enumerate().map(|(i, &s)| (s, i)).collect();
    let mine: BTreeSet<usize> = parts.iter().copied().collect();
    let mut follows: BTreeMap<usize, usize> = BTreeMap::new();
    for &s in parts {
        // A part hung off another (to=, along=) follows it; one standing under another (below=) is still an anchor.
        if let Some(t) = hung_target(board, core, s) {
            if mine.contains(&t) {
                follows.insert(s, t);
            }
        }
    }
    let mut anchors: Vec<usize> = parts.iter().copied().filter(|&s| is_anchor(board, s)).collect();
    let mut power_only: Vec<usize> = parts
        .iter()
        .copied()
        .filter(|&s| board.syms[s].connector() && !board.syms[s].pins.iter().any(|p| sig(board, p.net)))
        .collect();
    anchors.retain(|a| !power_only.contains(a) && !follows.contains_key(a));
    power_only.retain(|a| !follows.contains_key(a));
    // A part of several units whose unit carries only supply pins (a dual op-amp's power unit) is no anchor.
    anchors.retain(|&a| {
        let s = &board.syms[a];
        s.units == 1 || s.pins.iter().any(|p| sig(board, p.net))
    });
    let mut on_net: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for &s in parts {
        for p in &board.syms[s].pins {
            if let Some(n) = p.net {
                let v = on_net.entry(n).or_default();
                if !v.contains(&s) {
                    v.push(s);
                }
            }
        }
    }
    let mut home: BTreeMap<usize, usize> = anchors.iter().map(|&a| (a, a)).collect();
    // A cap a Path() names beside an anchor goes with that anchor (an IC before a connector).
    let mut path_next: BTreeMap<usize, usize> = BTreeMap::new();
    for chain in chains {
        for w in chain.windows(2) {
            let (a, b) = (w[0].0, w[1].0);
            if !mine.contains(&a) || !mine.contains(&b) {
                continue;
            }
            for (cap, other) in [(a, b), (b, a)] {
                if !anchors.contains(&cap) && anchors.contains(&other) {
                    match path_next.get(&cap) {
                        Some(&cur) if board.syms[cur].connector() && !board.syms[other].connector() => {
                            path_next.insert(cap, other);
                        }
                        None => {
                            path_next.insert(cap, other);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let passives: Vec<usize> =
        parts.iter().copied().filter(|s| !anchors.contains(s) && !power_only.contains(s)).collect();
    // Passive units: two-pin parts joined by signal nets.
    let mut unit_of: BTreeMap<usize, usize> = BTreeMap::new();
    let mut units: Vec<Vec<usize>> = Vec::new();
    for &r in &passives {
        if unit_of.contains_key(&r) {
            continue;
        }
        let key = units.len();
        let mut unit = vec![r];
        unit_of.insert(r, key);
        let mut stack = vec![r];
        while let Some(cur) = stack.pop() {
            for p in &board.syms[cur].pins {
                if !sig(board, p.net) {
                    continue;
                }
                for &o in on_net.get(&p.net.unwrap_or(0)).map(Vec::as_slice).unwrap_or(&[]) {
                    if passives.contains(&o) && !unit_of.contains_key(&o) {
                        unit_of.insert(o, key);
                        unit.push(o);
                        stack.push(o);
                    }
                }
            }
        }
        unit.sort_by_key(|s| pos[s]);
        units.push(unit);
    }
    let mut banks: BTreeMap<Vec<u32>, Vec<usize>> = BTreeMap::new();
    for unit in &units {
        let nets: BTreeSet<u32> = unit
            .iter()
            .flat_map(|&u| board.syms[u].pins.iter().filter_map(|p| p.net))
            .filter(|&n| sig(board, Some(n)))
            .collect();
        if nets.is_empty() {
            for &u in unit {
                let rails: Vec<u32> = {
                    let mut v: Vec<u32> = board.syms[u].pins.iter().filter_map(|p| p.net).collect();
                    v.sort_unstable();
                    v.dedup();
                    v
                };
                banks.entry(rails).or_default().push(u);
            }
            continue;
        }
        let mut cands: Vec<usize> =
            nets.iter().flat_map(|n| on_net[n].iter().copied()).filter(|o| anchors.contains(o)).collect();
        cands.sort_by_key(|s| pos[s]);
        cands.dedup();
        let pick = cands
            .iter()
            .copied()
            .find(|&c| board.syms[c].connector())
            .or_else(|| cands.iter().copied().min_by_key(|&a| (board.syms[a].pins.len(), pos[&a])));
        for &u in unit {
            home.insert(u, pick.unwrap_or(unit[0]));
        }
    }
    for (rails, bank) in &banks {
        let mut rest = Vec::new();
        for &c in bank {
            match path_next.get(&c) {
                Some(&a) => {
                    home.insert(c, a);
                }
                None => rest.push(c),
            }
        }
        if rest.is_empty() {
            continue;
        }
        let rail: Vec<u32> = rails.iter().copied().filter(|&n| board.net(n).kind == Kind::Power).collect();
        let on_rail: Vec<usize> =
            anchors.iter().copied().filter(|&a| power_rails(board, a).iter().any(|n| rail.contains(n))).collect();
        let regs: Vec<usize> = on_rail
            .iter()
            .copied()
            .filter(|&a| !board.syms[a].connector() && power_rails(board, a).len() >= 2)
            .collect();
        let mut ics: Vec<usize> = on_rail.iter().copied().filter(|&a| !board.syms[a].connector()).collect();
        ics.sort_by_key(|&a| (std::cmp::Reverse(board.syms[a].pins.len()), pos[&a]));
        let mut pick = regs.first().or(ics.first()).or(on_rail.first()).copied();
        if pick.is_none() {
            pick = rail
                .iter()
                .flat_map(|n| on_net[n].iter().copied())
                .filter(|o| !rest.contains(o))
                .find_map(|o| home.get(&o).copied());
        }
        // With several ICs on the rail and no regulator, a cap goes with the IC the board declares last before it
        // (a part's decoupling is written beside it): a board of many channels keeps each channel's caps, instead
        // of every cap on the rail piling into one region.
        let ics_in_order: Vec<usize> = {
            let mut v: Vec<usize> = on_rail.iter().copied().filter(|&a| !board.syms[a].connector()).collect();
            v.sort_by_key(|a| pos[a]);
            v
        };
        for &c in &rest {
            let near = if regs.is_empty() && ics_in_order.len() > 1 {
                ics_in_order.iter().copied().take_while(|a| pos[a] < pos[&c]).last()
            } else {
                None
            };
            home.insert(c, near.or(pick).unwrap_or(rest[0]));
        }
    }
    for &c in &power_only {
        let rail: Vec<u32> =
            board.syms[c].pins.iter().filter_map(|p| p.net).filter(|&n| board.net(n).kind == Kind::Power).collect();
        let h =
            rail.iter().flat_map(|n| on_net[n].iter().copied()).filter(|&o| o != c).find_map(|o| home.get(&o).copied());
        home.insert(c, h.unwrap_or(c));
    }
    // A unit of a part of several units that carries only supplies goes with a sibling unit.
    for &r in parts {
        let s = &board.syms[r];
        if s.units > 1
            && !anchors.contains(&r)
            && !follows.contains_key(&r)
            && !s.pins.iter().any(|p| sig(board, p.net))
        {
            let sib =
                board.units_of[&s.reference].iter().copied().find(|&o| o != r && home.get(&o).is_some_and(|&h| h != r));
            if let Some(o) = sib {
                let h = home[&o];
                home.insert(r, h);
            }
        }
    }
    for &r in parts {
        if !follows.contains_key(&r) {
            home.entry(r).or_insert(r);
        }
    }
    for &r in parts {
        if follows.contains_key(&r) {
            let mut cur = r;
            let mut seen = BTreeSet::new();
            while let Some(&t) = follows.get(&cur) {
                if !seen.insert(cur) {
                    break;
                }
                cur = t;
            }
            let h = home.get(&cur).copied().unwrap_or(cur);
            home.insert(r, h);
        }
    }
    let mut roots: Vec<usize> = Vec::new();
    for &r in parts {
        if let Some(&h) = home.get(&r) {
            if !roots.contains(&h) {
                roots.push(h);
            }
        }
    }
    let mut all_anchors: Vec<usize> = anchors.iter().copied().chain(roots.iter().copied()).collect();
    all_anchors.sort_by_key(|s| pos.get(s).copied().unwrap_or(usize::MAX));
    all_anchors.dedup();
    let mut adj: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (n, rs) in &on_net {
        if !sig(board, Some(*n)) {
            continue;
        }
        let hs: BTreeSet<usize> = rs.iter().filter_map(|r| home.get(r).copied()).collect();
        for &a in &hs {
            adj.entry(a).or_default().extend(hs.iter().copied().filter(|&b| b != a));
        }
    }
    let comps = |nodes: &[usize]| -> Vec<Vec<usize>> {
        let set: BTreeSet<usize> = nodes.iter().copied().collect();
        let mut out = Vec::new();
        let mut done = BTreeSet::new();
        for &a in nodes {
            if done.contains(&a) {
                continue;
            }
            let mut comp = Vec::new();
            let mut q = vec![a];
            done.insert(a);
            while let Some(c) = q.pop() {
                comp.push(c);
                let mut next: Vec<usize> = adj
                    .get(&c)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|o| set.contains(o) && !done.contains(o))
                    .collect();
                next.sort_by_key(|s| pos.get(s).copied().unwrap_or(usize::MAX));
                for o in next {
                    done.insert(o);
                    q.push(o);
                }
            }
            comp.sort_by_key(|s| pos.get(s).copied().unwrap_or(usize::MAX));
            out.push(comp);
        }
        out
    };
    let mut groups: Vec<(Vec<usize>, bool)> = Vec::new();
    let mut work = comps(&all_anchors);
    while !work.is_empty() {
        let c = work.remove(0);
        if c.len() <= 2 {
            groups.push((c, false));
            continue;
        }
        let set: BTreeSet<usize> = c.iter().copied().collect();
        let cut = *c
            .iter()
            .max_by_key(|&&a| {
                (
                    adj.get(&a).map_or(0, |n| n.intersection(&set).count()),
                    board.syms[a].pins.len(),
                    std::cmp::Reverse(pos.get(&a).copied().unwrap_or(0)),
                )
            })
            .unwrap_or(&c[0]);
        groups.push((vec![cut], true));
        let rest: Vec<usize> = c.into_iter().filter(|&a| a != cut).collect();
        let mut next = comps(&rest);
        next.extend(work);
        work = next;
    }
    let mut out = Vec::new();
    for (anchors_r, hub) in groups {
        let mut members: Vec<usize> =
            parts.iter().copied().filter(|r| home.get(r).is_some_and(|h| anchors_r.contains(h))).collect();
        members.sort_by_key(|s| pos[s]);
        if members.is_empty() {
            continue;
        }
        let ld = lead(board, &anchors_r);
        let mut ordered = vec![ld];
        ordered.extend(anchors_r.iter().copied().filter(|&a| a != ld));
        let title = ordered
            .iter()
            .map(|&a| format!("{} {}", board.syms[a].shown(), board.syms[a].value).trim().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let regulator =
            !hub && anchors_r.iter().any(|&a| !board.syms[a].connector() && power_rails(board, a).len() >= 2);
        out.push(Region {
            name: format!("{AUTO}{}", board.syms[ld].key),
            title,
            members,
            anchors: ordered,
            declared: None,
            hub,
            regulator,
            outline: true,
            row: 0,
            col: 0,
            stack: 0,
            note: String::new(),
            face: None,
            alone: false,
        });
    }
    out
}

/// A declared region's anchor: its member a `SchPlace` with no anchor names, else its connector, else its member of
/// most pins among those no relation line hangs, else its first.
fn declared_anchor(board: &Board, core: &SchCore, members: &[usize]) -> Option<usize> {
    let place = |s: usize| core.places.iter().find(|p| p.key == board.syms[s].key);
    if let Some(&m) =
        members.iter().find(|&&m| matches!(place(m).map(|p| &p.anchor), Some(pcbc_model::sch::PlaceAnchor::Region)))
    {
        return Some(m);
    }
    let free: Vec<usize> = members
        .iter()
        .copied()
        .filter(|&m| {
            !matches!(
                place(m).map(|p| &p.anchor),
                Some(
                    pcbc_model::sch::PlaceAnchor::To { .. }
                        | pcbc_model::sch::PlaceAnchor::Along { .. }
                        | pcbc_model::sch::PlaceAnchor::Below { .. }
                )
            )
        })
        .collect();
    let cands: Vec<usize> = free.iter().copied().filter(|&m| is_anchor(board, m)).collect();
    if !cands.is_empty() {
        return Some(lead(board, &cands));
    }
    free.first().or(members.first()).copied()
}

/// The symbols a declared region's `members` names: a key, or a part's reference standing for every unit of it no
/// other region names.
pub fn members_of(board: &Board, core: &SchCore, r: &SchRegion) -> Vec<usize> {
    let named: BTreeSet<&str> =
        core.regions.iter().flat_map(|o| o.members.iter()).filter(|m| m.contains(':')).map(String::as_str).collect();
    let mut out = Vec::new();
    for m in &r.members {
        if let Some(s) = board.sym(m) {
            out.push(s);
        } else if let Some(units) = board.units_of.get(m) {
            out.extend(units.iter().copied().filter(|&u| !named.contains(board.syms[u].key.as_str())));
        }
    }
    out.sort_by_key(|&s| (board.syms[s].order, board.syms[s].unit));
    out.dedup();
    out
}

/// Every region of the sheet, in a fixed order (declared ones by their first member in the board, then inferred
/// ones), each with its grid cell.
pub fn regions(board: &Board, core: &SchCore, chains: &[Vec<(usize, usize)>]) -> Vec<Region> {
    let all: Vec<usize> = (0..board.syms.len()).collect();
    let autos: Vec<usize> = (0..core.regions.len()).filter(|&i| core.regions[i].name.starts_with(AUTO)).collect();
    // An auto-… line whose members are the inference's is that inferred region; the others are closed. The
    // inference runs over every symbol outside the closed ones, until the set of neutral lines is stable.
    let mut neutral: BTreeSet<usize> = autos.iter().copied().collect();
    let (closed, inferred) = loop {
        let closed: Vec<usize> = (0..core.regions.len()).filter(|i| !neutral.contains(i)).collect();
        let taken: BTreeSet<usize> = closed.iter().flat_map(|&i| members_of(board, core, &core.regions[i])).collect();
        let free: Vec<usize> = all.iter().copied().filter(|s| !taken.contains(s)).collect();
        let inferred = infer(board, core, &free, chains);
        let still: BTreeSet<usize> = neutral
            .iter()
            .copied()
            .filter(|&i| {
                let r = &core.regions[i];
                let want: BTreeSet<usize> = members_of(board, core, r).into_iter().collect();
                inferred.iter().any(|g| g.name == r.name && g.members.iter().copied().collect::<BTreeSet<_>>() == want)
            })
            .collect();
        if still == neutral {
            break (closed, inferred);
        }
        neutral = still;
    };
    let mut declared: Vec<Region> = Vec::new();
    for &i in &closed {
        let r = &core.regions[i];
        let members = members_of(board, core, r);
        if members.is_empty() {
            continue;
        }
        let anchor = declared_anchor(board, core, &members);
        let mut anchors: Vec<usize> = anchor.into_iter().collect();
        anchors.extend(
            members
                .iter()
                .copied()
                .filter(|&m| Some(m) != anchor && is_anchor(board, m) && hung_target(board, core, m).is_none()),
        );
        let regulator = anchor.is_some_and(|a| {
            !board.syms[a].connector()
                && power_rails(board, a).len() >= 2
                && !board.syms[a].pins.iter().any(|p| sig(board, p.net))
        });
        declared.push(Region {
            name: r.name.clone(),
            title: r.title.clone().unwrap_or_else(|| r.name.clone()),
            members,
            anchors,
            declared: Some(i),
            hub: false,
            regulator,
            outline: true,
            row: 0,
            col: 0,
            stack: 0,
            note: String::new(),
            face: None,
            alone: false,
        });
    }
    declared.sort_by_key(|r| (r.members.first().map(|&s| (board.syms[s].order, board.syms[s].unit)), r.name.clone()));
    let mut out = declared;
    for mut g in inferred {
        if let Some(&i) = neutral.iter().find(|&&i| core.regions[i].name == g.name) {
            g.declared = Some(i);
            if let Some(t) = &core.regions[i].title {
                g.title = t.clone();
            }
        }
        out.push(g);
    }
    let single = out.len() == 1;
    for r in out.iter_mut() {
        let line = r.declared.map(|i| &core.regions[i]);
        r.outline = line.and_then(|l| l.outline).unwrap_or(!single);
    }
    grid(board, core, &mut out);
    out
}

/// Each region's grid cell (§2.4).
fn grid(board: &Board, core: &SchCore, regions: &mut [Region]) {
    let sig_nets = |r: &Region| -> BTreeSet<u32> {
        r.members
            .iter()
            .flat_map(|&s| board.syms[s].pins.iter().filter_map(|p| p.net))
            .filter(|&n| sig(board, Some(n)))
            .collect()
    };
    let nets: Vec<BTreeSet<u32>> = regions.iter().map(sig_nets).collect();
    let n = regions.len();
    // Hubs: inferred hubs, and with none, the region sharing nets with the most others when there are three or more.
    let mut hubs: Vec<usize> = (0..n).filter(|&i| regions[i].hub).collect();
    if hubs.is_empty() && n >= 3 {
        let deg = |i: usize| (0..n).filter(|&j| j != i && !nets[i].is_disjoint(&nets[j])).count();
        let best = (0..n).filter(|&i| !regions[i].regulator).max_by_key(|&i| (deg(i), std::cmp::Reverse(i)));
        if let Some(b) = best {
            if deg(b) >= 2 {
                hubs.push(b);
            }
        }
    }
    let shared = |i: usize, j: usize| nets[i].intersection(&nets[j]).count();
    // Hubs left to right: the most connected in the middle.
    hubs.sort_by_key(|&h| std::cmp::Reverse((0..n).filter(|&j| j != h).map(|j| shared(h, j)).sum::<usize>()));
    let mut order: Vec<usize> = Vec::new();
    for (k, &h) in hubs.iter().enumerate() {
        if k % 2 == 0 {
            order.push(h);
        } else {
            order.insert(0, h);
        }
    }
    let mut col_of_hub: BTreeMap<usize, u32> = BTreeMap::new();
    for (k, &h) in order.iter().enumerate() {
        col_of_hub.insert(h, 3 * k as u32 + 1);
    }
    let mut stacks: BTreeMap<(u32, u32), Vec<(f64, usize)>> = BTreeMap::new();
    let mut top_col = 0u32;
    for i in 0..n {
        let decl = regions[i].declared.map(|d| &core.regions[d]);
        let (row, col, note, key);
        if let Some(&c) = col_of_hub.get(&i) {
            row = 1;
            col = c;
            key = 0.0;
            note = "hub".to_string();
        } else if regions[i].regulator {
            row = 0;
            col = top_col;
            top_col += 1;
            key = 0.0;
            note = "regulator".to_string();
        } else if let Some(&h) = order.iter().max_by_key(|&&h| (shared(i, h), std::cmp::Reverse(h))) {
            // Beside the hub it shares most with, on the side of the hub pins it reaches.
            let hub = &regions[h];
            let mut left = 0;
            let mut right = 0;
            let mut ys = Vec::new();
            for &s in &hub.anchors[..1] {
                for p in &board.syms[s].pins {
                    if p.net.is_some_and(|n| nets[i].contains(&n)) {
                        if p.at.0 < 0.0 {
                            left += 1;
                        } else {
                            right += 1;
                        }
                        ys.push(-p.at.1);
                    }
                }
            }
            let mean = if ys.is_empty() { 0.0 } else { ys.iter().sum::<f64>() / ys.len() as f64 };
            row = 1;
            col = if right > left { col_of_hub[&h] + 1 } else { col_of_hub[&h] - 1 };
            key = mean;
            note = format!("beside {} ({} pins left, {} right)", hub.name, left, right);
            regions[i].face =
                Some(if right > left { pcbc_model::sch::Side::Left } else { pcbc_model::sch::Side::Right });
        } else {
            row = 1;
            col = 3 * order.len() as u32 + i as u32;
            key = 0.0;
            note = "alone".to_string();
            regions[i].alone = decl.is_none_or(|d| d.row.is_none() && d.col.is_none());
        }
        let row = decl.and_then(|d| d.row).unwrap_or(row);
        let col = decl.and_then(|d| d.col).unwrap_or(col);
        regions[i].row = row;
        regions[i].col = col;
        regions[i].note = note;
        stacks.entry((row, col)).or_default().push((key, i));
    }
    for v in stacks.values_mut() {
        v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (k, &(_, i)) in v.iter().enumerate() {
            regions[i].stack = k as u32;
        }
    }
}
