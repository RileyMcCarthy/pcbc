//! A Path's current on a model's copper (docs/rust-architecture.md §25.8 V4, V5), hop by hop between consecutive
//! stations, on the copper the inference gives the hop's links (§25.6).
//!
//! **Required.** Each copper layer's width from the fab profile's standard at the Path's amps and rise, unrounded
//! (§25.20 question 5): IPC-2221B eq. 6-2 on the layer's copper, IPC-2152 with the board modifier, and the plane
//! modifier only for copper lying wholly over reference-net copper on the neighbouring layer (the spec's ground nets,
//! or the Path's `reference=`); elsewhere the plane modifier is 1.
//!
//! **Exact** (integer nm, i128 predicates):
//! - pass is certain when the item cores at the required width join the stations: a leg's core is its centre line swept
//!   by its half width less half the requirement, a pad's its pieces shrunk by half the requirement, a via is its
//!   barrel (its current is V5's); a neck (a narrow leg within about 1 mm of a station pad of the hop, no narrower than
//!   the pad across it) passes as its centre line. Cores that touch join; the union of the cores lies inside the
//!   copper eroded by half the width, so a disc of the required width travels the route.
//! - fail is certain on an isolated narrow cut: legs each narrower than required and not a neck, each with a point of
//!   its centre line that no other copper of the net comes within the required width of, such that cutting each leg
//!   there separates the stations. Every route then crosses a cross-section narrower than required.
//! - otherwise the exact method cannot decide, and the raster does (its cell is its interval).
//! - The narrowest track of the widest route (the re-measure's "trk"): the route through the hop's copper whose
//!   narrowest leg is widest, pads, vias and fills passing at any width.
//!
//! **Vias (V5).** Judged only on a hop whose cores at the required width do not join within one layer. The copper of
//! each layer is cut into its pieces; each via of the hop is a unit-capacity edge between the pieces it joins; the minimum cut from one station to the other (max flow) is the
//! number of barrels the current must share. Pass when that many barrels of the cut's smallest drill carry the amps at
//! the rise (IPC-2221B's internal curve on the barrel). Two methods find the pieces: the exact touches of the items,
//! and the raster's labelling of the painted copper.

use crate::decide::{call, Call, Limit};
use crate::raster::{Ends, Raster};
use pcbc_geom::exact::{dist, Core};
use pcbc_geom::{Polygon, Shape};
use pcbc_judge::numbers::Numbers;
use pcbc_judge::scene::{Item, ItemId, What};
use pcbc_judge::topology::{across, neck_width, outside_pad, NECK_MAX};
use pcbc_judge::Judge;
use pcbc_model::layout::{mm, Nm, Rect};
use pcbc_model::{Fact, FabProfile, StackItem, WidthStandard};
use pcbc_physics::ampacity as amp;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

/// The raster's cell: 0.01 mm, the h2h re-measure's.
pub const CELL: Nm = 10_000;

/// One copper layer of the profile's stack, as the IPC widths read it.
#[derive(Clone, Debug)]
pub struct Layer {
    pub name: String,
    pub t_mm: f64,
    pub outer: bool,
    /// The neighbouring copper layers (stack indices) and the dielectric between, mm.
    pub neighbours: Vec<(usize, f64)>,
}

/// The stack as the widths read it.
pub fn layers(fab: &FabProfile) -> (Vec<Layer>, f64) {
    let mut out: Vec<Layer> = Vec::new();
    let mut gap = 0.0;
    let mut board = 0.0;
    for item in &fab.stack {
        match item {
            StackItem::Copper { layer, thickness } => {
                board += thickness.value;
                let k = out.len();
                if k > 0 {
                    out[k - 1].neighbours.push((k, gap));
                }
                out.push(Layer { name: layer.clone(), t_mm: thickness.value, outer: false, neighbours: if k > 0 { vec![(k - 1, gap)] } else { vec![] } });
                gap = 0.0;
            }
            StackItem::Dielectric { thickness, .. } => {
                board += thickness.value;
                gap += thickness.value;
            }
        }
    }
    let n = out.len();
    if n > 0 {
        out[0].outer = true;
        out[n - 1].outer = true;
    }
    (out, board)
}

/// The width a current needs on a layer, mm: the standard's, with IPC-2152's plane modifier at `plane_mm` (None: no
/// plane under it), and the two IPC numbers it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Need {
    pub mm: f64,
    pub ipc2221: f64,
    pub ipc2152: f64,
}

pub fn need(standard: WidthStandard, amps: f64, rise: f64, l: &Layer, board: f64, plane_mm: Option<f64>) -> Need {
    let w2221 = amp::ipc2221_width_mm(amps, rise, l.t_mm, l.outer);
    let w2152 = amp::ipc2152_width_mm(amps, rise, l.t_mm, board, plane_mm);
    let mm = match standard {
        WidthStandard::Ipc2221 => w2221,
        WidthStandard::Ipc2152 => w2152,
        WidthStandard::Max => w2221.max(w2152),
    };
    Need { mm, ipc2221: w2221, ipc2152: w2152 }
}

/// A requirement a hop's copper is held to: its layer, the plane under it (None: no plane), and the widths.
#[derive(Clone, Debug, PartialEq)]
pub struct NeedAt {
    pub layer: String,
    pub plane_mm: Option<f64>,
    pub need: Need,
}

/// One hop of a Path: its stations' pads and the links that carry it.
#[derive(Clone, Debug)]
pub struct Hop {
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub links: BTreeSet<usize>,
}

impl Hop {
    pub fn name(&self) -> String {
        format!("{}->{}", self.from.join("|"), self.to.join("|"))
    }
}

/// The hops of a Path: consecutive stations, each with the links whose station pads lie in the two (a tee's leads and
/// trunk are the hop to their far station).
pub fn hops(n: &Numbers, path: usize) -> Vec<Hop> {
    let p = &n.paths[path];
    p.stations
        .windows(2)
        .map(|w| {
            let pads: BTreeSet<&String> = w[0].iter().chain(w[1].iter()).collect();
            let links = p
                .links
                .iter()
                .copied()
                .filter(|l| {
                    let s = n.links[*l].station_pads();
                    !s.is_empty() && s.iter().all(|x| pads.contains(x))
                })
                .collect();
            Hop { from: w[0].clone(), to: w[1].clone(), links }
        })
        .collect()
}

/// The inputs a hop is judged with.
pub struct Inputs<'a> {
    pub j: &'a Judge,
    pub layers: &'a [Layer],
    pub board_mm: f64,
    pub standard: WidthStandard,
    pub amps: f64,
    pub rise: f64,
    pub plating_mm: f64,
    /// The nets whose copper on a neighbouring layer earns the plane modifier.
    pub reference: BTreeSet<String>,
}

/// What a hop's current measured.
#[derive(Clone, Debug)]
pub struct HopWidth {
    pub hop: String,
    /// The exact method's call, and the raster's where the exact method could not decide.
    pub exact: Call,
    pub raster: Option<(Call, Option<f64>)>,
    /// The narrowest track of the widest route, nm (None: the stations join with no track, or not at all).
    pub narrowest: Option<Nm>,
    /// That track, as the scene names it.
    pub narrowest_at: Option<String>,
    /// The width each item of the hop's copper is held to, mm, by the scene's name.
    pub need_of: BTreeMap<String, f64>,
    /// The hop's station pads the board does not have (parity reports them): the hop is not judged.
    pub missing: Vec<String>,
    /// The least and the largest requirement any of the hop's copper has, mm.
    pub required: (f64, f64),
    /// The requirements its copper is held to, least first.
    pub needs: Vec<NeedAt>,
    pub vias: Option<ViaCut>,
    pub facts: Vec<Fact>,
}

/// V5's answer on a hop that must change layer.
#[derive(Clone, Debug)]
pub struct ViaCut {
    /// How many barrels the current must share at its tightest change.
    pub cut: usize,
    /// The barrels of that minimum cut, by name.
    pub barrels: Vec<String>,
    /// The smallest drill among them.
    pub drill: Nm,
    /// The cut the raster's labelling finds (the second method; None where it finds the stations joined without a
    /// barrel, or not at all).
    pub raster_cut: Option<usize>,
    pub amps_each: f64,
    pub call: Call,
}

/// One node of a hop's graph: an item's shapes on its layers.
#[derive(Clone)]
struct Node {
    shapes: Vec<Shape>,
    region: Option<Arc<Polygon>>,
    layers: u64,
}

fn touch(a: &Node, b: &Node) -> bool {
    a.layers & b.layers != 0
        && (a.shapes.iter().any(|x| b.shapes.iter().any(|y| x.touches(y)))
            || a.region.as_ref().is_some_and(|r| b.shapes.iter().any(|y| r.touches(y)) || b.region.as_ref().is_some_and(|q| r.touches_region(q)))
            || b.region.as_ref().is_some_and(|r| a.shapes.iter().any(|x| r.touches(x))))
}

/// Whether the nodes join `from` to `to` (indices into `nodes`).
fn joins(nodes: &[Node], from: &[usize], to: &[usize]) -> bool {
    let mut seen = vec![false; nodes.len()];
    let mut q: VecDeque<usize> = from.iter().copied().collect();
    for &f in from {
        seen[f] = true;
    }
    let target: BTreeSet<usize> = to.iter().copied().collect();
    while let Some(i) = q.pop_front() {
        if target.contains(&i) {
            return true;
        }
        for (k, n) in nodes.iter().enumerate() {
            if !seen[k] && touch(&nodes[i], n) {
                seen[k] = true;
                q.push_back(k);
            }
        }
    }
    false
}

/// A convex polygon shrunk by `d` nm, its vertices rounded inward (None when nothing is left).
fn shrink(poly: &[(Nm, Nm)], d: Nm) -> Option<Vec<(Nm, Nm)>> {
    let n = poly.len();
    if n < 3 {
        return None;
    }
    let area: f64 = (0..n).map(|i| poly[i].0 as f64 * poly[(i + 1) % n].1 as f64 - poly[(i + 1) % n].0 as f64 * poly[i].1 as f64).sum();
    let sign = if area > 0.0 { 1.0 } else { -1.0 };
    // Each edge's line moved inward by d (one nanometre more, so rounding never leaves the true erosion).
    let lines: Vec<((f64, f64), (f64, f64))> = (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
            let len = (dx * dx + dy * dy).sqrt();
            let (nx, ny) = (-dy / len * sign, dx / len * sign);
            let off = (d + 1) as f64;
            ((a.0 as f64 + nx * off, a.1 as f64 + ny * off), (dx, dy))
        })
        .collect();
    let mut out = Vec::new();
    for i in 0..n {
        let (p, u) = lines[(i + n - 1) % n];
        let (q, v) = lines[i];
        let den = u.0 * v.1 - u.1 * v.0;
        if den.abs() < 1e-9 {
            continue;
        }
        let t = ((q.0 - p.0) * v.1 - (q.1 - p.1) * v.0) / den;
        out.push((p.0 + t * u.0, p.1 + t * u.1));
    }
    // The shrunk polygon keeps the orientation, or it has vanished.
    let m = out.len();
    let a2: f64 = (0..m).map(|i| out[i].0 * out[(i + 1) % m].1 - out[(i + 1) % m].0 * out[i].1).sum();
    if m < 3 || a2 * sign <= 0.0 {
        return None;
    }
    let (cx, cy) = (out.iter().map(|p| p.0).sum::<f64>() / m as f64, out.iter().map(|p| p.1).sum::<f64>() / m as f64);
    let round_in = |v: f64, c: f64| if v > c { v.floor() } else { v.ceil() };
    Some(out.iter().map(|p| (round_in(p.0, cx) as Nm, round_in(p.1, cy) as Nm)).collect())
}

/// An item's copper shrunk by `h` nm (None: nothing is left, or it is a region, which no core is taken of).
fn core_of(it: &Item, h: Nm) -> Option<Vec<Shape>> {
    if it.area.is_some() || matches!(it.what, What::Fill(_)) {
        return None;
    }
    let shapes = it.join.as_deref().unwrap_or(&it.copper);
    let mut out = Vec::new();
    for s in shapes {
        if s.r >= h {
            out.push(Shape { core: s.core.clone(), r: s.r - h });
            continue;
        }
        match &s.core {
            Core::Poly(v) => out.push(Shape::poly(shrink(v, h - s.r)?, 0)),
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// An item's width as copper of one width, nm (a leg's, an arc's); None for anything else.
fn width_of(j: &Judge, it: &Item) -> Option<Nm> {
    match it.what {
        What::Leg { track, .. } => Some(j.scene.copper.tracks[track].width),
        What::Arc(a) => Some(j.scene.copper.arcs[a].width),
        _ => None,
    }
}

/// A leg's centre line.
fn centre_line(it: &Item) -> Option<((Nm, Nm), (Nm, Nm))> {
    match (&it.what, it.copper.first().map(|s| &s.core)) {
        (What::Leg { .. }, Some(Core::Seg(a, b))) => Some((*a, *b)),
        _ => None,
    }
}

fn layer_of(it: &Item) -> Option<usize> {
    (it.layers.count_ones() == 1).then(|| it.layers.trailing_zeros() as usize)
}

/// What lies under an item on its neighbouring layers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Under {
    /// Reference copper holds it on a neighbouring layer this far under it, mm (the nearest such).
    Plane(f64),
    /// None holds it.
    Bare,
    /// It lies wholly within the neck's reach of a through-hole station pad (on a neighbouring layer none holds it
    /// elsewhere): its plane is the copper's it adjoins past that reach.
    Near,
}

/// The plane under an item: the nearest neighbouring layer whose reference copper holds it, mm. A station pad with
/// copper on that layer (a through-hole pad) stands in a void of the pour there, so a leg is judged away from such a
/// pad by the neck's reach: the copper where the current enters the pad is the neck's (§25.8 V4). Copper with nothing
/// left to judge there is `Near`.
fn plane_under(inp: &Inputs<'_>, it: &Item, fills: &[(usize, Arc<Polygon>)], stations: &[(u64, Shape)]) -> Under {
    let Some(l) = layer_of(it) else { return Under::Bare };
    let judged = |nb: usize| -> Vec<Shape> {
        match centre_line(it) {
            Some((a, b)) => {
                let r = it.copper[0].r;
                let at = |t: f64| ((a.0 as f64 + t * (b.0 - a.0) as f64).round() as Nm, (a.1 as f64 + t * (b.1 - a.1) as f64).round() as Nm);
                let pads = stations.iter().filter(|(on, _)| on & (1 << nb) != 0).map(|(_, s)| (&s.core, s.r + NECK_MAX));
                free(&blocked(a, b, pads)).into_iter().map(|(x, y)| Shape::seg(at(x), at(y), r)).collect()
            }
            None => it.copper.clone(),
        }
    };
    let Some(layer) = inp.layers.get(l) else { return Under::Bare };
    let mut near = false;
    let mut credit: Option<f64> = None;
    for (nb, h) in &layer.neighbours {
        let shapes = judged(*nb);
        if shapes.is_empty() {
            near = true;
        } else if shapes.iter().all(|s| fills.iter().any(|(fl, r)| fl == nb && r.holds(s))) {
            credit = Some(credit.map_or(*h, |c: f64| c.min(*h)));
        }
    }
    match (credit, near) {
        (Some(h), _) => Under::Plane(h),
        (None, true) => Under::Near,
        (None, false) => Under::Bare,
    }
}

/// The planes under a hop's copper. Copper `Near` a through-hole station pad takes the plane of the copper it adjoins
/// past the neck's reach (through other such copper; vias and fills are not copper a plane is judged under): the credit
/// when every such piece earns it (the nearest of their planes), none when one does not or none adjoins.
fn planes(j: &Judge, u: &[ItemId], under: &BTreeMap<ItemId, Under>) -> BTreeMap<ItemId, Option<f64>> {
    let judged = |i: &ItemId| j.scene.item(*i).is_some_and(|x| matches!(x.what, What::Leg { .. } | What::Arc(_)));
    let touch = |a: ItemId, b: ItemId| match (j.scene.item(a), j.scene.item(b)) {
        (Some(x), Some(y)) => x.layers & y.layers != 0 && x.copper.iter().any(|s| y.copper.iter().any(|t| s.touches(t))),
        _ => false,
    };
    let mut out = BTreeMap::new();
    for &i in u {
        let p = match under.get(&i) {
            Some(Under::Plane(h)) => Some(*h),
            Some(Under::Near) => {
                let mut seen: BTreeSet<ItemId> = BTreeSet::from([i]);
                let mut q: VecDeque<ItemId> = VecDeque::from([i]);
                let mut past: Vec<Under> = Vec::new();
                while let Some(x) = q.pop_front() {
                    let next: Vec<ItemId> = u.iter().copied().filter(|y| judged(y) && !seen.contains(y) && touch(x, *y)).collect();
                    for y in next {
                        seen.insert(y);
                        match under[&y] {
                            Under::Near => q.push_back(y),
                            other => past.push(other),
                        }
                    }
                }
                let hs: Vec<f64> = past.iter().filter_map(|x| if let Under::Plane(h) = x { Some(*h) } else { None }).collect();
                (!past.is_empty() && hs.len() == past.len()).then(|| hs.into_iter().fold(f64::INFINITY, f64::min))
            }
            _ => None,
        };
        out.insert(i, p);
    }
    out
}

/// The parameter intervals of the segment a-b (t in [0, 1]) lying nearer than its reach to each convex core, merged:
/// the distance to a convex set is convex along a line, so each is one interval, found by ternary search for its least
/// point and bisection for its two ends.
fn blocked<'a>(a: (Nm, Nm), b: (Nm, Nm), cores: impl IntoIterator<Item = (&'a Core, Nm)>) -> Vec<(f64, f64)> {
    let at = |t: f64| ((a.0 as f64 + t * (b.0 - a.0) as f64).round() as Nm, (a.1 as f64 + t * (b.1 - a.1) as f64).round() as Nm);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (core, reach) in cores {
        let d = |t: f64| dist(core, &Core::Point(at(t))) - reach as f64;
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..60 {
            let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if d(m1) < d(m2) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let tm = (lo + hi) / 2.0;
        if d(tm) >= 0.0 {
            continue;
        }
        let edge = |mut inn: f64, mut out: f64| {
            for _ in 0..60 {
                let m = (inn + out) / 2.0;
                if d(m) < 0.0 {
                    inn = m;
                } else {
                    out = m;
                }
            }
            out
        };
        let l = if d(0.0) < 0.0 { 0.0 } else { edge(tm, 0.0) };
        let h = if d(1.0) < 0.0 { 1.0 } else { edge(tm, 1.0) };
        out.push((l, h));
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

/// The parts of [0, 1] no interval covers.
fn free(blocked: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut from = 0.0f64;
    for (l, h) in blocked {
        if *l > from {
            out.push((from, *l));
        }
        from = from.max(*h);
    }
    if from < 1.0 {
        out.push((from, 1.0));
    }
    out
}

/// A narrow leg is a neck of the hop: it runs at most `NECK_MAX` outside one of the hop's station pads it touches,
/// and is no narrower than that pad across it (the judge's own definition, `pcbc_judge::topology`).
fn neck(j: &Judge, hop: &Hop, it: &Item) -> Option<String> {
    let (a, b) = centre_line(it)?;
    let w = width_of(j, it)? as f64;
    for pad in hop.from.iter().chain(&hop.to) {
        let shapes: Vec<Shape> = j.scene.pad_item.get(pad).into_iter().flatten().filter_map(|i| j.scene.item(*i)).flat_map(|x| x.copper.clone()).collect();
        if !shapes.iter().any(|s| it.copper.iter().any(|c| c.touches(s))) {
            continue;
        }
        let past = outside_pad(j, pad, a, b);
        let wide = across(j, pad, (b.0 - a.0, b.1 - a.1));
        if past <= NECK_MAX as f64 && neck_width(w, wide) {
            return Some(format!("{:.3} mm past {pad}, at least its {:.3} mm across", past / 1e6, wide / 1e6));
        }
    }
    None
}

/// A point of a leg's centre line that no other copper of the net comes within `reach` nm of (exact), if one exists.
fn clear_point(j: &Judge, net: &BTreeSet<ItemId>, id: ItemId, reach: Nm) -> Option<(Nm, Nm)> {
    let it = j.scene.item(id)?;
    let (a, b) = centre_line(it)?;
    let at = |t: f64| ((a.0 as f64 + t * (b.0 - a.0) as f64).round() as Nm, (a.1 as f64 + t * (b.1 - a.1) as f64).round() as Nm);
    let others: Vec<&Item> = net.iter().filter(|i| **i != id).filter_map(|i| j.scene.item(*i)).filter(|o| o.layers & it.layers != 0).collect();
    // Each shape blocks the stretch within reach of it; a fill's edges block theirs, and its inside is caught by the
    // exact check of the point chosen.
    let edges: Vec<Core> = others.iter().filter_map(|o| o.area.as_ref()).flat_map(|r| r.rings().iter().flat_map(|ring| (0..ring.len()).map(move |k| Core::Seg(ring[k], ring[(k + 1) % ring.len()])))).collect();
    let cores = others.iter().flat_map(|o| o.copper.iter().map(move |s| (&s.core, s.r + reach))).chain(edges.iter().map(|e| (e, reach)));
    let mut open = free(&blocked(a, b, cores));
    open.sort_by(|x, y| (y.1 - y.0).total_cmp(&(x.1 - x.0)));
    for (l, h) in open {
        let p = at((l + h) / 2.0);
        let probe = Shape::point(p, 0);
        let clear = others.iter().all(|o| !o.closer_than(&probe, reach) && o.area.as_ref().is_none_or(|r| r.gap_cmp(&probe, reach) != std::cmp::Ordering::Less));
        if clear {
            return Some(p);
        }
    }
    None
}

/// One hop judged.
pub fn hop_width(inp: &Inputs<'_>, net: &str, hop: &Hop) -> HopWidth {
    let j = inp.j;
    let mut facts = Vec::new();
    let items: Vec<ItemId> = j.scene.by_net.get(net).into_iter().flatten().copied().collect();
    let all: BTreeSet<ItemId> = items.iter().copied().collect();
    let pad_ids = |pads: &[String]| -> Vec<ItemId> { pads.iter().flat_map(|p| j.scene.pad_item.get(p).cloned().unwrap_or_default()).collect() };
    let (s_ids, t_ids) = (pad_ids(&hop.from), pad_ids(&hop.to));
    let missing: Vec<String> = hop.from.iter().chain(&hop.to).filter(|p| !j.scene.pad_item.contains_key(*p)).cloned().collect();
    if !missing.is_empty() {
        return HopWidth {
            hop: hop.name(),
            exact: Call::Undecided,
            raster: None,
            narrowest: None,
            narrowest_at: None,
            need_of: BTreeMap::new(),
            missing,
            required: (0.0, 0.0),
            needs: Vec::new(),
            vias: None,
            facts,
        };
    }
    let station: BTreeSet<ItemId> = s_ids.iter().chain(&t_ids).copied().collect();
    let u: Vec<ItemId> = items
        .iter()
        .copied()
        .filter(|i| !station.contains(i))
        .filter(|i| j.scene.item(*i).is_some_and(|x| x.links.iter().any(|l| hop.links.contains(l))))
        .collect();
    // Reference copper on each layer: the reference nets' fills.
    let fills: Vec<(usize, Arc<Polygon>)> = items_of_nets(j, &inp.reference)
        .into_iter()
        .filter_map(|i| j.scene.item(i))
        .filter(|x| matches!(x.what, What::Fill(_)))
        .filter_map(|x| Some((layer_of(x)?, x.area.clone()?)))
        .collect();
    let bare: Vec<Need> = inp.layers.iter().map(|l| need(inp.standard, inp.amps, inp.rise, l, inp.board_mm, None)).collect();
    let station_shapes: Vec<(u64, Shape)> = station.iter().filter_map(|i| j.scene.item(*i)).flat_map(|x| x.copper.iter().map(move |s| (x.layers, s.clone()))).collect();
    // Each item's requirement: on its layer with the plane under it, or on its most demanding layer with none.
    let under: BTreeMap<ItemId, Under> = u.iter().filter_map(|i| Some((*i, plane_under(inp, j.scene.item(*i)?, &fills, &station_shapes)))).collect();
    let plane = planes(j, &u, &under);
    let need_of = |i: ItemId, it: &Item| -> NeedAt {
        match (layer_of(it), plane.get(&i).copied().flatten()) {
            (Some(l), Some(h)) => NeedAt { layer: inp.layers[l].name.clone(), plane_mm: Some(h), need: need(inp.standard, inp.amps, inp.rise, &inp.layers[l], inp.board_mm, Some(h)) },
            _ => {
                let l = (0..inp.layers.len()).filter(|l| it.on(*l)).max_by(|a, b| bare[*a].mm.total_cmp(&bare[*b].mm)).unwrap_or(0);
                NeedAt { layer: inp.layers[l].name.clone(), plane_mm: None, need: bare[l] }
            }
        }
    };
    let mut needs: Vec<NeedAt> = Vec::new();
    let mut req: BTreeMap<ItemId, (f64, Option<f64>)> = BTreeMap::new();
    for &i in &u {
        let Some(it) = j.scene.item(i) else { continue };
        let n = need_of(i, it);
        req.insert(i, (n.need.mm * 1e6, n.plane_mm));
        if !needs.contains(&n) {
            needs.push(n);
        }
    }
    needs.sort_by(|a, b| a.need.mm.total_cmp(&b.need.mm));
    let required = match (needs.first(), needs.last()) {
        (Some(a), Some(b)) => (a.need.mm, b.need.mm),
        _ => (bare.iter().map(|n| n.mm).fold(f64::INFINITY, f64::min), bare.iter().map(|n| n.mm).fold(0.0, f64::max)),
    };
    // Narrow legs, and which are necks.
    let mut narrow: Vec<ItemId> = Vec::new();
    let mut necks: BTreeMap<ItemId, String> = BTreeMap::new();
    for &i in &u {
        let Some(it) = j.scene.item(i) else { continue };
        let (Some(w), Some((r, _))) = (width_of(j, it), req.get(&i)) else { continue };
        if (w as f64) < *r {
            match neck(j, hop, it) {
                Some(why) => {
                    necks.insert(i, why);
                }
                None => narrow.push(i),
            }
        }
    }
    let station_nodes = |ids: &[ItemId]| -> Vec<Node> {
        ids.iter().filter_map(|i| j.scene.item(*i)).map(|x| Node { shapes: x.copper.clone(), region: x.area.clone(), layers: x.layers }).collect()
    };
    // The graph at per-item half widths (`h(i)`: None leaves the item out; Some(None) is its plain copper).
    let graph = |h: &dyn Fn(ItemId, &Item) -> Option<Option<Nm>>, only: Option<usize>| -> (Vec<Node>, Vec<usize>, Vec<usize>) {
        let mut nodes = station_nodes(&s_ids);
        let from: Vec<usize> = (0..nodes.len()).collect();
        nodes.extend(station_nodes(&t_ids));
        let to: Vec<usize> = (from.len()..nodes.len()).collect();
        for &i in &u {
            let Some(it) = j.scene.item(i) else { continue };
            let layers = match only {
                Some(l) if !it.on(l) => continue,
                Some(l) => 1u64 << l,
                None => it.layers,
            };
            if matches!(it.what, What::Via(_)) {
                if only.is_some() {
                    continue;
                }
                if let Some(hole) = &it.hole {
                    nodes.push(Node { shapes: vec![hole.shape.clone()], region: None, layers });
                }
                continue;
            }
            match h(i, it) {
                Some(Some(hh)) => {
                    if let Some(shapes) = core_of(it, hh) {
                        nodes.push(Node { shapes, region: None, layers });
                    }
                }
                Some(None) => nodes.push(Node { shapes: it.join.clone().unwrap_or_else(|| it.copper.clone()), region: it.area.clone(), layers }),
                None => {}
            }
        }
        (nodes, from, to)
    };
    let half = |r: f64| (r / 2.0).ceil() as Nm;
    let at_required = |i: ItemId, it: &Item| -> Option<Option<Nm>> {
        if necks.contains_key(&i) {
            return Some(Some(width_of(j, it).map_or(0, |w| w / 2)));
        }
        req.get(&i).map(|(r, _)| Some(half(*r)))
    };
    let (nodes, from, to) = graph(&at_required, None);
    let pass = joins(&nodes, &from, &to);
    let mut exact = if pass { Call::Pass } else { Call::Undecided };
    if !pass {
        // The isolated narrow cut.
        let mut cut_points: BTreeMap<ItemId, (Nm, Nm)> = BTreeMap::new();
        for &i in &narrow {
            let Some(r) = req.get(&i) else { continue };
            if let Some(p) = clear_point(j, &all, i, r.0.ceil() as Nm) {
                cut_points.insert(i, p);
            }
        }
        if !cut_points.is_empty() {
            let (mut nodes, from, to) = graph(&|i, _| (!cut_points.contains_key(&i)).then_some(None), None);
            for (&i, &p) in &cut_points {
                let it = j.scene.item(i).expect("live");
                let (a, b) = centre_line(it).expect("a leg");
                let r = it.copper[0].r;
                nodes.push(Node { shapes: vec![Shape::seg(a, p, r)], region: None, layers: it.layers });
                nodes.push(Node { shapes: vec![Shape::seg(p, b, r)], region: None, layers: it.layers });
            }
            if !joins_cut(&nodes, &from, &to, &cut_points.len()) {
                exact = Call::Fail;
                for (&i, &p) in &cut_points {
                    let it = j.scene.item(i).expect("live");
                    let w = width_of(j, it).unwrap_or(0);
                    let (a, b) = centre_line(it).expect("a leg");
                    let len = (((b.0 - a.0) as f64).powi(2) + ((b.1 - a.1) as f64).powi(2)).sqrt();
                    let layer = layer_of(it).map(|l| inp.layers[l].name.clone()).unwrap_or_default();
                    facts.push(
                        Fact::error(
                            "judge.width",
                            format!(
                                "{} ({}, {layer}) is {} mm wide over {:.3} mm; hop {} needs {:.6} mm there, and no other copper of {net} comes within that of it at ({:.3}, {:.3})",
                                j.scene.name(i),
                                hop.name(),
                                mm(w),
                                len / 1e6,
                                hop.name(),
                                req[&i].0 / 1e6,
                                mm(p.0),
                                mm(p.1)
                            ),
                        )
                        .items([j.scene.name(i)])
                        .number("measured", pcbc_model::num::Quantity { value: mm(w), unit: pcbc_model::Unit::Mm })
                        .number("required", pcbc_model::num::Quantity { value: pcbc_model::num::round_to(req[&i].0 / 1e6, 6), unit: pcbc_model::Unit::Mm })
                        .number("length", pcbc_model::num::Quantity { value: pcbc_model::num::round_to(len / 1e6, 3), unit: pcbc_model::Unit::Mm }),
                    );
                }
            }
        }
    }
    for (i, why) in &necks {
        facts.push(Fact::note("judge.neck", format!("{} is a neck of hop {}: {why}", j.scene.name(*i), hop.name())).items([j.scene.name(*i)]));
    }
    if exact == Call::Pass {
        for &i in &narrow {
            let it = j.scene.item(i).expect("live");
            facts.push(
                Fact::note(
                    "verify.narrow_branch",
                    format!("{} of hop {} is {} mm wide, under the {:.6} mm its current needs, and off the route the current has at full width", j.scene.name(i), hop.name(), mm(width_of(j, it).unwrap_or(0)), req[&i].0 / 1e6),
                )
                .items([j.scene.name(i)]),
            );
        }
    }
    // The narrowest track of the widest route: legs and arcs added widest first until the stations join.
    let narrowest = {
        let (nodes, from, to) = graph(&|_, _| Some(None), None);
        let ids: Vec<Option<ItemId>> = s_ids.iter().chain(&t_ids).map(|_| None).chain(u.iter().filter(|i| j.scene.item(**i).is_some_and(|x| !matches!(x.what, What::Via(_)) || x.hole.is_some())).map(|i| Some(*i))).collect();
        let weight = |k: usize| -> Option<Nm> { ids.get(k).copied().flatten().and_then(|i| j.scene.item(i)).and_then(|it| width_of(j, it)) };
        let mut order: Vec<usize> = (0..nodes.len()).collect();
        order.sort_by_key(|k| std::cmp::Reverse(weight(*k).unwrap_or(Nm::MAX)));
        let mut parent: Vec<usize> = (0..nodes.len()).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        let mut on = vec![false; nodes.len()];
        let mut found = None;
        for k in order {
            on[k] = true;
            for m in 0..nodes.len() {
                if on[m] && m != k && touch(&nodes[k], &nodes[m]) {
                    let (a, b) = (root(&mut parent, k), root(&mut parent, m));
                    parent[a] = b;
                }
            }
            let joined = from.iter().any(|f| to.iter().any(|t| on[*f] && on[*t] && root(&mut parent, *f) == root(&mut parent, *t)));
            if joined {
                found = weight(k).map(|w| (w, ids.get(k).copied().flatten().map(|i| j.scene.name(i))));
                break;
            }
        }
        found
    };
    let (narrowest, narrowest_at) = match narrowest {
        Some((w, at)) => (Some(w), at),
        None => (None, None),
    };
    let need_of: BTreeMap<String, f64> = req.iter().map(|(i, (r, _))| (j.scene.name(*i), r / 1e6)).collect();
    // The raster credits the cells within the neck's reach of a through-hole station pad as the exact method credits the
    // copper there: when every piece `Near` it took the plane of the copper past that reach.
    let near: Vec<ItemId> = u.iter().copied().filter(|i| under.get(i) == Some(&Under::Near)).collect();
    let voids: Vec<(Shape, f64)> = match near.iter().map(|i| plane.get(i).copied().flatten()).collect::<Option<Vec<f64>>>() {
        Some(hs) if !hs.is_empty() => {
            let h = hs.into_iter().fold(f64::INFINITY, f64::min);
            station_shapes.iter().filter(|(on, _)| on.count_ones() > 1).map(|(_, s)| (Shape { core: s.core.clone(), r: s.r + NECK_MAX }, h)).collect()
        }
        _ => Vec::new(),
    };
    let raster = (exact == Call::Undecided).then(|| raster_call(inp, &u, &s_ids, &t_ids, &fills, &voids, &bare));
    // V5: only where the cores at the required width do not join within one layer.
    let one_layer = (0..inp.layers.len()).any(|l| {
        let (n, f, t) = graph(&at_required, Some(l));
        joins(&n, &f, &t)
    });
    let vias = (!one_layer).then(|| via_cut(inp, &u, &s_ids, &t_ids)).flatten();
    HopWidth { hop: hop.name(), exact, raster, narrowest, narrowest_at, need_of, missing: Vec::new(), required, needs, vias, facts }
}

/// Whether the graph joins `from` to `to` when the last `2 × cuts` nodes are the cut legs' halves, each pair meeting
/// only at its cut point: the halves never join each other directly.
fn joins_cut(nodes: &[Node], from: &[usize], to: &[usize], cuts: &usize) -> bool {
    let first_half = nodes.len() - 2 * cuts;
    let pair = |k: usize| (k >= first_half).then(|| (k - first_half) / 2);
    let mut seen = vec![false; nodes.len()];
    let mut q: VecDeque<usize> = from.iter().copied().collect();
    for &f in from {
        seen[f] = true;
    }
    let target: BTreeSet<usize> = to.iter().copied().collect();
    while let Some(i) = q.pop_front() {
        if target.contains(&i) {
            return true;
        }
        for (k, n) in nodes.iter().enumerate() {
            if seen[k] || (pair(k).is_some() && pair(k) == pair(i)) {
                continue;
            }
            if touch(&nodes[i], n) {
                seen[k] = true;
                q.push_back(k);
            }
        }
    }
    false
}

fn items_of_nets(j: &Judge, nets: &BTreeSet<String>) -> Vec<ItemId> {
    nets.iter().flat_map(|n| j.scene.by_net.get(n).into_iter().flatten().copied()).collect()
}

/// The raster's call on a hop the exact method cannot decide: a route of copper at least the required width, each
/// cell's requirement with the plane modifier where reference copper lies under that cell, or where it lies in a
/// through-hole station pad's void that `voids` credits (the pad's copper grown by the neck's reach, the plane under
/// the copper past it); ± one cell.
fn raster_call(inp: &Inputs<'_>, u: &[ItemId], s_ids: &[ItemId], t_ids: &[ItemId], fills: &[(usize, Arc<Polygon>)], voids: &[(Shape, f64)], bare: &[Need]) -> (Call, Option<f64>) {
    let (r, ends) = paint(inp, u, s_ids, t_ids);
    let n = r.w * r.h;
    let widths: Vec<Vec<f64>> = (0..inp.layers.len()).map(|l| r.widths(l)).collect();
    // Each cell's requirement: the plane's where reference copper lies under its centre on a neighbouring layer.
    let mut cell_req: Vec<Vec<f64>> = bare.iter().map(|b| vec![b.mm * 1e6; n]).collect();
    for (l, layer) in inp.layers.iter().enumerate() {
        for (nb, h) in &layer.neighbours {
            let with = need(inp.standard, inp.amps, inp.rise, layer, inp.board_mm, Some(*h)).mm * 1e6;
            for (_, region) in fills.iter().filter(|(fl, _)| fl == nb) {
                for i in r.region_cells(region) {
                    cell_req[l][i] = cell_req[l][i].min(with);
                }
            }
        }
        for (void, h) in voids {
            let with = need(inp.standard, inp.amps, inp.rise, layer, inp.board_mm, Some(*h)).mm * 1e6;
            for i in r.cells_of(void) {
                cell_req[l][i] = cell_req[l][i].min(with);
            }
        }
    }
    let c = r.cell as f64;
    let pass = r.joins(&|l, i| widths[l][i] - c >= cell_req[l][i], &ends);
    let fail = !r.joins(&|l, i| widths[l][i] + c >= cell_req[l][i], &ends);
    let call = if pass { Call::Pass } else if fail { Call::Fail } else { Call::Undecided };
    (call, r.widest(&widths, &ends))
}

/// The hop's copper and its stations painted on the raster, with the barrels that join its layers.
pub fn paint(inp: &Inputs<'_>, u: &[ItemId], s_ids: &[ItemId], t_ids: &[ItemId]) -> (Raster, Ends) {
    let j = inp.j;
    let ids: Vec<ItemId> = u.iter().chain(s_ids).chain(t_ids).copied().collect();
    let bbox = ids.iter().filter_map(|i| j.scene.item(*i)).map(|x| x.bbox).reduce(|a, b| a.union(&b)).unwrap_or(Rect::new(0, 0, 0, 0));
    let mut r = Raster::new(&bbox, CELL, inp.layers.len());
    let mut barrels = Vec::new();
    for &i in u {
        let Some(it) = j.scene.item(i) else { continue };
        for l in (0..inp.layers.len()).filter(|l| it.on(*l)) {
            for s in it.join.as_deref().unwrap_or(&it.copper) {
                r.paint(l, s);
            }
            if let Some(a) = &it.area {
                r.paint_region(l, a);
            }
        }
        if let (Some(_), Some(hole)) = (barrel(it), &it.hole) {
            let on: Vec<usize> = (0..inp.layers.len()).filter(|l| it.on(*l)).collect();
            for c in r.cells_of(&hole.shape) {
                for w in on.windows(2) {
                    barrels.push(((w[0], c), (w[1], c)));
                }
            }
        }
    }
    // The stations' pads are copper too: the width of the copper entering a pad is read against the pad's copper.
    for it in s_ids.iter().chain(t_ids).filter_map(|i| j.scene.item(*i)) {
        for l in (0..inp.layers.len()).filter(|l| it.on(*l)) {
            for s in &it.copper {
                r.paint(l, s);
            }
        }
    }
    let end_cells = |ids: &[ItemId], r: &Raster| -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for it in ids.iter().filter_map(|i| j.scene.item(*i)) {
            for l in (0..inp.layers.len()).filter(|l| it.on(*l)) {
                for s in &it.copper {
                    out.extend(r.cells_of(s).into_iter().map(|c| (l, c)));
                }
            }
        }
        out
    };
    let ends = Ends { from: end_cells(s_ids, &r), to: end_cells(t_ids, &r), barrels };
    (r, ends)
}

/// V5: the barrels the hop's current must share. The hop's copper and its stations' pads in pieces, one per layer
/// (the items that touch on that layer: a via's land is copper of each of its layers, so a via standing in a station
/// pad joins that pad's piece); each via a unit-capacity edge between its land's pieces on consecutive layers; the
/// stations' pieces the ends; the max flow from one to the other, and the vias of a minimum cut. None when the stations
/// join on one layer without a barrel, or not at all (the topology verdict's open).
fn via_cut(inp: &Inputs<'_>, u: &[ItemId], s_ids: &[ItemId], t_ids: &[ItemId]) -> Option<ViaCut> {
    let j = inp.j;
    let item = |i: ItemId| j.scene.item(i).expect("live");
    let ids: Vec<ItemId> = u.iter().chain(s_ids).chain(t_ids).copied().collect();
    let vias: Vec<ItemId> = u.iter().copied().filter(|i| barrel(item(*i)).is_some()).collect();
    let mut piece: BTreeMap<(usize, ItemId), usize> = BTreeMap::new();
    let mut parent: Vec<usize> = Vec::new();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for l in 0..inp.layers.len() {
        let on: Vec<ItemId> = ids.iter().copied().filter(|i| item(*i).on(l)).collect();
        for &i in &on {
            piece.insert((l, i), parent.len());
            parent.push(parent.len());
        }
        for (x, &a) in on.iter().enumerate() {
            for &b in &on[x + 1..] {
                if item(a).touches(item(b)) {
                    let (pa, pb) = (find(&mut parent, piece[&(l, a)]), find(&mut parent, piece[&(l, b)]));
                    parent[pa] = pb;
                }
            }
        }
    }
    // Node ids: 0 the source, 1 the sink, then one per piece.
    let roots: BTreeSet<usize> = (0..parent.len()).map(|k| find(&mut parent, k)).collect();
    let index: BTreeMap<usize, usize> = roots.iter().enumerate().map(|(k, r)| (*r, k + 2)).collect();
    let mut node_of = |l: usize, i: ItemId| -> usize { index[&find(&mut parent, piece[&(l, i)])] };
    let ends = |ids: &[ItemId], node_of: &mut dyn FnMut(usize, ItemId) -> usize| -> BTreeSet<usize> {
        ids.iter().flat_map(|&i| (0..inp.layers.len()).filter(move |l| item(i).on(*l)).map(move |l| (l, i))).map(|(l, i)| node_of(l, i)).collect()
    };
    let (from, to) = (ends(s_ids, &mut node_of), ends(t_ids, &mut node_of));
    if !from.is_disjoint(&to) {
        return None;
    }
    let n = index.len() + 2;
    let mut cap: Capacities = BTreeMap::new();
    let mut edge = |a: usize, b: usize, ab: i64, ba: i64| {
        *cap.entry((a, b)).or_default() += ab;
        *cap.entry((b, a)).or_default() += ba;
    };
    for &k in &from {
        edge(0, k, INF, 0);
    }
    for &k in &to {
        edge(k, 1, INF, 0);
    }
    // Vias whose holes meet are one hole, so one barrel: each such group is one unit edge, named by all its vias.
    let groups = holes(&vias, &|a, b| match (&item(a).hole, &item(b).hole) {
        (Some(x), Some(y)) => x.shape.touches(&y.shape),
        _ => false,
    });
    let mut barrel_edges: Vec<(usize, usize, usize)> = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        let v = group[0];
        let on: Vec<usize> = (0..inp.layers.len()).filter(|l| item(v).on(*l)).collect();
        for w in on.windows(2) {
            let (a, b) = (node_of(w[0], v), node_of(w[1], v));
            edge(a, b, 1, 1);
            barrel_edges.push((g, a, b));
        }
    }
    let (flow, side) = max_flow(n, cap);
    if flow == 0 {
        return None;
    }
    let cut_vias: BTreeSet<ItemId> = barrel_edges.iter().filter(|(_, a, b)| side[*a] != side[*b]).flat_map(|(g, _, _)| groups[*g].iter().copied()).collect();
    let drill = cut_vias.iter().filter_map(|v| barrel(item(*v))).min().expect("a cut of barrels has a barrel");
    let cut = flow as usize;
    let each = amp::via_amps(mm(drill), inp.plating_mm, inp.rise);
    let total = cut as f64 * each;
    Some(ViaCut { cut, barrels: cut_vias.iter().map(|v| j.scene.name(*v)).collect(), drill, raster_cut: raster_via_cut(inp, u, s_ids, t_ids), amps_each: each, call: call(total, total, Limit::AtLeast(inp.amps)) })
}

/// The vias grouped by `meet` (their holes meeting, directly or through others), each group in the vias' order.
fn holes(vias: &[ItemId], meet: &dyn Fn(ItemId, ItemId) -> bool) -> Vec<Vec<ItemId>> {
    let mut groups: Vec<Vec<ItemId>> = Vec::new();
    for &v in vias {
        let joined: Vec<usize> = (0..groups.len()).filter(|g| groups[*g].iter().any(|w| meet(v, *w))).collect();
        let mut merged = vec![v];
        for g in joined.iter().rev() {
            merged.extend(groups.remove(*g));
        }
        merged.sort();
        groups.push(merged);
    }
    groups.sort();
    groups
}

/// A via of the hop's copper, by its drill. A pad is never a link's copper (the inference gives links to legs, arcs
/// and vias), so a via is the only barrel a hop has.
fn barrel(it: &Item) -> Option<Nm> {
    match (&it.what, &it.hole) {
        (What::Via(_), Some(h)) => Some(2 * h.shape.r),
        _ => None,
    }
}

/// Edge capacities of a flow graph, by (from, to).
type Capacities = BTreeMap<(usize, usize), i64>;

/// No limit: the joins of a piece to an end.
const INF: i64 = i64::MAX / 4;

/// The max flow from node 0 to node 1 by shortest augmenting paths, and which nodes lie on the source's side of the
/// residual graph at the end (a minimum cut).
fn max_flow(n: usize, mut cap: Capacities) -> (i64, Vec<bool>) {
    let reach = |cap: &Capacities| -> Vec<usize> {
        let mut prev = vec![usize::MAX; n];
        prev[0] = 0;
        let mut q = VecDeque::from([0usize]);
        while let Some(a) = q.pop_front() {
            for (&(_, y), &c) in cap.range((a, 0)..(a + 1, 0)) {
                if c > 0 && prev[y] == usize::MAX {
                    prev[y] = a;
                    q.push_back(y);
                }
            }
        }
        prev
    };
    let mut flow = 0i64;
    loop {
        let prev = reach(&cap);
        if prev[1] == usize::MAX {
            return (flow, prev.iter().map(|p| *p != usize::MAX).collect());
        }
        let mut b = INF;
        let mut y = 1;
        while y != 0 {
            b = b.min(cap[&(prev[y], y)]);
            y = prev[y];
        }
        let mut y = 1;
        while y != 0 {
            *cap.get_mut(&(prev[y], y)).expect("edge") -= b;
            *cap.entry((y, prev[y])).or_default() += b;
            y = prev[y];
        }
        flow += b;
    }
}

/// V5's second method, the raster's labelling: the hop's copper and its stations' pads painted, each layer's copper
/// cells in pieces, each via a unit edge between the pieces its hole's cells lie in on consecutive layers, the
/// stations' cells the ends; the max flow. None as for `via_cut`.
fn raster_via_cut(inp: &Inputs<'_>, u: &[ItemId], s_ids: &[ItemId], t_ids: &[ItemId]) -> Option<usize> {
    let j = inp.j;
    let (r, ends) = paint(inp, u, s_ids, t_ids);
    let pieces: Vec<Vec<Option<usize>>> = (0..inp.layers.len()).map(|l| r.pieces(l)).collect();
    let mut index: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut node = |l: usize, i: usize| -> Option<usize> {
        let p = pieces[l][i]?;
        let k = index.len() + 2;
        Some(*index.entry((l, p)).or_insert(k))
    };
    let from: BTreeSet<usize> = ends.from.iter().filter_map(|&(l, i)| node(l, i)).collect();
    let to: BTreeSet<usize> = ends.to.iter().filter_map(|&(l, i)| node(l, i)).collect();
    if !from.is_disjoint(&to) {
        return None;
    }
    let mut cap: Capacities = BTreeMap::new();
    let mut edge = |a: usize, b: usize, ab: i64, ba: i64| {
        *cap.entry((a, b)).or_default() += ab;
        *cap.entry((b, a)).or_default() += ba;
    };
    for &k in &from {
        edge(0, k, INF, 0);
    }
    for &k in &to {
        edge(k, 1, INF, 0);
    }
    // Vias whose painted holes share a cell are one hole, so one barrel.
    let vias: Vec<ItemId> = u.iter().copied().filter(|i| j.scene.item(*i).is_some_and(|it| barrel(it).is_some() && it.hole.is_some())).collect();
    let cells_of: BTreeMap<ItemId, BTreeSet<usize>> = vias.iter().map(|i| (*i, r.cells_of(&j.scene.item(*i).and_then(|x| x.hole.as_ref()).expect("a hole").shape).into_iter().collect())).collect();
    for group in holes(&vias, &|a, b| !cells_of[&a].is_disjoint(&cells_of[&b])) {
        let it = j.scene.item(group[0]).expect("live");
        let on: Vec<usize> = (0..inp.layers.len()).filter(|l| it.on(*l)).collect();
        let cells: Vec<usize> = group.iter().flat_map(|v| cells_of[v].iter().copied()).collect();
        for w in on.windows(2) {
            let side = |l: usize, node: &mut dyn FnMut(usize, usize) -> Option<usize>| -> BTreeSet<usize> { cells.iter().filter_map(|&i| node(l, i)).collect() };
            let (a, b) = (side(w[0], &mut node), side(w[1], &mut node));
            if let (Some(&a), Some(&b)) = (a.first(), b.first()) {
                edge(a, b, 1, 1);
            }
        }
    }
    let n = index.len() + 2;
    let (flow, _) = max_flow(n, cap);
    (flow > 0).then_some(flow as usize)
}
