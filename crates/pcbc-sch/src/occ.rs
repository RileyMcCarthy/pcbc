//! What is already drawn, indexed by a coarse grid of cells so a test touches only its neighbours (no all-pairs loop:
//! a sheet of 250 symbols lays out in the same time per symbol as one of 10). Every candidate the layout tries is
//! tested here, and only a clean one is committed: the hard readability numbers are zero by construction, and the
//! score recomputes them from the written sheet.
//!
//! Two jobs. **Connectivity**: KiCad joins a wire's ends to pin ends, label anchors, power pins and other wires' ends
//! or interiors, so a new wire may touch only its own net, and only at its ends. **Readability**: every drawn thing
//! is also a box, and a new box may not sit on another.

use crate::geom::{near, overlaps, Pt, Rect, Seg};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A symbol's graphics.
    Body,
    /// A pin's drawn line, from its electrical end to the body.
    PinLine,
    /// A pin's number or name beside its line.
    PinText,
    /// A Reference or Value.
    Field,
    /// A local label's text.
    Label,
    /// A power symbol's or PWR_FLAG's graphic.
    Power,
    /// A power symbol's or PWR_FLAG's name.
    PowerText,
    Wire,
    NoConnect,
    /// Room held for something not drawn yet (a pin's way out: its segment is the wire it holds room for): only its
    /// own net's wires may pass.
    Reserve,
    /// Room held for a pin's name until its node is drawn: nothing may use it.
    NameRoom,
    /// A region's title.
    Title,
}

impl Kind {
    pub fn is_text(self) -> bool {
        matches!(self, Kind::Field | Kind::Label | Kind::PowerText | Kind::PinText | Kind::Title)
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    pub rect: Rect,
    /// A wire's or pin line's segment.
    pub seg: Option<Seg>,
    pub net: Option<u32>,
    /// The sheet symbol it belongs to (a body, a pin line, a field), or `NONE`.
    pub owner: u32,
    pub alive: bool,
}

pub const NONE: u32 = u32::MAX;

/// What sits at a point: its net, its kind, its owner.
pub type PointAt = (u32, PointKind, u32);

/// What sits at a connection point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointKind {
    PinEnd,
    WireEnd,
    Label,
    PowerPin,
    NoConnect,
}

/// The air a text or power symbol keeps from another net's wire or pin line, so it never seems to touch it.
pub const TEXT_AIR: f64 = 0.3;
/// The air a power symbol's name keeps from another net's wire: a grid step, so the name is never read as naming a
/// wire or junction just past its symbol's tip (DS2: a VSS name 0.3 mm over a GND junction read as VSS there).
pub const NAME_AIR: f64 = 1.27;

/// The air a box of `kind` keeps from another net's wire.
pub fn air(kind: Kind) -> f64 {
    match kind {
        Kind::PowerText => NAME_AIR,
        Kind::Label | Kind::Power | Kind::Field => TEXT_AIR,
        _ => 0.0,
    }
}

fn cells(r: &Rect) -> impl Iterator<Item = (i64, i64)> {
    crate::bins::cells(&r.grow(0.1))
}

fn pkey(p: Pt) -> (i64, i64) {
    ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64)
}

#[derive(Default, Clone)]
pub struct Occ {
    pub items: Vec<Item>,
    grid: HashMap<(i64, i64), Vec<u32>>,
    points: HashMap<(i64, i64), Vec<PointAt>>,
    /// What changed since the start, so a candidate can be taken back whole.
    log: Vec<Change>,
}

#[derive(Clone)]
enum Change {
    Cell((i64, i64)),
    Point((i64, i64)),
    Removed(u32),
    PointRemoved((i64, i64), usize, PointAt),
}

/// A point in the log: `rollback` takes back everything after it.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    items: usize,
    log: usize,
}

impl Occ {
    pub fn mark(&self) -> Mark {
        Mark { items: self.items.len(), log: self.log.len() }
    }

    /// Take back everything added or removed since `m`.
    pub fn rollback(&mut self, m: Mark) {
        while self.log.len() > m.log {
            match self.log.pop() {
                Some(Change::Cell(c)) => {
                    if let Some(v) = self.grid.get_mut(&c) {
                        v.pop();
                    }
                }
                Some(Change::Point(k)) => {
                    if let Some(v) = self.points.get_mut(&k) {
                        v.pop();
                    }
                }
                Some(Change::Removed(id)) => self.items[id as usize].alive = true,
                Some(Change::PointRemoved(k, i, e)) => {
                    let v = self.points.entry(k).or_default();
                    v.insert(i.min(v.len()), e);
                }
                None => {}
            }
        }
        self.items.truncate(m.items);
    }

    pub fn add(&mut self, kind: Kind, rect: Rect, seg: Option<Seg>, net: Option<u32>, owner: u32) -> u32 {
        let id = self.items.len() as u32;
        for c in cells(&rect) {
            self.grid.entry(c).or_default().push(id);
            self.log.push(Change::Cell(c));
        }
        self.items.push(Item { kind, rect, seg, net, owner, alive: true });
        id
    }

    pub fn add_seg(&mut self, kind: Kind, seg: Seg, net: Option<u32>, owner: u32) -> u32 {
        self.add(kind, seg.bounds(), Some(seg), net, owner)
    }

    pub fn remove(&mut self, id: u32) {
        if let Some(i) = self.items.get_mut(id as usize) {
            if i.alive {
                i.alive = false;
                self.log.push(Change::Removed(id));
            }
        }
    }

    pub fn add_point(&mut self, p: Pt, net: u32, kind: PointKind, owner: u32) {
        let k = pkey(p);
        self.points.entry(k).or_default().push((net, kind, owner));
        self.log.push(Change::Point(k));
    }

    /// Take one thing of `net` and `kind` off the point `p` (undone by `rollback`).
    pub fn remove_point(&mut self, p: Pt, net: u32, kind: PointKind) {
        let k = pkey(p);
        if let Some(v) = self.points.get_mut(&k) {
            if let Some(i) = v.iter().position(|e| e.0 == net && e.1 == kind) {
                let e = v.remove(i);
                self.log.push(Change::PointRemoved(k, i, e));
            }
        }
    }

    /// What sits at a point (within the file's precision).
    pub fn at_point(&self, p: Pt) -> Vec<PointAt> {
        let (kx, ky) = pkey(p);
        let mut out = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(v) = self.points.get(&(kx + dx, ky + dy)) {
                    out.extend(v.iter().copied());
                }
            }
        }
        out
    }

    /// Live items whose box shares a cell with `r`, each once.
    pub fn near(&self, r: &Rect) -> Vec<&Item> {
        self.near_ids(r).into_iter().map(|i| &self.items[i as usize]).collect()
    }

    /// The ids of the live items whose box shares a cell with `r`, ascending, each once.
    pub fn near_ids(&self, r: &Rect) -> Vec<u32> {
        let mut ids: Vec<u32> = cells(r).filter_map(|c| self.grid.get(&c)).flatten().copied().collect();
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&i| self.items[i as usize].alive);
        ids
    }

    /// Every point on `seg` (ends included) where something connects, with its net.
    fn points_on(&self, seg: &Seg) -> Vec<(Pt, u32, PointKind)> {
        let r = seg.bounds();
        let mut out = Vec::new();
        let (kx0, ky0) = pkey((r.x0, r.y0));
        let (kx1, ky1) = pkey((r.x1, r.y1));
        if seg.horizontal() {
            // Walk the keys along the segment; points sit on 0.01 mm keys.
            for kx in (kx0 - 1)..=(kx1 + 1) {
                for ky in (ky0 - 1)..=(ky0 + 1) {
                    if let Some(v) = self.points.get(&(kx, ky)) {
                        let p = (kx as f64 / 100.0, ky as f64 / 100.0);
                        if seg.touches(p) {
                            out.extend(v.iter().map(|(n, k, _)| (p, *n, *k)));
                        }
                    }
                }
            }
        } else {
            for ky in (ky0 - 1)..=(ky1 + 1) {
                for kx in (kx0 - 1)..=(kx0 + 1) {
                    if let Some(v) = self.points.get(&(kx, ky)) {
                        let p = (kx as f64 / 100.0, ky as f64 / 100.0);
                        if seg.touches(p) {
                            out.extend(v.iter().map(|(n, k, _)| (p, *n, *k)));
                        }
                    }
                }
            }
        }
        out
    }

    /// A box of `kind` may go here: it overlaps nothing drawn, and no wire or pin line passes through it. `owner`'s
    /// own pin lines may touch its body; a power symbol's or label's own stub (`net`) may end on its edge.
    pub fn rect_clear(&self, r: &Rect, kind: Kind, owner: u32, net: Option<u32>) -> bool {
        for it in self.near(r) {
            match it.kind {
                Kind::Wire | Kind::PinLine => {
                    let Some(s) = it.seg else { continue };
                    if kind == Kind::Body && it.owner == owner && it.kind == Kind::PinLine {
                        continue;
                    }
                    if it.kind == Kind::Wire && kind == Kind::Reserve && it.net.is_some() && it.net == net {
                        continue;
                    }
                    // A text or symbol keeps a little air from another net's wire or pin (it may not seem to touch it).
                    let own = net.is_some() && it.net == net;
                    let probe = if own { *r } else { r.grow(air(kind)) };
                    if s.through(&probe) {
                        return false;
                    }
                }
                Kind::Reserve => {
                    if kind == Kind::Wire && it.net.is_some() && it.net == net {
                        continue;
                    }
                    if overlaps(r, &it.rect) {
                        return false;
                    }
                    // A box keeps from a held way out the air it keeps from the wire that will run there, so the
                    // wire is still clean when it comes (a power name a grid step from it: NAME_AIR).
                    if let Some(s) = it.seg {
                        if it.net != net && s.through(&r.grow(air(kind))) {
                            return false;
                        }
                    }
                }
                _ => {
                    if it.owner == owner && owner != crate::occ::NONE && kind == Kind::Body && it.kind == Kind::PinText
                    {
                        continue;
                    }
                    if overlaps(r, &it.rect) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// A wire of `net` from `seg.a` to `seg.b` may be drawn: it crosses and overlaps no wire, passes through no box,
    /// runs along no pin line, and touches nothing of another net; it touches its own net only where `ends_ok` allows
    /// (each end: a pin end, a wire end or a wire's interior of `net`, or nothing).
    pub fn seg_clear(&self, seg: &Seg, net: u32) -> bool {
        if seg.is_point() {
            return true;
        }
        let pad = seg.padded(0.05);
        for it in self.near(&pad) {
            match it.kind {
                Kind::Wire => {
                    let Some(s) = it.seg else { continue };
                    if s.crosses(seg) || s.collinear_overlap(seg) {
                        return false;
                    }
                    let own = it.net == Some(net);
                    // Ends meeting: a connection, allowed only within the net.
                    let touch = s.touches(seg.a) || s.touches(seg.b) || seg.touches(s.a) || seg.touches(s.b);
                    if touch && !own {
                        return false;
                    }
                    // Our interior over its end: a T made by the other wire, fine in the net only.
                    if own && (seg.interior(s.a) || seg.interior(s.b)) {
                        return false;
                    }
                }
                Kind::PinLine => {
                    let Some(s) = it.seg else { continue };
                    if s.crosses(seg) || s.collinear_overlap(seg) {
                        return false;
                    }
                    // The pin's electrical end is s.a; anything else of the pin line touched is a wire over a pin.
                    for p in [seg.a, seg.b] {
                        if s.touches(p) && !(near(p, s.a) && it.net == Some(net)) {
                            return false;
                        }
                    }
                    if seg.interior(s.a) {
                        return false;
                    }
                }
                Kind::Reserve => {
                    if it.net != Some(net) && seg.through(&it.rect) {
                        return false;
                    }
                }
                _ => {
                    // Keep a little air from another net's text or symbol, as they keep from wires.
                    let own = it.net == Some(net);
                    let r = if own { it.rect } else { it.rect.grow(air(it.kind)) };
                    if seg.through(&r) {
                        return false;
                    }
                }
            }
        }
        for (p, n, k) in self.points_on(seg) {
            let end = near(p, seg.a) || near(p, seg.b);
            if n != net {
                return false;
            }
            if !end && matches!(k, PointKind::PinEnd | PointKind::PowerPin | PointKind::NoConnect | PointKind::Label) {
                return false;
            }
        }
        true
    }

    /// The live items of these kinds, for the score.
    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.alive && i.kind == kind)
    }

    /// The box of everything drawn.
    pub fn bounds(&self) -> Option<Rect> {
        self.items
            .iter()
            .filter(|i| i.alive && !matches!(i.kind, Kind::Reserve | Kind::NameRoom))
            .map(|i| i.rect)
            .reduce(|a, b| a.union(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    #[test]
    fn a_wire_may_not_touch_another_net_or_cross_any_wire() {
        let mut o = Occ::default();
        let w = Seg::new((0.0, 0.0), (10.0, 0.0));
        o.add_seg(Kind::Wire, w, Some(1), NONE);
        o.add_point((0.0, 0.0), 1, PointKind::WireEnd, NONE);
        o.add_point((10.0, 0.0), 1, PointKind::WireEnd, NONE);
        assert!(!o.seg_clear(&Seg::new((5.0, -5.0), (5.0, 5.0)), 2), "a crossing");
        assert!(!o.seg_clear(&Seg::new((5.0, 0.0), (5.0, 5.0)), 2), "a T of another net connects");
        assert!(o.seg_clear(&Seg::new((5.0, 0.0), (5.0, 5.0)), 1), "a T of its own net is a junction");
        assert!(!o.seg_clear(&Seg::new((8.0, 0.0), (12.0, 0.0)), 1), "along its own net's wire is an overlap");
        assert!(o.seg_clear(&Seg::new((10.0, 0.0), (12.0, 0.0)), 1), "end to end continues it");
        o.add(Kind::Field, rect(20.0, -1.0, 24.0, 1.0), None, None, NONE);
        assert!(!o.seg_clear(&Seg::new((15.0, 0.0), (30.0, 0.0)), 1), "through a text");
        assert!(!o.rect_clear(&rect(23.0, 0.0, 26.0, 2.0), Kind::Label, NONE, None));
    }

    #[test]
    fn a_wire_ends_on_a_pin_of_its_net_only_at_the_pins_end() {
        let mut o = Occ::default();
        let pin = Seg::new((0.0, 0.0), (2.54, 0.0));
        o.add_seg(Kind::PinLine, pin, Some(3), 7);
        o.add_point((0.0, 0.0), 3, PointKind::PinEnd, 7);
        assert!(o.seg_clear(&Seg::new((-5.08, 0.0), (0.0, 0.0)), 3));
        assert!(!o.seg_clear(&Seg::new((-5.08, 0.0), (0.0, 0.0)), 4), "another net's pin");
        assert!(!o.seg_clear(&Seg::new((1.27, -2.54), (1.27, 2.54)), 3), "across the pin line");
        assert!(!o.seg_clear(&Seg::new((-5.08, 0.0), (1.27, 0.0)), 3), "along the pin line");
    }

    /// A held way out keeps a box the air the box keeps from the wire that will run there: a power symbol's name
    /// (NAME_AIR) just outside the held band would otherwise leave the wire no clean way when it comes (the waist
    /// board's J_SALEAE.P39: a pull-up's V3V3 name beside its held row left ADS_RESET split).
    #[test]
    fn a_held_way_out_keeps_the_air_of_the_wire_it_holds() {
        let mut o = Occ::default();
        let way = Seg::new((0.0, 0.0), (-20.0, 0.0));
        o.add(Kind::Reserve, way.padded(0.6), Some(way), Some(1), NONE);
        // 0.7 mm below the held wire: outside the band, inside a name's air, outside a label's.
        let near = rect(-10.0, 0.7, -5.0, 2.0);
        assert!(!o.rect_clear(&near, Kind::PowerText, NONE, Some(2)), "a power name keeps NAME_AIR from the wire");
        assert!(o.rect_clear(&near, Kind::Label, NONE, Some(2)), "a label keeps TEXT_AIR");
        assert!(o.rect_clear(&near, Kind::PowerText, NONE, Some(1)), "its own net's name may stand beside it");
        // Once the wire is drawn there, the same name would not be clean beside it either.
        let mut w = Occ::default();
        w.add_seg(Kind::Wire, way, Some(1), NONE);
        assert!(!w.rect_clear(&near, Kind::PowerText, NONE, Some(2)));
    }

    /// A power symbol's name keeps a grid step (NAME_AIR, 1.27 mm) from another net's wire, a label only TEXT_AIR:
    /// the owner kept this spacing on 2026-11-01 although it costs node an A3 sheet (DS2: a VSS name 0.3 mm over a GND
    /// junction read as naming it).
    #[test]
    fn a_power_name_keeps_a_grid_step_from_another_nets_wire() {
        let mut o = Occ::default();
        o.add_seg(Kind::Wire, Seg::new((0.0, 0.0), (20.0, 0.0)), Some(1), NONE);
        for (gap, name_clean) in [(0.5, false), (1.2, false), (1.3, true)] {
            let r = rect(5.0, gap, 9.0, gap + 1.6);
            assert_eq!(o.rect_clear(&r, Kind::PowerText, NONE, Some(2)), name_clean, "a power name {gap} mm off");
            assert!(o.rect_clear(&r, Kind::Label, NONE, Some(2)), "a label {gap} mm off");
        }
    }

    #[test]
    fn a_point_taken_off_comes_back_on_rollback() {
        let mut o = Occ::default();
        o.add_point((1.27, 2.54), 5, PointKind::Label, NONE);
        let m = o.mark();
        o.remove_point((1.27, 2.54), 5, PointKind::Label);
        assert!(o.at_point((1.27, 2.54)).is_empty());
        o.rollback(m);
        assert_eq!(o.at_point((1.27, 2.54)), vec![(5, PointKind::Label, NONE)]);
    }
}
