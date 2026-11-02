//! What a candidate pose is worth (docs/rust-architecture.md §18.4). The `Objective` trait is where step 5's router
//! plugs in; `Physics` is the objective now: the AI's relation first, then the budgets the spec states (a rail's
//! decoupling-loop budget, a `Loop(max_nh=)`, a length), then the loops no budget bounds, then the length bounds, and
//! airwire last, a tie-breaker: **an engine objective, never an enforced number**. Compared tier by tier, so no weight
//! between kinds is invented. A score counts only what is earlier in the schedule (Rule F, §18.3).

use crate::loops::{estimate, height_over, octile, Model, Step};
use crate::scene::Scene;
use pcbc_model::compiled::Compiled;
use pcbc_model::layout::Pose;
use pcbc_model::{Design, Device, NetKind, PinRole, ReqBody, Subject};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// A candidate's worth, compared tier by tier (lower is better).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Score {
    /// A `to=` part: octile mm between its pad on the net and the pin it names.
    pub relation_mm: f64,
    /// How many stated budgets the candidate breaks.
    pub fails: u32,
    /// The sum of measured/limit - 1 over the broken budgets.
    pub excess: f64,
    /// The nH of decap loops no budget bounds.
    pub loop_nh: f64,
    /// The length bounds of budgeted paths, mm.
    pub length_mm: f64,
    /// Airwire, mm: a tie-breaker, never an enforced number.
    pub airwire_mm: f64,
}

impl Score {
    /// Tier by tier: the first tier that differs decides.
    pub fn order(&self, o: &Score) -> Ordering {
        self.relation_mm
            .total_cmp(&o.relation_mm)
            .then(self.fails.cmp(&o.fails))
            .then(self.excess.total_cmp(&o.excess))
            .then(self.loop_nh.total_cmp(&o.loop_nh))
            .then(self.length_mm.total_cmp(&o.length_mm))
            .then(self.airwire_mm.total_cmp(&o.airwire_mm))
    }
}

/// The relation a `to=` part keeps: its own pads on the target's net, and the target pin's pads (foot, pad).
#[derive(Clone, Debug, PartialEq)]
pub struct Relation {
    pub own: Vec<usize>,
    pub target: Vec<(usize, usize)>,
}

/// What scores a candidate. Step 5's router implements it and replaces `Physics` behind it.
pub trait Objective {
    fn name(&self) -> &'static str;
    fn score(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Score;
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
    /// The F.Cu track centre's height over the ground net's plane, when the ground is poured under F.Cu.
    pub plane_z: Option<f64>,
}

/// A loop the spec states, or a length budget, as stations (foot, pad).
#[derive(Clone, Debug, PartialEq)]
pub struct Stated {
    pub req: String,
    pub stations: Vec<(usize, usize)>,
    pub limit: f64,
    /// Loop only: the plane the loop's net steps on its ground return to, and which net.
    pub plane: Option<(String, f64)>,
}

/// A pad: (foot, pad).
pub type PadId = (usize, usize);

/// A decap's least loop over the placed loads: (nH, the load), and what the closed form refused.
#[derive(Clone, Debug, PartialEq)]
pub struct DecapLoop {
    pub best: Option<(f64, PadId)>,
    pub refused: Vec<String>,
}

/// The physics objective, with everything it needs indexed once.
pub struct Physics {
    pub model: Model,
    pub decaps: BTreeMap<usize, Decap>,
    /// Rail net → its load pads (foot, pad): pads of an IC or transistor on the rail whose pin's role is power in or
    /// out, or not stated.
    pub loads: BTreeMap<String, Vec<(usize, usize)>>,
    /// Loads whose pin role was not stated (the record says so).
    pub unstated: Vec<(usize, usize)>,
    pub loops: Vec<Stated>,
    pub lengths: Vec<Stated>,
    /// For each foot, the stated loops and lengths it is the last part of in the schedule.
    last_of: BTreeMap<usize, (Vec<usize>, Vec<usize>)>,
}

/// The pad of foot `i` that a `REF.PIN` names.
pub fn pad_of(scene: &Scene, reference: &str, pin: &str) -> Option<(usize, usize)> {
    let i = scene.feet.iter().position(|f| f.reference == reference)?;
    let f = &scene.feet[i];
    let k = f.pads.iter().position(|p| p.pin.as_deref() == Some(pin)).or_else(|| f.pads.iter().position(|p| p.number == pin))?;
    Some((i, k))
}

impl Physics {
    pub fn new(design: &Design, compiled: Option<&Compiled>, scene: &Scene, rank: &[usize]) -> Physics {
        let fab = &design.board.as_ref().expect("a board").fab;
        let model = Model::of(fab);
        let kind = |n: &str| design.nets.iter().find(|x| x.name == n).map(|x| x.kind);
        let plane_z = |net: &str| -> Option<f64> {
            design.planes.iter().filter(|p| p.net == net).find_map(|p| height_over(fab, &p.layer))
        };
        let budget = |net: &str| -> Option<(f64, String)> {
            let r = compiled?.rails.iter().find(|r| r.net == net)?;
            Some((r.loop_max_nh.derived()?.value, r.req.clone()))
        };
        let mut decaps = BTreeMap::new();
        let mut loads: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
        let mut unstated = Vec::new();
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
                            Decap {
                                budget: budget(&rn),
                                plane_z: plane_z(&gn),
                                rail: rn,
                                ground: gn,
                                rail_pad: r,
                                ground_pad: g,
                            },
                        );
                        break;
                    }
                }
            }
            if matches!(f.device, Some(Device::Ic) | Some(Device::Transistor)) {
                let part = design.library.iter().find(|p| p.key == f.part);
                for (k, pad) in f.pads.iter().enumerate() {
                    let Some(n) = &pad.net else { continue };
                    if !rails.contains(&n.as_str()) {
                        continue;
                    }
                    let role = part.and_then(|p| pad.pin.as_deref().and_then(|pin| p.pin(pin))).and_then(|p| p.effective_role());
                    match role {
                        Some(PinRole::PowerIn) | Some(PinRole::PowerOut) => loads.entry(n.clone()).or_default().push((i, k)),
                        None => {
                            loads.entry(n.clone()).or_default().push((i, k));
                            unstated.push((i, k));
                        }
                        _ => {}
                    }
                }
            }
        }
        let stations = |pads: &[pcbc_model::PadRef]| -> Option<Vec<(usize, usize)>> {
            pads.iter().map(|p| pad_of(scene, &p.part, &p.pin)).collect()
        };
        let mut loops = Vec::new();
        let mut lengths = Vec::new();
        for r in pcbc_model::merged(&design.spec) {
            match (&r.body, &r.subject) {
                (ReqBody::Loop { max_nh: Some(m) }, Subject::Loop { pads }) => {
                    if let Some(st) = stations(pads) {
                        let plane = st.iter().filter_map(|(i, k)| scene.feet[*i].pads[*k].net.clone()).find_map(|n| {
                            (kind(&n) == Some(NetKind::Ground)).then(|| plane_z(&n).map(|z| (n.clone(), z))).flatten()
                        });
                        loops.push(Stated { req: r.id.clone(), stations: st, limit: m.value, plane });
                    }
                }
                (ReqBody::Path { length_mm: Some(l), .. }, Subject::Path { stations: s, .. }) => {
                    if let Some(st) = stations(s) {
                        lengths.push(Stated { req: r.id.clone(), stations: st, limit: l.value, plane: None });
                    }
                }
                (ReqBody::Pair { length_mm: Some(l), .. }, Subject::Pair { p, n }) => {
                    for net in [p, n] {
                        if let Some(st) = two_pads(scene, net) {
                            lengths.push(Stated { req: r.id.clone(), stations: st, limit: l.value, plane: None });
                        }
                    }
                }
                (ReqBody::Bus { length_mm: Some(l), .. }, Subject::Bus { nets }) => {
                    for net in nets {
                        if let Some(st) = two_pads(scene, net) {
                            lengths.push(Stated { req: r.id.clone(), stations: st, limit: l.value, plane: None });
                        }
                    }
                }
                _ => {}
            }
        }
        let mut last_of: BTreeMap<usize, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        let last = |st: &[(usize, usize)]| st.iter().map(|(i, _)| *i).max_by_key(|i| rank[*i]);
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
        Physics { model, decaps, loads, unstated, loops, lengths, last_of }
    }

    /// A decap's loop on the model with the part at `pose` and the load (foot, pad): the load pad, the cap's rail pad,
    /// its ground pad, the load part's ground pad nearest it.
    pub fn decap_steps(&self, scene: &Scene, cap: usize, pose: &Pose, load: (usize, usize), d: &Decap) -> Option<Vec<Step>> {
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

    /// The least loop over the earlier loads on the decap's rail: (nH, the load), or None when no load is placed or
    /// the closed form refused every one (the refusals).
    pub fn decap_loop(&self, scene: &Scene, cap: usize, pose: &Pose) -> DecapLoop {
        let Some(d) = self.decaps.get(&cap) else { return DecapLoop { best: None, refused: Vec::new() } };
        let mut best: Option<(f64, (usize, usize))> = None;
        let mut refused = Vec::new();
        for &load in self.loads.get(&d.rail).map(Vec::as_slice).unwrap_or(&[]) {
            if load.0 == cap || !scene.placed[load.0] {
                continue;
            }
            let Some(steps) = self.decap_steps(scene, cap, pose, load, d) else { continue };
            match estimate(&self.model, &steps, d.plane_z) {
                Ok(nh) => {
                    if best.is_none_or(|(b, l)| nh < b || (nh == b && load < l)) {
                        best = Some((nh, load));
                    }
                }
                Err(e) => refused.push(e.0),
            }
        }
        DecapLoop { best, refused }
    }

    /// A stated loop's steps with its parts at their poses (`pose` for `part`).
    pub fn stated_steps(&self, scene: &Scene, l: &Stated, part: usize, pose: &Pose) -> Option<Vec<Step>> {
        let at = |(i, k): (usize, usize)| -> Option<((i64, i64), pcbc_model::layout::Rect)> {
            let ps = if i == part { *pose } else { scene.poses[i]? };
            Some((scene.feet[i].pads[k].world(&ps), scene.feet[i].pads[k].world_copper(&ps)))
        };
        let n = l.stations.len();
        let mut steps = Vec::new();
        for s in 0..n {
            let (a, b) = (l.stations[s], l.stations[(s + 1) % n]);
            let ((pa, ca), (pb, cb)) = (at(a)?, at(b)?);
            if a.0 == b.0 {
                steps.push(Step::Part { a: pa, b: pb, width: across(&ca, &cb, pa, pb), label: scene.feet[a.0].reference.clone() });
            } else {
                let net = scene.feet[a.0].pads[a.1].net.clone().unwrap_or_default();
                let plane = l.plane.as_ref().is_some_and(|(pn, _)| *pn == net);
                steps.push(Step::Net { a: pa, b: pb, plane, label: net });
            }
        }
        Some(steps)
    }

    /// A stated length's octile lower bound with `part` at `pose` (mm).
    pub fn length_bound(&self, scene: &Scene, l: &Stated, part: usize, pose: &Pose) -> Option<f64> {
        let at = |(i, k): (usize, usize)| -> Option<(i64, i64)> {
            let ps = if i == part { *pose } else { scene.poses[i]? };
            Some(scene.feet[i].pads[k].world(&ps))
        };
        let mut total = 0.0;
        for w in l.stations.windows(2) {
            total += octile(at(w[0])?, at(w[1])?);
        }
        Some(total)
    }
}

/// The narrower of two pads' copper across the line from a to b (mm): the width a part step is modelled at.
fn across(ca: &pcbc_model::layout::Rect, cb: &pcbc_model::layout::Rect, a: (i64, i64), b: (i64, i64)) -> f64 {
    let horizontal = (b.0 - a.0).abs() >= (b.1 - a.1).abs();
    let w = |r: &pcbc_model::layout::Rect| if horizontal { r.height() } else { r.width() };
    pcbc_model::layout::mm(w(ca).min(w(cb))).max(1e-3)
}

/// A net of exactly two pads, as two stations.
fn two_pads(scene: &Scene, net: &str) -> Option<Vec<(usize, usize)>> {
    let mut st = Vec::new();
    for (i, f) in scene.feet.iter().enumerate() {
        for (k, p) in f.pads.iter().enumerate() {
            if p.net.as_deref() == Some(net) {
                st.push((i, k));
            }
        }
    }
    (st.len() == 2).then_some(st)
}

impl Objective for Physics {
    fn name(&self) -> &'static str {
        "pcbc physics objective (decoupling-loop and stated budgets, closed-form inductance on the placement model, octile length bounds; airwire a tie-breaker)"
    }

    fn score(&self, scene: &Scene, part: usize, pose: &Pose, relation: Option<&Relation>) -> Score {
        let f = &scene.feet[part];
        let mut s = Score::default();
        if let Some(r) = relation {
            s.relation_mm = r
                .own
                .iter()
                .flat_map(|&k| {
                    let a = f.pads[k].world(pose);
                    r.target.iter().filter_map(move |&(i, t)| Some(octile(a, scene.feet[i].pads[t].world(&scene.poses[i]?))))
                })
                .fold(f64::INFINITY, f64::min);
            if !s.relation_mm.is_finite() {
                s.relation_mm = 0.0;
            }
        }
        let judge = |measured: f64, limit: f64, s: &mut Score| {
            if measured > limit {
                s.fails += 1;
                s.excess += measured / limit - 1.0;
            }
        };
        if let Some(d) = self.decaps.get(&part) {
            match self.decap_loop(scene, part, pose).best {
                Some((nh, _)) => match &d.budget {
                    Some((limit, _)) => judge(nh, *limit, &mut s),
                    None => s.loop_nh += nh,
                },
                None if self.loads.get(&d.rail).is_some_and(|l| l.iter().any(|(i, _)| scene.placed[*i])) => {
                    s.loop_nh = f64::INFINITY;
                }
                None => {}
            }
        }
        if let Some((ls, lens)) = self.last_of.get(&part) {
            for &k in ls {
                let l = &self.loops[k];
                match self.stated_steps(scene, l, part, pose).map(|st| estimate(&self.model, &st, l.plane.as_ref().map(|p| p.1))) {
                    Some(Ok(nh)) => judge(nh, l.limit, &mut s),
                    _ => s.loop_nh = f64::INFINITY,
                }
            }
            for &k in lens {
                let l = &self.lengths[k];
                if let Some(b) = self.length_bound(scene, l, part, pose) {
                    judge(b, l.limit, &mut s);
                    s.length_mm += b;
                }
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
