//! Which copper carries which link (docs/rust-architecture.md §25.6). A model's board writes no `link=`; the links are
//! inferred from the copper and the Paths' stations, and KiCad's groups are only compared with them.
//!
//! **The contact graph, one per net.** Its vertices are the net's items and the points where its copper branches.
//! Two items that touch on a shared layer are joined by an edge, except two pieces of copper (neither a pad nor a
//! fill):
//! - whose every contact lies inside one pad of the net that both touch, to within `TAU`: they are joined through that
//!   pad, and each keeps its own edge to it;
//! - that end at one point (a leg's or an arc's end) and whose every contact lies within that point's joint
//!   (`joint_radius`): joined through a via of the net centred there, when one is, else each to a vertex for the
//!   point. Three pieces branching at a point are a star about it, not a triangle, so the piece one link leaves by is
//!   not on the other's path through the branch; a via at the point is that branch, so a layer change runs through
//!   its barrel.
//!
//! A contact is measured on a superset (`pcbc_geom::Contact`), so the measurement errs towards "outside" and cannot
//! hide a bypass deeper than `TAU`. The junction, Kelvin and tee rules (`crate::topology`) meet by the same test, so
//! the judge and the inference cannot contradict each other.
//!
//! **A link's copper** is every copper vertex on some simple path from one of its stations to the other, with the pads
//! of every other station of the net's Paths taken out: the biconnected block holding a virtual edge between a node
//! that is the one station's pads and a node that is the other's (Hopcroft–Tarjan, iterative). A station is one node,
//! so copper between two pads of one station (a flow-through part's pad 1 to pad 6) is the station's. None, though the
//! stations join once those pads are put back: the copper passes the stations out of order (`judge.order`). None at
//! all: `judge.open`.
//!
//! **A tee** (a station of several pads, its leads and trunk as compile builds them): its point is the model's choice
//! and not visible in the copper, so a point is searched for. The candidates are the leg ends, arc ends and via
//! centres of the copper between the station's pads and the far station, nearest the pads' centroid first. At a
//! candidate, contacts inside the tee disc join through one node D; each lead is the copper from its pad to D and the
//! trunk the copper from D to the far station. The first candidate whose leads and trunk each join, share no item, and
//! together hold all of that copper but what touches only inside the disc (the tee's own, as copper inside a pad is
//! the pad's) is the tee point; the station's span is judged on it (`crate::topology`), as on pcbc's own copper. None:
//! `judge.tee`, naming the candidate that shares least.
//!
//! **Shared and off-path copper.** An item in two links' copper carries both: `judge.junction`, with the station pad
//! it bypasses and how far its contact reaches outside it. An item in no link's copper is the net's off-path copper.

use crate::judge::Judge;
use crate::numbers::{Role, TeeSpec};
use crate::read::Group;
use crate::scene::{ItemId, Links, What};
use pcbc_geom::Contact;
use pcbc_model::layout::{mm_text, Nm};
use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Unit};
use std::collections::{BTreeMap, BTreeSet};

/// The contact resolution at a pad: a contact reaching no further than this outside a pad lies inside it (an owner
/// preference, docs/rust-architecture.md §25.20 question 1: KiCad's default arc approximation error, 0.005 mm, so the
/// arbiter cannot resolve anything finer; any value from 0.00125 to 0.02 mm gives the same answers on the h2h corpus,
/// `tau_lies_in_a_gap_of_the_corpus`).
pub const TAU: Nm = 5_000;

/// `TAU`'s source.
pub const TAU_SOURCE: &str = "owner: docs/rust-architecture.md §25.20 question 1, KiCad's default arc approximation error, 0.005 mm";

type P = (Nm, Nm);

fn q_mm(v_nm: f64) -> Quantity {
    Quantity { value: pcbc_model::num::round_to(v_nm / 1e6, 6), unit: Unit::Mm }
}

/// Where two pieces of copper are joined, rather than to each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Joint {
    /// Through a pad of the net, by its name.
    Pad(String),
    /// Through a via of the net centred where both end.
    Via(ItemId),
    /// Through the point both end at.
    Point(P),
}

/// One touch of two items of a net, as the contact graph reads it.
#[derive(Clone, Debug)]
pub struct Touch {
    pub a: ItemId,
    pub b: ItemId,
    /// Where the two are joined instead of to each other.
    pub joint: Option<Joint>,
    /// For two pieces of copper: the pad of the net that best holds their contact (one both touch first), and how far
    /// the contact reaches outside it, nm.
    pub at_pad: Option<(String, f64)>,
    /// The contacts of two pieces of copper (empty when one is a pad, a fill or a filled drawing).
    pub contacts: Vec<Contact>,
}

/// The net's items, the points its copper branches at, and every touch between them.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub items: Vec<ItemId>,
    pub index: BTreeMap<ItemId, usize>,
    pub touches: Vec<Touch>,
    /// The points pieces are joined at: vertex `items.len() + k` is `points[k]`.
    pub points: Vec<P>,
}

/// How far from the point two legs ending at it can touch, nm: a leg of width w leaving a point at least 45° from
/// another of at most its width (direction §0.7) is apart from it w / (2 sin 22.5°) out (`tee_radius` with no
/// clearance).
fn joint_radius(j: &Judge, id: ItemId) -> Option<Nm> {
    match j.scene.item(id).map(|i| &i.what) {
        Some(What::Leg { track, .. }) => Some(crate::numbers::tee_radius(0, j.scene.copper.tracks[*track].width)),
        Some(What::Arc(a)) => Some(crate::numbers::tee_radius(0, j.scene.copper.arcs[*a].width)),
        _ => None,
    }
}

/// The points a leg or an arc ends at.
fn ends(j: &Judge, id: ItemId) -> Vec<P> {
    match j.scene.item(id).map(|i| &i.what) {
        Some(What::Leg { track, leg }) => {
            let t = &j.scene.copper.tracks[*track];
            vec![t.pts[*leg], t.pts[leg + 1]]
        }
        Some(What::Arc(a)) => vec![j.scene.copper.arcs[*a].start, j.scene.copper.arcs[*a].end],
        _ => Vec::new(),
    }
}

/// Neither a pad nor a region: copper whose contact with another such piece can be measured.
fn measurable(j: &Judge, id: ItemId) -> bool {
    j.scene.item(id).is_some_and(|it| it.area.is_none() && !matches!(it.what, What::Pad(_)))
}

impl Graph {
    /// The contact graph of a net.
    pub fn of(j: &Judge, net: &str) -> Graph {
        let items: Vec<ItemId> =
            j.scene.by_net.get(net).into_iter().flatten().copied().filter(|i| j.scene.item(*i).is_some()).collect();
        let index: BTreeMap<ItemId, usize> = items.iter().enumerate().map(|(k, i)| (*i, k)).collect();
        let pads: Vec<ItemId> =
            items.iter().copied().filter(|i| matches!(j.scene.item(*i).map(|x| &x.what), Some(What::Pad(_)))).collect();
        let vias: BTreeMap<P, ItemId> = items
            .iter()
            .filter_map(|i| match j.scene.item(*i).map(|x| &x.what) {
                Some(What::Via(v)) => Some((j.scene.copper.vias[*v].at_nm, *i)),
                _ => None,
            })
            .collect();
        let mut touches = Vec::new();
        for &x in &items {
            let it = j.scene.item(x).expect("live");
            if !it.has_copper() {
                continue;
            }
            let mut near: BTreeSet<ItemId> = BTreeSet::new();
            for l in (0..j.numbers.copper.len()).filter(|l| it.on(*l)) {
                near.extend(j.scene.near(l, &it.bbox));
            }
            for y in near {
                if y <= x || !index.contains_key(&y) {
                    continue;
                }
                let other = j.scene.item(y).expect("live");
                if it.layers & other.layers == 0 || !it.touches(other) {
                    continue;
                }
                let mut t = Touch { a: x, b: y, joint: None, at_pad: None, contacts: Vec::new() };
                if measurable(j, x) && measurable(j, y) {
                    let (sx, sy) =
                        (it.join.as_deref().unwrap_or(&it.copper), other.join.as_deref().unwrap_or(&other.copper));
                    t.contacts = sx
                        .iter()
                        .flat_map(|a| sy.iter().filter(|b| a.touches(b)).filter_map(move |b| Contact::of(a, b)))
                        .collect();
                    let shared = it.layers & other.layers;
                    let mut best: Option<(String, f64, bool)> = None;
                    for &p in &pads {
                        let pi = j.scene.item(p).expect("live");
                        if pi.layers & shared == 0
                            || !t.contacts.iter().any(|c| pi.bbox.intersection(&c.bbox()).is_some())
                        {
                            continue;
                        }
                        let depth = t.contacts.iter().map(|c| c.depth_outside(&pi.copper)).fold(0.0, f64::max);
                        let both = pi.touches(it) && pi.touches(other);
                        let name = j.scene.name(p);
                        // The pad both touch that holds the contact best; then by name, so the answer has one order.
                        let better = best.as_ref().is_none_or(|b| (!b.2, depth, &b.0) > (!both, b.1, &name));
                        if better {
                            best = Some((name, depth, both));
                        }
                    }
                    if let Some((pad, depth, both)) = best {
                        if both && depth <= TAU as f64 {
                            t.joint = Some(Joint::Pad(pad.clone()));
                        }
                        t.at_pad = Some((pad, depth));
                    }
                    if t.joint.is_none() {
                        let r = joint_radius(j, x).max(joint_radius(j, y)).unwrap_or(0);
                        let ey = ends(j, y);
                        let at = ends(j, x).into_iter().filter(|p| ey.contains(p)).find(|p| !t.contacts.is_empty() && t.contacts.iter().all(|c| c.within(*p, r)));
                        t.joint = at.map(|p| match vias.get(&p) {
                            Some(v) => Joint::Via(*v),
                            None => Joint::Point(p),
                        });
                    }
                }
                touches.push(t);
            }
        }
        let points: Vec<P> =
            touches.iter().filter_map(|t| match t.joint { Some(Joint::Point(p)) => Some(p), _ => None }).collect::<BTreeSet<P>>().into_iter().collect();
        Graph { items, index, touches, points }
    }

    /// The vertices: the items, then the points.
    pub fn nodes(&self) -> usize {
        self.items.len() + self.points.len()
    }

    /// The edges of the graph (vertex indices): every touch not joined through a pad, as an edge or as two edges to
    /// its point; with a disc, the touches of two pieces of copper whose every contact lies inside it join through one
    /// more vertex, D (`nodes()`).
    fn edges(&self, disc: Option<(P, Nm)>) -> Vec<(usize, usize)> {
        let d = self.nodes();
        let mut out = Vec::new();
        for t in self.touches.iter().filter(|t| !matches!(t.joint, Some(Joint::Pad(_) | Joint::Via(_)))) {
            let (a, b) = (self.index[&t.a], self.index[&t.b]);
            let to = match (disc, &t.joint) {
                (Some((c, r)), _) if !t.contacts.is_empty() && t.contacts.iter().all(|x| x.within(c, r)) => Some(d),
                (_, Some(Joint::Point(p))) => self.points.binary_search(p).ok().map(|k| self.items.len() + k),
                _ => None,
            };
            match to {
                Some(n) => {
                    out.push((a, n));
                    out.push((b, n));
                }
                None => out.push((a, b)),
            }
        }
        out
    }

    /// The net's pieces: each a set of items joined by touches (through pads too).
    pub fn pieces(&self) -> Vec<BTreeSet<ItemId>> {
        let n = self.items.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for t in &self.touches {
            let (a, b) = (find(&mut parent, self.index[&t.a]), find(&mut parent, self.index[&t.b]));
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        }
        let mut out: BTreeMap<usize, BTreeSet<ItemId>> = BTreeMap::new();
        for k in 0..n {
            let r = find(&mut parent, k);
            out.entry(r).or_default().insert(self.items[k]);
        }
        out.into_values().collect()
    }
}

/// The vertices of the biconnected block holding the edge s–t (Hopcroft–Tarjan with an edge stack, iterative):
/// exactly the vertices on some simple path from s to t. Edges are by index, so parallel edges are a cycle.
fn st_block(n: usize, edges: &[(usize, usize)], s: usize, t: usize) -> BTreeSet<usize> {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (e, &(a, b)) in edges.iter().enumerate() {
        adj[a].push((b, e));
        adj[b].push((a, e));
    }
    let st = edges.iter().position(|&(a, b)| (a, b) == (s, t) || (a, b) == (t, s));
    let mut disc = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut timer = 0;
    let mut estack: Vec<usize> = Vec::new();
    // Frames: (vertex, the edge it was entered by, the next neighbour to try).
    let mut stack: Vec<(usize, usize, usize)> = vec![(s, usize::MAX, 0)];
    disc[s] = 0;
    low[s] = 0;
    timer += 1;
    while let Some(&mut (v, via, ref mut k)) = stack.last_mut() {
        if *k < adj[v].len() {
            let (w, e) = adj[v][*k];
            *k += 1;
            if e == via {
                continue;
            }
            if disc[w] == usize::MAX {
                estack.push(e);
                disc[w] = timer;
                low[w] = timer;
                timer += 1;
                stack.push((w, e, 0));
            } else if disc[w] < disc[v] {
                estack.push(e);
                low[v] = low[v].min(disc[w]);
            }
        } else {
            stack.pop();
            if let Some(&(u, _, _)) = stack.last() {
                low[u] = low[u].min(low[v]);
                if low[v] >= disc[u] {
                    let mut block = BTreeSet::new();
                    let mut has = false;
                    while let Some(e) = estack.pop() {
                        block.insert(edges[e].0);
                        block.insert(edges[e].1);
                        has |= Some(e) == st;
                        if e == via {
                            break;
                        }
                    }
                    if has {
                        return block;
                    }
                }
            }
        }
    }
    BTreeSet::new()
}

/// The vertices on some simple path from any of `from` to any of `to`, `removed` taken out: None when there is none.
/// Each end's pads are one vertex (a station is its pads, joined inside its part), so copper between two pads of one
/// station (a flow-through part's pad 1 to pad 6) is the station's own and lies on no path between the ends; two ends
/// whose pads touch join with no copper between them.
fn between(
    n: usize,
    edges: &[(usize, usize)],
    from: &[usize],
    to: &[usize],
    removed: &BTreeSet<usize>,
) -> Option<BTreeSet<usize>> {
    let (s, t) = (n, n + 1);
    let end = |v: usize| if from.contains(&v) { s } else if to.contains(&v) { t } else { v };
    let mut all: Vec<(usize, usize)> = vec![(s, t)];
    for &(a, b) in edges.iter().filter(|(a, b)| !removed.contains(a) && !removed.contains(b)) {
        let (x, y) = (end(a), end(b));
        if x != y {
            all.push((x, y));
        }
    }
    let touching = all[1..].iter().any(|&(x, y)| (x, y) == (s, t) || (x, y) == (t, s));
    let block = st_block(n + 2, &all, s, t);
    (block.len() > 2 || touching).then(|| block.into_iter().filter(|v| *v < n).collect())
}

/// What became of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Joined,
    /// Its stations join only through these other stations' pads.
    Order(Vec<String>),
    Open,
}

/// A tee point found: where, the disc's radius, and how many candidates were tried.
#[derive(Clone, Debug, PartialEq)]
pub struct TeePoint {
    pub at: P,
    pub radius: Nm,
    pub tried: usize,
}

/// Copper that carries two links or more: the pieces, the links, and the station pad they pass with how far their
/// contact reaches outside it (None: they touch away from every station pad the links share).
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub items: Vec<ItemId>,
    pub links: Links,
    pub bypass: Option<(String, f64)>,
}

/// Which copper carries which link on one net, and what that breaks.
#[derive(Clone, Debug, Default)]
pub struct Attribution {
    pub links: BTreeMap<ItemId, Links>,
    pub state: BTreeMap<usize, State>,
    /// Each tee of the net (by its index in `Numbers::tees`): its point, or None.
    pub tees: BTreeMap<usize, Option<TeePoint>>,
    pub shared: Vec<Shared>,
    /// What the attribution breaks, each with the links it is about.
    pub facts: Vec<(Links, Fact)>,
}

/// Infer the links of one net's copper.
pub fn infer(j: &Judge, net: &str, g: &Graph) -> Attribution {
    let n = &j.numbers;
    let mut out = Attribution::default();
    let paths: Vec<usize> = n.paths_on(net).map(|(i, _)| i).collect();
    if paths.is_empty() {
        return out;
    }
    let v = g.items.len();
    let nodes = g.nodes();
    let base = g.edges(None);
    let pads_of = |names: &[String]| -> Vec<usize> {
        names
            .iter()
            .flat_map(|p| j.scene.pad_item.get(p).cloned().unwrap_or_default())
            .filter_map(|i| g.index.get(&i).copied())
            .collect()
    };
    let copper = |set: BTreeSet<usize>| -> BTreeSet<usize> {
        set.into_iter()
            .filter(|k| *k < v && !matches!(j.scene.item(g.items[*k]).map(|x| &x.what), Some(What::Pad(_))))
            .collect()
    };
    let all_stations: BTreeSet<usize> = paths
        .iter()
        .flat_map(|p| n.paths[*p].stations.iter().flatten())
        .flat_map(|s| pads_of(std::slice::from_ref(s)))
        .collect();
    let mut carries: BTreeMap<usize, Links> = BTreeMap::new();
    let give = |set: &BTreeSet<usize>, l: usize, carries: &mut BTreeMap<usize, Links>| {
        for k in set {
            carries.entry(*k).or_default().insert(l);
        }
    };
    // Items by name, in the names' order: the file's order of its objects decides no fact.
    let names = |set: &BTreeSet<usize>| -> Vec<String> {
        let mut v: Vec<String> = set.iter().map(|k| j.scene.name(g.items[*k])).collect();
        v.sort();
        v
    };
    // Plain links.
    for &p in &paths {
        for &l in &n.paths[p].links {
            let spec = &n.links[l];
            if spec.role != Role::Link {
                continue;
            }
            let (from, to) = (pads_of(&spec.from), pads_of(&spec.to));
            let own: BTreeSet<usize> = from.iter().chain(to.iter()).copied().collect();
            let removed: BTreeSet<usize> = all_stations.difference(&own).copied().collect();
            match between(nodes, &base, &from, &to, &removed).map(copper) {
                Some(set) => {
                    give(&set, l, &mut carries);
                    out.state.insert(l, State::Joined);
                }
                None => {
                    let state = match between(nodes, &base, &from, &to, &BTreeSet::new()) {
                        Some(set) => State::Order(names(&set.intersection(&removed).copied().collect())),
                        None => State::Open,
                    };
                    if let State::Order(through) = &state {
                        out.facts.push((
                            Links::from([l]),
                            Fact::error(
                                "judge.order",
                                format!(
                                    "{} ({net}) joins its stations only through {}: its copper passes the Path's stations out of order",
                                    spec.key,
                                    through.join(", ")
                                ),
                            )
                            .req(&n.paths[p].req)
                            .items(std::iter::once(spec.key.to_string()).chain(through.iter().cloned())),
                        ));
                    }
                    out.state.insert(l, state);
                }
            }
        }
    }
    // Tees.
    for (ti, t) in n.tees.iter().enumerate().filter(|(_, t)| t.net == net) {
        let found = tee(j, g, &base, t, &all_stations, &pads_of);
        let tee_links: Vec<usize> = t.leads.iter().chain(t.trunks.iter()).copied().collect();
        match found {
            Search::Found { point, leads, trunks } => {
                for (l, set) in t.leads.iter().zip(leads.iter()) {
                    give(set, *l, &mut carries);
                    out.state.insert(*l, State::Joined);
                }
                for (l, set) in t.trunks.iter().zip(trunks.iter()) {
                    give(set, *l, &mut carries);
                    out.state.insert(*l, State::Joined);
                }
                out.tees.insert(ti, Some(point));
            }
            Search::None { union, best, joined } => {
                for l in &tee_links {
                    give(&union, *l, &mut carries);
                    out.state.insert(*l, if joined { State::Joined } else { State::Open });
                }
                out.tees.insert(ti, None);
                if joined {
                    let (msg, shared) = match &best {
                        Some((c, r, shared)) => (
                            format!(
                                "no tee point of {} joins its leads and trunk apart: at the best candidate ({}, {}) (disc {} mm) the leads and trunk share {}",
                                t.station,
                                mm_text(c.0),
                                mm_text(c.1),
                                mm_text(*r),
                                if shared.is_empty() { "nothing, but leave copper of the tee to none of them".to_string() } else { names(shared).join(", ") }
                            ),
                            names(shared),
                        ),
                        None => (
                            format!("no tee point of {}: at no leg end, arc end or via centre of its copper do its leads and its trunk each join", t.station),
                            Vec::new(),
                        ),
                    };
                    let f = Fact::error("judge.tee", msg)
                        .req(&n.paths[n.links[tee_links[0]].path].req)
                        .items(std::iter::once(t.station.clone()).chain(shared));
                    out.facts.push((tee_links.iter().copied().collect(), f));
                }
            }
        }
    }
    // Shared copper.
    let unresolved: Vec<BTreeSet<usize>> = n
        .tees
        .iter()
        .enumerate()
        .filter(|(ti, _)| out.tees.get(ti) == Some(&None))
        .map(|(_, t)| t.leads.iter().chain(t.trunks.iter()).copied().collect())
        .collect();
    let mut groups: BTreeMap<Links, BTreeSet<usize>> = BTreeMap::new();
    for (k, ls) in &carries {
        if ls.len() >= 2 && !unresolved.iter().any(|u| ls.is_subset(u)) {
            groups.entry(ls.clone()).or_default().insert(*k);
        }
    }
    for (ls, ks) in &groups {
        let keys: Vec<String> = ls.iter().map(|l| n.links[*l].key.to_string()).collect();
        // The station pads two of the links share: where one current should leave the copper for the other.
        let mut common: BTreeSet<String> = BTreeSet::new();
        for a in ls {
            for b in ls.iter().filter(|b| *b > a) {
                let sa: BTreeSet<String> = n.links[*a].station_pads().into_iter().collect();
                common.extend(n.links[*b].station_pads().into_iter().filter(|p| sa.contains(p)));
            }
        }
        let items: BTreeSet<ItemId> = ks.iter().map(|k| g.items[*k]).collect();
        let bypass = g
            .touches
            .iter()
            .filter(|t| !matches!(t.joint, Some(Joint::Pad(_) | Joint::Via(_))) && (items.contains(&t.a) || items.contains(&t.b)))
            .filter_map(|t| t.at_pad.as_ref().filter(|(p, _)| common.contains(p)))
            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0)));
        let mut f = Fact::error(
            "judge.junction",
            format!(
                "{} carr{} {}: one piece carries two links' current{}",
                names(ks).join(", "),
                if ks.len() == 1 { "ies" } else { "y" },
                keys.join(" and "),
                match bypass {
                    Some((p, d)) => format!(
                        ", its contact reaching {} mm outside {p}, past the {} mm a contact inside a pad may",
                        mm_text(d.ceil() as Nm),
                        mm_text(TAU)
                    ),
                    None => " away from every station pad they share".to_string(),
                }
            ),
        )
        .items(names(ks).into_iter().chain(keys.iter().cloned()).chain(bypass.map(|b| b.0.clone())));
        if let Some((_, d)) = bypass {
            f = f.number("depth", q_mm(*d)).number("required", q_mm(TAU as f64)).limit_source(TAU_SOURCE);
        }
        if let Some(l) = ls.first() {
            f = f.req(&n.paths[n.links[*l].path].req);
        }
        // Placed at the line of the first item by name.
        let first = ks.iter().min_by_key(|k| j.scene.name(g.items[**k])).and_then(|k| j.scene.line(g.items[*k]));
        if let Some((_, at)) = first {
            f = f.at(Some(at));
        }
        out.facts.push((ls.clone(), f));
        out.shared.push(Shared { items: items.into_iter().collect(), links: ls.clone(), bypass: bypass.cloned() });
    }
    out.links = carries.into_iter().map(|(k, ls)| (g.items[k], ls)).collect();
    out
}

enum Search {
    Found {
        point: TeePoint,
        leads: Vec<BTreeSet<usize>>,
        trunks: Vec<BTreeSet<usize>>,
    },
    /// No point: the copper between the station and its far stations, whether it joins them at all, and the best
    /// candidate (point, disc, the items its leads and trunk share).
    None {
        union: BTreeSet<usize>,
        best: Option<(P, Nm, BTreeSet<usize>)>,
        joined: bool,
    },
}

/// Search the tee point of one tee station.
fn tee(
    j: &Judge,
    g: &Graph,
    base: &[(usize, usize)],
    t: &TeeSpec,
    all_stations: &BTreeSet<usize>,
    pads_of: &dyn Fn(&[String]) -> Vec<usize>,
) -> Search {
    let n = &j.numbers;
    let v = g.items.len();
    let nodes = g.nodes();
    let is_pad = |k: usize| matches!(j.scene.item(g.items[k]).map(|x| &x.what), Some(What::Pad(_)));
    let copper =
        |set: BTreeSet<usize>| -> BTreeSet<usize> { set.into_iter().filter(|k| *k < v && !is_pad(*k)).collect() };
    let station: Vec<Vec<usize>> = t.pads.iter().map(|p| pads_of(std::slice::from_ref(p))).collect();
    let station_all: BTreeSet<usize> = station.iter().flatten().copied().collect();
    let far: Vec<Vec<usize>> = t.trunks.iter().map(|l| pads_of(&n.links[*l].station_pads())).collect();
    let far_all: BTreeSet<usize> = far.iter().flatten().copied().collect();
    let removed: BTreeSet<usize> =
        all_stations.iter().copied().filter(|k| !station_all.contains(k) && !far_all.contains(k)).collect();
    // The copper between each pad of the station and the far stations.
    let mut union: BTreeSet<usize> = BTreeSet::new();
    let mut joined = !station.is_empty() && !far.is_empty();
    for (i, pads) in station.iter().enumerate() {
        let mut r = removed.clone();
        r.extend(station.iter().enumerate().filter(|(k, _)| *k != i).flat_map(|(_, p)| p.iter().copied()));
        let mut any = false;
        for f in &far {
            if let Some(s) = between(nodes, base, pads, f, &r) {
                any = true;
                union.extend(copper(s));
            }
        }
        joined &= any;
    }
    if !joined {
        return Search::None { union, best: None, joined };
    }
    // The candidates, nearest the pads' centroid first (compared on k times the distance, exactly), then by place.
    let centres: Vec<P> = t.pads.iter().filter_map(|p| j.scene.pad(p).map(|x| x.at)).collect();
    let k = centres.len() as i128;
    let sum = centres.iter().fold((0i128, 0i128), |s, c| (s.0 + i128::from(c.0), s.1 + i128::from(c.1)));
    let mut cands: BTreeSet<P> = BTreeSet::new();
    for &u in &union {
        match j.scene.item(g.items[u]).map(|x| &x.what) {
            Some(What::Leg { track, leg }) => {
                let tr = &j.scene.copper.tracks[*track];
                cands.insert(tr.pts[*leg]);
                cands.insert(tr.pts[leg + 1]);
            }
            Some(What::Via(x)) => {
                cands.insert(j.scene.copper.vias[*x].at_nm);
            }
            Some(What::Arc(x)) => {
                let a = &j.scene.copper.arcs[*x];
                cands.insert(a.start);
                cands.insert(a.end);
            }
            _ => {}
        }
    }
    let mut cands: Vec<P> = cands.into_iter().collect();
    cands.sort_by_key(|c| ((k * i128::from(c.0) - sum.0).pow(2) + (k * i128::from(c.1) - sum.1).pow(2), *c));
    let mut best: Option<(P, Nm, BTreeSet<usize>)> = None;
    for (k, c) in cands.into_iter().enumerate() {
        let tried = k + 1;
        let radius = disc_at(j, t, c, union.iter().map(|u| g.items[*u]));
        let edges = g.edges(Some((c, radius)));
        let d = nodes;
        let size = nodes + 1;
        let mut leads = Vec::new();
        for (i, pads) in station.iter().enumerate() {
            let mut r = removed.clone();
            r.extend(far_all.iter().copied());
            r.extend(station.iter().enumerate().filter(|(k, _)| *k != i).flat_map(|(_, p)| p.iter().copied()));
            leads.push(between(size, &edges, pads, &[d], &r).map(copper).unwrap_or_default());
        }
        let mut trunks = Vec::new();
        for (m, f) in far.iter().enumerate() {
            let mut r = removed.clone();
            r.extend(station_all.iter().copied());
            r.extend(far.iter().enumerate().filter(|(k, _)| *k != m).flat_map(|(_, p)| p.iter().copied()));
            trunks.push(between(size, &edges, &[d], f, &r).map(copper).unwrap_or_default());
        }
        let all_join = leads.iter().chain(trunks.iter()).all(|s| !s.is_empty());
        let mut seen: BTreeSet<usize> = BTreeSet::new();
        let mut shared: BTreeSet<usize> = BTreeSet::new();
        for s in leads.iter().chain(trunks.iter()) {
            shared.extend(s.intersection(&seen).copied());
            seen.extend(s.iter().copied());
        }
        // Copper whose every edge goes to D is the tee's own.
        let mut to_d: BTreeMap<usize, bool> = BTreeMap::new();
        for &(a, b) in &edges {
            for (x, y) in [(a, b), (b, a)] {
                if x < v {
                    let e = to_d.entry(x).or_insert(true);
                    *e &= y == d;
                }
            }
        }
        let own: BTreeSet<usize> = union.iter().copied().filter(|u| to_d.get(u) == Some(&true)).collect();
        let want: BTreeSet<usize> = union.difference(&own).copied().collect();
        if all_join && shared.is_empty() && seen == want {
            return Search::Found { point: TeePoint { at: c, radius, tried }, leads, trunks };
        }
        if all_join && best.as_ref().is_none_or(|b| shared.len() < b.2.len()) {
            best = Some((c, radius, shared));
        }
    }
    Search::None { union, best, joined }
}

/// The tee disc's radius at a point: `TeeSpec::radius_for` the widest leg or arc of `items` whose copper holds the
/// point, and at least the land of a via standing there (every contact with a via lies inside its land).
pub fn disc_at(j: &Judge, t: &TeeSpec, p: P, items: impl IntoIterator<Item = ItemId>) -> Nm {
    let (mut w, mut land) = (0, 0);
    for i in items {
        let Some(it) = j.scene.item(i) else { continue };
        if !it.copper.iter().any(|s| s.contains(p)) {
            continue;
        }
        match &it.what {
            What::Leg { track, .. } => w = w.max(j.scene.copper.tracks[*track].width),
            What::Arc(a) => w = w.max(j.scene.copper.arcs[*a].width),
            What::Via(v) => land = land.max(crate::board::half(j.scene.copper.vias[*v].diameter)),
            _ => {}
        }
    }
    t.radius_for(w).max(land)
}

/// The KiCad groups pcbc names, compared with the inferred links (never an input): a `pcbc:link:<net>:<from>><to>`
/// group whose members differ from its link's copper is `link.hint_differs`, and any other `pcbc:` group
/// `link.hint_form`. `legs` maps a segment's uuid to the legs it became (`crate::read::Read::legs`).
pub fn hints(j: &Judge, groups: &[Group], legs: &crate::read::Legs, file: &str) -> Vec<Fact> {
    let n = &j.numbers;
    let mut out = Vec::new();
    let at = |g: &Group| Some(pcbc_model::Span::new(file, g.line, 0));
    for g in groups.iter().filter(|g| g.name.starts_with("pcbc:")) {
        let Some(rest) = g.name.strip_prefix("pcbc:link:") else {
            out.push(
                Fact::note(
                    "link.hint_form",
                    format!(
                        "group {:?} is not of the form pcbc:link:<net>:<from>><to>, so it is compared with no link",
                        g.name
                    ),
                )
                .at(at(g)),
            );
            continue;
        };
        let parsed = rest.split_once(':').and_then(|(net, key)| key.split_once('>').map(|(a, b)| (net, a, b)));
        let Some(l) = parsed
            .and_then(|(net, a, b)| n.links.iter().position(|l| l.net == net && l.key.from == a && l.key.to == b))
        else {
            out.push(
                Fact::warning(
                    "link.hint_differs",
                    format!("group {:?} names no compiled link: its members are compared with nothing", g.name),
                )
                .at(at(g)),
            );
            continue;
        };
        // The items the group's members are: a segment's legs, a via, an arc.
        let mut said: BTreeSet<ItemId> = BTreeSet::new();
        for m in &g.members {
            match legs.get(m) {
                Some(ls) => {
                    said.extend(ls.iter().filter_map(|(id, k)| j.scene.by_id.get(id).and_then(|v| v.get(*k)).copied()))
                }
                None => said.extend(j.scene.by_id.get(m).into_iter().flatten().copied()),
            }
        }
        let inferred: BTreeSet<ItemId> = j
            .scene
            .by_net
            .get(&n.links[l].net)
            .into_iter()
            .flatten()
            .copied()
            .filter(|i| j.scene.item(*i).is_some_and(|x| x.links.contains(&l)))
            .collect();
        if said != inferred {
            let only = |a: &BTreeSet<ItemId>, b: &BTreeSet<ItemId>| {
                a.difference(b).map(|i| j.scene.name(*i)).collect::<Vec<_>>()
            };
            let (g_only, i_only) = (only(&said, &inferred), only(&inferred, &said));
            out.push(
                Fact::warning(
                    "link.hint_differs",
                    format!(
                        "group {:?} differs from link {}'s inferred copper: in the group only {}; inferred only {} (the inference stands)",
                        g.name,
                        n.links[l].key,
                        if g_only.is_empty() { "nothing".into() } else { g_only.join(", ") },
                        if i_only.is_empty() { "nothing".into() } else { i_only.join(", ") }
                    ),
                )
                .at(at(g))
                .items(g_only.into_iter().chain(i_only)),
            );
        }
    }
    out
}
