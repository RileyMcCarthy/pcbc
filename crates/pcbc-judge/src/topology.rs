//! A net's rules (docs/rust-architecture.md §24.4, §25.6): what touches what, the net's pieces and each link's, the
//! widths and necks, the vias per layer change and the Path's budget, the junction and tee rules, and what is open.
//! They read the whole net, so an edit re-runs them for the nets it touches only.
//!
//! **Meeting.** Two pieces of one net meet where their copper touches (exact). A meeting a rule keeps apart is legal
//! at an allowed region when every contact between the two lies inside it: inside a pad to within `links::TAU` (the
//! contact graph's own test, so the judge and the link inference cannot disagree), or inside the tee disc. A pad's own
//! touch is inside that pad. Any other touch is a meeting outside every allowed region.

use crate::judge::Judge;
use crate::links::{Attribution, Graph, Joint, State, Touch, TAU};
use crate::numbers::{LinkSpec, Role};
use crate::scene::{ItemId, What};
use pcbc_geom::exact::{dist, Core};
use pcbc_geom::Shape;
use pcbc_model::layout::{mm, mm_text, Nm};
use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Property, Unit};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// The pad-neck length past its pad: "about 1 mm" (owner, 2026-10-01, decision 1; direction §5b), nm.
pub const NECK_MAX: Nm = 1_000_000;

/// A link's state after the net's rules: joined (its copper joins its two stations), its copper's length, its vias.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LinkState {
    pub joined: bool,
    pub length_mm: f64,
    pub vias: u32,
}

/// A pad as `open` states it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PadInfo {
    pub pad: String,
    pub at: (f64, f64),
    pub layers: Vec<String>,
}

/// Something left for the AI to route.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Open {
    /// `link` (a Path's link, lead or trunk not joined) or `net` (a net in pieces).
    pub kind: String,
    pub net: String,
    pub req: Option<String>,
    pub link: Option<String>,
    pub role: Option<String>,
    pub from: Vec<PadInfo>,
    pub to: Vec<PadInfo>,
    /// The tee station a lead or trunk joins at.
    pub tee: Option<String>,
    /// Width per allowed layer, mm (None: not derived; the track must write one).
    pub widths: BTreeMap<String, Option<f64>>,
    pub vias_per_change: Option<u32>,
    pub one_via_drill_mm: Option<f64>,
    /// The profile's via (drill, land), mm.
    pub via_mm: (f64, f64),
    /// Vias left in the Path's budget.
    pub vias_left: Option<i64>,
    /// The net's pieces, for `net`.
    pub pieces: usize,
    /// The nearest two pads not yet joined and their distance, mm.
    pub nearest: Option<(String, String, f64)>,
}

/// A net's findings, what is open on it, its links' state.
#[derive(Clone, Debug, Default)]
pub struct NetResult {
    pub facts: Vec<Fact>,
    pub open: Vec<Open>,
    pub links: BTreeMap<usize, LinkState>,
    /// What each finding breaks: (the Path's requirement, the property, the finding's message).
    pub breaks: Vec<(String, Property, String)>,
    /// Each tee of the net (its index in `Numbers::tees`): the point its leads and trunk meet at, or None (inferred
    /// links only).
    pub tees: BTreeMap<usize, Option<crate::links::TeePoint>>,
    /// The copper carrying two links or more (inferred links only).
    pub shared: Vec<crate::links::Shared>,
}

impl NetResult {
    fn broke(&mut self, req: &str, p: Property, f: &Fact) {
        self.breaks.push((req.to_string(), p, f.message.clone()));
    }
}

struct Uf(Vec<usize>);

impl Uf {
    fn new(n: usize) -> Uf {
        Uf((0..n).collect())
    }
    fn find(&mut self, i: usize) -> usize {
        let mut r = i;
        while self.0[r] != r {
            r = self.0[r];
        }
        let mut k = i;
        while self.0[k] != r {
            let next = self.0[k];
            self.0[k] = r;
            k = next;
        }
        r
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

/// A place two pieces may meet.
#[derive(Clone, Debug, PartialEq)]
enum Region {
    Pad(String),
    Disc((Nm, Nm), Nm),
}

fn q_mm(v: f64) -> Quantity {
    Quantity { value: pcbc_model::num::round_to(v, 6), unit: Unit::Mm }
}

struct Net<'a> {
    j: &'a Judge,
    name: String,
    items: Vec<ItemId>,
    /// Item id → its index in `items`.
    at: BTreeMap<ItemId, usize>,
    touch: Vec<(ItemId, ItemId)>,
    plane: bool,
    /// Items that join the net's plane (copper on its layer).
    on_plane: Vec<ItemId>,
}

impl<'a> Net<'a> {
    /// The net as its contact graph has it. A declared plane joins what is on its layer while its copper is not on the
    /// board (pcbc's own copper: KiCad fills it after the judge); a board read from KiCad carries its fills.
    fn new(j: &'a Judge, net: &str, g: &Graph) -> Net<'a> {
        let items = g.items.clone();
        let at = g.index.clone();
        let touch: Vec<(ItemId, ItemId)> = g.touches.iter().map(|t| (t.a, t.b)).collect();
        let planes: Vec<usize> = if j.inferred {
            Vec::new()
        } else {
            j.numbers.plane(net).iter().filter_map(|l| j.numbers.layer(l)).collect()
        };
        let on_plane: Vec<ItemId> = items
            .iter()
            .copied()
            .filter(|i| {
                let it = j.scene.item(*i).expect("live");
                it.has_copper() && planes.iter().any(|l| it.on(*l))
            })
            .collect();
        Net { j, name: net.to_string(), items, at, touch, plane: !planes.is_empty(), on_plane }
    }

    /// Union-find over `keep` (and the plane, when `plane`), by the net's touches; the plane is index `keep.len()`.
    fn pieces(&self, keep: &dyn Fn(ItemId) -> bool, plane: bool) -> (Uf, BTreeMap<ItemId, usize>) {
        let ids: Vec<ItemId> = self.items.iter().copied().filter(|i| keep(*i)).collect();
        let idx: BTreeMap<ItemId, usize> = ids.iter().enumerate().map(|(k, i)| (*i, k)).collect();
        let mut uf = Uf::new(ids.len() + 1);
        for (a, b) in &self.touch {
            if let (Some(p), Some(q)) = (idx.get(a), idx.get(b)) {
                uf.join(*p, *q);
            }
        }
        if plane {
            for i in &self.on_plane {
                if let Some(p) = idx.get(i) {
                    uf.join(*p, ids.len());
                }
            }
        }
        (uf, idx)
    }

    fn pad_items(&self, names: &[String]) -> Vec<ItemId> {
        names.iter().flat_map(|n| self.j.scene.pad_item.get(n).cloned().unwrap_or_default()).filter(|i| self.at.contains_key(i)).collect()
    }

    fn link_items(&self, l: usize) -> Vec<ItemId> {
        self.items.iter().copied().filter(|i| self.j.scene.item(*i).is_some_and(|x| x.links.contains(&l))).collect()
    }
}

fn pad_info(j: &Judge, name: &str) -> Option<PadInfo> {
    let p = j.scene.pad(name)?;
    Some(PadInfo { pad: name.to_string(), at: (mm(p.at.0), mm(p.at.1)), layers: p.layers.clone() })
}

fn nearest(j: &Judge, a: &[String], b: &[String]) -> Option<(String, String, f64)> {
    let c = |n: &str| j.scene.pad(n).map(|p| p.at);
    let mut best: Option<(String, String, f64)> = None;
    for x in a {
        for y in b {
            if let (Some(p), Some(q)) = (c(x), c(y)) {
                let d = mm(((((p.0 - q.0) as f64).powi(2) + ((p.1 - q.1) as f64).powi(2)).sqrt()) as Nm);
                if best.as_ref().is_none_or(|b| d < b.2) {
                    best = Some((x.clone(), y.clone(), d));
                }
            }
        }
    }
    best
}

/// A point in nm.
type P = (Nm, Nm);

/// A leg's end points and the track it is in.
fn leg(j: &Judge, id: ItemId) -> Option<(usize, P, P)> {
    match j.scene.item(id).map(|i| &i.what) {
        Some(What::Leg { track, leg }) => {
            let t = &j.scene.copper.tracks[*track];
            Some((*track, t.pts[*leg], t.pts[leg + 1]))
        }
        _ => None,
    }
}

/// An arc track an item is.
fn arc_of(j: &Judge, id: ItemId) -> Option<&crate::scene::RArc> {
    match j.scene.item(id).map(|i| &i.what) {
        Some(What::Arc(a)) => j.scene.copper.arcs.get(*a),
        _ => None,
    }
}

/// An arc track's length along its chords, mm.
fn arc_length_mm(a: &crate::scene::RArc) -> f64 {
    let c = pcbc_geom::arc::chords(a.start, a.mid, a.end);
    c.pts.windows(2).map(|w| ((w[1].0 - w[0].0) as f64).hypot((w[1].1 - w[0].1) as f64)).sum::<f64>() / 1e6
}

/// The copper layer of a track's leg or an arc.
fn line_layer(j: &Judge, id: ItemId) -> Option<usize> {
    leg(j, id).map(|(t, _, _)| j.scene.copper.tracks[t].layer).or_else(|| arc_of(j, id).map(|a| a.layer))
}

/// A track or an arc as the width rules read it.
struct Line {
    id: String,
    width: Nm,
    layer: usize,
    at: pcbc_model::Span,
    /// The track, for a track (an arc is none).
    track: Option<usize>,
}

/// The tracks and arcs some items are, each once.
fn lines_of(j: &Judge, items: &[ItemId]) -> Vec<Line> {
    let tracks: BTreeSet<usize> = items.iter().filter_map(|i| leg(j, *i).map(|x| x.0)).collect();
    let mut out: Vec<Line> = tracks
        .into_iter()
        .map(|t| {
            let tr = &j.scene.copper.tracks[t];
            Line { id: tr.id.clone(), width: tr.width, layer: tr.layer, at: tr.at.clone(), track: Some(t) }
        })
        .collect();
    out.extend(items.iter().filter_map(|i| arc_of(j, *i)).map(|a| Line {
        id: a.id.clone(),
        width: a.width,
        layer: a.layer,
        at: a.at.clone(),
        track: None,
    }));
    out
}

/// Whether a point lies in a region, on a layer set.
fn in_region(j: &Judge, p: (Nm, Nm), layers: u64, r: &Region) -> bool {
    match r {
        Region::Disc(c, rad) => {
            let (dx, dy) = (i128::from(p.0 - c.0), i128::from(p.1 - c.1));
            dx * dx + dy * dy <= i128::from(*rad) * i128::from(*rad)
        }
        Region::Pad(name) => j.scene.pad_item.get(name).into_iter().flatten().any(|i| {
            j.scene.item(*i).is_some_and(|it| it.layers & layers != 0 && it.copper.iter().any(|s| s.contains(p)))
        }),
    }
}

/// Every contact of the touch lies inside the region: a pad's own touch is inside it; two pieces of copper meet
/// inside a pad when their contacts reach no further than `TAU` outside its copper, and inside the tee disc when they
/// lie within it. A fill, a filled drawing or another pad meets nothing inside a region.
fn meets(j: &Judge, t: &Touch, r: &Region) -> bool {
    match r {
        Region::Pad(name) => {
            let own = j.scene.pad_item.get(name).into_iter().flatten().any(|i| *i == t.a || *i == t.b);
            if own || t.joint == Some(crate::links::Joint::Pad(name.clone())) {
                return true;
            }
            let pieces: Vec<Shape> = j
                .scene
                .pad_item
                .get(name)
                .into_iter()
                .flatten()
                .filter_map(|i| j.scene.item(*i))
                .flat_map(|x| x.copper.clone())
                .collect();
            !t.contacts.is_empty() && t.contacts.iter().all(|c| c.depth_outside(&pieces) <= TAU as f64)
        }
        Region::Disc(c, rad) => !t.contacts.is_empty() && t.contacts.iter().all(|x| x.within(*c, *rad)),
    }
}

/// What a link's copper keeps apart from `other`, and where it may meet it; None when it does not keep it apart.
fn allowed(j: &Judge, tees: &BTreeMap<usize, Region>, me: ItemId, other: ItemId) -> Option<Vec<Region>> {
    let x = j.scene.item(me)?;
    if !x.is_copper_decision() {
        return None;
    }
    let l = x.link()?;
    let spec = &j.numbers.links[l];
    let path = &j.numbers.paths[spec.path];
    if path.pour.is_some() {
        return None;
    }
    let y = j.scene.item(other)?;
    let (o_link, o_pad) = match &y.what {
        What::Pad(k) => (None, Some(j.scene.board.pads[*k].name())),
        _ => (y.link(), None),
    };
    let pads = |names: &[String]| names.iter().map(|n| Region::Pad(n.clone())).collect::<Vec<_>>();
    let tee = spec.tee.as_ref().and_then(|_| tees.get(&l).cloned());
    match spec.role {
        Role::Lead => {
            let foreign = match &o_pad {
                Some(p) => !spec.from.contains(p),
                None => o_link != Some(l),
            };
            foreign.then(|| pads(&spec.from).into_iter().chain(tee).collect())
        }
        _ if path.sense => {
            let own = |k: Option<usize>| k.is_some_and(|k| path.links.contains(&k));
            let foreign = match &o_pad {
                Some(p) => !path.stations.iter().flatten().any(|s| s == p),
                None => !own(o_link),
            };
            foreign.then(|| pads(path.stations.first().map(Vec::as_slice).unwrap_or(&[])))
        }
        _ if path.amps || spec.role == Role::Trunk => {
            let foreign = match &o_pad {
                Some(p) => !spec.station_pads().contains(p),
                None => o_link != Some(l),
            };
            foreign.then(|| pads(&spec.station_pads()).into_iter().chain(tee).collect())
        }
        _ if path.stations.len() > 2 => {
            // A path through a station keeps its links apart outside their station pads (§5d), and off the net's
            // copper of no link.
            let foreign = match (&o_pad, o_link) {
                (Some(_), _) => false,
                (None, Some(k)) => k != l && path.links.contains(&k),
                (None, None) => true,
            };
            foreign.then(|| pads(&spec.station_pads()))
        }
        _ => None,
    }
}

/// The part of a→b inside one convex shape, as an interval of t in [0, 1] (None: none of it): the distance to a convex
/// set is convex along a line, so its least point is found by ternary search and each side's crossing of the boundary
/// by bisection.
fn inside(a: (Nm, Nm), b: (Nm, Nm), s: &Shape) -> Option<(f64, f64)> {
    let at = |t: f64| ((a.0 as f64 + t * (b.0 - a.0) as f64).round() as Nm, (a.1 as f64 + t * (b.1 - a.1) as f64).round() as Nm);
    let d = |t: f64| dist(&s.core, &Core::Point(at(t))) - s.r as f64;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..80 {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if d(m1) < d(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let tm = (lo + hi) / 2.0;
    if d(tm) > 0.0 {
        return None;
    }
    let cross = |mut inn: f64, mut out: f64| {
        for _ in 0..80 {
            let m = (inn + out) / 2.0;
            if d(m) <= 0.0 {
                inn = m;
            } else {
                out = m;
            }
        }
        (inn + out) / 2.0
    };
    Some((if d(0.0) <= 0.0 { 0.0 } else { cross(tm, 0.0) }, if d(1.0) <= 0.0 { 1.0 } else { cross(tm, 1.0) }))
}

/// How far the segment a→b runs outside a pad's copper (the union of its convex pieces), nm.
pub fn outside_pad(j: &Judge, pad: &str, a: (Nm, Nm), b: (Nm, Nm)) -> f64 {
    let len = (((b.0 - a.0) as f64).powi(2) + ((b.1 - a.1) as f64).powi(2)).sqrt();
    let mut cover: Vec<(f64, f64)> = j
        .scene
        .pad_item
        .get(pad)
        .into_iter()
        .flatten()
        .filter_map(|i| j.scene.item(*i))
        .flat_map(|x| x.copper.iter().filter_map(|s| inside(a, b, s)).collect::<Vec<_>>())
        .collect();
    cover.sort_by(|x, y| x.0.total_cmp(&y.0));
    let (mut held, mut to) = (0.0, 0.0f64);
    for (lo, hi) in cover {
        let lo = lo.max(to);
        if hi > lo {
            held += hi - lo;
        }
        to = to.max(hi);
    }
    (1.0 - held) * len
}

/// A pad's extent across a direction, nm (its copper projected on the normal).
pub fn across(j: &Judge, pad: &str, u: (Nm, Nm)) -> f64 {
    let len = ((u.0 as f64).powi(2) + (u.1 as f64).powi(2)).sqrt();
    let (nx, ny) = (-(u.1 as f64) / len, (u.0 as f64) / len);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in j.scene.pad_item.get(pad).into_iter().flatten() {
        for s in j.scene.item(*i).map(|x| x.copper.clone()).unwrap_or_default() {
            for p in s.core.points() {
                let v = p.0 as f64 * nx + p.1 as f64 * ny;
                lo = lo.min(v - s.r as f64);
                hi = hi.max(v + s.r as f64);
            }
        }
    }
    hi - lo
}

/// Whether copper `w` nm wide may be a neck of a pad `wide` nm across it: no narrower than the pad (to the nanometre),
/// so the pad and not the neck is the narrowest copper the current enters (direction §5b; the gate SPEC).
pub fn neck_width(w: f64, wide: f64) -> bool {
    w + 1.0 >= wide
}

/// The tee points: where a lead's end and a trunk's end coincide, else where two leads' ends do; each a disc.
fn tees(j: &Judge, net: &Net<'_>, facts: &mut Vec<Fact>) -> BTreeMap<usize, Region> {
    let mut out = BTreeMap::new();
    for t in j.numbers.tees.iter().filter(|t| t.net == net.name) {
        let ends = |links: &[usize]| -> BTreeSet<(Nm, Nm)> {
            let mut s = BTreeSet::new();
            for i in &net.items {
                if let (Some(it), Some((track, _, _))) = (j.scene.item(*i), leg(j, *i)) {
                    if it.links.iter().any(|l| links.contains(l)) {
                        let tr = &j.scene.copper.tracks[track];
                        s.insert(tr.pts[0]);
                        s.insert(*tr.pts.last().expect("two points"));
                    }
                }
            }
            s
        };
        let lead_ends: Vec<BTreeSet<(Nm, Nm)>> = t.leads.iter().map(|l| ends(&[*l])).collect();
        let trunk_ends = ends(&t.trunks);
        let mut hit: Vec<(Nm, Nm)> = lead_ends.iter().flat_map(|e| e.intersection(&trunk_ends).copied()).collect();
        if hit.is_empty() {
            let mut seen = BTreeSet::new();
            for e in &lead_ends {
                hit.extend(e.intersection(&seen).copied());
                seen.extend(e.iter().copied());
            }
        }
        hit.sort();
        let Some(p) = hit.first().copied() else { continue };
        span(j, t, p, facts);
        let copper = net.items.iter().copied().filter(|i| {
            j.scene.item(*i).is_some_and(|x| x.links.iter().any(|l| t.leads.contains(l) || t.trunks.contains(l)))
        });
        let radius = crate::links::disc_at(j, t, p, copper);
        for l in t.leads.iter().chain(t.trunks.iter()) {
            out.insert(*l, Region::Disc(p, radius));
        }
    }
    out
}

/// The source of the tee's span rule.
pub const TEE_SPAN_SOURCE: &str = "owner, 2026-10-18 (docs/rust-architecture.md §25.6): the tee point stands within the station's span of every pad";

/// The tee point stands within the station's span of every pad's centre (owner, 2026-10-18).
fn span(j: &Judge, t: &crate::numbers::TeeSpec, p: (Nm, Nm), facts: &mut Vec<Fact>) {
    for pad in &t.pads {
        if let Some(c) = j.scene.pad(pad).map(|x| x.at) {
            let (dx, dy) = (i128::from(p.0 - c.0), i128::from(p.1 - c.1));
            if dx * dx + dy * dy > i128::from(t.span) * i128::from(t.span) {
                let d = ((dx * dx + dy * dy) as f64).sqrt();
                facts.push(
                        Fact::error(
                            "judge.tee",
                            format!(
                                "the tee of {} at ({}, {}) is {} mm from {pad}, past the station's span of {} mm (the tee point stands within it of every pad, owner 2026-10-18)",
                                t.station,
                                mm_text(p.0),
                                mm_text(p.1),
                                mm_text(d as Nm),
                                mm_text(t.span)
                            ),
                        )
                        .number("measured", q_mm(d / 1e6))
                        .number("required", q_mm(mm(t.span)))
                        .limit_source(TEE_SPAN_SOURCE)
                        .items([t.station.clone(), pad.clone()]),
                    );
            }
        }
    }
}

/// Judge one net on its contact graph; `inferred` is the attribution of a board whose links were inferred
/// (`crate::links`), None for pcbc's own copper, whose lines write their links.
pub fn judge(j: &Judge, net_name: &str, g: &Graph, inferred: Option<&Attribution>) -> NetResult {
    let net = Net::new(j, net_name, g);
    let mut r = NetResult::default();
    let n = &j.numbers;
    let on = |f: Fact, ids: &[ItemId]| -> Fact {
        let mut f = f.items(ids.iter().map(|i| j.scene.name(*i)).collect::<Vec<_>>());
        let lines: Vec<pcbc_model::Span> = ids.iter().filter_map(|i| j.scene.line(*i).map(|l| l.1)).collect();
        if let Some(first) = lines.first() {
            f = f.at(Some(first.clone()));
        }
        for l in lines.iter().skip(1) {
            f = f.related(l.clone());
        }
        f
    };
    let tee_regions = match inferred {
        None => {
            let regions = tees(j, &net, &mut r.facts);
            for f in r.facts.clone() {
                for t in n.tees.iter().filter(|t| t.net == net_name && f.items.first() == Some(&t.station)) {
                    for l in t.leads.iter().chain(t.trunks.iter()) {
                        r.broke(&n.paths[n.links[*l].path].req.clone(), Property::Topology, &f);
                    }
                }
            }
            regions
        }
        Some(a) => {
            for (ls, f) in &a.facts {
                for l in ls {
                    r.broke(&n.paths[n.links[*l].path].req.clone(), Property::Topology, f);
                }
                r.facts.push(f.clone());
            }
            let mut regions = BTreeMap::new();
            for (ti, point) in &a.tees {
                if let Some(p) = point {
                    let t = &n.tees[*ti];
                    let before = r.facts.len();
                    span(j, t, p.at, &mut r.facts);
                    let added: Vec<Fact> = r.facts[before..].to_vec();
                    for f in added {
                        for l in t.leads.iter().chain(t.trunks.iter()) {
                            r.broke(&n.paths[n.links[*l].path].req.clone(), Property::Topology, &f);
                        }
                    }
                    for l in t.leads.iter().chain(t.trunks.iter()) {
                        regions.insert(*l, Region::Disc(p.at, p.radius));
                    }
                }
            }
            r.tees = a.tees.clone();
            r.shared = a.shared.clone();
            regions
        }
    };
    // The junction rules, over every touch of two pieces of the net. A piece carrying two links is the inference's
    // one finding (`judge.junction`, one piece carries two links' current), and so are the pieces branching where it
    // does: at a point it ends at, or through a via that carries two links itself. A piece of one link is judged here.
    let shared = |i: ItemId| j.scene.item(i).is_some_and(|x| x.links.len() > 1);
    let branch = |t: &Touch| t.joint.clone().filter(|k| matches!(k, Joint::Point(_) | Joint::Via(_)));
    let shared_vias = g.items.iter().filter(|i| shared(**i) && matches!(j.scene.item(**i).map(|x| &x.what), Some(What::Via(_))));
    let shared_at: Vec<Joint> = g
        .touches
        .iter()
        .filter(|t| shared(t.a) || shared(t.b))
        .filter_map(branch)
        .chain(shared_vias.map(|v| Joint::Via(*v)))
        .collect();
    for t in &g.touches {
        let (x, y) = (t.a, t.b);
        let (ix, iy) = (j.scene.item(x).expect("live"), j.scene.item(y).expect("live"));
        if !ix.is_copper_decision() && !iy.is_copper_decision() {
            continue;
        }
        if shared(x) || shared(y) || !ix.links.is_disjoint(&iy.links) || branch(t).is_some_and(|k| shared_at.contains(&k)) {
            continue;
        }
        let (ax, ay) = (allowed(j, &tee_regions, x, y), allowed(j, &tee_regions, y, x));
        let regions: Vec<Region> = match (&ax, &ay) {
            (None, None) => continue,
            (Some(a), None) | (None, Some(a)) => a.clone(),
            (Some(a), Some(b)) => a.iter().filter(|r| b.contains(r)).cloned().collect(),
        };
        if regions.iter().any(|reg| meets(j, t, reg)) {
            continue;
        }
        // Named in a fixed order (by name), so the finding does not depend on which piece was laid first.
        let (x, y) = if j.scene.name(x) <= j.scene.name(y) { (x, y) } else { (y, x) };
        let (ix, iy) = (j.scene.item(x).expect("live"), j.scene.item(y).expect("live"));
        let who = |i: &crate::scene::Item| {
            i.link().map(|l| n.links[l].key.to_string()).unwrap_or_else(|| "copper of no link".into())
        };
        let wheres: Vec<String> = regions
            .iter()
            .map(|g| match g {
                Region::Pad(p) => p.clone(),
                Region::Disc(c, rad) => {
                    format!("the tee disc at ({}, {}) r {} mm", mm_text(c.0), mm_text(c.1), mm_text(*rad))
                }
            })
            .collect();
        let f = Fact::error(
            "judge.junction",
            format!(
                "{} ({}) meets {} ({}) outside {}: one current per link, and a Kelvin sense path carries none (direction §5b)",
                j.scene.name(x),
                who(ix),
                j.scene.name(y),
                who(iy),
                if wheres.is_empty() { "any place both may meet".to_string() } else { wheres.join(", ") }
            ),
        );
        for it in [ix, iy] {
            if let Some(l) = it.link() {
                r.broke(&n.paths[n.links[l].path].req.clone(), Property::Topology, &f);
            }
        }
        r.facts.push(on(f, &[x, y]));
    }
    // A tee station's pads are its leads' alone.
    for t in n.tees.iter().filter(|t| t.net == net_name && t.amps) {
        for p in net.pad_items(&t.pads) {
            let pname = j.scene.name(p);
            for &(a, b) in &net.touch {
                let other = if a == p {
                    b
                } else if b == p {
                    a
                } else {
                    continue;
                };
                let Some(o) = j.scene.item(other) else { continue };
                if !o.is_copper_decision() || o.links.len() > 1 {
                    continue;
                }
                let own_lead =
                    o.link().is_some_and(|l| n.links[l].role == Role::Lead && n.links[l].from.contains(&pname));
                if !own_lead {
                    let f = on(
                        Fact::error(
                            "judge.tee",
                            format!(
                                "{} touches {pname}, a pad of the tee station {}: the station's pads are its leads' alone, and the trunk meets them only at the tee (owner, 2026-10-18)",
                                j.scene.name(other),
                                t.station
                            ),
                        ),
                        &[other, p],
                    );
                    for l in t.leads.iter().chain(t.trunks.iter()) {
                        r.broke(&n.paths[n.links[*l].path].req.clone(), Property::Topology, &f);
                    }
                    r.facts.push(f);
                }
            }
        }
    }
    slivers(j, &net, &mut r.facts);
    // Each link: joined, its widths and necks, its layers, its vias per change.
    let path_links: Vec<usize> = n.paths_on(net_name).flat_map(|(_, p)| p.links.clone()).collect();
    for &l in &path_links {
        let spec = &n.links[l];
        let path = &n.paths[spec.path];
        let mine = net.link_items(l);
        let state = match inferred {
            Some(a) => a.state.get(&l).cloned().unwrap_or(State::Open),
            None if joined(j, &net, l, spec) => State::Joined,
            None => State::Open,
        };
        let joined = state == State::Joined;
        // The copper's length: its legs, and each via's barrel between the layers the link's copper leaves it on
        // (KiCad's via length, docs/rust-architecture.md §24.5).
        let tracks: f64 = mine
            .iter()
            .filter_map(|i| leg(j, *i))
            .map(|(_, a, b)| (((b.0 - a.0) as f64).powi(2) + ((b.1 - a.1) as f64).powi(2)).sqrt() / 1e6)
            .sum::<f64>()
            + mine.iter().filter_map(|i| arc_of(j, *i)).map(arc_length_mm).sum::<f64>();
        let barrels: f64 = mine
            .iter()
            .filter(|i| matches!(j.scene.item(**i).map(|x| &x.what), Some(What::Via(_))))
            .map(|v| {
                let layers: Vec<usize> = net
                    .touch
                    .iter()
                    .filter_map(|&(a, b)| {
                        if a == *v {
                            Some(b)
                        } else if b == *v {
                            Some(a)
                        } else {
                            None
                        }
                    })
                    .filter(|o| j.scene.item(*o).is_some_and(|x| x.links.contains(&l)))
                    .filter_map(|o| line_layer(j, o))
                    .collect();
                match (layers.iter().min(), layers.iter().max()) {
                    (Some(a), Some(b)) => n.barrel(*a, *b),
                    _ => 0.0,
                }
            })
            .sum();
        let length = tracks + barrels;
        let vias = mine.iter().filter(|i| matches!(j.scene.item(**i).map(|x| &x.what), Some(What::Via(_)))).count() as u32;
        r.links.insert(l, LinkState { joined, length_mm: pcbc_model::num::round_to(length, 6), vias });
        if !joined {
            let used: u32 = path.links.iter().map(|k| net.link_items(*k).iter().filter(|i| matches!(j.scene.item(**i).map(|x| &x.what), Some(What::Via(_)))).count() as u32).sum();
            let infos = |v: &[String]| v.iter().filter_map(|p| pad_info(j, p)).collect::<Vec<_>>();
            let near = match spec.role {
                Role::Link => nearest(j, &spec.from, &spec.to),
                _ => None,
            };
            let o = Open {
                kind: "link".into(),
                net: net_name.to_string(),
                req: Some(path.req.clone()),
                link: Some(spec.key.to_string()),
                role: Some(spec.role.word().into()),
                from: infos(&spec.from),
                to: infos(&spec.to),
                tee: spec.tee.clone(),
                widths: spec.widths.iter().map(|(k, w)| (k.clone(), w.nominal.map(mm))).collect(),
                vias_per_change: spec.vias_per_change,
                one_via_drill_mm: spec.one_via_drill.map(mm),
                via_mm: (mm(n.fab.via_drill), mm(n.fab.via_diameter)),
                vias_left: if !path.vias_allowed {
                    Some(0)
                } else {
                    path.vias_max.map(|m| i64::from(m) - i64::from(used))
                },
                pieces: 0,
                nearest: near,
            };
            if matches!(state, State::Order(_)) {
                // The inference said it: its copper passes the stations out of order (`judge.order`).
                r.open.push(o);
                continue;
            }
            let f = Fact::error(
                "judge.open",
                format!(
                    "{} ({}, {} of {}) is open: its copper does not join {}",
                    spec.key,
                    net_name,
                    spec.role.word(),
                    path.req,
                    match spec.role {
                        Role::Lead => format!("its pad to the tee of {}", spec.tee.clone().unwrap_or_default()),
                        Role::Trunk => format!("the tee of {} to its station", spec.tee.clone().unwrap_or_default()),
                        Role::Link => "its two stations".to_string(),
                    }
                ),
            )
            .req(&path.req)
            .items([spec.key.to_string()]);
            r.broke(&path.req.clone(), Property::Topology, &f);
            r.facts.push(f);
            r.open.push(o);
        }
        if path.pour.is_none() {
            let before = r.facts.len();
            widths(j, &net, l, spec, &mut r.facts);
            via_changes(j, &net, l, spec, &mut r.facts);
            let impedance = spec.widths.values().any(|w| w.max.is_some());
            let added: Vec<Fact> = r.facts[before..].to_vec();
            for f in added {
                let p = match f.code.as_str() {
                    "judge.width" | "judge.layer" if impedance => Property::Impedance,
                    "judge.width" | "judge.layer" | "judge.via" => Property::Current,
                    _ => continue,
                };
                r.broke(&path.req.clone(), p, &f);
            }
        }
    }
    // Off-path copper at the fab's floor (direction §5b: a branch no path names is the class floor).
    let off: Vec<ItemId> =
        net.items.iter().copied().filter(|i| j.scene.item(*i).is_some_and(|x| x.links.is_empty())).collect();
    for tr in lines_of(j, &off) {
        if tr.width < n.fab.track_min {
            r.facts.push(
                Fact::error(
                    "judge.width",
                    format!(
                        "{} is {} mm wide, under the fab's narrowest track {} mm",
                        tr.id,
                        mm_text(tr.width),
                        mm_text(n.fab.track_min)
                    ),
                )
                .at(Some(tr.at.clone()))
                .items([tr.id.clone()])
                .number("measured", q_mm(mm(tr.width)))
                .number("required", q_mm(mm(n.fab.track_min)))
                .limit_source(n.fab.source("track_min")),
            );
        }
    }
    // A Path's vias against its budget.
    for (_, path) in n.paths_on(net_name) {
        let ids: Vec<ItemId> = path.links.iter().flat_map(|l| net.link_items(*l)).filter(|i| matches!(j.scene.item(*i).map(|x| &x.what), Some(What::Via(_)))).collect();
        let count = ids.len() as u32;
        let over = if !path.vias_allowed { (count > 0).then_some(0) } else { path.vias_max.filter(|m| count > *m) };
        if let Some(max) = over {
            let mut f = Fact::error("judge.via", format!("{} has {count} via(s) on its copper, over its budget of {max}", path.req))
                .req(&path.req)
                .number("measured", Quantity { value: f64::from(count), unit: Unit::Count })
                .number("required", Quantity { value: f64::from(max), unit: Unit::Count });
            f = on(f, &ids);
            r.broke(&path.req.clone(), Property::Vias, &f);
            r.facts.push(f);
        }
    }
    // The net's pieces (the plane joins what is on its layer: assumed until KiCad fills).
    let (mut uf, idx) = net.pieces(&|_| true, net.plane);
    let pads = j.scene.pads_on(net_name);
    let mut roots: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for p in &pads {
        if let Some(k) = idx.get(p) {
            roots.entry(uf.find(*k)).or_default().push(j.scene.name(*p));
        }
    }
    // The plane is a piece of its net: a pour nothing of the net reaches is copper KiCad finds unconnected (blinky's GND
    // on B.Cu with its one pad on F.Cu, measured: no pad pair is apart, and KiCad reports the zone unconnected).
    if net.plane && !pads.is_empty() {
        let plane = format!("the {net_name} plane on {}", n.plane(net_name).join(", "));
        roots.entry(uf.find(idx.len())).or_default().push(plane);
    }
    let covered = |p: &String| path_links.iter().any(|l| n.links[*l].station_pads().contains(p) || n.tees.iter().any(|t| t.pads.contains(p) && t.leads.contains(l)));
    // A net whose every pad is a station of its Paths is reported by its links; any other net in pieces by itself.
    let by_links = !path_links.is_empty() && roots.values().flatten().all(covered);
    if roots.len() > 1 && !by_links {
        let groups: Vec<Vec<String>> = roots.into_values().collect();
        let mut best: Option<(String, String, f64)> = None;
        for a in 0..groups.len() {
            for b in a + 1..groups.len() {
                if let Some(x) = nearest(j, &groups[a], &groups[b]) {
                    if best.as_ref().is_none_or(|bb| x.2 < bb.2) {
                        best = Some(x);
                    }
                }
            }
        }
        r.facts.push(
            Fact::error(
                "judge.open",
                format!(
                    "{net_name} is in {} pieces{}{}",
                    groups.len(),
                    best.as_ref().map(|b| format!(": the nearest two pads apart are {} and {}, {:.3} mm", b.0, b.1, b.2)).unwrap_or_default(),
                    if net.plane { " (its plane assumed whole until KiCad fills it)" } else { "" }
                ),
            )
            .items(groups.iter().map(|g| g.join(" ")).collect::<Vec<_>>()),
        );
        r.open.push(Open {
            kind: "net".into(),
            net: net_name.to_string(),
            req: None,
            link: None,
            role: None,
            from: Vec::new(),
            to: Vec::new(),
            tee: None,
            widths: BTreeMap::new(),
            vias_per_change: None,
            one_via_drill_mm: None,
            via_mm: (mm(n.fab.via_drill), mm(n.fab.via_diameter)),
            vias_left: None,
            pieces: groups.len(),
            nearest: best,
        });
    }
    r
}

/// The link's copper joins its two stations (a lead: its pad to the trunk; a trunk: the leads to its station; a link of
/// a poured Path: its stations through the net and its plane).
fn joined(j: &Judge, net: &Net<'_>, l: usize, spec: &LinkSpec) -> bool {
    let n = &j.numbers;
    let path = &n.paths[spec.path];
    if path.pour.is_some() {
        let (mut uf, idx) = net.pieces(&|_| true, true);
        let roots = |names: &[String], uf: &mut Uf| -> BTreeSet<usize> {
            net.pad_items(names).iter().filter_map(|i| idx.get(i)).map(|k| uf.find(*k)).collect()
        };
        let (a, b) = (roots(&spec.from, &mut uf), roots(&spec.to, &mut uf));
        return !a.is_disjoint(&b);
    }
    let tee = spec.tee.as_ref().and_then(|s| n.tees.iter().find(|t| &t.station == s && t.net == spec.net));
    let tee_links: Vec<usize> = tee.map(|t| t.leads.iter().chain(t.trunks.iter()).copied().collect()).unwrap_or_default();
    let keep: BTreeSet<ItemId> = match spec.role {
        Role::Link => net.link_items(l).into_iter().chain(net.pad_items(&spec.from)).chain(net.pad_items(&spec.to)).collect(),
        _ => tee_links
            .iter()
            .flat_map(|k| net.link_items(*k))
            .chain(net.pad_items(&spec.from))
            .chain(net.pad_items(&spec.to))
            .collect(),
    };
    let (mut uf, idx) = net.pieces(&|i| keep.contains(&i), false);
    let comps = |ids: Vec<ItemId>, uf: &mut Uf| -> BTreeSet<usize> { ids.iter().filter_map(|i| idx.get(i)).map(|k| uf.find(*k)).collect() };
    match spec.role {
        Role::Link => {
            let (a, b) = (comps(net.pad_items(&spec.from), &mut uf), comps(net.pad_items(&spec.to), &mut uf));
            !a.is_disjoint(&b)
        }
        Role::Lead => {
            // Its pad's piece holds its own copper and a trunk's.
            let trunks: Vec<ItemId> = tee.map(|t| t.trunks.iter().flat_map(|k| net.link_items(*k)).collect()).unwrap_or_default();
            let own = comps(net.link_items(l), &mut uf);
            let (a, b) = (comps(net.pad_items(&spec.from), &mut uf), comps(trunks, &mut uf));
            !a.is_disjoint(&b) && !a.is_disjoint(&own)
        }
        Role::Trunk => {
            let leads: Vec<ItemId> = tee.map(|t| t.leads.iter().flat_map(|k| net.link_items(*k)).collect()).unwrap_or_default();
            let station = if spec.from.is_empty() { &spec.to } else { &spec.from };
            let own = comps(net.link_items(l), &mut uf);
            let (a, b) = (comps(net.pad_items(station), &mut uf), comps(leads, &mut uf));
            !a.is_disjoint(&b) && !a.is_disjoint(&own)
        }
    }
}

/// Each track of the link at its width on its layer (within the impedance band), or a legal neck; only on its layers.
fn widths(j: &Judge, net: &Net<'_>, l: usize, spec: &LinkSpec, facts: &mut Vec<Fact>) {
    let n = &j.numbers;
    for tr in lines_of(j, &net.link_items(l)) {
        let layer = &n.copper[tr.layer];
        let Some(w) = spec.widths.get(layer) else {
            facts.push(
                Fact::error(
                    "judge.layer",
                    format!(
                        "{} runs link {} on {layer}; its Path allows {}",
                        tr.id,
                        spec.key,
                        spec.widths.keys().cloned().collect::<Vec<_>>().join(", ")
                    ),
                )
                .at(Some(tr.at.clone()))
                .items([tr.id.clone()]),
            );
            continue;
        };
        if let Some(max) = w.max.filter(|m| tr.width > *m) {
            facts.push(
                Fact::error(
                    "judge.width",
                    format!("{} is {} mm wide on {layer}, over link {}'s {} mm ({})", tr.id, mm_text(tr.width), spec.key, mm_text(max), w.why),
                )
                .at(Some(tr.at.clone()))
                .items([tr.id.clone()])
                .number("measured", q_mm(mm(tr.width)))
                .number("required", q_mm(mm(max))),
            );
        }
        // On a model's copper a current's width is the widest route's (pcbc verify, §25.8 V4): a narrow piece the
        // current can avoid is no breach, so no piece is judged alone.
        if j.inferred {
            continue;
        }
        let Some(min) = w.min else { continue };
        if tr.width >= min {
            continue;
        }
        let as_neck = match tr.track {
            Some(t) => neck(j, net, l, spec, t, min),
            None => Err("an arc track is no pad neck".to_string()),
        };
        match as_neck {
            Ok(why) => facts.push(
                Fact::note("judge.neck", format!("{} is a pad neck of link {}: {why}", tr.id, spec.key)).at(Some(tr.at.clone())).items([tr.id.clone()]),
            ),
            Err(why) => facts.push(
                Fact::error(
                    "judge.width",
                    format!(
                        "{} is {} mm wide on {layer}, under link {}'s {} mm ({}), and is no pad neck: {why}",
                        tr.id,
                        mm_text(tr.width),
                        spec.key,
                        mm_text(min),
                        w.why
                    ),
                )
                .at(Some(tr.at.clone()))
                .items([tr.id.clone()])
                .number("measured", q_mm(mm(tr.width)))
                .number("required", q_mm(mm(min))),
            ),
        }
    }
}

/// A narrower track of a link is a neck (owner decision 1, direction §5b): one end inside a station pad of the link, no
/// narrower than the pad across its leg (`neck_width`), at most `NECK_MAX` past the pad, its other end in the link's
/// full-width copper, a via of the net, or the net's plane (a saved fill of the net on its layer, or on pcbc's own
/// copper a declared one).
fn neck(j: &Judge, net: &Net<'_>, l: usize, spec: &LinkSpec, t: usize, min: Nm) -> Result<String, String> {
    let tr = &j.scene.copper.tracks[t];
    let layers = 1u64 << tr.layer;
    let ends = [(tr.pts[0], tr.pts[1], *tr.pts.last().expect("two")), (*tr.pts.last().expect("two"), tr.pts[tr.pts.len() - 2], tr.pts[0])];
    for pad in spec.station_pads() {
        for (e, next, far) in ends {
            if !in_region(j, e, layers, &Region::Pad(pad.clone())) {
                continue;
            }
            let past = (0..tr.pts.len() - 1).map(|k| outside_pad(j, &pad, tr.pts[k], tr.pts[k + 1])).sum::<f64>() / 1e6;
            if past > mm(NECK_MAX) + 1e-9 {
                return Err(format!("it runs {past:.3} mm past {pad}, over the 1 mm a neck may (direction §5b)"));
            }
            let wide = across(j, &pad, (next.0 - e.0, next.1 - e.1));
            if !neck_width(tr.width as f64, wide) {
                return Err(format!("it is narrower than {pad} across its leg ({} mm)", mm_text(wide as Nm)));
            }
            // Its far end in the link's full-width copper, a via of the net, or the net's plane.
            let full = net.items.iter().any(|i| {
                let Some(it) = j.scene.item(*i) else { return false };
                match &it.what {
                    What::Via(_) => it.copper.iter().any(|s| s.contains(far)),
                    What::Leg { track, .. } => {
                        *track != t
                            && it.links.contains(&l)
                            && j.scene.copper.tracks[*track].width >= min
                            && it.layers & layers != 0
                            && it.copper.iter().any(|s| s.contains(far))
                    }
                    What::Arc(a) => {
                        it.links.contains(&l)
                            && j.scene.copper.arcs[*a].width >= min
                            && it.layers & layers != 0
                            && it.join.iter().flatten().any(|s| s.contains(far))
                    }
                    // The net's pour as KiCad saved it.
                    What::Fill(_) => it.layers & layers != 0 && it.area.as_ref().is_some_and(|r| r.contains(far)),
                    What::Pad(_) | What::Drawing(_) => false,
                }
            });
            let pour = !j.inferred && j.numbers.plane(&spec.net).iter().any(|p| j.numbers.layer(p) == Some(tr.layer));
            if full || pour {
                return Ok(format!("{} mm past {pad}, at most its {} mm across", pcbc_model::num::round_to(past, 3), mm_text(wide as Nm)));
            }
            return Err(format!(
                "its far end ({}, {}) is in none of the link's full-width copper, a via of {} or its plane",
                mm_text(far.0),
                mm_text(far.1),
                spec.net
            ));
        }
    }
    Err(format!("neither end is inside a station pad of {} ({})", spec.key, spec.station_pads().join(", ")))
}

/// Each layer change of a link: its barrels (vias joined by the link's copper on two layers, or touching) against the
/// vias its current needs, or one of the larger drill.
fn via_changes(j: &Judge, net: &Net<'_>, l: usize, spec: &LinkSpec, facts: &mut Vec<Fact>) {
    // On a model's copper "a layer change" is not one place: the barrels a current shares are its minimum cut
    // (pcbc verify, §25.8 V5).
    if j.inferred {
        return;
    }
    let (Some(need), drill) = (spec.vias_per_change, spec.one_via_drill) else { return };
    let vias: Vec<ItemId> = net.link_items(l).into_iter().filter(|i| matches!(j.scene.item(*i).map(|x| &x.what), Some(What::Via(_)))).collect();
    if vias.is_empty() {
        return;
    }
    let tracks_of = |v: ItemId| -> BTreeSet<(usize, usize)> {
        net.touch
            .iter()
            .filter_map(|&(a, b)| if a == v { Some(b) } else if b == v { Some(a) } else { None })
            .filter_map(|o| {
                let it = j.scene.item(o)?;
                it.links.contains(&l).then_some(())?;
                leg(j, o).map(|(t, _, _)| (j.scene.copper.tracks[t].layer, t))
            })
            .collect()
    };
    let sets: Vec<BTreeSet<(usize, usize)>> = vias.iter().map(|v| tracks_of(*v)).collect();
    let mut uf = Uf::new(vias.len());
    for a in 0..vias.len() {
        for b in a + 1..vias.len() {
            let shared: BTreeSet<usize> = sets[a].intersection(&sets[b]).map(|(layer, _)| *layer).collect();
            let touch = net.touch.contains(&(vias[a].min(vias[b]), vias[a].max(vias[b])));
            if shared.len() >= 2 || touch {
                uf.join(a, b);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for k in 0..vias.len() {
        groups.entry(uf.find(k)).or_default().push(k);
    }
    for g in groups.values() {
        let big = drill.is_some_and(|d| {
            g.iter().any(|k| match j.scene.item(vias[*k]).map(|x| &x.what) {
                Some(What::Via(v)) => j.scene.copper.vias[*v].drill >= d,
                _ => false,
            })
        });
        if g.len() as u32 >= need || big {
            continue;
        }
        let ids: Vec<ItemId> = g.iter().map(|k| vias[*k]).collect();
        let mut f = Fact::error(
            "judge.via",
            format!(
                "a layer change of link {} has {} via(s); its current needs {need} of the profile's{} (IPC-2221B via compile)",
                spec.key,
                g.len(),
                drill.map(|d| format!(", or one of {} mm drill", mm_text(d))).unwrap_or_default()
            ),
        )
        .number("measured", Quantity { value: g.len() as f64, unit: Unit::Count })
        .number("required", Quantity { value: f64::from(need), unit: Unit::Count });
        f = f.items(ids.iter().map(|i| j.scene.name(*i)).collect::<Vec<_>>());
        if let Some((_, at)) = ids.first().and_then(|i| j.scene.line(*i)) {
            f = f.at(Some(at));
        }
        facts.push(f);
    }
}

/// Slivers (KAT 7: KiCad cannot judge them): two pieces of the net on one layer nearer than the fab's clearance, not
/// touching, with bare laminate between them, where the etch can bridge them or leave a sliver. A gap that ends at a
/// joint of the net's own copper (a corner of one track by the pad it turns into, the legs of one jog) is a notch at
/// that joint, not a sliver: the middle of the gap at one of the two pieces' nearest point pairs lies in a third piece
/// of the net (Python's census, `route_verify.same_net_slots`, asked the same of its closest-approach line; with two
/// parallel edges both ends of the run are probed). Two pads are their footprint's.
/// Judged per net: a piece added anywhere on the net can close a gap, so an edit re-runs it with the net's rules.
fn slivers(j: &Judge, net: &Net<'_>, facts: &mut Vec<Fact>) {
    let c = j.numbers.fab.clearance_min;
    let touching: BTreeSet<(ItemId, ItemId)> = net.touch.iter().copied().collect();
    for &x in &net.items {
        let ix = j.scene.item(x).expect("live");
        if ix.copper.is_empty() {
            continue;
        }
        for l in (0..j.numbers.copper.len()).filter(|l| ix.on(*l)) {
            for y in j.scene.near(l, &ix.bbox.grown(c)) {
                if y <= x || !net.at.contains_key(&y) || touching.contains(&(x, y)) {
                    continue;
                }
                let iy = j.scene.item(y).expect("live");
                if !ix.is_copper_decision() && !iy.is_copper_decision() {
                    continue;
                }
                // Each layer once: the lowest both are on.
                if (0..l).any(|k| ix.on(k) && iy.on(k)) || !iy.on(l) {
                    continue;
                }
                let pair = ix.copper.iter().flat_map(|a| iy.copper.iter().map(move |b| (a, b))).filter(|(a, b)| a.gap_cmp(b, c) == std::cmp::Ordering::Less);
                let Some((a, b)) = pair.min_by(|p, q| p.0.gap(p.1).total_cmp(&q.0.gap(q.1))) else { continue };
                if a.touches(b) {
                    continue;
                }
                let bridged = a.gap_middles(b).into_iter().any(|mid| {
                    j.scene.near(l, &pcbc_model::layout::Rect::new(mid.0, mid.1, mid.0, mid.1)).into_iter().any(|z| {
                        z != x && z != y && net.at.contains_key(&z) && j.scene.item(z).is_some_and(|iz| iz.copper.iter().any(|s| s.contains(mid)))
                    })
                });
                if bridged {
                    continue;
                }
                let g = a.gap(b);
                let (x, y) = if j.scene.name(x) <= j.scene.name(y) { (x, y) } else { (y, x) };
                let mut f = Fact::error(
                    "judge.sliver",
                    format!(
                        "{} and {} of {} are {} mm apart on {} without touching, bare laminate between them, under the fab's {} mm: the etch can bridge them",
                        j.scene.name(x),
                        j.scene.name(y),
                        net.name,
                        mm_text(g.floor() as Nm),
                        j.numbers.copper[l],
                        mm_text(c)
                    ),
                )
                .number("measured", q_mm(g / 1e6))
                .number("required", q_mm(mm(c)))
                .limit_source(j.numbers.fab.source("clearance_min"))
                .items([j.scene.name(x), j.scene.name(y)]);
                let lines: Vec<pcbc_model::Span> = [x, y].iter().filter_map(|i| j.scene.line(*i).map(|l| l.1)).collect();
                if let Some(first) = lines.first() {
                    f = f.at(Some(first.clone()));
                }
                for s in lines.iter().skip(1) {
                    f = f.related(s.clone());
                }
                facts.push(f);
            }
        }
    }
}
