//! The board as the judge sees it (docs/rust-architecture.md §24.4): every placed pad and every piece of the AI's
//! copper as an item with its net, layers, exact shapes in nm, hole and link, in one bins index per copper layer and
//! one for holes. Items are never moved: an edit removes items and adds others, and an item's id stays its own.

use crate::numbers::Numbers;
use pcbc_geom::{Bins, Shape};
use pcbc_model::copper::{Track, ViaDecl};
use pcbc_model::geom::Convex;
use pcbc_model::layout::{mm_text, Nm, Rect};
use pcbc_model::placed::{PlacedBoard, PlacedPad};
use pcbc_model::{Fact, Span};
use std::collections::{BTreeMap, BTreeSet};

pub type ItemId = usize;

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
    /// A placed pad (an index into the placed board's pads).
    Pad(usize),
    /// One leg of a resolved track.
    Leg { track: usize, leg: usize },
    /// A resolved via.
    Via(usize),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub what: What,
    pub net: Option<String>,
    /// Copper layer indices, as a bit set.
    pub layers: u64,
    /// The copper, as exact shapes (several for a pad of several pieces; none for a bare hole).
    pub copper: Vec<Shape>,
    pub hole: Option<Hole>,
    /// The compiled link the copper is (`Numbers::links`), when written and known.
    pub link: Option<usize>,
    /// The shapes are the copper exactly (else a superset: its gaps are lower bounds).
    pub exact: bool,
    pub bbox: Rect,
}

impl Item {
    pub fn on(&self, layer: usize) -> bool {
        self.layers & (1 << layer) != 0
    }

    pub fn is_copper_decision(&self) -> bool {
        !matches!(self.what, What::Pad(_))
    }
}

/// A Track as the judge lays it: its width resolved and its layer and link found.
#[derive(Clone, Debug, PartialEq)]
pub struct RTrack {
    pub id: String,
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
    pub link: Option<usize>,
    pub at: Span,
}

/// The copper decisions, resolved against the numbers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Copper {
    pub tracks: Vec<RTrack>,
    pub vias: Vec<RVia>,
}

fn half(w: Nm) -> Nm {
    (w + 1) / 2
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

fn bbox_of(copper: &[Shape], hole: &Option<Hole>) -> Rect {
    copper
        .iter()
        .map(Shape::bbox)
        .chain(hole.iter().map(|h| h.shape.bbox()))
        .reduce(|a, b| a.union(&b))
        .unwrap_or(Rect::new(0, 0, 0, 0))
}

/// The items of the scene, the index, and each net's items.
#[derive(Clone, Debug)]
pub struct Scene {
    pub board: PlacedBoard,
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
    /// The placed pads as items; no copper yet. `cell` is the index's bin (an engine parameter).
    pub fn new(board: &PlacedBoard, n: &Numbers, cell: Nm) -> Scene {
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
        let layers = p.layers.iter().filter_map(|l| n.layer(l)).fold(0u64, |m, i| m | (1 << i));
        Item { what: What::Pad(k), net: p.net.clone(), layers, bbox: bbox_of(&copper, &hole), copper, hole, link: None, exact }
    }

    /// Index an item; its id.
    pub fn insert(&mut self, item: Item) -> ItemId {
        let id = self.items.len();
        for (l, bins) in self.layers.iter_mut().enumerate() {
            if item.on(l) && !item.copper.is_empty() {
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

    /// An item's name in a fact: `REF.PAD`, `TRACK-ID leg k`, `VIA-ID`.
    pub fn name(&self, id: ItemId) -> String {
        match self.item(id).map(|i| &i.what) {
            Some(What::Pad(k)) => self.board.pads[*k].name(),
            Some(What::Leg { track, leg }) => format!("{} leg {}", self.copper.tracks[*track].id, leg + 1),
            Some(What::Via(v)) => self.copper.vias[*v].id.clone(),
            None => format!("#{id}"),
        }
    }

    /// The copper line an item came from: its id and its core line.
    pub fn line(&self, id: ItemId) -> Option<(String, Span)> {
        match self.item(id).map(|i| &i.what) {
            Some(What::Leg { track, .. }) => Some((self.copper.tracks[*track].id.clone(), self.copper.tracks[*track].at.clone())),
            Some(What::Via(v)) => Some((self.copper.vias[*v].id.clone(), self.copper.vias[*v].at.clone())),
            _ => None,
        }
    }

    /// Add a resolved track: one item per leg. Its item ids.
    pub fn add_track(&mut self, t: RTrack) -> Vec<ItemId> {
        let k = self.copper.tracks.len();
        let layers = 1u64 << t.layer;
        let r = half(t.width);
        let mut ids = Vec::new();
        for leg in 0..t.pts.len().saturating_sub(1) {
            let shape = Shape::seg(t.pts[leg], t.pts[leg + 1], r);
            let copper = vec![shape];
            let item = Item {
                what: What::Leg { track: k, leg },
                net: Some(t.net.clone()),
                layers,
                bbox: bbox_of(&copper, &None),
                copper,
                hole: None,
                link: t.link,
                exact: t.width % 2 == 0,
            };
            ids.push(self.insert(item));
        }
        self.by_id.entry(t.id.clone()).or_default().extend(ids.iter().copied());
        self.copper.tracks.push(t);
        ids
    }

    /// Add a resolved via: one item on every copper layer, with its hole.
    pub fn add_via(&mut self, v: RVia, layers: usize) -> ItemId {
        let k = self.copper.vias.len();
        let copper = vec![Shape::point(v.at_nm, half(v.diameter))];
        let hole = Some(Hole { shape: Shape::point(v.at_nm, half(v.drill)), kind: HoleKind::Via });
        let item = Item {
            what: What::Via(k),
            net: Some(v.net.clone()),
            layers: (0..layers).fold(0u64, |m, i| m | (1 << i)),
            bbox: bbox_of(&copper, &hole),
            copper,
            hole,
            link: v.link,
            exact: v.diameter % 2 == 0 && v.drill % 2 == 0,
        };
        let id = self.insert(item);
        self.by_id.entry(v.id.clone()).or_default().push(id);
        self.copper.vias.push(v);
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
                    format!("{what}: its drill {} mm is not inside its land {} mm; the via is not laid", mm_text(drill), mm_text(diameter)),
                )
                .at(Some(v.at.clone())),
            );
            continue;
        }
        out.vias.push(RVia { id: v.id.clone(), net: v.net.clone(), at_nm: v.at_nm, drill, diameter, link, at: v.at.clone() });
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
