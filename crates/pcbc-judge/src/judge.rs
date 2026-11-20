//! The judge (docs/rust-architecture.md §24.4, §25.5): every rule over the scene, findings kept by what they name, so
//! an edit re-judges only what it touches. A full judgement is the incremental one from an empty board: pads, fills
//! and drawings first, then each copper item against what is already there, then every net's rules; an edit removes
//! the findings that name a removed item, judges each added item against its neighbours, and re-runs the net rules of
//! the nets it touches only.
//!
//! Two boards are judged. pcbc's own (`Judge::new`): its copper lines write their links. A board a model edited in
//! KiCad (`Judge::inferred`): no line writes a link, so each net's links are inferred from its copper (`crate::links`)
//! before its rules run, and again whenever an edit touches it.

use crate::board::Board;
use crate::links::{self, Graph};
use crate::numbers::{finish_tees, Clearance, Numbers};
use crate::scene::{resolve, Copper, HoleKind, Item, ItemId, Links, RArc, RTrack, RVia, Scene, What};
use crate::topology::{self, NetResult};
use pcbc_geom::exact::runs_inside;
use pcbc_model::compiled::Compiled;
use pcbc_model::layout::{mm_text, KeepoutWord, LayoutCore, Nm};
use pcbc_model::num::Quantity;
use pcbc_model::placed::PlacedBoard;
use pcbc_model::{Design, Fact, Unit};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

/// The index's bin: 2 mm (an engine parameter; a test shows it changes no answer).
pub const CELL: Nm = 2_000_000;

/// An edit: lines removed by id, resolved lines added.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub remove: Vec<String>,
    pub tracks: Vec<RTrack>,
    pub vias: Vec<RVia>,
    pub arcs: Vec<RArc>,
}

/// The judge over one board.
#[derive(Clone, Debug)]
pub struct Judge {
    pub numbers: Numbers,
    pub scene: Scene,
    /// Findings about two items, by (code, the lower id, the higher).
    pair: BTreeMap<(&'static str, ItemId, ItemId), Fact>,
    /// Findings about one item, by (code, item).
    item: BTreeMap<(&'static str, ItemId), Fact>,
    /// Each net's rules: its findings, what is open, its links' state.
    pub nets: BTreeMap<String, NetResult>,
    /// What resolving the core's lines found.
    pub resolve: Vec<Fact>,
    /// The links are inferred from the copper (a board a model edited), not written.
    pub inferred: bool,
    /// How far a rule reaches past an item's box: the largest number any rule asks.
    radius: Nm,
}

fn q_mm(v: f64) -> Quantity {
    Quantity { value: pcbc_model::num::round_to(v / 1e6, 6), unit: Unit::Mm }
}

fn deg(v: f64) -> Quantity {
    Quantity { value: pcbc_model::num::round_to(v, 6), unit: Unit::Deg }
}

/// A leg's direction as an octant index 0..8, when it is one (dx, dy on integer nm).
pub fn octant(d: (Nm, Nm)) -> Option<usize> {
    let (dx, dy) = d;
    let k = match (dx.signum(), dy.signum()) {
        (1, 0) => 0,
        (1, 1) if dx == dy => 1,
        (0, 1) => 2,
        (-1, 1) if -dx == dy => 3,
        (-1, 0) => 4,
        (-1, -1) if dx == dy => 5,
        (0, -1) => 6,
        (1, -1) if dx == -dy => 7,
        _ => return None,
    };
    Some(k)
}

/// The angle between two legs meeting at a vertex (from the vertex to each far end), degrees: exact for octile legs.
pub fn bend_deg(back: (Nm, Nm), on: (Nm, Nm)) -> f64 {
    if let (Some(a), Some(b)) = (octant(back), octant(on)) {
        let d = (a as i64 - b as i64).rem_euclid(8);
        return 45.0 * d.min(8 - d) as f64;
    }
    let (ax, ay, bx, by) = (back.0 as f64, back.1 as f64, on.0 as f64, on.1 as f64);
    let c = (ax * bx + ay * by) / ((ax * ax + ay * ay).sqrt() * (bx * bx + by * by).sqrt());
    c.clamp(-1.0, 1.0).acos().to_degrees()
}

impl Judge {
    /// Judge a board's copper: the design and its compiled record (the numbers), the placed board, the core's copper.
    pub fn new(design: &Design, compiled: Option<&Compiled>, placed: &PlacedBoard, core: &LayoutCore) -> Judge {
        Judge::with_cell(design, compiled, placed, core, CELL)
    }

    /// As `new`, with the index's bin `cell` (an engine parameter).
    pub fn with_cell(design: &Design, compiled: Option<&Compiled>, placed: &PlacedBoard, core: &LayoutCore, cell: Nm) -> Judge {
        let directions = core.angles.as_ref().map(|a| a.reduced()).unwrap_or_default();
        let numbers = Numbers::of(design, compiled, &directions);
        let nets: BTreeSet<String> = design.nets.iter().map(|n| n.name.clone()).collect();
        let (copper, facts) = resolve(&core.tracks, &core.vias, &nets, &numbers);
        Judge::build(numbers, &Board::placed(placed), copper, facts, cell, false)
    }

    /// Judge a board a model edited (`crate::read`): its copper writes no links, so they are inferred.
    pub fn inferred(numbers: Numbers, board: &Board, copper: Copper, cell: Nm) -> Judge {
        Judge::build(numbers, board, copper, Vec::new(), cell, true)
    }

    /// Judge resolved copper on a board; `inferred`: infer the links rather than read them from the copper.
    pub fn build(
        mut numbers: Numbers,
        board: &Board,
        copper: Copper,
        resolve: Vec<Fact>,
        cell: Nm,
        inferred: bool,
    ) -> Judge {
        let centres: BTreeMap<String, (Nm, Nm)> = board.pads.iter().map(|p| (p.name(), p.at)).collect();
        finish_tees(&mut numbers, &|p| centres.get(p).copied());
        let scene = Scene::new(board, &numbers, cell);
        let radius = numbers.reach;
        let mut j = Judge {
            numbers,
            scene,
            pair: BTreeMap::new(),
            item: BTreeMap::new(),
            nets: BTreeMap::new(),
            resolve,
            inferred,
            radius,
        };
        // The board's own copper (fills, drawings) against everything near it.
        let fixed: Vec<ItemId> = (0..j.scene.items.len())
            .filter(|i| matches!(j.scene.item(*i).map(|x| &x.what), Some(What::Fill(_) | What::Drawing(_))))
            .collect();
        for id in fixed {
            j.judge_item(id);
            j.judge_pairs(id);
        }
        j.add(copper.tracks, copper.vias, copper.arcs);
        let all: Vec<String> = j.scene.by_net.keys().cloned().collect();
        for net in all {
            j.judge_net(&net);
        }
        j
    }

    /// Apply an edit, re-judging only what it touches.
    pub fn apply(&mut self, change: Change) {
        let mut touched: BTreeSet<String> = BTreeSet::new();
        for id in &change.remove {
            for i in self.scene.by_id.get(id).cloned().unwrap_or_default() {
                if let Some(n) = self.scene.item(i).and_then(|x| x.net.clone()) {
                    touched.insert(n);
                }
            }
            let gone: BTreeSet<ItemId> = self.scene.remove_line(id).into_iter().collect();
            self.pair.retain(|(_, a, b), _| !gone.contains(a) && !gone.contains(b));
            self.item.retain(|(_, a), _| !gone.contains(a));
        }
        touched.extend(change.tracks.iter().map(|t| t.net.clone()));
        touched.extend(change.vias.iter().map(|v| v.net.clone()));
        touched.extend(change.arcs.iter().map(|a| a.net.clone()));
        touched.remove("");
        self.add(change.tracks, change.vias, change.arcs);
        for net in touched {
            self.judge_net(&net);
        }
    }

    fn add(&mut self, tracks: Vec<RTrack>, vias: Vec<RVia>, arcs: Vec<RArc>) {
        for t in tracks {
            let ids = self.scene.add_track(t);
            for (k, id) in ids.iter().enumerate() {
                self.judge_item(*id);
                if k > 0 {
                    self.judge_bend(ids[k - 1], *id);
                }
                self.judge_pairs(*id);
            }
        }
        for v in vias {
            let id = self.scene.add_via(v);
            self.judge_item(id);
            self.judge_pairs(id);
        }
        for a in arcs {
            let id = self.scene.add_arc(a);
            self.judge_item(id);
            self.judge_pairs(id);
        }
    }

    fn judge_net(&mut self, net: &str) {
        let g = Graph::of(self, net);
        let attribution = self.inferred.then(|| links::infer(self, net, &g));
        if let Some(a) = &attribution {
            for &i in &g.items {
                if self.scene.item(i).is_some_and(Item::is_copper_decision)
                    || matches!(self.scene.item(i).map(|x| &x.what), Some(What::Fill(_) | What::Drawing(_)))
                {
                    self.scene.set_links(i, a.links.get(&i).cloned().unwrap_or_else(Links::new));
                }
            }
        }
        let r = topology::judge(self, net, &g, attribution.as_ref());
        self.nets.insert(net.to_string(), r);
    }

    /// Every finding: the resolved lines', each item's, each pair's, each net's, sorted.
    pub fn facts(&self) -> Vec<Fact> {
        let mut out: Vec<Fact> = self.resolve.clone();
        out.extend(self.item.values().cloned());
        out.extend(self.pair.values().cloned());
        for r in self.nets.values() {
            out.extend(r.facts.iter().cloned());
        }
        out.sort_by(|a, b| a.code.cmp(&b.code).then_with(|| a.message.cmp(&b.message)));
        out.dedup();
        out
    }

    /// The two nets of every clearance finding.
    pub fn clearance_items(&self) -> Vec<(Option<String>, Option<String>)> {
        self.pair
            .keys()
            .filter(|(code, ..)| *code == "judge.clearance")
            .map(|(_, a, b)| (self.scene.item(*a).and_then(|i| i.net.clone()), self.scene.item(*b).and_then(|i| i.net.clone())))
            .collect()
    }

    /// What is left for the AI: every open link and every net in pieces.
    pub fn open(&self) -> Vec<topology::Open> {
        self.nets.values().flat_map(|r| r.open.iter().cloned()).collect()
    }

    /// A fact about copper items: their names, the first one's core line, the others' as related.
    fn on(&self, f: Fact, ids: &[ItemId]) -> Fact {
        let mut f = f.items(ids.iter().map(|i| self.scene.name(*i)).collect::<Vec<_>>());
        let lines: Vec<pcbc_model::Span> = ids.iter().filter_map(|i| self.scene.line(*i).map(|l| l.1)).collect();
        if let Some(first) = lines.first() {
            f = f.at(Some(first.clone()));
        }
        for l in lines.iter().skip(1) {
            f = f.related(l.clone());
        }
        f
    }

    // ------------------------------------------------------------------------------------------------- one item

    fn judge_item(&mut self, id: ItemId) {
        let Some(it) = self.scene.item(id).cloned() else { return };
        let mut found: Vec<(&'static str, Fact)> = Vec::new();
        // The edge: copper and holes inside the outline, the fab's edge clearance from every edge's centre line (where
        // the fab cuts, and as KiCad measures).
        if let Some(o) = &self.scene.board.outline {
            let c = self.numbers.fab.edge;
            let probe = it
                .copper
                .first()
                .map(|s| s.core.points()[0])
                .or_else(|| it.area.as_ref().and_then(|r| r.rings().first().map(|x| x[0])))
                .or_else(|| it.hole.as_ref().map(|h| h.shape.core.points()[0]));
            let inside = probe.is_none_or(|p| o.region.contains(p));
            let near = o.near(&it.bbox.grown(c));
            let hole = it.hole.as_ref().map(|h| &h.shape);
            let close: Vec<(usize, f64)> = near
                .iter()
                .filter(|(_, s)| it.closer_than(s, c) || hole.is_some_and(|h| h.gap_cmp(s, c) == Ordering::Less))
                .map(|(e, s)| (*e, it.gap_to(s).min(hole.map_or(f64::INFINITY, |h| h.gap(s)))))
                .collect();
            if !inside || !close.is_empty() {
                let gap = close.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
                let exact = close.iter().all(|(e, _)| o.edges[*e].exact) && it.exact;
                let f = if inside {
                    Fact::error(
                        "judge.edge",
                        format!(
                            "{} reaches {} mm from the board edge (its centre line){}; the fab keeps copper {} mm inside",
                            self.scene.name(id),
                            mm_text(gap.floor() as Nm),
                            if exact { "" } else { " (a lower bound: an arc edge is read along chords that hold it)" },
                            mm_text(c)
                        ),
                    )
                    .number("measured", q_mm(gap))
                    .number("required", q_mm(c as f64))
                    .limit_source(self.numbers.fab.source("edge"))
                } else {
                    Fact::error(
                        "judge.edge",
                        format!(
                            "{} lies outside the board outline; the fab keeps copper {} mm inside",
                            self.scene.name(id),
                            mm_text(c)
                        ),
                    )
                    .number("required", q_mm(c as f64))
                    .limit_source(self.numbers.fab.source("edge"))
                };
                found.push(("judge.edge", self.on(f, &[id])));
            }
        }
        // Rule areas: a track or via where the area's words forbid it, on its layers.
        let word = match it.what {
            What::Via(_) => Some(KeepoutWord::Vias),
            What::Leg { .. } | What::Arc(_) => Some(KeepoutWord::Tracks),
            _ => None,
        };
        for k in &self.scene.board.rule_areas {
            if !word.is_some_and(|w| k.no.contains(&w)) {
                continue;
            }
            let on = (0..self.numbers.copper.len())
                .any(|l| it.on(l) && (k.layers.is_empty() || k.layers.iter().any(|x| *x == self.numbers.copper[l])));
            if on && it.copper.iter().any(|s| k.region.gap_cmp(s, 0) == Ordering::Less) {
                found.push((
                    "judge.keepout",
                    self.on(
                        Fact::error(
                            "judge.keepout",
                            format!(
                                "{} is inside the rule area {:?}, which allows no {} there",
                                self.scene.name(id),
                                k.name,
                                word.map(KeepoutWord::word).unwrap_or_default()
                            ),
                        )
                        .related(k.at.clone()),
                        &[id],
                    ),
                ));
            }
        }
        match &it.what {
            What::Leg { track, leg } => {
                let t = &self.scene.copper.tracks[*track];
                let (a, b) = (t.pts[*leg], t.pts[leg + 1]);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let octile = dx == 0 || dy == 0 || dx.abs() == dy.abs();
                let extra = self.numbers.directions.iter().any(|&(p, q)| i128::from(dx) * i128::from(q) == i128::from(dy) * i128::from(p));
                if !octile && !extra {
                    let ang = (dy as f64).atan2(dx as f64).to_degrees().rem_euclid(45.0);
                    let off = ang.min(45.0 - ang);
                    found.push((
                        "judge.angle",
                        self.on(
                            Fact::error(
                                "judge.angle",
                                format!(
                                    "{}: ({}, {}) to ({}, {}) runs {off:.4} degrees off 0/45/90 (dx {} mm, dy {} mm on integer nm); every leg is exactly horizontal, vertical or 45 degrees (direction §0.7), or a declared Angles() direction",
                                    self.scene.name(id),
                                    mm_text(a.0),
                                    mm_text(a.1),
                                    mm_text(b.0),
                                    mm_text(b.1),
                                    mm_text(dx),
                                    mm_text(dy)
                                ),
                            )
                            .number("off", deg(off)),
                            &[id],
                        ),
                    ));
                }
            }
            What::Via(v) => {
                let v = &self.scene.copper.vias[*v];
                let f = &self.numbers.fab;
                let ring = (v.diameter - v.drill) / 2;
                let mut short = Vec::new();
                if v.drill < f.via_drill_min {
                    short.push(format!("drill {} mm under the fab's {} mm", mm_text(v.drill), mm_text(f.via_drill_min)));
                }
                if v.diameter < f.via_diameter_min {
                    short.push(format!("land {} mm under the fab's {} mm", mm_text(v.diameter), mm_text(f.via_diameter_min)));
                }
                if ring < f.via_annular_min {
                    short.push(format!("ring {} mm under the fab's {} mm", mm_text(ring), mm_text(f.via_annular_min)));
                }
                if !short.is_empty() {
                    found.push(("judge.via", self.on(Fact::error("judge.via", format!("{}: {}", v.id, short.join("; "))), &[id])));
                }
            }
            What::Arc(a) => {
                let a = &self.scene.copper.arcs[*a];
                found.push((
                    "judge.angle",
                    self.on(
                        Fact::error(
                            "judge.angle",
                            format!(
                                "{} is an arc track from ({}, {}) through ({}, {}) to ({}, {}): every leg is exactly horizontal, vertical or 45 degrees (direction §0.7), and an arc is none",
                                a.id,
                                mm_text(a.start.0),
                                mm_text(a.start.1),
                                mm_text(a.mid.0),
                                mm_text(a.mid.1),
                                mm_text(a.end.0),
                                mm_text(a.end.1)
                            ),
                        ),
                        &[id],
                    ),
                ));
            }
            What::Pad(_) | What::Fill(_) | What::Drawing(_) => {}
        }
        for (code, f) in found {
            self.item.insert((code, id), f);
        }
    }

    /// The bend between two consecutive legs of one track (`b` follows `a`).
    fn judge_bend(&mut self, a: ItemId, b: ItemId) {
        let (Some(What::Leg { track, leg }), Some(_)) = (self.scene.item(a).map(|i| i.what.clone()), self.scene.item(b)) else { return };
        let t = &self.scene.copper.tracks[track];
        let (p, v, n) = (t.pts[leg], t.pts[leg + 1], t.pts[leg + 2]);
        let angle = bend_deg((p.0 - v.0, p.1 - v.1), (n.0 - v.0, n.1 - v.1));
        let min = self.numbers.fab.min_bend;
        if angle + 1e-9 < min {
            let f = Fact::error(
                "judge.bend",
                format!(
                    "{} turns at ({}, {}) leaving {angle:.1} degrees between its legs, under the {min} degree minimum ({})",
                    t.id,
                    mm_text(v.0),
                    mm_text(v.1),
                    self.numbers.fab.source("min_bend")
                ),
            )
            .number("measured", deg(angle))
            .number("required", deg(min))
            .limit_source(self.numbers.fab.source("min_bend"));
            let f = self.on(f, &[a, b]);
            self.pair.insert(("judge.bend", a, b), f);
        }
    }

    // ------------------------------------------------------------------------------------------------- pairs

    /// Judge an added copper item against everything near it.
    fn judge_pairs(&mut self, id: ItemId) {
        let Some(it) = self.scene.item(id).cloned() else { return };
        let bx = it.bbox.grown(self.radius);
        let mut near: BTreeSet<ItemId> = BTreeSet::new();
        for l in 0..self.numbers.copper.len() {
            near.extend(self.scene.near(l, &bx));
        }
        near.extend(self.scene.near_holes(&bx));
        for o in near {
            if o == id {
                continue;
            }
            let Some(other) = self.scene.item(o).cloned() else { continue };
            // The two judged in a fixed order (by name), so a finding does not depend on which was laid first.
            let found = if self.scene.name(id) <= self.scene.name(o) { self.judge_pair(id, &it, o, &other) } else { self.judge_pair(o, &other, id, &it) };
            for (code, f) in found {
                self.pair.insert((code, id.min(o), id.max(o)), f);
            }
        }
    }

    fn judge_pair(&self, a: ItemId, x: &Item, b: ItemId, y: &Item) -> Vec<(&'static str, Fact)> {
        let mut out = Vec::new();
        let n = &self.numbers;
        let common = x.layers & y.layers;
        let same = x.net.is_some() && x.net == y.net;
        let pad = matches!(x.what, What::Pad(_)) || matches!(y.what, What::Pad(_));
        let lower = if x.exact && y.exact { "" } else { " (a lower bound: a pad's copper is drawn as a superset)" };
        if !same && x.has_copper() && y.has_copper() && common != 0 {
            // Copper to another net's copper, on each layer both are on.
            let floor = if pad { "pad_track" } else { "clearance_min" };
            let mut worst: Option<(f64, Clearance, usize)> = None;
            for l in 0..n.copper.len() {
                if common & (1 << l) == 0 {
                    continue;
                }
                let k = match (&x.net, &y.net) {
                    (Some(p), Some(q)) => n.clearance(p, q, l, floor),
                    _ => n.floor(floor, "the fab's floor for these items (a pad on no net)"),
                };
                if x.closer(y, k.mm) {
                    let g = x.gap(y);
                    if worst.as_ref().is_none_or(|w| g - (k.mm as f64) < w.0 - (w.1.mm as f64)) {
                        worst = Some((g, k, l));
                    }
                }
            }
            if let Some((g, Clearance { mm: c, why, source, .. }, l)) = worst {
                let f = Fact::error(
                    "judge.clearance",
                    format!(
                        "{} ({}) and {} ({}) are {} mm apart on {}, under the {} mm they keep: {why}{lower}",
                        self.scene.name(a),
                        x.net.as_deref().unwrap_or("[no net]"),
                        self.scene.name(b),
                        y.net.as_deref().unwrap_or("[no net]"),
                        mm_text(g.floor() as Nm),
                        n.copper[l],
                        mm_text(c)
                    ),
                )
                .number("measured", q_mm(g))
                .number("required", q_mm(c as f64))
                .limit_source(source);
                out.push(("judge.clearance", self.on(f, &[a, b])));
            }
        }
        // A hole to another net's copper (on any layer: a hole runs through the board).
        for (h, hid, cu, cid) in [(&x.hole, a, y, b), (&y.hole, b, x, a)] {
            let Some(h) = h else { continue };
            let other_net = h.kind == HoleKind::Npth || !(x.net.is_some() && x.net == y.net);
            if !other_net
                || !cu.has_copper()
                || (pad
                    && matches!(cu.what, What::Pad(_))
                    && matches!(self.scene.item(hid).map(|i| &i.what), Some(What::Pad(_))))
            {
                continue;
            }
            let (c, field) = match h.kind {
                HoleKind::Via => (n.fab.via_hole, "via_hole"),
                HoleKind::Pth => (n.fab.pth_hole, "pth_hole"),
                HoleKind::Npth => (n.fab.npth_hole, "npth_hole"),
            };
            if cu.closer_than(&h.shape, c) {
                let g = cu.gap_to(&h.shape);
                let f = Fact::error(
                    "judge.hole",
                    format!(
                        "the hole of {} is {} mm from {} of another net, under the fab's {} mm",
                        self.scene.name(hid),
                        mm_text(g.floor() as Nm),
                        self.scene.name(cid),
                        mm_text(c)
                    ),
                )
                .number("measured", q_mm(g))
                .number("required", q_mm(c as f64))
                .limit_source(n.fab.source(field));
                out.push(("judge.hole", self.on(f, &[hid, cid])));
            }
        }
        // Hole to hole, any net.
        if let (Some(p), Some(q)) = (&x.hole, &y.hole) {
            let (c, field) = if p.kind == HoleKind::Via && q.kind == HoleKind::Via {
                (n.fab.via_hole_to_hole, "via_hole_to_hole")
            } else {
                (n.fab.pad_hole_to_hole, "pad_hole_to_hole")
            };
            if p.shape.gap_cmp(&q.shape, c) == Ordering::Less {
                let g = p.shape.gap(&q.shape);
                let f = Fact::error(
                    "judge.hole_to_hole",
                    format!(
                        "the holes of {} and {} are {} mm apart, under the fab's {} mm",
                        self.scene.name(a),
                        self.scene.name(b),
                        mm_text(g.floor() as Nm),
                        mm_text(c)
                    ),
                )
                .number("measured", q_mm(g))
                .number("required", q_mm(c as f64))
                .limit_source(n.fab.source(field));
                out.push(("judge.hole_to_hole", self.on(f, &[a, b])));
            }
        }
        if same {
            // A via in a pad of its net: only where the fab fills and caps its vias (IPC-4761 VII).
            for (v, vid, p, pid) in [(x, a, y, b), (y, b, x, a)] {
                if let (What::Via(_), What::Pad(_), Some(h)) = (&v.what, &p.what, &v.hole) {
                    if !n.fab.via_in_pad && p.copper.iter().any(|s| s.overlaps(&h.shape)) {
                        let f = Fact::error(
                            "judge.via_in_pad",
                            format!(
                                "{}'s hole is in the pad {}: the fab profile fills and caps no via (IPC-4761 VII), so solder wicks into it",
                                self.scene.name(vid),
                                self.scene.name(pid)
                            ),
                        );
                        out.push(("judge.via_in_pad", self.on(f, &[vid, pid])));
                    }
                }
            }
            // Entry (§5d): a leg running inside a pad of its net runs along one of the pad's axes through its centre.
            for (l, lid, p, pid) in [(x, a, y, b), (y, b, x, a)] {
                let (What::Leg { track, leg }, What::Pad(k)) = (&l.what, &p.what) else { continue };
                if l.layers & p.layers == 0 {
                    continue;
                }
                let t = &self.scene.copper.tracks[*track];
                let (s, e) = (t.pts[*leg], t.pts[leg + 1]);
                if !p.copper.iter().any(|sh| runs_inside(s, e, sh)) {
                    continue;
                }
                let pad = &self.scene.board.pads[*k];
                if !on_axis_through(s, e, pad.at, pad.angle) {
                    let f = Fact::error(
                        "judge.entry",
                        format!(
                            "{} runs inside the pad {} off its axes through its centre ({}, {}): a track enters a pad of its net straight, along a pad axis through its centre; any jog is outside the pad (direction §5d)",
                            self.scene.name(lid),
                            pad.name(),
                            mm_text(pad.at.0),
                            mm_text(pad.at.1)
                        ),
                    );
                    out.push(("judge.entry", self.on(f, &[lid, pid])));
                }
            }
        }
        out
    }
}

/// The line a→b runs along one of a pad's axes (the pad turned `angle` degrees counter-clockwise) through its centre:
/// exact for a pad turned by a multiple of 45 degrees.
pub fn on_axis_through(a: (Nm, Nm), b: (Nm, Nm), c: (Nm, Nm), angle: f64) -> bool {
    let (dx, dy) = (i128::from(b.0 - a.0), i128::from(b.1 - a.1));
    let through = dx * i128::from(c.1 - a.1) - dy * i128::from(c.0 - a.0) == 0;
    if !through {
        return false;
    }
    let r = angle.rem_euclid(90.0);
    if r.abs() < 1e-9 || (r - 90.0).abs() < 1e-9 {
        return dx == 0 || dy == 0;
    }
    if (r - 45.0).abs() < 1e-9 {
        return dx.abs() == dy.abs();
    }
    // Any other turn: its axes in floating point (no octile leg is along them; a declared direction may be).
    let t = angle.to_radians();
    let len = ((dx * dx + dy * dy) as f64).sqrt();
    [(t.cos(), -t.sin()), (t.sin(), t.cos())].iter().any(|(ux, uy)| ((dx as f64) * uy - (dy as f64) * ux).abs() / len < 1e-9)
}
