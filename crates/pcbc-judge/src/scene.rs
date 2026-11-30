//! The board as the judge sees it (docs/rust-architecture.md §24.4, §25.5): every pad, every piece of copper (a track's
//! legs, a via, an arc track, a saved fill's island, a copper drawing) as an item with its net, layers, exact shapes
//! in nm (or a region read even-odd), hole and links, in one bins index per copper layer and one for holes. Items are
//! never moved: an edit removes items and adds others, and an item's id stays its own.

use crate::board::{half, Board};
use crate::numbers::Numbers;
use pcbc_geom::{arc, Bins, Polygon, Shape};
use pcbc_model::copper::{Track, ViaDecl};
use pcbc_model::geom::Convex;
use pcbc_model::layout::{mm_text, Nm, Rect};
use pcbc_model::placed::PlacedPad;
use pcbc_model::{Fact, Span};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub type ItemId = usize;

/// The links (indices into `Numbers::links`) a piece of copper carries: one when written or inferred alone, several
/// when one piece carries two links' current (`judge.junction`), none for the net's off-path copper.
pub type Links = BTreeSet<usize>;

/// What a hole is, which sets the fab number it keeps from copper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleKind {
    Via,
    Pth,
    Npth,
}

#[derive(Clone, Debug)]
pub struct Hole {
    pub shape: Shape,
    pub kind: HoleKind,
}

/// What an item is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// A placed pad (an index into the board's pads).
    Pad(usize),
    /// One leg of a resolved track.
    Leg { track: usize, leg: usize },
    /// A resolved via.
    Via(usize),
    /// An arc track.
    Arc(usize),
    /// One island of a saved zone fill (an index into the board's fills).
    Fill(usize),
    /// Copper drawn on a copper layer (an index into the board's drawings).
    Drawing(usize),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub what: What,
    pub net: Option<String>,
    /// Copper layer indices, as a bit set.
    pub layers: u64,
    /// The copper, as exact shapes (several for a pad of several pieces; none for a bare hole or a fill).
    pub copper: Vec<Shape>,
    /// The copper as a region (a fill's island, a filled drawing).
    pub area: Option<Arc<Polygon>>,
    /// Shapes held by the copper, when `copper` is a superset of it (an arc's chords): what touches is joined by
    /// these, so a join is never false.
    pub join: Option<Vec<Shape>>,
    pub hole: Option<Hole>,
    /// The compiled links the copper carries (`Numbers::links`): written on pcbc's own copper, inferred on a board
    /// a model edited (`crate::links`).
    pub links: Links,
    /// The shapes are the copper exactly (else a superset: its gaps are lower bounds).
    pub exact: bool,
    pub bbox: Rect,
}

impl Item {
    pub fn on(&self, layer: usize) -> bool {
        self.layers & (1 << layer) != 0
    }

    /// A decision of the copper's author: a track's leg, an arc or a via (a pad is the part's, a fill KiCad's).
    pub fn is_copper_decision(&self) -> bool {
        matches!(self.what, What::Leg { .. } | What::Via(_) | What::Arc(_))
    }

    pub fn has_copper(&self) -> bool {
        !self.copper.is_empty() || self.area.is_some()
    }

    /// The one link it carries, when it carries exactly one.
    pub fn link(&self) -> Option<usize> {
        match self.links.len() {
            1 => self.links.first().copied(),
            _ => None,
        }
    }

    fn joining(&self) -> &[Shape] {
        self.join.as_deref().unwrap_or(&self.copper)
    }

    /// The two items' copper shares a point (on any layer: the caller asks for a shared one), read by the shapes that
    /// join.
    pub fn touches(&self, o: &Item) -> bool {
        let (a, b) = (self.joining(), o.joining());
        a.iter().any(|x| b.iter().any(|y| x.touches(y)))
            || self
                .area
                .as_ref()
                .is_some_and(|r| b.iter().any(|y| r.touches(y)) || o.area.as_ref().is_some_and(|q| r.touches_region(q)))
            || o.area.as_ref().is_some_and(|r| a.iter().any(|x| r.touches(x)))
    }

    /// Some of the copper is nearer `s` than `c` (exact).
    pub fn closer_than(&self, s: &Shape, c: Nm) -> bool {
        self.copper.iter().any(|x| x.gap_cmp(s, c) == Ordering::Less)
            || self.area.as_ref().is_some_and(|r| r.gap_cmp(s, c) == Ordering::Less)
    }

    /// The least gap from the copper to `s`, nm (a report).
    pub fn gap_to(&self, s: &Shape) -> f64 {
        let shapes = self.copper.iter().map(|x| x.gap(s)).fold(f64::INFINITY, f64::min);
        self.area.as_ref().map_or(shapes, |r| shapes.min(r.gap(s)))
    }

    /// Some of the two items' copper is nearer than `c` (exact). Two regions are never judged against each other by
    /// distance: KiCad fills each one keeping its clearance from the other's copper, which the shapes stand for.
    pub fn closer(&self, o: &Item, c: Nm) -> bool {
        self.copper.iter().any(|s| o.closer_than(s, c))
            || o.copper.iter().any(|s| self.area.as_ref().is_some_and(|r| r.gap_cmp(s, c) == Ordering::Less))
    }

    /// The least gap between the two items' copper, nm (a report).
    pub fn gap(&self, o: &Item) -> f64 {
        let a = self.copper.iter().map(|s| o.gap_to(s)).fold(f64::INFINITY, f64::min);
        let b = self
            .area
            .as_ref()
            .map_or(f64::INFINITY, |r| o.copper.iter().map(|s| r.gap(s)).fold(f64::INFINITY, f64::min));
        a.min(b)
    }
}

/// A Track as the judge lays it: its width resolved and its layer and link found.
#[derive(Clone, Debug, PartialEq)]
pub struct RTrack {
    pub id: String,
    /// Its net (the empty name is no net, as KiCad names it).
    pub net: String,
    pub layer: usize,
    pub width: Nm,
    /// The width was written on the line (else the compiled one, or the fab's floor).
    pub written: bool,
    pub pts: Vec<(Nm, Nm)>,
    pub link: Option<usize>,
    pub at: Span,
}

/// A Via as the judge lays it.
#[derive(Clone, Debug, PartialEq)]
pub struct RVia {
    pub id: String,
    pub net: String,
    pub at_nm: (Nm, Nm),
    pub drill: Nm,
    pub diameter: Nm,
    /// Its first and last copper layer (indices, top first).
    pub layers: (usize, usize),
    pub link: Option<usize>,
    pub at: Span,
}

/// An arc track, as KiCad states it.
#[derive(Clone, Debug, PartialEq)]
pub struct RArc {
    pub id: String,
    pub net: String,
    pub layer: usize,
    pub width: Nm,
    pub start: (Nm, Nm),
    pub mid: (Nm, Nm),
    pub end: (Nm, Nm),
    pub link: Option<usize>,
    pub at: Span,
}

/// The copper decisions, resolved against the numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copper {
    pub tracks: Vec<RTrack>,
    pub vias: Vec<RVia>,
    pub arcs: Vec<RArc>,
}

/// A frame coordinate in mm to nm, and whether it was a whole nanometre.
fn to_nm(v: f64) -> (Nm, bool) {
    let x = v * 1e6;
    let r = x.round();
    (r as Nm, (x - r).abs() < 1e-3)
}

/// A pad's piece (mm) as an exact shape: corners rounded to the nm, the radius grown by 1 nm where any was not whole,
/// so the shape holds the copper.
fn shape_of(c: &Convex) -> (Shape, bool) {
    let mut exact = true;
    let pts: Vec<(Nm, Nm)> = c
        .pts
        .iter()
        .map(|p| {
            let ((x, ex), (y, ey)) = (to_nm(p.0), to_nm(p.1));
            exact &= ex && ey;
            (x, y)
        })
        .collect();
    let rr = c.r * 1e6;
    let mut r = rr.ceil() as Nm;
    exact &= (rr - rr.round()).abs() < 1e-3;
    if !exact {
        r += 1;
    }
    let shape = match pts.len() {
        1 => Shape::point(pts[0], r),
        2 => Shape::seg(pts[0], pts[1], r),
        _ => Shape::poly(pts, r),
    };
    (shape, exact)
}

/// A pad's hole: a round one is a point swept by its radius, an oval one its long axis swept by half its width,
/// turned with the pad.
fn hole_of(h: &pcbc_model::placed::PlacedHole) -> (Shape, bool) {
    let (w, ht) = h.size;
    let (cx, cy) = h.at;
    if (w - ht).abs() < 1e-9 {
        let c = Convex::new(vec![(cx, cy)], w / 2.0);
        return shape_of(&c);
    }
    let (len, r, along_x) = if w > ht { (w - ht, ht / 2.0, true) } else { (ht - w, w / 2.0, false) };
    // KiCad turns counter-clockwise on screen, y down: the pad's x axis is (cos a, -sin a), its y axis (sin a, cos a).
    let a = h.angle.to_radians();
    let (ux, uy) = if along_x { (a.cos(), -a.sin()) } else { (a.sin(), a.cos()) };
    let d = len / 2.0;
    shape_of(&Convex::new(vec![(cx - ux * d, cy - uy * d), (cx + ux * d, cy + uy * d)], r))
}

fn bbox_of(copper: &[Shape], area: &Option<Arc<Polygon>>, hole: &Option<Hole>) -> Rect {
    copper
        .iter()
        .map(Shape::bbox)
        .chain(area.iter().map(|r| r.bbox()))
        .chain(hole.iter().map(|h| h.shape.bbox()))
        .reduce(|a, b| a.union(&b))
        .unwrap_or(Rect::new(0, 0, 0, 0))
}

fn layer_bits(layers: impl IntoIterator<Item = usize>) -> u64 {
    layers.into_iter().fold(0u64, |m, i| m | (1 << i))
}

/// The items of the scene, the index, and each net's items.
#[derive(Clone, Debug)]
pub struct Scene {
    pub board: Board,
    pub copper: Copper,
    /// Every item ever added; a removed one is None, so ids stay stable.
    pub items: Vec<Option<Item>>,
    layers: Vec<Bins>,
    holes: Bins,
    pub by_net: BTreeMap<String, BTreeSet<ItemId>>,
    /// The items of each copper line, by its id.
    pub by_id: BTreeMap<String, Vec<ItemId>>,
    /// The pads' item ids, by `REF.PAD`.
    pub pad_item: BTreeMap<String, Vec<ItemId>>,
    /// The largest item radius (copper or hole) seen: part of the search radius.
    pub max_r: Nm,
}

impl Scene {
    /// The board's pads, fills and drawings as items; no tracks or vias yet. `cell` is the index's bin (an engine
    /// parameter).
    pub fn new(board: &Board, n: &Numbers, cell: Nm) -> Scene {
        let mut s = Scene {
            board: board.clone(),
            copper: Copper::default(),
            items: Vec::new(),
            layers: (0..n.copper.len()).map(|_| Bins::with_cell(cell)).collect(),
            holes: Bins::with_cell(cell),
            by_net: BTreeMap::new(),
            by_id: BTreeMap::new(),
            pad_item: BTreeMap::new(),
            max_r: 0,
        };
        for (k, p) in board.pads.iter().enumerate() {
            let item = s.pad_item_of(k, p, n);
            let id = s.insert(item);
            s.pad_item.entry(p.name()).or_default().push(id);
        }
        for (k, f) in board.fills.iter().enumerate() {
            let area = Some(f.region.clone());
            let item = Item {
                what: What::Fill(k),
                net: f.net.clone(),
                layers: layer_bits(n.layer(&f.layer)),
                bbox: bbox_of(&[], &area, &None),
                copper: Vec::new(),
                area,
                join: None,
                hole: None,
                links: Links::new(),
                exact: true,
            };
            s.insert(item);
        }
        for (k, d) in board.drawings.iter().enumerate() {
            let item = Item {
                what: What::Drawing(k),
                net: d.net.clone(),
                layers: layer_bits(n.layer(&d.layer)),
                bbox: bbox_of(&d.shapes, &d.region, &None),
                copper: d.shapes.clone(),
                area: d.region.clone(),
                join: None,
                hole: None,
                links: Links::new(),
                exact: d.exact,
            };
            s.insert(item);
        }
        s
    }

    fn pad_item_of(&self, k: usize, p: &PlacedPad, n: &Numbers) -> Item {
        let mut exact = p.exact;
        let copper: Vec<Shape> = p
            .copper
            .iter()
            .map(|c| {
                let (s, e) = shape_of(c);
                exact &= e;
                s
            })
            .collect();
        let hole = p.hole.as_ref().map(|h| {
            let (shape, e) = hole_of(h);
            exact &= e;
            Hole { shape, kind: if h.plated { HoleKind::Pth } else { HoleKind::Npth } }
        });
        let layers = layer_bits(p.layers.iter().filter_map(|l| n.layer(l)));
        Item {
            what: What::Pad(k),
            net: p.net.clone(),
            layers,
            bbox: bbox_of(&copper, &None, &hole),
            copper,
            area: None,
            join: None,
            hole,
            links: Links::new(),
            exact,
        }
    }

    /// Index an item; its id.
    pub fn insert(&mut self, item: Item) -> ItemId {
        let id = self.items.len();
        for (l, bins) in self.layers.iter_mut().enumerate() {
            if item.on(l) && item.has_copper() {
                bins.insert(id, item.bbox);
            }
        }
        if let Some(h) = &item.hole {
            self.holes.insert(id, h.shape.bbox());
        }
        for s in item.copper.iter().chain(item.hole.iter().map(|h| &h.shape)) {
            self.max_r = self.max_r.max(s.r);
        }
        if let Some(net) = &item.net {
            self.by_net.entry(net.clone()).or_default().insert(id);
        }
        self.items.push(Some(item));
        id
    }

    /// Remove an item (its id stays taken).
    pub fn remove(&mut self, id: ItemId) {
        if let Some(Some(item)) = self.items.get(id) {
            if let Some(net) = &item.net {
                if let Some(set) = self.by_net.get_mut(net) {
                    set.remove(&id);
                }
            }
        }
        if let Some(slot) = self.items.get_mut(id) {
            *slot = None;
        }
    }

    pub fn item(&self, id: ItemId) -> Option<&Item> {
        self.items.get(id).and_then(Option::as_ref)
    }

    /// Set the links an item carries.
    pub fn set_links(&mut self, id: ItemId, links: Links) {
        if let Some(Some(item)) = self.items.get_mut(id) {
            item.links = links;
        }
    }

    /// Items with copper on `layer` whose box shares a point with `r`, live, in id order.
    pub fn near(&self, layer: usize, r: &Rect) -> Vec<ItemId> {
        let mut ids: Vec<ItemId> = self.layers[layer].touching(r).into_iter().map(|(i, _)| i).filter(|i| self.item(*i).is_some()).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Items with a hole whose box shares a point with `r`, live.
    pub fn near_holes(&self, r: &Rect) -> Vec<ItemId> {
        let mut ids: Vec<ItemId> = self.holes.touching(r).into_iter().map(|(i, _)| i).filter(|i| self.item(*i).is_some()).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// An item's name in a fact: `REF.PAD`, `TRACK-ID leg k`, `VIA-ID`, `ARC-ID`, `fill of ZONE on LAYER`, a
    /// drawing's name.
    pub fn name(&self, id: ItemId) -> String {
        match self.item(id).map(|i| &i.what) {
            Some(What::Pad(k)) => self.board.pads[*k].name(),
            Some(What::Leg { track, leg }) => format!("{} leg {}", self.copper.tracks[*track].id, leg + 1),
            Some(What::Via(v)) => self.copper.vias[*v].id.clone(),
            Some(What::Arc(a)) => self.copper.arcs[*a].id.clone(),
            Some(What::Fill(f)) => {
                // Its place among its zone's islands on its layer, as the file lists them.
                let fill = &self.board.fills[*f];
                let same = |x: &&crate::board::Fill| x.zone == fill.zone && x.layer == fill.layer;
                let k = self.board.fills[..*f].iter().filter(same).count();
                let n = self.board.fills.iter().filter(same).count();
                format!("fill of zone {} on {}{}", fill.zone, fill.layer, if n > 1 { format!(" (island {})", k + 1) } else { String::new() })
            }
            Some(What::Drawing(d)) => self.board.drawings[*d].name.clone(),
            None => format!("#{id}"),
        }
    }

    /// The line an item came from: its id and its place.
    pub fn line(&self, id: ItemId) -> Option<(String, Span)> {
        match self.item(id).map(|i| &i.what) {
            Some(What::Leg { track, .. }) => Some((self.copper.tracks[*track].id.clone(), self.copper.tracks[*track].at.clone())),
            Some(What::Via(v)) => Some((self.copper.vias[*v].id.clone(), self.copper.vias[*v].at.clone())),
            Some(What::Arc(a)) => Some((self.copper.arcs[*a].id.clone(), self.copper.arcs[*a].at.clone())),
            Some(What::Fill(f)) => Some((self.board.fills[*f].zone.clone(), self.board.fills[*f].at.clone())),
            Some(What::Drawing(d)) => Some((self.board.drawings[*d].name.clone(), self.board.drawings[*d].at.clone())),
            _ => None,
        }
    }

    /// Add a resolved track: one item per leg. Its item ids.
    pub fn add_track(&mut self, t: RTrack) -> Vec<ItemId> {
        let k = self.copper.tracks.len();
        let layers = 1u64 << t.layer;
        let r = half(t.width);
        let net = (!t.net.is_empty()).then(|| t.net.clone());
        let mut ids = Vec::new();
        for leg in 0..t.pts.len().saturating_sub(1) {
            let copper = vec![Shape::seg(t.pts[leg], t.pts[leg + 1], r)];
            let item = Item {
                what: What::Leg { track: k, leg },
                net: net.clone(),
                layers,
                bbox: bbox_of(&copper, &None, &None),
                copper,
                area: None,
                join: None,
                hole: None,
                links: t.link.into_iter().collect(),
                exact: t.width % 2 == 0,
            };
            ids.push(self.insert(item));
        }
        self.by_id.entry(t.id.clone()).or_default().extend(ids.iter().copied());
        self.copper.tracks.push(t);
        ids
    }

    /// Add a resolved via: one item on every copper layer it spans, with its hole.
    pub fn add_via(&mut self, v: RVia) -> ItemId {
        let k = self.copper.vias.len();
        let copper = vec![Shape::point(v.at_nm, half(v.diameter))];
        let hole = Some(Hole { shape: Shape::point(v.at_nm, half(v.drill)), kind: HoleKind::Via });
        let item = Item {
            what: What::Via(k),
            net: (!v.net.is_empty()).then(|| v.net.clone()),
            layers: layer_bits(v.layers.0..=v.layers.1),
            bbox: bbox_of(&copper, &None, &hole),
            copper,
            area: None,
            join: None,
            hole,
            links: v.link.into_iter().collect(),
            exact: v.diameter % 2 == 0 && v.drill % 2 == 0,
        };
        let id = self.insert(item);
        self.by_id.entry(v.id.clone()).or_default().push(id);
        self.copper.vias.push(v);
        id
    }

    /// Add an arc track: its chords swept a little wider than its copper for clearance, and a little narrower for
    /// joining (`pcbc_geom::arc`).
    pub fn add_arc(&mut self, a: RArc) -> ItemId {
        let k = self.copper.arcs.len();
        let c = arc::chords(a.start, a.mid, a.end);
        let sweep = |r: Nm| -> Vec<Shape> { c.pts.windows(2).map(|w| Shape::seg(w[0], w[1], r)).collect() };
        let copper = sweep(half(a.width) + c.grow);
        let item = Item {
            what: What::Arc(k),
            net: (!a.net.is_empty()).then(|| a.net.clone()),
            layers: 1u64 << a.layer,
            bbox: bbox_of(&copper, &None, &None),
            join: Some(sweep((a.width / 2 - c.grow).max(0))),
            copper,
            area: None,
            hole: None,
            links: a.link.into_iter().collect(),
            exact: false,
        };
        let id = self.insert(item);
        self.by_id.entry(a.id.clone()).or_default().push(id);
        self.copper.arcs.push(a);
        id
    }

    /// Remove a copper line by its id: its item ids (empty when no line has it).
    pub fn remove_line(&mut self, id: &str) -> Vec<ItemId> {
        let ids = self.by_id.remove(id).unwrap_or_default();
        for i in &ids {
            self.remove(*i);
        }
        ids
    }

    /// A placed pad by `REF.PAD` (an index lookup, never a scan).
    pub fn pad(&self, name: &str) -> Option<&PlacedPad> {
        self.pad_item.get(name)?.iter().find_map(|i| match self.item(*i).map(|x| &x.what) {
            Some(What::Pad(k)) => self.board.pads.get(*k),
            _ => None,
        })
    }

    /// The live pads on a net.
    pub fn pads_on(&self, net: &str) -> Vec<ItemId> {
        self.by_net.get(net).into_iter().flatten().copied().filter(|i| matches!(self.item(*i).map(|x| &x.what), Some(What::Pad(_)))).collect()
    }
}

/// Resolve the core's copper against the numbers: a line naming no net of the board, a layer the profile has not, or a
/// link whose width compile does not derive with no width written is refused (a fact at its line, the copper not laid);
/// an unknown link is laid as off-path copper with its fact.
pub fn resolve(tracks: &[Track], vias: &[ViaDecl], nets: &BTreeSet<String>, n: &Numbers) -> (Copper, Vec<Fact>) {
    let mut out = Copper::default();
    let mut facts = Vec::new();
    let link_of = |net: &str, key: &Option<pcbc_model::copper::LinkKey>, what: &str, at: &Span, facts: &mut Vec<Fact>| -> Option<usize> {
        let key = key.as_ref()?;
        match n.link(net, key) {
            Ok(i) => Some(i),
            Err(count) => {
                let known: Vec<String> = n.links.iter().filter(|l| l.net == net).map(|l| l.key.to_string()).collect();
                facts.push(
                    Fact::error(
                        "copper.link",
                        if count == 0 {
                            format!(
                                "{what}: link={key} is no compiled link of {net} (its links: {}); the copper is judged as the net's off-path copper",
                                if known.is_empty() { "none".to_string() } else { known.join(", ") }
                            )
                        } else {
                            format!("{what}: link={key} names {count} compiled links of {net} (two Paths share it); the copper is judged as off-path copper")
                        },
                    )
                    .at(Some(at.clone())),
                );
                None
            }
        }
    };
    for t in tracks {
        let what = format!("Track({:?}, id={:?})", t.net, t.id);
        if !nets.contains(&t.net) {
            facts.push(Fact::error("copper.net", format!("{what}: {} is no net of the board; the copper is not laid", t.net)).at(Some(t.at.clone())));
            continue;
        }
        let Some(layer) = n.layer(&t.layer) else {
            facts.push(
                Fact::error(
                    "copper.layer",
                    format!("{what}: layer={:?} is no copper layer of the fab profile ({}); the copper is not laid", t.layer, n.copper.join(", ")),
                )
                .at(Some(t.at.clone())),
            );
            continue;
        };
        let link = link_of(&t.net, &t.link, &what, &t.at, &mut facts);
        let width = match (t.width, link) {
            (Some(w), _) => Some(w),
            (None, Some(l)) => match n.links[l].widths.get(&t.layer) {
                Some(w) => w.nominal,
                // A layer the link may not run on: laid at the fab's floor and judged (judge.layer).
                None => Some(n.fab.track_min),
            },
            (None, None) => Some(n.fab.track_min),
        };
        let Some(width) = width else {
            let why = link.and_then(|l| n.links[l].widths.get(&t.layer)).map(|w| w.why.clone()).unwrap_or_default();
            facts.push(
                Fact::error(
                    "copper.width_unknown",
                    format!("{what}: no width= and link {}'s width on {} is not derived ({why}); the copper is not laid", n.links[link.unwrap_or(0)].key, t.layer),
                )
                .at(Some(t.at.clone())),
            );
            continue;
        };
        out.tracks.push(RTrack { id: t.id.clone(), net: t.net.clone(), layer, width, written: t.width.is_some(), pts: t.pts.clone(), link, at: t.at.clone() });
    }
    for v in vias {
        let what = format!("Via({:?}, id={:?})", v.net, v.id);
        if !nets.contains(&v.net) {
            facts.push(Fact::error("copper.net", format!("{what}: {} is no net of the board; the via is not laid", v.net)).at(Some(v.at.clone())));
            continue;
        }
        let link = link_of(&v.net, &v.link, &what, &v.at, &mut facts);
        let (drill, diameter) = (v.drill.unwrap_or(n.fab.via_drill), v.diameter.unwrap_or(n.fab.via_diameter));
        if drill >= diameter {
            facts.push(
                Fact::error(
                    "copper.via",
                    format!(
                        "{what}: its drill {} mm is not inside its land {} mm; the via is not laid",
                        mm_text(drill),
                        mm_text(diameter)
                    ),
                )
                .at(Some(v.at.clone())),
            );
            continue;
        }
        out.vias.push(RVia {
            id: v.id.clone(),
            net: v.net.clone(),
            at_nm: v.at_nm,
            drill,
            diameter,
            layers: (0, n.copper.len().saturating_sub(1)),
            link,
            at: v.at.clone(),
        });
    }
    (out, facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_pads_corners_are_rounded_outward() {
        let c = Convex::rect(1.0, 1.0, 0.0).placed(30.0, (0.0, 0.0));
        let (s, exact) = shape_of(&c);
        assert!(!exact && s.r == 1);
        let (s2, exact2) = shape_of(&Convex::rect(1.0, 0.5, 0.0).placed(0.0, (2.0, 3.0)));
        assert!(exact2 && s2.r == 0 && s2.core.points()[0] == (1_500_000, 2_750_000));
    }

    #[test]
    fn an_oval_hole_is_its_axis_swept() {
        let h = pcbc_model::placed::PlacedHole { at: (0.0, 0.0), size: (0.6, 1.2), angle: 90.0, plated: true };
        let (s, exact) = hole_of(&h);
        // Long along the pad's y axis, turned 90: along the frame's x.
        assert!(exact, "{s:?}");
        assert_eq!(s.r, 300_000);
        let pts = s.core.points();
        assert_eq!((pts[0].1, pts[1].1), (0, 0));
        assert_eq!((pts[1].0 - pts[0].0).abs(), 600_000);
    }
}
