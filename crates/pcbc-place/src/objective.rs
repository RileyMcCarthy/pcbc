//! What a candidate pose is worth (docs/rust-architecture.md §18.4, §21). The `Objective` trait is where step 5's
//! router plugs in; `Physics` is the objective now: the AI's relation first, then decoupling (every load a decap of
//! its own), then the budgets the spec states, each kind in its own tiers (a decap's loop and `Loop(max_nh=)`, a
//! net's span, a length), then the measured quantities no budget bounds, and airwire last, a tie-breaker: **an engine
//! objective, never an enforced number**. Kinds are never summed into one number: the order of the tiers is the only
//! priority, and it is stated here and in the record. A score counts only what is earlier in the schedule (Rule F,
//! §18.3).
//!
//! **Loads.** A decap serves a load: a pin on its rail whose role (`part.star`'s `pin_roles=`, else its symbol's
//! electrical type) is `power_in`. A regulator's output (`power_out`) is a source, never a load. An IC's or a
//! transistor's pin on a rail whose role neither states is a missing input (`place.load_role`), never taken as a
//! load. Each decap serves the load its loop is least to; a candidate that leaves fewer loads with no decap of their
//! own is better, so the decaps spread over the loads before any load gets a second one.

use crate::loops::{estimate, height_over, octile, Model, Plane, PlaneCover, Step};
use crate::scene::Scene;
use pcbc_model::compiled::Compiled;
use pcbc_model::layout::Pose;
use pcbc_model::{Design, Device, Fact, NetKind, PinRole, ReqBody, Subject};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

/// A candidate's worth: its objective's tiers in order, compared tier by tier (lower is better; the first tier that
/// differs decides). No weight joins two tiers: the order is the only priority, and the objective states it (`tiers`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score(pub Vec<f64>);

impl Score {
    /// Tier by tier: the first tier that differs decides; a score that runs out first is the lesser.
    pub fn order(&self, o: &Score) -> Ordering {
        for (a, b) in self.0.iter().zip(&o.0) {
            match a.total_cmp(b) {
                Ordering::Equal => continue,
                x => return x,
            }
        }
        self.0.len().cmp(&o.0.len())
    }
}

/// The physics objective's measure of a candidate, tier by tier in the field order (`Physics::TIERS`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PhysicsScore {
    /// A `to=` part: octile mm between its pad on the net and the pin it names.
    pub relation_mm: f64,
    /// Loads on a decap's rail no decap serves, with this candidate placed.
    pub unserved: u32,
    /// Loop budgets broken (a decap's rail budget, a `Loop(max_nh=)`) and the sum of measured/limit - 1 over them.
    pub loop_fails: u32,
    pub loop_excess: f64,
    /// Span budgets broken (`NetReq(span_mm=)`) and their excess.
    pub span_fails: u32,
    pub span_excess: f64,
    /// Length budgets broken (`Path`/`Pair`/`Bus(length_mm=)`, by their octile lower bound) and their excess.
    pub length_fails: u32,
    pub length_excess: f64,
    /// The nH of the loops measured (a decap's to the load it serves, a stated loop's), budget or none: a loop under
    /// its budget on the model is still pulled in, since the model leaves out the parts' own inductance.
    pub loop_nh: f64,
    /// The spans of the nets with a span budget, mm.
    pub span_mm: f64,
    /// The length bounds of budgeted lengths, mm.
    pub length_mm: f64,
    /// References left with no room (`room`): the candidate's own, and every earlier reserved spot it covers. An
    /// engine objective serving the printed references, after every physics tier.
    pub ref_room: f64,
    /// Airwire, mm: a tie-breaker, never an enforced number.
    pub airwire_mm: f64,
}

impl PhysicsScore {
    /// The tiers, in `Physics::TIERS`' order.
    pub fn tiers(&self) -> Score {
        Score(vec![
            self.relation_mm,
            f64::from(self.unserved),
            f64::from(self.loop_fails),
            self.loop_excess,
            f64::from(self.span_fails),
            self.span_excess,
            f64::from(self.length_fails),
            self.length_excess,
            self.loop_nh,
            self.span_mm,
            self.length_mm,
            self.ref_room,
            self.airwire_mm,
        ])
    }

    /// Tier by tier.
    pub fn order(&self, o: &PhysicsScore) -> Ordering {
        self.tiers().order(&o.tiers())
    }
}

/// The relation a `to=` part keeps: its own pads on the target's net, and the target pin's pads (foot, pad).
#[derive(Clone, Debug, PartialEq)]
pub struct Relation {
    pub own: Vec<usize>,
    pub target: Vec<(usize, usize)>,
}

/// What scores a candidate: the seam step 5's router plugs into (§18.4, §22.3). The engine asks only this trait: the
/// candidates it generates are scored by `score` and the least by `Score::order` is committed; `bound` lets it skip a
/// candidate whose lower bound is no better than the best so far. What the record and the verdicts state is measured
/// by `Physics` whatever objective drafted the board, so a router objective changes the draft, never the judge.
pub trait Objective {
    fn name(&self) -> String;
    /// The tiers' names, in the order `score` gives them.
    fn tiers(&self) -> Vec<String>;
    /// Part `part` at `pose`, with what is earlier in the schedule placed (Rule F, §18.3: a score counts only that).
    fn score(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Score;
    /// A lower bound on `score` at `pose`, cheaper to find; None knows none.
    fn bound(&self, _scene: &Scene, _part: usize, _pose: &Pose, _relation: Option<&Relation>) -> Option<Score> {
        None
    }
}

impl<T: Objective + ?Sized> Objective for &T {
    fn name(&self) -> String {
        (**self).name()
    }
    fn tiers(&self) -> Vec<String> {
        (**self).tiers()
    }
    fn score(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Score {
        (**self).score(scene, part, pose, relation)
    }
    fn bound(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Option<Score> {
        (**self).bound(scene, part, pose, relation)
    }
}

/// What an objective is made from, once the board is bound: the design, the compiled record, the physics measure
/// (which a router objective may rank ahead of or after its own tiers), and the scene and schedule as they stand
/// before the pass (the scene is not held: the pass moves it).
pub struct Context<'p, 's> {
    pub design: &'p Design,
    pub compiled: Option<&'p Compiled>,
    pub physics: &'p Physics,
    pub scene: &'s Scene,
    pub rank: &'s [usize],
}

/// Makes the objective a placement drafts by (`Input::objective`); with none, `Physics` drafts.
pub trait MakeObjective {
    fn make<'p>(&self, cx: &Context<'p, '_>) -> Box<dyn Objective + 'p>;
}

/// A decoupling capacitor: its pads on a rail and on a ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Decap {
    pub rail: String,
    pub ground: String,
    pub rail_pad: usize,
    pub ground_pad: usize,
    /// The rail's derived budget (nH) and its requirement.
    pub budget: Option<(f64, String)>,
    /// The ground net's plane under F.Cu (its height under the track centre and its copper), when one is declared.
    pub plane: Option<Plane>,
}

/// A pad: (foot, pad).
pub type PadId = (usize, usize);

/// A decap at a pose and a load: what its loop is cached by.
type LoopKey = (usize, Pose, PadId);

/// A loop the spec states, or a length budget, as stations: each station every pad of its pin (a route may land on
/// any of them).
#[derive(Clone, Debug, PartialEq)]
pub struct Stated {
    pub req: String,
    pub stations: Vec<Vec<PadId>>,
    pub limit: f64,
    /// Loop only: the ground plane the loop's return steps onto.
    pub plane: Option<Plane>,
}

/// A net's span budget (`NetReq(span_mm=)`): the farthest two pad centres of the node.
#[derive(Clone, Debug, PartialEq)]
pub struct SpanReq {
    pub req: String,
    pub net: String,
    pub limit: f64,
}

/// A decap's least loop over the placed loads: (nH, the load it serves), and what the closed form refused.
#[derive(Clone, Debug, PartialEq)]
pub struct DecapLoop {
    pub best: Option<(f64, PadId)>,
    pub refused: Vec<String>,
}

/// The physics objective, with everything it needs indexed once.
pub struct Physics {
    pub model: Model,
    pub decaps: BTreeMap<usize, Decap>,
    /// Rail net → its loads (foot, pad): pins on the rail whose role is `power_in`.
    pub loads: BTreeMap<String, Vec<PadId>>,
    pub loops: Vec<Stated>,
    pub lengths: Vec<Stated>,
    pub spans: Vec<SpanReq>,
    /// What the objective could not measure, said once: a load pin's role not stated, a member length with no route.
    pub facts: Vec<Fact>,
    /// For each foot, the stated loops and lengths it is the last part of in the schedule.
    last_of: BTreeMap<usize, (Vec<usize>, Vec<usize>)>,
    /// For each foot, the span budgets of the nets it has a pad on.
    span_of: BTreeMap<usize, Vec<usize>>,
    /// A placed decap's loop to a load at the decap's pose: what the closed form gave (or refused).
    cache: RefCell<HashMap<LoopKey, Result<f64, String>>>,
    /// The core's keepouts: a plane holds no copper where one bars a pour on its layer.
    keepouts: Vec<pcbc_model::layout::Keepout>,
    /// The part being scored and its candidates' tiers but the room (the bound, read again by the score).
    memo: RefCell<(Option<usize>, HashMap<Pose, PhysicsScore>)>,
}

/// The pads of foot `i` that a `REF.PIN` names: every pad of the pin, else the pad numbered so.
pub fn pads_of(scene: &Scene, reference: &str, pin: &str) -> Vec<PadId> {
    let Some(i) = scene.feet.iter().position(|f| f.reference == reference) else { return Vec::new() };
    let f = &scene.feet[i];
    let by_pin: Vec<PadId> = (0..f.pads.len()).filter(|k| f.pads[*k].pin.as_deref() == Some(pin)).map(|k| (i, k)).collect();
    if !by_pin.is_empty() {
        return by_pin;
    }
    (0..f.pads.len()).filter(|k| f.pads[*k].number == pin).map(|k| (i, k)).collect()
}

/// The first pad a `REF.PIN` names.
pub fn pad_of(scene: &Scene, reference: &str, pin: &str) -> Option<PadId> {
    pads_of(scene, reference, pin).first().copied()
}

/// Every pad on `net`.
fn net_pads(scene: &Scene, net: &str) -> Vec<PadId> {
    let mut st = Vec::new();
    for (i, f) in scene.feet.iter().enumerate() {
        for (k, p) in f.pads.iter().enumerate() {
            if p.net.as_deref() == Some(net) {
                st.push((i, k));
            }
        }
    }
    st
}

impl Physics {
    pub fn new(design: &Design, compiled: Option<&Compiled>, scene: &Scene, rank: &[usize]) -> Physics {
        let fab = &design.board.as_ref().expect("a board").fab;
        // `place` refuses a fab profile with no copper before it builds the objective (`place.no_copper`).
        let model = Model::of(fab).expect("a fab profile with copper");
        let mut facts = Vec::new();
        let kind = |n: &str| design.nets.iter().find(|x| x.name == n).map(|x| x.kind);
        let plane = |net: &str| -> Option<Plane> {
            design.planes.iter().filter(|p| p.net == net).find_map(|p| {
                Some(Plane {
                    net: net.to_string(),
                    layer: p.layer.clone(),
                    z: height_over(fab, &p.layer)?,
                    cover: PlaneCover::of(&p.layer, scene.outline, &scene.keepouts),
                })
            })
        };
        let budget = |net: &str| -> Option<(f64, String)> {
            let r = compiled?.rails.iter().find(|r| r.net == net)?;
            Some((r.loop_max_nh.derived()?.value, r.req.clone()))
        };
        let mut decaps = BTreeMap::new();
        let mut loads: BTreeMap<String, Vec<PadId>> = BTreeMap::new();
        let rails: Vec<&str> = design
            .spec
            .iter()
            .filter_map(|r| match (&r.body, &r.subject) {
                (ReqBody::Rail { .. }, Subject::Rail { net }) => Some(net.as_str()),
                _ => None,
            })
            .collect();
        for (i, f) in scene.feet.iter().enumerate() {
            let numbered: Vec<usize> = (0..f.pads.len()).filter(|k| !f.pads[*k].number.is_empty()).collect();
            if f.device == Some(Device::Capacitor) && numbered.len() == 2 {
                let (a, b) = (numbered[0], numbered[1]);
                let net = |k: usize| f.pads[k].net.clone();
                for (r, g) in [(a, b), (b, a)] {
                    let (Some(rn), Some(gn)) = (net(r), net(g)) else { continue };
                    if kind(&rn) == Some(NetKind::Power) && kind(&gn) == Some(NetKind::Ground) && rails.contains(&rn.as_str()) {
                        decaps.insert(
                            i,
                            Decap { budget: budget(&rn), plane: plane(&gn), rail: rn, ground: gn, rail_pad: r, ground_pad: g },
                        );
                        break;
                    }
                }
                continue;
            }
            let part = design.library.iter().find(|p| p.key == f.part);
            let mut unstated: Vec<(String, String)> = Vec::new();
            let mut undirected: Vec<String> = Vec::new();
            for (k, pad) in f.pads.iter().enumerate() {
                let Some(n) = &pad.net else { continue };
                if !rails.contains(&n.as_str()) {
                    continue;
                }
                let pin = part.and_then(|p| pad.pin.as_deref().and_then(|pin| p.pin(pin)));
                match pin.and_then(|p| p.effective_role()) {
                    Some(PinRole::PowerIn) => loads.entry(n.clone()).or_default().push((i, k)),
                    None if matches!(f.device, Some(Device::Ic | Device::Transistor)) => {
                        let name = pad.pin.clone().unwrap_or_else(|| pad.number.clone());
                        if !unstated.iter().any(|(p, _)| *p == name) {
                            if pin.is_some_and(|p| p.power_undirected && p.etype == "power_in") {
                                undirected.push(name.clone());
                            }
                            unstated.push((name, n.clone()));
                        }
                    }
                    _ => {}
                }
            }
            if !unstated.is_empty() {
                let why = if undirected.is_empty() {
                    "part.star's pin_roles=, and the symbol's electrical type states none".to_string()
                } else {
                    format!(
                        "part.star has no pin_roles=; its symbol is easyeda2kicad's, which types {} power_in for EasyEDA's one power type: a power pin, not which way its current flows",
                        undirected.join(", ")
                    )
                };
                facts.push(
                    Fact::warning(
                        "place.load_role",
                        format!(
                            "{}: pin(s) {} on rail(s) {} state no role ({why}): whether each is a load is not stated, so no decap's loop is measured to it",
                            f.reference,
                            unstated.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", "),
                            {
                                let mut r: Vec<&str> = unstated.iter().map(|(_, n)| n.as_str()).collect();
                                r.sort_unstable();
                                r.dedup();
                                r.join(", ")
                            }
                        ),
                    )
                    .items(std::iter::once(f.reference.clone()).chain(unstated.iter().map(|(p, _)| p.clone()))),
                );
            }
        }
        let stations = |pads: &[pcbc_model::PadRef]| -> Option<Vec<Vec<PadId>>> {
            pads.iter().map(|p| Some(pads_of(scene, &p.part, &p.pin)).filter(|v| !v.is_empty())).collect()
        };
        let merged = pcbc_model::merged(&design.spec);
        // A Pair's or a Bus's member: a net of two pads is its two pads; a net of more is its one Path's stations
        // (check holds that there is exactly one: timing.member_path).
        let member = |net: &str| -> Option<Vec<Vec<PadId>>> {
            let pads = net_pads(scene, net);
            if pads.len() == 2 {
                return Some(pads.into_iter().map(|p| vec![p]).collect());
            }
            let paths: Vec<&Vec<pcbc_model::PadRef>> = merged
                .iter()
                .filter_map(|r| match &r.subject {
                    Subject::Path { net: n, stations } if n == net => Some(stations),
                    _ => None,
                })
                .collect();
            match paths.as_slice() {
                [one] => stations(one),
                _ => None,
            }
        };
        let mut loops = Vec::new();
        let mut lengths = Vec::new();
        let mut spans = Vec::new();
        for r in &merged {
            match (&r.body, &r.subject) {
                (ReqBody::Loop { max_nh: Some(m) }, Subject::Loop { pads }) => {
                    if let Some(st) = stations(pads) {
                        let pl = st
                            .iter()
                            .filter_map(|s| scene.feet[s[0].0].pads[s[0].1].net.clone())
                            .find_map(|n| (kind(&n) == Some(NetKind::Ground)).then(|| plane(&n)).flatten());
                        loops.push(Stated { req: r.id.clone(), stations: st, limit: m.value, plane: pl });
                    }
                }
                (ReqBody::Path { length_mm: Some(l), .. }, Subject::Path { stations: s, .. }) => {
                    if let Some(st) = stations(s) {
                        lengths.push(Stated { req: r.id.clone(), stations: st, limit: l.value, plane: None });
                    }
                }
                (ReqBody::Pair { length_mm: Some(l), .. }, Subject::Pair { p, n }) => {
                    for net in [p, n] {
                        match member(net) {
                            Some(st) => lengths.push(Stated { req: r.id.clone(), stations: st, limit: l.value, plane: None }),
                            None => facts.push(member_fact(&r.id, net)),
                        }
                    }
                }
                (ReqBody::Bus { length_mm: Some(l), .. }, Subject::Bus { nets }) => {
                    for net in nets {
                        match member(net) {
                            Some(st) => lengths.push(Stated { req: r.id.clone(), stations: st, limit: l.value, plane: None }),
                            None => facts.push(member_fact(&r.id, net)),
                        }
                    }
                }
                (ReqBody::NetReq { span_mm: Some(m), .. }, Subject::Net { net }) => {
                    spans.push(SpanReq { req: r.id.clone(), net: net.clone(), limit: m.value });
                }
                _ => {}
            }
        }
        let mut last_of: BTreeMap<usize, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        let last = |st: &[Vec<PadId>]| st.iter().flatten().map(|(i, _)| *i).max_by_key(|i| rank[*i]);
        for (k, l) in loops.iter().enumerate() {
            if let Some(i) = last(&l.stations) {
                last_of.entry(i).or_default().0.push(k);
            }
        }
        for (k, l) in lengths.iter().enumerate() {
            if let Some(i) = last(&l.stations) {
                last_of.entry(i).or_default().1.push(k);
            }
        }
        let mut span_of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (k, s) in spans.iter().enumerate() {
            for (i, _) in net_pads(scene, &s.net) {
                let v = span_of.entry(i).or_default();
                if !v.contains(&k) {
                    v.push(k);
                }
            }
        }
        Physics {
            model,
            decaps,
            loads,
            loops,
            lengths,
            spans,
            facts,
            last_of,
            span_of,
            cache: RefCell::new(HashMap::new()),
            keepouts: scene.keepouts.clone(),
            memo: RefCell::new((None, HashMap::new())),
        }
    }

    /// Every plane's copper read against `outline` from now on (the final outline, for the record): the cache is
    /// emptied, so every loop is measured again.
    pub fn set_outline(&mut self, outline: Option<pcbc_model::layout::Rect>) {
        let ks = &self.keepouts;
        let cover = |p: &mut Plane| p.cover = PlaneCover::of(&p.layer, outline, ks);
        self.decaps.values_mut().filter_map(|d| d.plane.as_mut()).for_each(cover);
        self.loops.iter_mut().filter_map(|l| l.plane.as_mut()).for_each(|p| p.cover = PlaneCover::of(&p.layer, outline, ks));
        self.cache.borrow_mut().clear();
        *self.memo.borrow_mut() = (None, HashMap::new());
    }

    /// A decap's loop on the model with the part at `pose` and the load (foot, pad): the load pad, the cap's rail pad,
    /// its ground pad, the load part's ground pad nearest it.
    pub fn decap_steps(&self, scene: &Scene, cap: usize, pose: &Pose, load: PadId, d: &Decap) -> Option<Vec<Step>> {
        let f = &scene.feet[cap];
        let lf = &scene.feet[load.0];
        let lpose = scene.poses[load.0]?;
        let p_ic = lf.pads[load.1].world(&lpose);
        let p_cr = f.pads[d.rail_pad].world(pose);
        let p_cg = f.pads[d.ground_pad].world(pose);
        let p_ig = lf
            .pads_on(&d.ground)
            .map(|(_, p)| p.world(&lpose))
            .min_by(|a, b| octile(*a, p_cg).total_cmp(&octile(*b, p_cg)).then(a.cmp(b)))?;
        let cap_w = across(&f.pads[d.rail_pad].world_copper(pose), &f.pads[d.ground_pad].world_copper(pose), p_cr, p_cg);
        let ic_w = across(&lf.pads[load.1].world_copper(&lpose), &lf.pads[load.1].world_copper(&lpose), p_ig, p_ic);
        Some(vec![
            Step::Net { a: p_ic, b: p_cr, plane: false, label: format!("{} {}", d.rail, lf.reference) },
            Step::Part { a: p_cr, b: p_cg, width: cap_w, label: f.reference.clone() },
            Step::Net { a: p_cg, b: p_ig, plane: true, label: d.ground.clone() },
            Step::Part { a: p_ig, b: p_ic, width: ic_w, label: lf.reference.clone() },
        ])
    }

    fn loop_at(&self, scene: &Scene, cap: usize, pose: &Pose, load: PadId, d: &Decap) -> Option<Result<f64, String>> {
        let steps = self.decap_steps(scene, cap, pose, load, d)?;
        Some(estimate(&self.model, &steps, d.plane.as_ref()))
    }

    /// The placed loads on a rail.
    fn placed_loads<'a>(&'a self, scene: &'a Scene, rail: &str) -> impl Iterator<Item = PadId> + 'a {
        self.loads.get(rail).map(Vec::as_slice).unwrap_or(&[]).iter().copied().filter(|l| scene.placed[l.0])
    }

    /// The decap at `pose`: the load it serves (its least loop over the placed loads on its rail), or None when no load
    /// is placed or the closed form refused every one (the refusals).
    pub fn decap_loop(&self, scene: &Scene, cap: usize, pose: &Pose) -> DecapLoop {
        let Some(d) = self.decaps.get(&cap) else { return DecapLoop { best: None, refused: Vec::new() } };
        let mut best: Option<(f64, PadId)> = None;
        let mut refused = Vec::new();
        for load in self.placed_loads(scene, &d.rail) {
            if load.0 == cap {
                continue;
            }
            match self.loop_at(scene, cap, pose, load, d) {
                Some(Ok(nh)) => {
                    if best.is_none_or(|(b, l)| nh < b || (nh == b && load < l)) {
                        best = Some((nh, load));
                    }
                }
                Some(Err(e)) => refused.push(e),
                None => {}
            }
        }
        DecapLoop { best, refused }
    }

    /// The placed decap `cap` at its pose: the load it serves, from the cache.
    fn served(&self, scene: &Scene, cap: usize) -> Option<(f64, PadId)> {
        let d = self.decaps.get(&cap)?;
        let pose = scene.poses[cap].filter(|_| scene.placed[cap])?;
        let mut best: Option<(f64, PadId)> = None;
        for load in self.placed_loads(scene, &d.rail) {
            let key = (cap, pose, load);
            let got = self.cache.borrow().get(&key).cloned();
            let got = match got {
                Some(g) => Some(g),
                None => {
                    let g = self.loop_at(scene, cap, &pose, load, d);
                    if let Some(g) = &g {
                        self.cache.borrow_mut().insert(key, g.clone());
                    }
                    g
                }
            };
            if let Some(Ok(nh)) = got {
                if best.is_none_or(|(b, l)| nh < b || (nh == b && load < l)) {
                    best = Some((nh, load));
                }
            }
        }
        best
    }

    /// Every placed load on `rail` and the decaps that serve it (the placed decaps but `except`): load → (least nH,
    /// the decaps).
    pub fn coverage(&self, scene: &Scene, rail: &str, except: Option<usize>) -> BTreeMap<PadId, (f64, Vec<usize>)> {
        let mut out: BTreeMap<PadId, (f64, Vec<usize>)> = BTreeMap::new();
        for (&c, d) in &self.decaps {
            if d.rail != rail || Some(c) == except || !scene.placed[c] {
                continue;
            }
            if let Some((nh, load)) = self.served(scene, c) {
                let e = out.entry(load).or_insert((f64::INFINITY, Vec::new()));
                e.0 = e.0.min(nh);
                e.1.push(c);
            }
        }
        out
    }

    /// A stated loop's steps with its parts at their poses (`pose` for `part`), through each station's first pad.
    pub fn stated_steps(&self, scene: &Scene, l: &Stated, part: usize, pose: &Pose) -> Option<Vec<Step>> {
        let at = |(i, k): PadId| -> Option<((i64, i64), pcbc_model::layout::Rect)> {
            let ps = if i == part { *pose } else { scene.poses[i]? };
            Some((scene.feet[i].pads[k].world(&ps), scene.feet[i].pads[k].world_copper(&ps)))
        };
        let n = l.stations.len();
        let mut steps = Vec::new();
        for s in 0..n {
            let (a, b) = (l.stations[s][0], l.stations[(s + 1) % n][0]);
            let ((pa, ca), (pb, cb)) = (at(a)?, at(b)?);
            if a.0 == b.0 {
                steps.push(Step::Part { a: pa, b: pb, width: across(&ca, &cb, pa, pb), label: scene.feet[a.0].reference.clone() });
            } else {
                let net = scene.feet[a.0].pads[a.1].net.clone().unwrap_or_default();
                let plane = l.plane.as_ref().is_some_and(|p| p.net == net);
                steps.push(Step::Net { a: pa, b: pb, plane, label: net });
            }
        }
        Some(steps)
    }

    /// A stated length's octile lower bound with `part` at `pose` (mm): each hop between consecutive stations at its
    /// nearest pair of pads (a route may land on any pad of a station's pin, so the least is a lower bound).
    pub fn length_bound(&self, scene: &Scene, l: &Stated, part: usize, pose: &Pose) -> Option<f64> {
        let at = |(i, k): PadId| -> Option<(i64, i64)> {
            let ps = if i == part { *pose } else { scene.poses[i]? };
            Some(scene.feet[i].pads[k].world(&ps))
        };
        let mut total = 0.0;
        for w in l.stations.windows(2) {
            let mut least = f64::INFINITY;
            for &a in &w[0] {
                for &b in &w[1] {
                    least = least.min(octile(at(a)?, at(b)?));
                }
            }
            total += least;
        }
        Some(total)
    }

    /// A span's measure with `part` at `pose`: the farthest two centres among the placed pads on the net (mm, straight
    /// line), and whether every pad of the net is placed.
    pub fn span(&self, scene: &Scene, s: &SpanReq, part: usize, pose: &Pose) -> (Option<f64>, bool) {
        let mut pts = Vec::new();
        let mut all = true;
        for (i, k) in net_pads(scene, &s.net) {
            let ps = if i == part { Some(*pose) } else { scene.poses[i].filter(|_| scene.placed[i]) };
            match ps {
                Some(p) => pts.push(scene.feet[i].pads[k].world(&p)),
                None => all = false,
            }
        }
        if pts.len() < 2 {
            return (None, all);
        }
        let mut m = 0.0f64;
        for (x, a) in pts.iter().enumerate() {
            for b in &pts[x + 1..] {
                let (dx, dy) = (pcbc_model::layout::mm(b.0 - a.0), pcbc_model::layout::mm(b.1 - a.1));
                m = m.max((dx * dx + dy * dy).sqrt());
            }
        }
        (Some(m), all)
    }
}

fn member_fact(req: &str, net: &str) -> Fact {
    Fact::warning(
        "place.length_member",
        format!("{req}: member {net} has more than two pads and no one Path naming its stations, so its length is not bounded at place"),
    )
    .req(req)
    .items([net.to_string()])
}

/// The narrower of two pads' copper across the line from a to b (mm): the width a part step is modelled at.
fn across(ca: &pcbc_model::layout::Rect, cb: &pcbc_model::layout::Rect, a: (i64, i64), b: (i64, i64)) -> f64 {
    let horizontal = (b.0 - a.0).abs() >= (b.1 - a.1).abs();
    let w = |r: &pcbc_model::layout::Rect| if horizontal { r.height() } else { r.width() };
    pcbc_model::layout::mm(w(ca).min(w(cb))).max(1e-3)
}

/// Measured against its limit: one more broken budget and its relative excess, in the kind's own tiers.
fn judge(measured: f64, limit: f64, fails: &mut u32, excess: &mut f64) {
    if measured > limit {
        *fails += 1;
        *excess += measured / limit - 1.0;
    }
}

impl Physics {
    /// The tiers' names, in `PhysicsScore::tiers`' order.
    pub const TIERS: [&'static str; 13] = [
        "relation mm (to=)",
        "loads left with no decap",
        "loop budgets broken",
        "their excess",
        "span budgets broken",
        "their excess",
        "length budgets broken",
        "their excess",
        "loop nH",
        "span mm",
        "length bound mm",
        "references left with no room",
        "airwire mm (a tie-breaker)",
    ];

    /// The relation tier alone: octile mm from the part's own pads on the net to the pin it names.
    fn relation_mm(scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> f64 {
        let Some(r) = relation else { return 0.0 };
        let f = &scene.feet[part];
        let d = r
            .own
            .iter()
            .flat_map(|&k| {
                let a = f.pads[k].world(pose);
                r.target.iter().filter_map(move |&(i, t)| Some(octile(a, scene.feet[i].pads[t].world(&scene.poses[i]?))))
            })
            .fold(f64::INFINITY, f64::min);
        if d.is_finite() {
            d
        } else {
            0.0
        }
    }

    /// The candidate measured, tier by tier.
    pub fn measure(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> PhysicsScore {
        let mut s = self.measure_physics(scene, part, pose, relation);
        s.ref_room = scene.ref_cost(part, pose);
        s
    }

    /// Every tier but the references' room (left at its least, 0), from the memo when this candidate was measured.
    fn measure_physics(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> PhysicsScore {
        let mut memo = self.memo.borrow_mut();
        if memo.0 != Some(part) {
            *memo = (Some(part), HashMap::new());
        }
        if let Some(s) = memo.1.get(pose) {
            return *s;
        }
        drop(memo);
        let s = self.physics_tiers(scene, part, pose, relation);
        self.memo.borrow_mut().1.insert(*pose, s);
        s
    }

    fn physics_tiers(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> PhysicsScore {
        let f = &scene.feet[part];
        let mut s = PhysicsScore { relation_mm: Physics::relation_mm(scene, part, pose, relation), ..PhysicsScore::default() };
        if let Some(d) = self.decaps.get(&part) {
            let any_load = self.placed_loads(scene, &d.rail).next().is_some();
            match self.decap_loop(scene, part, pose).best {
                Some((nh, load)) => {
                    let covered = self.coverage(scene, &d.rail, Some(part));
                    let open = self.placed_loads(scene, &d.rail).filter(|l| !covered.contains_key(l)).count() as u32;
                    s.unserved = open - u32::from(!covered.contains_key(&load));
                    if let Some((limit, _)) = &d.budget {
                        judge(nh, *limit, &mut s.loop_fails, &mut s.loop_excess);
                    }
                    s.loop_nh += nh;
                }
                None if any_load => s.loop_nh = f64::INFINITY,
                None => {}
            }
        }
        if let Some((ls, lens)) = self.last_of.get(&part) {
            for &k in ls {
                let l = &self.loops[k];
                match self.stated_steps(scene, l, part, pose).map(|st| estimate(&self.model, &st, l.plane.as_ref())) {
                    Some(Ok(nh)) => {
                        judge(nh, l.limit, &mut s.loop_fails, &mut s.loop_excess);
                        s.loop_nh += nh;
                    }
                    _ => s.loop_nh = f64::INFINITY,
                }
            }
            for &k in lens {
                let l = &self.lengths[k];
                if let Some(b) = self.length_bound(scene, l, part, pose) {
                    judge(b, l.limit, &mut s.length_fails, &mut s.length_excess);
                    s.length_mm += b;
                }
            }
        }
        for &k in self.span_of.get(&part).map(Vec::as_slice).unwrap_or(&[]) {
            let sp = &self.spans[k];
            if let (Some(m), _) = self.span(scene, sp, part, pose) {
                judge(m, sp.limit, &mut s.span_fails, &mut s.span_excess);
                s.span_mm += m;
            }
        }
        for p in &f.pads {
            let Some(n) = &p.net else { continue };
            let Some(others) = scene.by_net.get(n) else { continue };
            let a = p.world(pose);
            let d = others
                .iter()
                .filter(|(i, _)| *i != part)
                .filter_map(|(i, k)| Some(octile(a, scene.feet[*i].pads[*k].world(&scene.poses[*i]?))))
                .fold(f64::INFINITY, f64::min);
            if d.is_finite() {
                s.airwire_mm += d;
            }
        }
        s
    }
}

impl Objective for Physics {
    fn name(&self) -> String {
        "pcbc physics objective (every load its own decap, the decoupling-loop and stated budgets by closed-form inductance on the placement model, net spans, octile length bounds; then room for the references; airwire a tie-breaker)".into()
    }

    fn tiers(&self) -> Vec<String> {
        Physics::TIERS.iter().map(|t| t.to_string()).collect()
    }

    fn score(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Score {
        self.measure(scene, part, pose, relation).tiers()
    }

    /// Every tier exactly but the references' room, at its least (0): the engine finds the room only for candidates
    /// that can still win, in the order of this bound.
    fn bound(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Option<Score> {
        Some(self.measure_physics(scene, part, pose, relation).tiers())
    }
}
