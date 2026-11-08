//! The one pass (docs/rust-architecture.md §18.3): the core's lines bound to the circuit, the schedule, and each part's
//! pose in it. A lock takes its pose; an edge part docks with the parts hung on it; a `to=` part takes the best legal
//! candidate around its pin; any other part is the generator's first draft by the objective. Candidates are generated
//! against what is earlier in the schedule and filtered by every fixed item, and a score counts only what is earlier,
//! so gen's lines pasted into the core are a fixed point.

use crate::attach::{around, candidates, dock, Hit, Target};
use crate::decoupling::Decoupling;
use crate::foot::Foot;
use crate::objective::{Objective, Relation};
use crate::scene::{Blocker, Scene};
use pcbc_model::layout::{
    grid_nearest, grid_toward, mm_text, Anchor, BoxTerm, LayoutCore, Nm, Pose, Rect, Side, Turn,
};
use pcbc_model::{Design, Fact, NetKind, Span};
use std::collections::{BTreeMap, BTreeSet};

/// How a part's pose was decided.
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    /// `at=` or box terms.
    Lock,
    /// `edge=`.
    Edge { side: Side, along: Option<BoxTerm> },
    /// `to=`.
    Relation { target: String, side: Option<Side> },
    /// No line: the generator's draft.
    Draft,
}

/// One part's decision, bound to the circuit.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub how: How,
    pub rotate: Option<Turn>,
    /// The core line, when there is one.
    pub line: Option<Span>,
    /// The lock's pose (`How::Lock`).
    pub pose: Option<Pose>,
    /// The relation's pads (`How::Relation`).
    pub relation: Option<Relation>,
    /// The core line as written (`Place(...)`), for gen.
    pub anchor: Option<Anchor>,
}

/// The circuit's foot index of a reference.
fn foot_of(scene: &Scene, r: &str) -> Option<usize> {
    scene.feet.iter().position(|f| f.reference == r)
}

/// Resolve box terms onto the grid away from the written side (§5d): `left=8` puts the courtyard's left edge at 8 and
/// the origin on the next grid line to the right of that.
pub fn box_pose(f: &Foot, x: BoxTerm, y: BoxTerm, turn: Turn) -> Pose {
    let cb = f.courtyard.turned(turn);
    let ox = match x.side {
        Side::Right => grid_toward(x.at - cb.x1, -1),
        _ => grid_toward(x.at - cb.x0, 1),
    };
    let oy = match y.side {
        Side::Bottom => grid_toward(y.at - cb.y1, -1),
        _ => grid_toward(y.at - cb.y0, 1),
    };
    Pose { at: (ox, oy), turn }
}

/// One along-edge or box term resolved onto the grid away from its side: the origin coordinate.
fn term_origin(f: &Foot, t: BoxTerm, turn: Turn) -> Nm {
    let cb = f.courtyard.turned(turn);
    match t.side {
        Side::Left => grid_toward(t.at - cb.x0, 1),
        Side::Right => grid_toward(t.at - cb.x1, -1),
        Side::Top => grid_toward(t.at - cb.y0, 1),
        Side::Bottom => grid_toward(t.at - cb.y1, -1),
    }
}

/// Bind every core line to the circuit: one decision per foot (a part with no line is a draft), and the facts.
pub fn bind(core: &LayoutCore, scene: &Scene) -> (Vec<Decision>, Vec<Fact>) {
    let n = scene.feet.len();
    let mut out: Vec<Decision> = (0..n)
        .map(|_| Decision { how: How::Draft, rotate: None, line: None, pose: None, relation: None, anchor: None })
        .collect();
    let mut facts = Vec::new();
    for p in &core.places {
        let what = format!("Place({:?})", p.key);
        let Some(i) = foot_of(scene, &p.key) else {
            facts.push(
                Fact::error("place.unknown", format!("{what} names {}, which is no part of the board", p.key))
                    .at(Some(p.at.clone()))
                    .items([p.key.clone()]),
            );
            continue;
        };
        let f = &scene.feet[i];
        let mut d = Decision {
            how: How::Draft,
            rotate: p.rotate,
            line: Some(p.at.clone()),
            pose: None,
            relation: None,
            anchor: Some(p.anchor.clone()),
        };
        match &p.anchor {
            Anchor::At { x, y } => {
                d.how = How::Lock;
                d.pose = Some(Pose { at: (*x, *y), turn: p.rotate.unwrap_or(Turn::R0) });
            }
            Anchor::Box { x, y } => {
                d.how = How::Lock;
                d.pose = Some(box_pose(f, *x, *y, p.rotate.unwrap_or(Turn::R0)));
            }
            Anchor::Edge { side, along } => d.how = How::Edge { side: *side, along: *along },
            Anchor::To { target, side } => {
                let (tr, tpin) = target.split_once('.').unwrap_or((target.as_str(), ""));
                let refuse = |m: String| Fact::error("place.relation", format!("{what}: {m}")).at(Some(p.at.clone()));
                let Some(t) = foot_of(scene, tr) else {
                    facts.push(refuse(format!("to={target:?} names {tr}, which is no part of the board")));
                    continue;
                };
                if t == i {
                    facts.push(refuse(format!("to={target:?} names the part itself")));
                    continue;
                }
                let tf = &scene.feet[t];
                let tpads: Vec<usize> = {
                    let by_pin: Vec<usize> =
                        (0..tf.pads.len()).filter(|k| tf.pads[*k].pin.as_deref() == Some(tpin)).collect();
                    if by_pin.is_empty() {
                        (0..tf.pads.len()).filter(|k| tf.pads[*k].number == tpin).collect()
                    } else {
                        by_pin
                    }
                };
                if tpads.is_empty() {
                    facts.push(refuse(format!("to={target:?}: {tr} has no pin or pad {tpin}")));
                    continue;
                }
                let Some(net) = tpads.iter().find_map(|k| tf.pads[*k].net.clone()) else {
                    facts.push(refuse(format!("to={target:?} is on no net")));
                    continue;
                };
                let own: Vec<usize> = f.pads_on(&net).map(|(k, _)| k).collect();
                if own.is_empty() {
                    facts.push(
                        refuse(format!("to={target:?} is on net {net}, and {} has no pad on it", p.key))
                            .items([net.clone()]),
                    );
                    continue;
                }
                d.how = How::Relation { target: target.clone(), side: *side };
                d.relation = Some(Relation { own, target: tpads.into_iter().map(|k| (t, k)).collect() });
            }
        }
        out[i] = d;
    }
    // A relation whose chain comes back to itself is refused at each of its lines.
    for i in 0..n {
        let mut seen = BTreeSet::new();
        let mut j = i;
        while let Some(r) = &out[j].relation {
            if !seen.insert(j) {
                break;
            }
            j = r.target[0].0;
            if j == i {
                facts.push(
                    Fact::error(
                        "place.cycle",
                        format!("Place({:?}, to=...): its chain of to= relations comes back to it", scene.feet[i].reference),
                    )
                    .at(out[i].line.clone()),
                );
                break;
            }
        }
    }
    let cyclic: Vec<usize> = facts
        .iter()
        .filter(|f| f.code == "place.cycle")
        .filter_map(|f| out.iter().position(|d| d.line == f.at))
        .collect();
    for i in cyclic {
        out[i].how = How::Draft;
        out[i].relation = None;
    }
    (out, facts)
}

/// One step of the schedule: a part alone, or an edge part with the parts hung on it by `to=` (placed with it).
#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    One(usize),
    Group(usize, Vec<usize>),
}

/// The schedule, from the circuit and the core's relations only (never from whether a line is a lock): parts by
/// numbered pad count descending, then reference; each `to=` part after its target; an edge part's `to=` tree with it;
/// and each decap straight after a load of its rail (`deal`), so the parts that crowd a load's pin cannot take the
/// decap's spot first (owner, 2026-11-07, §23 #31). Returns the slots and each foot's rank (its position in the pass).
pub fn schedule(scene: &Scene, decisions: &[Decision], parts: usize, decoupling: &Decoupling) -> (Vec<Slot>, Vec<usize>) {
    let numbered = |i: usize| scene.feet[i].pads.iter().filter(|p| !p.number.is_empty()).count();
    let mut base: Vec<usize> = (0..parts).collect();
    base.sort_by(|a, b| numbered(*b).cmp(&numbered(*a)).then(scene.feet[*a].reference.cmp(&scene.feet[*b].reference)));
    let dealt = dealt_decaps(&base, decisions, decoupling);
    base.retain(|i| !dealt.contains(i));
    let slots = order(&base, decisions, parts);
    let after = deal(&slots, &dealt, decisions, decoupling);
    let mut out = Vec::with_capacity(slots.len() + dealt.len());
    for s in slots {
        let feet: Vec<usize> = match &s {
            Slot::One(i) => vec![*i],
            Slot::Group(e, ms) => std::iter::once(*e).chain(ms.iter().copied()).collect(),
        };
        out.push(s);
        for f in feet {
            out.extend(after.get(&f).into_iter().flatten().map(|d| Slot::One(*d)));
        }
    }
    let mut rank = vec![usize::MAX; scene.feet.len()];
    let mut k = 0;
    for s in &out {
        match s {
            Slot::One(i) => {
                rank[*i] = k;
                k += 1;
            }
            Slot::Group(e, ms) => {
                rank[*e] = k;
                k += 1;
                for m in ms {
                    rank[*m] = k;
                    k += 1;
                }
            }
        }
    }
    (out, rank)
}

/// The decaps the schedule deals to a load, in base order: every decap whose rail has a load, but one that is a
/// relation's own part or target, or an edge part (the core's line orders those).
fn dealt_decaps(base: &[usize], decisions: &[Decision], decoupling: &Decoupling) -> Vec<usize> {
    let targeted: BTreeSet<usize> =
        decisions.iter().filter_map(|d| d.relation.as_ref()).flat_map(|r| r.target.iter().map(|t| t.0)).collect();
    base.iter()
        .copied()
        .filter(|i| {
            decoupling.decaps.get(i).is_some_and(|d| decoupling.loads.get(&d.rail).is_some_and(|l| !l.is_empty()))
                && decisions[*i].relation.is_none()
                && !matches!(decisions[*i].how, How::Edge { .. })
                && !targeted.contains(i)
        })
        .collect()
}

/// Each dealt decap to a load of its rail: the load with the fewest decaps so far (a relation decap whose target pin
/// is the load counts for it), ties to the load scheduled first; the decaps in base order. The objective's first
/// physics tier spreads decaps over the loads the same way, so a decap drafted after its load finds that load the
/// placed one with fewest decaps. Returns foot → the decaps drafted straight after it.
fn deal(slots: &[Slot], dealt: &[usize], decisions: &[Decision], decoupling: &Decoupling) -> BTreeMap<usize, Vec<usize>> {
    let order: Vec<usize> = slots
        .iter()
        .flat_map(|s| match s {
            Slot::One(i) => vec![*i],
            Slot::Group(e, ms) => std::iter::once(*e).chain(ms.iter().copied()).collect(),
        })
        .collect();
    let at: BTreeMap<usize, usize> = order.iter().enumerate().map(|(k, f)| (*f, k)).collect();
    let mut count: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (i, d) in decisions.iter().enumerate() {
        let (Some(r), Some(c)) = (&d.relation, decoupling.decaps.get(&i)) else { continue };
        let loads = decoupling.loads.get(&c.rail).map(Vec::as_slice).unwrap_or(&[]);
        if let Some(l) = r.target.iter().find(|t| loads.contains(t)) {
            *count.entry(*l).or_default() += 1;
        }
    }
    let mut after: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &c in dealt {
        let rail = &decoupling.decaps[&c].rail;
        let mut loads: Vec<(usize, usize)> = decoupling.loads[rail].iter().copied().filter(|l| at.contains_key(&l.0)).collect();
        loads.sort_by_key(|l| (at[&l.0], l.1));
        let Some(l) = loads.into_iter().min_by_key(|l| (count.get(l).copied().unwrap_or(0), at[&l.0], l.1)) else { continue };
        *count.entry(l).or_default() += 1;
        after.entry(l.0).or_default().push(c);
    }
    after
}

/// Slots for `base` (parts in base order): each `to=` part after its target, an edge part's `to=` tree with it.
fn order(base: &[usize], decisions: &[Decision], parts: usize) -> Vec<Slot> {
    let target = |i: usize| decisions[i].relation.as_ref().map(|r| r.target[0].0);
    let root = |i: usize| {
        let mut j = i;
        let mut steps = 0;
        while let Some(t) = target(j) {
            j = t;
            steps += 1;
            if steps > parts {
                break;
            }
        }
        j
    };
    let edge = |i: usize| matches!(decisions[i].how, How::Edge { .. });
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &i in base {
        let r = root(i);
        if r != i && edge(r) {
            groups.entry(r).or_default().push(i);
        }
    }
    let in_group: BTreeSet<usize> = groups.values().flatten().copied().collect();
    let mut done = vec![false; parts];
    let mut slots = Vec::new();
    fn emit(
        i: usize,
        done: &mut Vec<bool>,
        slots: &mut Vec<Slot>,
        target: &dyn Fn(usize) -> Option<usize>,
        in_group: &BTreeSet<usize>,
        groups: &BTreeMap<usize, Vec<usize>>,
        depth: usize,
    ) {
        if done[i] || in_group.contains(&i) || depth > done.len() {
            return;
        }
        done[i] = true;
        if let Some(t) = target(i) {
            if !done[t] {
                done[i] = false;
                emit(t, done, slots, target, in_group, groups, depth + 1);
                done[i] = true;
            }
        }
        match groups.get(&i) {
            Some(members) => {
                // Members in base order, each after its target.
                let mut order: Vec<usize> = Vec::new();
                let mut placed: BTreeSet<usize> = BTreeSet::from([i]);
                let mut left: Vec<usize> = members.clone();
                while !left.is_empty() {
                    let before = left.len();
                    left.retain(|m| {
                        if target(*m).is_some_and(|t| placed.contains(&t)) {
                            order.push(*m);
                            placed.insert(*m);
                            false
                        } else {
                            true
                        }
                    });
                    if left.len() == before {
                        order.append(&mut left);
                    }
                }
                for m in &order {
                    done[*m] = true;
                }
                slots.push(Slot::Group(i, order));
            }
            None => slots.push(Slot::One(i)),
        }
    }
    for &i in base {
        emit(i, &mut done, &mut slots, &target, &in_group, &groups, 0);
    }
    slots
}

/// Two courtyard reaches within this (nm) are alike: the edge-face tie, a measuring tolerance (owner preference,
/// direction §4c "Measuring tolerances", 2026-11-07).
pub const EDGE_FACE_TIE_NM: Nm = 1_000;

/// The side an edge part faces in its own frame: the side its courtyard reaches farthest past its numbered pads'
/// copper; two sides alike (within `EDGE_FACE_TIE_NM`) is a tie (None).
pub fn face(f: &Foot) -> Option<Side> {
    let p = f.pad_box()?;
    let c = &f.courtyard;
    let mut d = [(Side::Left, p.x0 - c.x0), (Side::Right, c.x1 - p.x1), (Side::Top, p.y0 - c.y0), (Side::Bottom, c.y1 - p.y1)];
    d.sort_by_key(|x| std::cmp::Reverse(x.1));
    if (d[0].1 - d[1].1).abs() <= EDGE_FACE_TIE_NM {
        return None;
    }
    Some(d[0].0)
}

/// The turn that takes the part's face to `side`.
pub fn turn_to_face(face: Side, side: Side) -> Turn {
    Turn::ALL.into_iter().find(|t| t.side(face) == side).unwrap_or(Turn::R0)
}

/// Per-candidate blocker counts, for `place.no_spot`.
fn count(scene: &Scene, i: usize, tried: &[Pose]) -> String {
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for p in tried {
        for b in scene.blocked(i, p) {
            *by.entry(b.text()).or_default() += 1;
        }
    }
    let mut v: Vec<(String, usize)> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.iter().map(|(k, n)| format!("{n} by {k}")).collect::<Vec<_>>().join(", ")
}

/// What the pass produced besides the poses: facts and, per draft part, what anchored it.
pub struct Pass {
    pub facts: Vec<Fact>,
    /// Edge sides, their fixed line and the edge part that set it.
    pub edge_lines: BTreeMap<Side, (Nm, String)>,
}

fn sign(s: Side) -> i64 {
    match s {
        Side::Right | Side::Bottom => 1,
        Side::Left | Side::Top => -1,
    }
}

fn horizontal(s: Side) -> bool {
    matches!(s, Side::Left | Side::Right)
}

/// A pose moved along an axis.
fn shifted(p: Pose, dir: Side, by: Nm) -> Pose {
    Pose { at: if horizontal(dir) { (p.at.0 + by, p.at.1) } else { (p.at.0, p.at.1 + by) }, turn: p.turn }
}

/// The edge part's line offset from its origin toward `side`: its flush box's face (its courtyard, or its pads plus the
/// fab's edge clearance where they reach farther out): its mating face stands at the edge.
fn line_offset(f: &Foot, turn: Turn, side: Side) -> Nm {
    f.flush_box.turned(turn).side(side)
}

/// Run the pass.
pub fn run(design: &Design, scene: &mut Scene, decisions: &[Decision], slots: &[Slot], obj: &dyn Objective) -> Pass {
    let mut facts = Vec::new();
    let mut edge_lines: BTreeMap<Side, (Nm, String)> = BTreeMap::new();
    let kind = |n: &str| design.nets.iter().find(|x| x.name == n).map(|x| x.kind);
    for (i, d) in decisions.iter().enumerate() {
        if let (How::Lock, Some(p)) = (&d.how, d.pose) {
            scene.set_lock(i, p);
        }
        scene.flush[i] = matches!(d.how, How::Edge { .. });
    }
    // What a walk may cross: everything the scene holds and the targets. Past it nothing blocks, so a walk that reaches
    // it is free there: the box ends walks that a wall turned back, and needs no margin of its own.
    let world = |scene: &Scene, extra: &Rect| -> Rect { scene.world().map_or(*extra, |w| w.union(extra)) };
    for slot in slots {
        match slot {
            Slot::One(i) => {
                let i = *i;
                let d = &decisions[i];
                let f = scene.feet[i].clone();
                match &d.how {
                    How::Lock => {
                        let p = d.pose.unwrap_or(Pose { at: (0, 0), turn: Turn::R0 });
                        // What is earlier (a lock later in the schedule reports the pair itself), and the edges.
                        let mut blocked = scene.blocked_earlier(i, &p);
                        blocked.extend(scene.edge_hits(i, &p));
                        let parts: Vec<String> = blocked
                            .iter()
                            .filter(|b| !matches!(b, Blocker::Edge(_)))
                            .map(Blocker::text)
                            .collect();
                        if !parts.is_empty() {
                            facts.push(
                                Fact::error(
                                    "place.overlap",
                                    format!(
                                        "Place({:?}) at {} puts its courtyard {} over {}",
                                        f.reference,
                                        p.text(),
                                        f.world_courtyard(&p).text(),
                                        parts.join(", ")
                                    ),
                                )
                                .at(d.line.clone())
                                .items(parts),
                            );
                        }
                        let edges: Vec<String> =
                            blocked.iter().filter(|b| matches!(b, Blocker::Edge(_))).map(Blocker::text).collect();
                        if !edges.is_empty() {
                            facts.push(
                                Fact::error(
                                    "place.outside",
                                    format!(
                                        "Place({:?}) at {} crosses {} (its courtyard past it, or a pad within the fab's {} mm edge clearance)",
                                        f.reference,
                                        p.text(),
                                        edges.join(", "),
                                        mm_text(scene.clearance)
                                    ),
                                )
                                .at(d.line.clone()),
                            );
                        }
                        scene.commit(i, p);
                    }
                    How::Relation { side, .. } => {
                        let r = d.relation.clone().unwrap_or(Relation { own: Vec::new(), target: Vec::new() });
                        let targets: Vec<Target> = r
                            .target
                            .iter()
                            .filter_map(|&(t, k)| {
                                let tp = scene.poses[t]?;
                                Some(Target { pad: scene.feet[t].pads[k].world(&tp), court: scene.feet[t].world_keep(&tp) })
                            })
                            .collect();
                        let turns: Vec<Turn> = d.rotate.map(|t| vec![t]).unwrap_or(Turn::ALL.to_vec());
                        place_by_candidates(scene, i, &f, &r.own, &targets, *side, &turns, Some(&r), obj, &mut facts, d.line.clone(), world);
                    }
                    How::Draft => {
                        let (own, targets) = anchors(scene, i, &kind);
                        let turns: Vec<Turn> = Turn::ALL.to_vec();
                        if targets.is_empty() {
                            place_unanchored(scene, i, &f, &turns, obj, &mut facts, world);
                        } else {
                            place_by_candidates(scene, i, &f, &own, &targets, None, &turns, None, obj, &mut facts, None, world);
                        }
                    }
                    How::Edge { .. } => place_group(design, scene, decisions, i, &[], &mut facts, &mut edge_lines),
                }
            }
            Slot::Group(e, members) => {
                place_group(design, scene, decisions, *e, members, &mut facts, &mut edge_lines);
            }
        }
    }
    Pass { facts, edge_lines }
}

fn no_spot(reference: &str, near: &str, counts: &str) -> Fact {
    let tail = if counts.is_empty() {
        ": no candidate pose was found to try".to_string()
    } else {
        format!(": of the candidates tried, {counts}")
    };
    Fact::error("place.no_spot", format!("{reference}: no legal pose {near}{tail}; it is not placed"))
        .items([reference.to_string()])
}

/// The draft's anchors: the earlier pads on its nets (a decoupling capacitor's rail; else its signal nets, when one of
/// them has an earlier pad; else its supplies; never a ground, which every part shares), and its own pads on those
/// nets.
pub(crate) fn anchors(scene: &Scene, i: usize, kind: &dyn Fn(&str) -> Option<NetKind>) -> (Vec<usize>, Vec<Target>) {
    let f = &scene.feet[i];
    let nets = f.nets();
    let signal: Vec<&str> = nets.iter().copied().filter(|n| !matches!(kind(n), Some(NetKind::Power | NetKind::Ground))).collect();
    let power: Vec<&str> = nets.iter().copied().filter(|n| kind(n) == Some(NetKind::Power)).collect();
    let is_decap = f.device == Some(pcbc_model::Device::Capacitor)
        && power.len() == 1
        && nets.iter().any(|n| kind(n) == Some(NetKind::Ground));
    let placed_on = |n: &&str| scene.by_net.get(*n).is_some_and(|v| v.iter().any(|(t, _)| *t != i && scene.poses[*t].is_some()));
    // A decap by its rail; any other part by its signal nets, else (none of them placed yet) by its supplies.
    let chosen: Vec<&str> = if is_decap || !signal.iter().any(placed_on) { power } else { signal };
    let mut own: Vec<usize> = Vec::new();
    let mut targets: Vec<Target> = Vec::new();
    for n in chosen {
        let Some(placed) = scene.by_net.get(n) else { continue };
        let mut any = false;
        for &(t, k) in placed {
            if t == i {
                continue;
            }
            let Some(tp) = scene.poses[t] else { continue };
            targets.push(Target { pad: scene.feet[t].pads[k].world(&tp), court: scene.feet[t].world_keep(&tp) });
            any = true;
        }
        if any {
            for (k, _) in f.pads_on(n) {
                if !own.contains(&k) {
                    own.push(k);
                }
            }
        }
    }
    (own, targets)
}

/// A part no earlier part shares a net with: candidates round everything placed (`attach::around`; round the origin on
/// an empty board), walked against what is earlier and filtered by every fixed item, the best by the objective. Only when none of them is legal does a
/// declared outline's free room add its own: candidates round the outline's centre. So a derived outline pasted into
/// the core keeps every draft where it stood (its pose was legal inside it, and the candidates it came from are the
/// same), and a declared outline whose corner is the origin still takes its parts.
fn place_unanchored(
    scene: &mut Scene,
    i: usize,
    f: &Foot,
    turns: &[Turn],
    obj: &dyn Objective,
    facts: &mut Vec<Fact>,
    world: impl Fn(&Scene, &Rect) -> Rect,
) {
    let hit_earlier = |p: &Pose| scene.hit(i, p, false);
    let hit_all = |p: &Pose| scene.hit(i, p, true);
    let first = scene.earlier_extent().unwrap_or(Rect::new(0, 0, 0, 0));
    let mut regions = vec![first];
    if let Some(o) = scene.outline {
        let (cx, cy) = o.centre();
        regions.push(Rect::new(cx, cy, cx, cy));
    }
    let mut tried: Vec<Pose> = Vec::new();
    let mut found = None;
    for r in &regions {
        // Walked against what is earlier, filtered by every fixed item (as `place_by_candidates`: a later lock only
        // removes candidates); against everything only when that leaves none.
        let w = world(scene, r);
        let mut cands = around(f, turns, r, &w, &hit_earlier);
        let mut legal: Vec<Pose> = cands.iter().copied().filter(|p| scene.blocked(i, p).is_empty()).collect();
        if legal.is_empty() {
            tried.append(&mut cands);
            cands = around(f, turns, r, &w, &hit_all);
            legal = cands.iter().copied().filter(|p| scene.blocked(i, p).is_empty()).collect();
        }
        tried.extend(cands);
        found = best_of(scene, i, &legal, None, obj);
        if found.is_some() {
            break;
        }
    }
    match found {
        Some((_, p)) => {
            facts.push(
                Fact::note(
                    "place.unanchored",
                    format!(
                        "{}: no part placed before it shares a signal or supply net with it, so its draft stands beside what is placed, at {}",
                        f.reference,
                        p.text()
                    ),
                )
                .items([f.reference.clone()]),
            );
            scene.commit(i, p);
        }
        None => {
            // The walks start beside what is placed: name what blocks the poses they started from.
            let mut starts: Vec<Pose> = regions
                .iter()
                .flat_map(|r| around(f, turns, r, &world(scene, r), &|_| Hit::Free))
                .collect();
            starts.extend(tried);
            facts.push(no_spot(&f.reference, "beside the placement or inside the outline", &count(scene, i, &starts)));
        }
    }
}

/// Candidates beside the targets, generated against the earlier items, filtered by every fixed item, scored; the best
/// committed. When every candidate is blocked by a lock or an edge, the walks run again against everything.
#[allow(clippy::too_many_arguments)]
fn place_by_candidates(
    scene: &mut Scene,
    i: usize,
    f: &Foot,
    own: &[usize],
    targets: &[Target],
    side: Option<Side>,
    turns: &[Turn],
    relation: Option<&Relation>,
    obj: &dyn Objective,
    facts: &mut Vec<Fact>,
    line: Option<Span>,
    world: impl Fn(&Scene, &Rect) -> Rect,
) {
    let tbox = targets.iter().map(|t| t.court).reduce(|a, b| a.union(&b)).unwrap_or(Rect::new(0, 0, 0, 0));
    let w = world(scene, &tbox);
    let hit_earlier = |p: &Pose| scene.hit(i, p, false);
    let mut tried = candidates(f, own, targets, side, turns, &w, &hit_earlier);
    let mut legal: Vec<Pose> = tried.iter().copied().filter(|p| scene.blocked(i, p).is_empty()).collect();
    if legal.is_empty() {
        let hit_all = |p: &Pose| scene.hit(i, p, true);
        let more = candidates(f, own, targets, side, turns, &w, &hit_all);
        legal = more.iter().copied().filter(|p| scene.blocked(i, p).is_empty()).collect();
        tried.extend(more);
    }
    let best = best_of(scene, i, &legal, relation, obj);
    match best {
        Some((_, p)) => scene.commit(i, p),
        None => {
            let near = match relation {
                Some(_) => "beside the pin its to= names".to_string(),
                None => "beside the parts it shares a net with".to_string(),
            };
            facts.push(no_spot(&f.reference, &near, &count(scene, i, &tried)).at(line));
        }
    }
}

/// The least candidate by the objective, the first on a tie. With a lower bound for every candidate, they are scored
/// in the order of their bounds (then their order) and the search stops at the first whose bound cannot beat the best
/// so far; with none, every candidate is scored in order, skipping one whose bound is no better than the best.
pub(crate) fn best_of(
    scene: &Scene,
    i: usize,
    legal: &[Pose],
    relation: Option<&Relation>,
    obj: &dyn Objective,
) -> Option<(crate::objective::Score, Pose)> {
    use std::cmp::Ordering;
    let bounds: Vec<Option<crate::objective::Score>> = legal.iter().map(|p| obj.bound(scene, i, p, relation)).collect();
    let sorted = !bounds.is_empty() && bounds.iter().all(Option::is_some);
    let mut order: Vec<usize> = (0..legal.len()).collect();
    if sorted {
        order.sort_by(|a, b| bounds[*a].as_ref().expect("all").order(bounds[*b].as_ref().expect("all")).then(a.cmp(b)));
    }
    let mut best: Option<(crate::objective::Score, usize)> = None;
    for k in order {
        if let (Some((b, bk)), Some(lb)) = (&best, &bounds[k]) {
            // A bound above the best, or equal to it on a later candidate, cannot win.
            if lb.order(b).then(k.cmp(bk)) != Ordering::Less {
                if sorted {
                    break;
                }
                continue;
            }
        }
        let s = obj.score(scene, i, &legal[k], relation);
        if best.as_ref().is_none_or(|(b, bk)| s.order(b).then(k.cmp(bk)) == Ordering::Less) {
            best = Some((s, k));
        }
    }
    best.map(|(s, k)| (s, legal[k]))
}

/// An edge part and its `to=` tree: shaped alone in the edge part's frame, then docked as one rigid body.
fn place_group(
    _design: &Design,
    scene: &mut Scene,
    decisions: &[Decision],
    e: usize,
    members: &[usize],
    facts: &mut Vec<Fact>,
    edge_lines: &mut BTreeMap<Side, (Nm, String)>,
) {
    let d = &decisions[e];
    let How::Edge { side, along } = d.how else { return };
    let f = scene.feet[e].clone();
    let turn = match d.rotate {
        Some(t) => t,
        None => match face(&f) {
            Some(fc) => turn_to_face(fc, side),
            None => {
                facts.push(
                    Fact::error(
                        "place.edge_face",
                        format!(
                            "Place({:?}, edge={:?}): its courtyard {} reaches equally far past its pads on two sides, so which side faces out is not stated; rotate= states it",
                            f.reference,
                            side.word(),
                            f.courtyard.text()
                        ),
                    )
                    .at(d.line.clone()),
                );
                Turn::R0
            }
        },
    };
    // Shape: the edge part at the origin, each member beside its target, against the group alone and inside the edge
    // part's line.
    let k = line_offset(&f, turn, side);
    let mut shaped: Vec<(usize, Pose)> = vec![(e, Pose { at: (0, 0), turn })];
    for &m in members {
        let md = &decisions[m];
        let Some(r) = &md.relation else { continue };
        let mf = scene.feet[m].clone();
        let targets: Vec<Target> = r
            .target
            .iter()
            .filter_map(|&(t, kk)| {
                let (_, tp) = shaped.iter().find(|(x, _)| *x == t)?;
                Some(Target { pad: scene.feet[t].pads[kk].world(tp), court: scene.feet[t].world_keep(tp) })
            })
            .collect();
        let feet = &scene.feet;
        let hit = |p: &Pose| -> Hit {
            let c = mf.world_keep(p);
            let beyond = match side {
                Side::Right => c.x1 > k,
                Side::Left => c.x0 < k,
                Side::Bottom => c.y1 > k,
                Side::Top => c.y0 < k,
            };
            if beyond {
                return Hit::Wall;
            }
            let rs: Vec<Rect> =
                shaped.iter().map(|(x, sp)| feet[*x].world_keep(sp)).filter(|r| r.overlaps(&c)).collect();
            if rs.is_empty() {
                Hit::Free
            } else {
                Hit::Rects(rs)
            }
        };
        let w = shaped.iter().map(|(x, sp)| feet[*x].world_keep(sp)).reduce(|a, b| a.union(&b)).unwrap_or(Rect::new(0, 0, 0, 0));
        let turns: Vec<Turn> = md.rotate.map(|t| vec![t]).unwrap_or(Turn::ALL.to_vec());
        let side_rel = match &md.how {
            How::Relation { side, .. } => *side,
            _ => None,
        };
        let cands = candidates(&mf, &r.own, &targets, side_rel, &turns, &w, &hit);
        let best = cands
            .iter()
            .map(|p| {
                let rel = r
                    .own
                    .iter()
                    .flat_map(|&o| {
                        let a = mf.pads[o].world(p);
                        targets.iter().map(move |t| crate::loops::octile(a, t.pad))
                    })
                    .fold(f64::INFINITY, f64::min);
                (rel, *p)
            })
            .reduce(|a, b| if b.0 < a.0 { b } else { a });
        match best {
            Some((_, p)) => shaped.push((m, p)),
            None => facts.push(no_spot(&mf.reference, &format!("beside its target in {}'s group", f.reference), "").at(md.line.clone())),
        }
    }
    // Along the edge: the written term, else centred on what was placed before it (else on the outline, else 0).
    let span = scene.earlier_extent().or(scene.outline);
    let cb = f.courtyard.turned(turn);
    let along_origin = match along {
        Some(t) => term_origin(&f, t, turn),
        None => match span {
            Some(s) => {
                if horizontal(side) {
                    grid_nearest((s.y0 + s.y1) / 2 - (cb.y0 + cb.y1) / 2)
                } else {
                    grid_nearest((s.x0 + s.x1) / 2 - (cb.x0 + cb.x1) / 2)
                }
            }
            None => 0,
        },
    };
    // Across: declared, flush at the outline's side and inward until legal; derived, from the farther of what is
    // placed and every placed pad plus the clearance, outward until legal.
    let sg = sign(side);
    // A side fixed from the start (a declared outline's, or a `Keepout(edge=)`'s face) is docked at like a declared one.
    let fixed_side = scene.outline.map(|o| (o.side(side), o.width().max(o.height()))).or_else(|| {
        scene.keepout_line(side).map(|(l, _)| (l, scene.world().map_or(0, |w| w.width().max(w.height()))))
    });
    let (start_across, dir, limit) = match fixed_side {
        Some((line, span)) => (grid_toward(line - k, -sg as i32), side.opposite(), span),
        None => {
            // The start: past everything placed and every lock (each one's keep and edge box: its courtyard, its pads
            // with the fab's edge clearance, its silk with the edge's tolerance) and the keepouts, and past a side an
            // earlier edge part fixed. A lock pasted from gen stood inside the line, so the start never passes where the
            // group docked.
            let mut l0: Option<Nm> = scene.dock_extent().map(|x| x.side(side));
            if let Some((fixed, _)) = edge_lines.get(&side) {
                l0 = Some(l0.map_or(*fixed, |o| if sg > 0 { o.max(*fixed) } else { o.min(*fixed) }));
            }
            let l0 = l0.unwrap_or(k);
            (grid_toward(l0 - k, sg as i32), side, Nm::MAX / 4)
        }
    };
    let origin = if horizontal(side) { (start_across, along_origin) } else { (along_origin, start_across) };
    let placed: Vec<(usize, Pose)> =
        shaped.iter().map(|(x, p)| (*x, Pose { at: (p.at.0 + origin.0, p.at.1 + origin.1), turn: p.turn })).collect();
    let refs: Vec<(&Foot, Pose)> = placed.iter().map(|(x, p)| (&scene.feet[*x], *p)).collect();
    let ids: Vec<usize> = placed.iter().map(|(x, _)| *x).collect();
    let hit = |m: usize, p: &Pose| scene.hit(ids[m], p, true);
    let shift = dock(&refs, dir, limit, &hit);
    match shift {
        Some(s) => {
            // The side is fixed before the group commits, so each member's reference room is found inside it, as it
            // is when the outline is declared (gen's Outline pasted into the core places the same board).
            let ep = shifted(placed[0].1, dir, s);
            let line = if horizontal(side) { ep.at.0 + k } else { ep.at.1 + k };
            if fixed_side.is_none() {
                let fixed = grid_toward(line, sg as i32);
                let entry = edge_lines.entry(side).or_insert((fixed, f.reference.clone()));
                if (sg > 0 && fixed > entry.0) || (sg < 0 && fixed < entry.0) {
                    *entry = (fixed, f.reference.clone());
                }
                let v = entry.0;
                scene.lines.insert(side, v);
            }
            for (x, p) in &placed {
                let q = shifted(*p, dir, s);
                scene.commit(*x, q);
            }
        }
        None => {
            // Name what stands in the group's way where it started docking.
            let mut by: Vec<String> = Vec::new();
            for (x, p) in &placed {
                let c = count(scene, *x, std::slice::from_ref(p));
                if !c.is_empty() {
                    by.push(if *x == e { c } else { format!("{} at the start: {c}", scene.feet[*x].reference) });
                }
            }
            facts.push(no_spot(&f.reference, &format!("on the {} edge", side.word()), &by.join("; ")).at(d.line.clone()))
        }
    }
}
