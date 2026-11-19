//! A region's drawing, in the region's own frame (its lead anchor's origin at (0, 0)).
//!
//! **First clean candidate.** Every object is decided in a fixed order (the region's anchors, each followed by what
//! hangs off it, depth first), by trying candidates in a fixed order and keeping the first one the occupancy index
//! (`occ`) finds clean: nothing is pushed or repaired afterwards, so the hard readability numbers are zero by
//! construction. A node's hangers are drawn in up to three passes: the layout's own (the core's pose and side/gap
//! lines left out), then with those lines, then with the node's name first when its hangers boxed the name in; a pass
//! that is not kept is taken back whole.
//!
//! **Locks.** A pose line is tried as the layout's own candidate at its object's turn, in a pass that applies lines;
//! a field, label or power symbol line is applied once the region is drawn, over what the layout drew (taken back and
//! replaced when the line's spot is clean, else the layout's stands). A line that is not met is `sch.lock_unmet` at
//! its line. So a line copied from gen meets the decision it was copied from and changes nothing: the first pass never
//! sees it, and a name or field never takes part in a candidate.
//!
//! **Room for what comes later.** A hung pin's way out is held (`Kind::Reserve`) until its node is drawn; a series
//! part is placed only where its far node can be named, and that name's room (`Kind::NameRoom`) is held until the node
//! is drawn; a part with no clean place near its node goes under the region's drawing, named at both ends.
//!
//! **What hangs where.** Each anchor's pins, in pin order, are nodes. A two-pin part on a node's signal net hangs off
//! it; its other pin is a node in turn (a passive unit: R6 off J2.3, C7 and C8 off R6.2). A part on supplies only (a
//! decoupling bank) hangs off the node a `Path()` names beside it, else the first node on its rail. A part reached by
//! no node is an anchor of its own. Off a node the hangers drop across its wire (a resistor to a rail, a capacitor
//! to ground), one tap after another out from the pin, and a series part with its own hangers continues the wire in
//! line. A wire is drawn only where it is clean and within the net's wire limit; otherwise the two ends are named.
//!
//! **Names.** Every connected group of a net carries its name: a label on its wire or at the end of a stub off one of
//! its pins (a signal), a power symbol at the end of a stub (a supply), a no-connect mark (an unbound pin). A stub is
//! straight; where no straight stub has room (outside a candidate only), it turns once across to free room (an L).

use crate::font::{self, HJust};
use crate::geom::{add, overlaps, q, rect, side_from, step, translate, Orient, Pt, Rect, Seg};
use crate::locks::{Locks, Relation};
use crate::net::{Board, Kind as NetKind, Sym};
use crate::occ::{Kind, Occ, PointKind, NONE, TEXT_AIR};
use crate::regions::Region;
use pcbc_model::sch::{FieldName, Mirror, Side, Turn};
use pcbc_model::{Fact, Span};
use std::collections::{BTreeMap, BTreeSet};

pub const G: f64 = pcbc_model::sch::GRID_MM;
const PITCH: f64 = 2.54;
/// How far out a hanger may go from its node before it is drawn free and named at both ends.
const MAX_REACH: f64 = 60.96;
/// How many grid pitches past the group's own wire a name's stub may run (its fact names the length); a turned stub's
/// each leg as far.
const STUB_STEPS: usize = 12;
/// The clearance kept between two bodies (a grid step).
const BODY_GAP: f64 = 1.27;
/// How many grid rows under a region's drawing a part with no clean place near its node may go down.
const ROWS_BELOW: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpot {
    pub at: Pt,
    pub vertical: bool,
    pub just: HJust,
    pub hide: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub at: Pt,
    pub orient: Orient,
    pub texts: [TextSpot; 2],
}

/// Where a label or power symbol stands: at the end of a stub off a pin (straight, or turned once), or on its group's
/// wire.
#[derive(Clone, Debug, PartialEq)]
pub enum Port {
    Stub { sym: usize, pin: usize, side: Side, stub: f64, turn: Option<Turn> },
    Wire { sym: usize, pin: usize, offset: Pt },
}

/// A name's wire from a point: `len` mm toward `side`, then, when it turns, `turn.mm` toward `turn.side` (an L).
#[derive(Clone, Copy, Debug)]
struct Stub {
    from: Pt,
    side: Side,
    len: f64,
    turn: Option<Turn>,
}

impl Stub {
    fn straight(from: Pt, side: Side, len: f64) -> Stub {
        Stub { from, side, len, turn: None }
    }

    /// Where the first leg ends.
    fn corner(&self) -> Pt {
        q(step(self.from, self.side, self.len))
    }

    /// Where the name stands.
    fn end(&self) -> Pt {
        match self.turn {
            Some(t) => q(step(self.corner(), t.side, t.mm)),
            None => self.corner(),
        }
    }
}

/// What a label or power symbol put in the occupancy index, so a lock line can take it back whole.
#[derive(Clone, Debug, Default)]
pub struct Made {
    pub ids: Vec<u32>,
    pub point: Option<(Pt, PointKind)>,
    /// Its stub's wires (from the pin out) and their occupancy ids, when it drew any.
    pub wires: Vec<(Seg, u32)>,
}

#[derive(Clone, Debug)]
pub struct LabelOut {
    pub net: u32,
    pub at: Pt,
    pub runs: Side,
    pub port: Port,
    pub locked: Option<u32>,
    pub made: Made,
}

#[derive(Clone, Debug)]
pub struct PowerOut {
    pub net: u32,
    pub at: Pt,
    pub points: Side,
    pub lib: usize,
    pub flag: bool,
    /// A ground symbol (it points down at rotation 0).
    pub ground: bool,
    /// Drawn only to carry the net's PWR_FLAG (no pin had room for one): not a lock line.
    pub island: bool,
    pub port: Port,
    pub locked: Option<u32>,
    pub made: Made,
}

impl PowerOut {
    /// KiCad's rotation of the symbol: a ground points down at 0, a supply and a flag up.
    pub fn rotate(&self) -> u32 {
        power_rotate(self.points, self.ground)
    }
}

/// How each symbol came to be where it is, for gen's comment.
#[derive(Clone, Debug, PartialEq)]
pub enum How {
    Anchor,
    Below(usize),
    Hang { parent: usize, pin: usize, own: usize },
    Free { parent: usize, pin: usize, own: usize },
}

#[derive(Default)]
pub struct Drawing {
    pub placed: BTreeMap<usize, Placed>,
    pub order: Vec<usize>,
    pub how: BTreeMap<usize, How>,
    pub wires: Vec<(Seg, u32)>,
    pub labels: Vec<LabelOut>,
    pub powers: Vec<PowerOut>,
    pub ncs: Vec<Pt>,
    pub occ: Occ,
    pub facts: Vec<Fact>,
    /// The box of what was drawn (pre-held locked poses excluded until drawn).
    pub drawn: Option<Rect>,
}

pub fn power_rotate(points: Side, ground: bool) -> u32 {
    if ground {
        match points {
            Side::Bottom => 0,
            Side::Right => 90,
            Side::Top => 180,
            Side::Left => 270,
        }
    } else {
        match points {
            Side::Top => 0,
            Side::Left => 90,
            Side::Bottom => 180,
            Side::Right => 270,
        }
    }
}

/// A power symbol's (or flag's) drawn graphic and the box of its name, standing at `at` and pointing to `points`.
pub fn power_boxes(at: Pt, points: Side, name: &str, ground: bool, flag: bool) -> (Rect, Rect, Pt) {
    let half = if flag {
        1.016
    } else if ground {
        1.27
    } else {
        0.762
    };
    let tip = step(at, points, PITCH);
    let graphic = match points {
        Side::Left | Side::Right => rect(at.0, at.1 - half, tip.0, at.1 + half),
        Side::Top | Side::Bottom => rect(at.0 - half, at.1, at.0 + half, tip.1),
    };
    let w = font::width(name) + 0.2;
    let centre = match points {
        // KiCad's own field places: GND's name 3.81 below its pin, VCC's 3.556 above, PWR_FLAG's 3.81 above.
        Side::Bottom => step(at, points, 3.81),
        Side::Top => step(at, points, if flag { 3.81 } else { 3.556 }),
        Side::Left | Side::Right => step(at, points, PITCH + 0.5 + w / 2.0),
    };
    let text = font::field_box(name, centre, HJust::Center, false);
    (graphic, text, centre)
}

/// A pin's place on the sheet.
#[derive(Clone, Copy, Debug)]
pub struct PinGeo {
    pub end: Pt,
    /// Away from the body.
    pub out: Side,
    pub line: Seg,
}

pub fn pin_geo(sym: &Sym, p: usize, at: Pt, o: Orient) -> PinGeo {
    let pin = &sym.pins[p];
    let end = add(at, o.apply(pin.at));
    let toward = o.apply_angle(pin.angle);
    PinGeo { end, out: toward.opposite(), line: Seg::new(end, step(end, toward, pin.length)) }
}

pub fn graphics(sym: &Sym, at: Pt, o: Orient) -> Rect {
    translate(&o.apply_rect(&sym.graphics), at)
}

/// The box of everything a symbol draws but its fields: graphics, pin lines and pin texts.
pub fn body_box(board: &Board, sym: &Sym, at: Pt, o: Orient) -> Rect {
    let mut r = graphics(sym, at, o);
    for t in pin_texts(board, sym, at, o) {
        r = r.union(t);
    }
    for i in 0..sym.pins.len() {
        r = r.union(pin_geo(sym, i, at, o).line.bounds());
    }
    r
}

/// The boxes of a symbol's pin numbers and names as KiCad draws them.
pub fn pin_texts(board: &Board, sym: &Sym, at: Pt, o: Orient) -> Vec<Rect> {
    let def = &board.libs[sym.lib].def;
    let mut out = Vec::new();
    for (i, pin) in sym.pins.iter().enumerate() {
        let g = pin_geo(sym, i, at, o);
        let toward = g.out.opposite();
        let root = g.line.b;
        let horizontal = matches!(g.out, Side::Left | Side::Right);
        let mid = ((g.line.a.0 + root.0) / 2.0, (g.line.a.1 + root.1) / 2.0);
        if !def.pin_numbers_hidden && !pin.number.is_empty() {
            let w = font::width(&pin.number);
            out.push(if horizontal {
                rect(mid.0 - w / 2.0, mid.1 - 1.6, mid.0 + w / 2.0, mid.1 - 0.1)
            } else {
                rect(mid.0 - 1.6, mid.1 - w / 2.0, mid.0 - 0.1, mid.1 + w / 2.0)
            });
        }
        let name = font::drawn(&pin.name);
        if !def.pin_names_hidden && !name.is_empty() && name != "~" {
            let w = font::width(&pin.name);
            if def.pin_name_offset > 0.0 {
                let a = step(root, toward, def.pin_name_offset);
                let b = step(a, toward, w);
                out.push(if horizontal {
                    rect(a.0, a.1 - 0.8, b.0, b.1 + 0.8)
                } else {
                    rect(a.0 - 0.8, a.1, b.0 + 0.8, b.1)
                });
            } else {
                out.push(if horizontal {
                    rect(mid.0 - w / 2.0, mid.1 + 0.1, mid.0 + w / 2.0, mid.1 + 1.6)
                } else {
                    rect(mid.0 + 0.1, mid.1 - w / 2.0, mid.0 + 1.6, mid.1 + w / 2.0)
                });
            }
        }
    }
    out
}

/// A field's box as drawn.
pub fn text_box(text: &str, t: &TextSpot) -> Rect {
    font::field_box(text, t.at, t.just, t.vertical)
}

/// What one region's structure is: its roots in order and what hangs off each node.
#[derive(Debug, Default)]
pub struct Structure {
    /// Roots in placement order, each with the root it stands under (none for the region's lead).
    pub roots: Vec<(usize, Option<usize>)>,
    /// Node (symbol, pin) → hangers (symbol, its pin), in order.
    pub children: BTreeMap<(usize, usize), Vec<(usize, usize)>>,
    pub parent: BTreeMap<usize, (usize, usize, usize)>,
}

fn sig(board: &Board, n: Option<u32>) -> bool {
    n.is_some_and(|n| board.net(n).kind == NetKind::Signal)
}

/// Who hangs off whom, from the netlist, with the core's relation lines applied over it.
///
/// A two-pin part on a signal net hangs off a pin already drawn on that net: of several, the pin whose net has the
/// fewest pins (a bootstrap capacitor off BOOT, not SW), the first drawn of equals; parts reached through other
/// passives follow round by round. A part on supplies only hangs off the pin a `Path()` names beside it, else the
/// first pin drawn on its supply rail, else its ground.
pub fn structure(board: &Board, region: &Region, locks: &Locks, chains: &[Vec<(usize, usize)>]) -> Structure {
    let members: BTreeSet<usize> = region.members.iter().copied().collect();
    let mut st = Structure::default();
    let mut roots: Vec<usize> = region.anchors.clone();
    // A core relation line that hangs an anchor makes it no root.
    roots.retain(|r| !matches!(locks.relation.get(r).map(|x| &x.0), Some(Relation::To { .. })));
    if let Some(a) =
        region.members.iter().copied().find(|m| matches!(locks.relation.get(m).map(|x| &x.0), Some(Relation::Anchor)))
    {
        roots.retain(|&r| r != a);
        roots.insert(0, a);
    }
    let mut attached: BTreeSet<usize> = roots.iter().copied().collect();
    // Pins drawn so far, in the order they became nodes.
    let mut nodes: Vec<(usize, usize)> = Vec::new();
    for &r in &roots {
        for p in 0..board.syms[r].pins.len() {
            nodes.push((r, p));
        }
    }
    let degree = |n: Option<u32>| n.map_or(usize::MAX, |n| board.pins_on[n as usize].len());
    let attach = |st: &mut Structure, nodes: &mut Vec<(usize, usize)>, node: (usize, usize), m: usize, own: usize| {
        // A hanger's own attach pin is its node's net: hang beside it, off the node itself.
        let mut node = node;
        while let Some(&(ps, pp, o)) = st.parent.get(&node.0) {
            if o != node.1 {
                break;
            }
            node = (ps, pp);
        }
        st.children.entry(node).or_default().push((m, own));
        st.parent.insert(m, (node.0, node.1, own));
        for p in 0..board.syms[m].pins.len() {
            if p != own {
                nodes.push((m, p));
            }
        }
    };
    loop {
        let mut changed = false;
        for &m in &region.members {
            if attached.contains(&m) || board.syms[m].pins.len() != 2 {
                continue;
            }
            let mut best: Option<(usize, usize, (usize, usize), usize)> = None;
            for (rank, &(s, p)) in nodes.iter().enumerate() {
                let net = board.syms[s].pins[p].net;
                if !sig(board, net) {
                    continue;
                }
                let Some(own) = board.syms[m].pins.iter().position(|q| q.net == net) else { continue };
                let key = (degree(net), rank);
                if best.is_none_or(|b| (b.0, b.1) > key) {
                    best = Some((key.0, key.1, (s, p), own));
                }
            }
            if let Some((_, _, node, own)) = best {
                attached.insert(m);
                attach(&mut st, &mut nodes, node, m, own);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for &m in &region.members {
        if attached.contains(&m) || board.syms[m].pins.len() != 2 {
            continue;
        }
        let nets: Vec<u32> = board.syms[m].pins.iter().filter_map(|q| q.net).collect();
        // The pin a Path() names beside it: the station next to one of its own, on its net.
        let beside: Option<(usize, usize)> = chains.iter().find_map(|c| {
            c.windows(2).find_map(|w| {
                let (other, mine) = if w[0].0 == m {
                    (w[1], w[0])
                } else if w[1].0 == m {
                    (w[0], w[1])
                } else {
                    return None;
                };
                let net = board.syms[m].pins[mine.1].net;
                (attached.contains(&other.0)
                    && members.contains(&other.0)
                    && board.syms[other.0].pins[other.1].net == net)
                    .then_some(other)
            })
        });
        let rail_first = |kind: NetKind| {
            nodes.iter().copied().find(|&(s, p)| {
                attached.contains(&s)
                    && board.syms[s].pins[p].net.is_some_and(|n| nets.contains(&n) && board.net(n).kind == kind)
            })
        };
        if let Some(node) = beside.or_else(|| rail_first(NetKind::Power)).or_else(|| rail_first(NetKind::Ground)) {
            let net = board.syms[node.0].pins[node.1].net;
            let own = board.syms[m].pins.iter().position(|q| q.net == net).unwrap_or(0);
            attached.insert(m);
            attach(&mut st, &mut nodes, node, m, own);
        }
    }
    // Anything else is a root of its own (under the last one).
    for &m in &region.members {
        if !attached.contains(&m) && !matches!(locks.relation.get(&m).map(|x| &x.0), Some(Relation::To { .. })) {
            attached.insert(m);
            roots.push(m);
        }
    }
    // The core's relation lines, over the netlist's.
    for &m in &region.members {
        match locks.relation.get(&m).map(|x| &x.0) {
            Some(Relation::To { parent, pin, own, .. }) if members.contains(parent) => {
                roots.retain(|&r| r != m);
                // Off a hanger's own attach pin is off its node (beside it).
                let mut node = (*parent, *pin);
                while let Some(&(ps, pp, o)) = st.parent.get(&node.0) {
                    if o != node.1 {
                        break;
                    }
                    node = (ps, pp);
                }
                if st.parent.get(&m) == Some(&(node.0, node.1, *own)) {
                    continue;
                }
                if let Some((ps, pp, _)) = st.parent.remove(&m) {
                    if let Some(v) = st.children.get_mut(&(ps, pp)) {
                        v.retain(|c| c.0 != m);
                    }
                }
                st.children.entry(node).or_default().push((m, *own));
                st.parent.insert(m, (node.0, node.1, *own));
            }
            Some(Relation::Below { .. }) | Some(Relation::Anchor) | None
                if !roots.contains(&m) && !st.parent.contains_key(&m) =>
            {
                roots.push(m);
            }
            _ => {}
        }
    }
    let mut prev: Option<usize> = None;
    for &r in &roots {
        let below = match locks.relation.get(&r).map(|x| &x.0) {
            Some(Relation::Below { target }) => Some(*target),
            _ => prev,
        };
        st.roots.push((r, below));
        prev = Some(r);
    }
    st
}

use crate::groups::Groups;
pub use crate::groups::PinKey;

/// The drawing of one region.
pub struct Layout<'a> {
    pub board: &'a Board,
    pub locks: &'a Locks,
    pub d: Drawing,
    /// The pins joined by wires so far, and which groups carry their name.
    pins: Groups,
    /// Supply nets that already have their PWR_FLAG (across regions).
    pub flagged: &'a mut BTreeSet<u32>,
    /// Inside a candidate: a failure is the candidate's, not a fact.
    quiet: u32,
    /// The side the region's connectors face (toward its hub).
    pub face: Option<Side>,
    /// The room held for the name of a series part's far pin until that pin's node is drawn.
    rooms: BTreeMap<PinKey, Vec<u32>>,
    /// Where parts with no clean place near their node go: the first row's left end and top, and the columns.
    apart: Option<(f64, f64, usize)>,
    /// Inside the layout's own pass of a node: the core's pose and side/gap lines are left out.
    no_locks: u32,
}

/// What one candidate may change, so it can be taken back whole.
#[derive(Clone)]
struct Saved {
    mark: crate::occ::Mark,
    labels: usize,
    powers: usize,
    ncs: usize,
    wires: usize,
    drawn: Option<Rect>,
    groups: usize,
    rooms: BTreeMap<PinKey, Vec<u32>>,
}

/// What a node's hangers changed, so they can be drawn again.
#[derive(Clone)]
struct Snapshot {
    saved: Saved,
    order: usize,
    facts: usize,
    placed: BTreeMap<usize, Placed>,
    how: BTreeMap<usize, How>,
}

/// Each node's state while its hangers are placed: the end of its wire so far.
#[derive(Clone, Copy, Debug)]
struct NodeState {
    end: Pt,
    out: Side,
    tail: Pt,
    reach: f64,
}

impl<'a> Layout<'a> {
    pub fn new(board: &'a Board, locks: &'a Locks, flagged: &'a mut BTreeSet<u32>) -> Layout<'a> {
        Layout {
            board,
            locks,
            d: Drawing::default(),
            pins: Groups::default(),
            flagged,
            quiet: 0,
            face: None,
            rooms: BTreeMap::new(),
            apart: None,
            no_locks: 0,
        }
    }

    fn group(&mut self, pin: PinKey) -> usize {
        self.pins.group(pin)
    }

    fn join(&mut self, a: PinKey, b: PinKey) {
        self.pins.join(a, b);
    }

    fn grow(&mut self, r: Rect) {
        self.d.drawn = Some(self.d.drawn.map_or(r, |d| d.union(r)));
    }

    fn sym(&self, s: usize) -> &'a Sym {
        &self.board.syms[s]
    }

    fn net_name(&self, n: u32) -> &'a str {
        &self.board.net(n).name
    }

    /// The name the sheet prints for a net (a Pair member's KiCad name): what its label's text box is measured on.
    fn net_label(&self, n: u32) -> &'a str {
        &self.board.net(n).label
    }

    /// The symbol's body and pin lines, if clean (nothing within a grid step of its graphics).
    fn body_clear(&self, s: usize, at: Pt, o: Orient) -> bool {
        let sym = self.sym(s);
        let g = graphics(sym, at, o);
        let grown = g.grow(BODY_GAP);
        for it in self.d.occ.near(&grown) {
            if it.owner == s as u32 {
                continue;
            }
            let hit = match it.kind {
                Kind::Body => overlaps(&grown, &it.rect),
                Kind::Wire | Kind::PinLine => it.seg.is_some_and(|sg| sg.through(&g)),
                _ => overlaps(&g, &it.rect),
            };
            if hit {
                return false;
            }
        }
        for i in 0..sym.pins.len() {
            let pg = pin_geo(sym, i, at, o);
            if !self.pin_line_clear(&pg, sym.pins[i].net, s) {
                return false;
            }
        }
        for t in pin_texts(self.board, sym, at, o) {
            if !self.d.occ.rect_clear(&t, Kind::PinText, s as u32, None) {
                return false;
            }
        }
        true
    }

    /// A pin line may go here: it touches no other net and no box, and its end lands on nothing but its own net.
    fn pin_line_clear(&self, pg: &PinGeo, net: Option<u32>, owner: usize) -> bool {
        let line = pg.line;
        for it in self.d.occ.near(&line.padded(0.05)) {
            if it.owner == owner as u32 && it.kind != Kind::Wire {
                continue;
            }
            match it.kind {
                Kind::Wire | Kind::PinLine => {
                    let Some(sg) = it.seg else { continue };
                    if sg.crosses(&line) || sg.collinear_overlap(&line) {
                        return false;
                    }
                    let own = net.is_some() && it.net == net;
                    if sg.touches(line.b) || line.interior(sg.a) || line.interior(sg.b) || (sg.interior(line.a)) {
                        return false;
                    }
                    if (sg.touches(line.a)) && !(own && it.kind == Kind::Wire) {
                        return false;
                    }
                }
                Kind::Reserve => {}
                _ => {
                    if line.through(&it.rect) {
                        return false;
                    }
                }
            }
        }
        // Its end on another net's point connects them.
        for (n, _, _) in self.d.occ.at_point(pg.end) {
            if Some(n) != net {
                return false;
            }
        }
        true
    }

    /// Commit a symbol: body, pin lines, pin ends, pin texts. Pins of one net whose ends coincide (a library's stacked
    /// pins: KiCad's USB-C receptacle puts A4, A9, B4 and B9 on one point) are one group: KiCad joins coincident ends.
    fn commit_sym(&mut self, s: usize, at: Pt, o: Orient) {
        let sym = self.sym(s);
        let g = graphics(sym, at, o);
        self.d.occ.add(Kind::Body, g, None, None, s as u32);
        self.grow(g);
        let mut stacked: BTreeMap<((i64, i64), u32), usize> = BTreeMap::new();
        for i in 0..sym.pins.len() {
            let pg = pin_geo(sym, i, at, o);
            if let Some(n) = sym.pins[i].net {
                let end = (pcbc_kicad::sheet::iu(pg.end.0), pcbc_kicad::sheet::iu(pg.end.1));
                match stacked.get(&(end, n)) {
                    Some(&first) => self.join((s, first), (s, i)),
                    None => {
                        stacked.insert((end, n), i);
                    }
                }
            }
            self.d.occ.add_seg(Kind::PinLine, pg.line, sym.pins[i].net, s as u32);
            self.grow(pg.line.bounds());
            if let Some(n) = sym.pins[i].net {
                self.d.occ.add_point(pg.end, n, PointKind::PinEnd, s as u32);
            } else {
                self.d.occ.add_point(pg.end, u32::MAX - 1, PointKind::PinEnd, s as u32);
            }
        }
        for t in pin_texts(self.board, sym, at, o) {
            self.d.occ.add(Kind::PinText, t, None, None, s as u32);
            self.grow(t);
        }
    }

    /// The candidate text spots of a symbol, as drawn: for a two-pin part beside its body; for a larger one where its
    /// library puts them, then above and below.
    fn text_candidates(&self, s: usize, at: Pt, o: Orient) -> Vec<[TextSpot; 2]> {
        let sym = self.sym(s);
        let g = graphics(sym, at, o);
        let body = body_box(self.board, sym, at, o);
        let spot = |x: f64, y: f64, just: HJust| TextSpot { at: (x, y), vertical: false, just, hide: false };
        let mut out = Vec::new();
        let cx = (g.x0 + g.x1) / 2.0;
        let cy = (g.y0 + g.y1) / 2.0;
        if sym.two_pin() {
            let a = pin_geo(sym, 0, at, o);
            let vertical = matches!(a.out, Side::Top | Side::Bottom);
            if vertical {
                out.push([spot(g.x1 + 0.8, cy - 0.85, HJust::Left), spot(g.x1 + 0.8, cy + 0.85, HJust::Left)]);
                out.push([spot(g.x0 - 0.8, cy - 0.85, HJust::Right), spot(g.x0 - 0.8, cy + 0.85, HJust::Right)]);
                out.push([spot(g.x1 + 0.8, cy - 2.6, HJust::Left), spot(g.x1 + 0.8, cy + 2.6, HJust::Left)]);
            } else {
                out.push([spot(cx, g.y0 - 2.7, HJust::Center), spot(cx, g.y0 - 1.0, HJust::Center)]);
                out.push([spot(cx, g.y1 + 1.0, HJust::Center), spot(cx, g.y1 + 2.7, HJust::Center)]);
                out.push([spot(cx, g.y0 - 1.0, HJust::Center), spot(cx, g.y1 + 1.0, HJust::Center)]);
            }
        } else {
            out.push([spot(cx, body.y0 - 1.0, HJust::Center), spot(cx, body.y1 + 1.0, HJust::Center)]);
            out.push([spot(cx, body.y0 - 2.7, HJust::Center), spot(cx, body.y0 - 1.0, HJust::Center)]);
            out.push([spot(cx, body.y1 + 1.0, HJust::Center), spot(cx, body.y1 + 2.7, HJust::Center)]);
            out.push([spot(g.x0, body.y0 - 1.0, HJust::Left), spot(g.x1, body.y0 - 1.0, HJust::Right)]);
            // Beside the body, where top and bottom pins leave no room above or below.
            out.push([spot(body.x1 + 0.8, cy - 0.85, HJust::Left), spot(body.x1 + 0.8, cy + 0.85, HJust::Left)]);
            out.push([spot(body.x0 - 0.8, cy - 0.85, HJust::Right), spot(body.x0 - 0.8, cy + 0.85, HJust::Right)]);
            out.push([spot(g.x1 + 0.8, body.y0 - 1.0, HJust::Left), spot(g.x1 + 0.8, body.y1 + 1.0, HJust::Left)]);
            out.push([spot(g.x0 - 0.8, body.y0 - 1.0, HJust::Right), spot(g.x0 - 0.8, body.y1 + 1.0, HJust::Right)]);
            out.push([
                spot(body.x1 + 0.8, body.y0 - 1.0, HJust::Left),
                spot(body.x1 + 0.8, body.y0 - 2.7, HJust::Left),
            ]);
            out.push([
                spot(body.x1 + 0.8, body.y1 + 1.0, HJust::Left),
                spot(body.x1 + 0.8, body.y1 + 2.7, HJust::Left),
            ]);
        }
        out
    }

    fn texts_of(&self, s: usize) -> [String; 2] {
        let sym = self.sym(s);
        [sym.shown(), sym.value.clone()]
    }

    /// The room in front of a symbol's pins, where their wires and names go: no field of its own stands there.
    fn pin_fronts(&self, s: usize, at: Pt, o: Orient) -> Vec<Rect> {
        let sym = self.sym(s);
        (0..sym.pins.len())
            .map(|i| {
                let pg = pin_geo(sym, i, at, o);
                Seg::new(step(pg.end, pg.out, 0.3), step(pg.end, pg.out, PITCH)).padded(0.9)
            })
            .collect()
    }

    /// Whether a field box may stand here for symbol `s`: clean, and not in front of its pins.
    fn field_clean(&self, s: usize, b: &Rect, fronts: &[Rect]) -> bool {
        self.text_clear(b, s) && !fronts.iter().any(|f| overlaps(f, b))
    }

    /// Place a symbol's two fields at the first clean candidate (a `SchText` line is applied once the region is
    /// drawn, `apply_text_locks`). None when no candidate is clean.
    fn place_texts(&mut self, s: usize, at: Pt, o: Orient) -> Option<[TextSpot; 2]> {
        let names = self.texts_of(s);
        let fronts = self.pin_fronts(s, at, o);
        let mut cands = self.text_candidates(s, at, o);
        for c in cands.iter_mut() {
            for spot in c.iter_mut() {
                spot.at = q(spot.at);
            }
        }
        let c = cands.into_iter().find(|c| {
            let boxes = [text_box(&names[0], &c[0]), text_box(&names[1], &c[1])];
            (0..2).all(|k| self.field_clean(s, &boxes[k], &fronts)) && !overlaps(&boxes[0], &boxes[1])
        })?;
        for k in 0..2 {
            let b = text_box(&names[k], &c[k]);
            self.d.occ.add(Kind::Field, b, None, None, s as u32);
            self.grow(b);
        }
        Some(c)
    }

    fn text_clear(&self, r: &Rect, owner: usize) -> bool {
        for it in self.d.occ.near(r) {
            match it.kind {
                Kind::Wire | Kind::PinLine => {
                    if it.seg.is_some_and(|sg| sg.through(r)) {
                        return false;
                    }
                }
                Kind::Body if it.owner == owner as u32 => {
                    if overlaps(r, &it.rect) {
                        return false;
                    }
                }
                _ => {
                    if overlaps(r, &it.rect) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The turns a symbol may take so that pin `p` points `out` (a two-pin part turns freely; a larger one mirrors).
    fn turns(&self, s: usize, p: usize, out: Side) -> Vec<Orient> {
        let sym = self.sym(s);
        let mut all: Vec<Orient> = if sym.two_pin() {
            [0, 90, 180, 270].iter().flat_map(|&r| [Orient::new(r, None), Orient::new(r, Some(Mirror::Y))]).collect()
        } else {
            [0, 90, 180, 270]
                .iter()
                .flat_map(|&r| [Orient::new(r, None), Orient::new(r, Some(Mirror::Y)), Orient::new(r, Some(Mirror::X))])
                .collect()
        };
        if let Some((rot, mirror, _)) = self.locks.turn.get(&s) {
            all.retain(|o| rot.is_none_or(|r| o.rot == r) && mirror.is_none_or(|m| o.mirror == Some(m)));
            if mirror.is_none() && rot.is_some() {
                // A rotation alone: unmirrored first.
            }
        }
        let mut out_ok: Vec<Orient> =
            all.into_iter().filter(|o| o.apply_angle(sym.pins[p].angle).opposite() == out).collect();
        out_ok.dedup();
        // Two turns that draw the part the same way (a symmetric two-pin part mirrored): keep the plainer.
        let mut seen: Vec<Vec<(i64, i64)>> = Vec::new();
        out_ok.retain(|o| {
            let key: Vec<(i64, i64)> = (0..sym.pins.len())
                .map(|i| {
                    let e = o.apply(sym.pins[i].at);
                    ((e.0 * 100.0).round() as i64, (e.1 * 100.0).round() as i64)
                })
                .collect();
            let g = o.apply_rect(&sym.graphics);
            let mut key = key;
            key.push(((g.x0 * 100.0).round() as i64, (g.y1 * 100.0).round() as i64));
            if seen.contains(&key) {
                false
            } else {
                seen.push(key);
                true
            }
        });
        out_ok
    }

    /// Draw the region: its roots, each followed by what hangs off it.
    pub fn draw(&mut self, region: &Region, st: &Structure) {
        for (i, &(root, below)) in st.roots.iter().enumerate() {
            if !self.place_root(root, below, i == 0) {
                continue;
            }
            self.expand(root, st);
        }
        // Every pin group carries its name.
        let pins: Vec<PinKey> = self.pins.pins();
        for pin in pins {
            let g = self.group(pin);
            if !self.pins.named(g) {
                self.name_group(pin);
            }
        }
        // The core's field and name lines, over what the layout drew: a line equal to the drawing changes nothing.
        self.apply_text_locks();
        self.apply_name_locks();
        self.flags(region);
        for &m in &region.members {
            if !self.d.placed.contains_key(&m)
                && !self.d.facts.iter().any(|f| f.code == "sch.unplaced" && f.message.starts_with(&self.sym(m).key))
            {
                self.d.facts.push(Fact::error(
                    "sch.unplaced",
                    format!(
                        "{}: the layout never reached it (what it hangs off was not drawn); the sheet leaves it out",
                        self.sym(m).key
                    ),
                ));
            }
        }
    }

    fn place_root(&mut self, s: usize, below: Option<usize>, lead: bool) -> bool {
        let sym = self.sym(s);
        // A pose line stands where it says when it is clean there; else it is unmet and the layout places the part.
        let lock = self.locks.pose.get(&s).cloned().filter(|(at, o, span)| {
            let clean = self.body_clear(s, *at, *o);
            if !clean {
                self.unmet(span, format!("{}: its pose is not clean on the drawing (it meets what was drawn before it); the layout places it", sym.key));
            }
            clean
        });
        let (at, o) = if let Some((at, o, _)) = lock {
            (at, o)
        } else {
            let o = self.root_turn(s);
            let mut found = None;
            if lead && below.is_none() {
                for k in 0..200 {
                    let at = (0.0, k as f64 * PITCH);
                    if self.body_clear(s, at, o) {
                        found = Some(at);
                        break;
                    }
                }
            } else {
                // Under what is drawn: its left edge with the region's, its top a gap below.
                let drawn = self.d.drawn.unwrap_or(rect(0.0, 0.0, 0.0, 0.0));
                let bb = body_box(self.board, sym, (0.0, 0.0), o);
                let x = crate::geom::snap(drawn.x0 - bb.x0, G);
                let y0 = crate::geom::snap(drawn.y1 + 3.0 * PITCH - bb.y0, G);
                for k in 0..400 {
                    let at = (x, y0 + k as f64 * PITCH);
                    if self.body_clear(s, at, o) {
                        found = Some(at);
                        break;
                    }
                }
            }
            match found {
                Some(at) => (at, o),
                None => {
                    self.d.facts.push(Fact::error(
                        "sch.unplaced",
                        format!(
                            "{}: no clean place under the region's drawing within 1 m; the sheet leaves it out",
                            sym.key
                        ),
                    ));
                    return false;
                }
            }
        };
        let at = q(at);
        self.commit_sym(s, at, o);
        let texts = self.place_texts(s, at, o).unwrap_or_else(|| self.forced_texts(s, at, o));
        self.d.placed.insert(s, Placed { at, orient: o, texts });
        self.d.order.push(s);
        self.d.how.insert(
            s,
            match below {
                Some(b) if !lead || self.locks.relation.contains_key(&s) => How::Below(b),
                _ => How::Anchor,
            },
        );
        true
    }

    /// Fields with no clean spot: drawn at the first candidate and named by a fact (the score counts the collision).
    fn forced_texts(&mut self, s: usize, at: Pt, o: Orient) -> [TextSpot; 2] {
        let mut c = self.text_candidates(s, at, o)[0];
        for spot in c.iter_mut() {
            spot.at = q(spot.at);
        }
        self.d.facts.push(Fact::warning(
            "sch.text_crowded",
            format!("{}: no clean spot for its Reference and Value; they stand where they collide", self.sym(s).key),
        ));
        let names = self.texts_of(s);
        for k in 0..2 {
            let b = text_box(&names[k], &c[k]);
            self.d.occ.add(Kind::Field, b, None, None, s as u32);
        }
        c
    }

    /// A root's turn: a core line's, else unturned (a connector with all its pins on one side faces into the sheet,
    /// toward the region's other symbols, which the region's place decides: unturned here).
    fn root_turn(&self, s: usize) -> Orient {
        if let Some((rot, mirror, _)) = self.locks.turn.get(&s) {
            return Orient::new(rot.unwrap_or(0), *mirror);
        }
        // A connector whose pins all leave one side faces the hub its region stands beside.
        let sym = self.sym(s);
        if let (true, Some(face)) = (sym.connector(), self.face) {
            let sides: BTreeSet<Side> =
                (0..sym.pins.len()).map(|p| Orient::PLAIN.apply_angle(sym.pins[p].angle).opposite()).collect();
            if sides.len() == 1
                && sides.iter().next() == Some(&face.opposite())
                && matches!(face, Side::Left | Side::Right)
            {
                return Orient::new(0, Some(Mirror::Y));
            }
        }
        Orient::PLAIN
    }

    /// The pins of a placed symbol not hanging anything: each named now (its own group, or a stacked pin's, named
    /// once).
    fn name_free_pins(&mut self, s: usize, st: &Structure) -> bool {
        let n = self.sym(s).pins.len();
        let mut ok = true;
        for p in 0..n {
            if st.children.get(&(s, p)).is_some_and(|v| !v.is_empty()) {
                continue;
            }
            if st.parent.get(&s).is_some_and(|&(_, _, own)| own == p) {
                continue;
            }
            if self.stacked_named((s, p)) {
                continue;
            }
            ok &= self.name_group((s, p));
        }
        ok
    }

    /// Whether `pin` stands on a pin of its symbol already named (stacked pins are one group from `commit_sym`).
    fn stacked_named(&mut self, pin: PinKey) -> bool {
        self.pins.has(pin) && {
            let g = self.group(pin);
            self.pins.named(g)
        }
    }

    /// The order a root's hung pins are drawn in, and the side each one's hangers drop to: on each side, the pins
    /// whose hangers lean up (toward a supply) from the first pin down, then those that lean down from the last pin
    /// up, so a pin's hangers go out past its neighbours' (no wire crosses a hanger's body).
    fn root_order(&self, root: usize, st: &Structure) -> (Vec<PinKey>, BTreeMap<PinKey, Side>) {
        let sym = self.sym(root);
        let Some(pl) = self.d.placed.get(&root) else { return (Vec::new(), BTreeMap::new()) };
        let mut lean = BTreeMap::new();
        let mut by_side: BTreeMap<Side, Vec<(f64, PinKey, Side)>> = BTreeMap::new();
        for p in 0..sym.pins.len() {
            let Some(kids) = st.children.get(&(root, p)) else { continue };
            if kids.is_empty() {
                continue;
            }
            let pg = pin_geo(sym, p, pl.at, pl.orient);
            let ups = kids
                .iter()
                .filter(|(c, own)| {
                    let far = if *own == 0 { 1 } else { 0 };
                    self.sym(*c)
                        .pins
                        .get(far)
                        .and_then(|q| q.net)
                        .is_some_and(|n| self.board.net(n).kind == NetKind::Power)
                })
                .count();
            let (l, pos) = match pg.out {
                Side::Left | Side::Right => (if 2 * ups >= kids.len() { Side::Top } else { Side::Bottom }, pg.end.1),
                _ => (Side::Right, pg.end.0),
            };
            by_side.entry(pg.out).or_default().push((pos, (root, p), l));
        }
        // The first hung pin of a side leans toward its free end, the last toward its own; a lone one as its hangers
        // prefer.
        for (side, v) in by_side.iter_mut() {
            if v.len() < 2 || matches!(side, Side::Top | Side::Bottom) {
                continue;
            }
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n = v.len();
            v[0].2 = Side::Top;
            v[n - 1].2 = Side::Bottom;
            for x in v.iter() {
                lean.insert(x.1, x.2);
            }
        }
        let mut order = Vec::new();
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            let Some(v) = by_side.get(&side) else { continue };
            let mut first: Vec<&(f64, (usize, usize), Side)> =
                v.iter().filter(|x| matches!(x.2, Side::Top | Side::Left)).collect();
            first.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut then: Vec<&(f64, (usize, usize), Side)> =
                v.iter().filter(|x| matches!(x.2, Side::Bottom | Side::Right)).collect();
            then.sort_by(|a, b| b.0.total_cmp(&a.0));
            order.extend(first.iter().map(|x| x.1));
            order.extend(then.iter().map(|x| x.1));
        }
        (order, lean)
    }

    fn expand(&mut self, root: usize, st: &Structure) {
        // Hold each hung pin's way out (its row, out to its net's wire limit) until it is drawn: no other pin's name
        // or hanger may stand in front of it first.
        let mut corridors: BTreeMap<(usize, usize), u32> = BTreeMap::new();
        if let Some(pl) = self.d.placed.get(&root).cloned() {
            for p in 0..self.sym(root).pins.len() {
                if st.children.get(&(root, p)).is_none_or(|v| v.is_empty()) {
                    continue;
                }
                let Some(net) = self.sym(root).pins[p].net else { continue };
                let pg = pin_geo(self.sym(root), p, pl.at, pl.orient);
                // The way out held is the net's wire limit, at most the sheet default: a net allowed a long wire
                // does not hold a whole row of the region before its node is drawn.
                let len = self.board.net(net).wire_mm.min(pcbc_model::sch::SHEET_WIRE_MM);
                if len < PITCH {
                    continue;
                }
                let far = step(pg.end, pg.out, len);
                let w = Seg::new(step(pg.end, pg.out, 0.3), far);
                corridors.insert((root, p), self.d.occ.add(Kind::Reserve, w.padded(0.6), Some(w), Some(net), NONE));
            }
        }
        // Hold the room just in front of each free pin while the root's pins are named, so one pin's name never stands
        // in front of its neighbour.
        let mut fronts: BTreeMap<usize, u32> = BTreeMap::new();
        if let Some(pl) = self.d.placed.get(&root).cloned() {
            for p in 0..self.sym(root).pins.len() {
                if corridors.contains_key(&(root, p)) || self.sym(root).pins[p].net.is_none() {
                    continue;
                }
                let pg = pin_geo(self.sym(root), p, pl.at, pl.orient);
                let net = self.sym(root).pins[p].net.unwrap_or(0);
                // Room for its label's text, or its power symbol on one side.
                let len = match self.board.net(net).kind {
                    NetKind::Signal => font::width(self.net_label(net)) + 0.6,
                    _ => 2.0 * PITCH,
                };
                let w = Seg::new(step(pg.end, pg.out, 0.3), step(pg.end, pg.out, len));
                fronts.insert(p, self.d.occ.add(Kind::Reserve, w.padded(0.9), Some(w), Some(net), NONE));
            }
        }
        let n = self.sym(root).pins.len();
        for p in 0..n {
            if st.children.get(&(root, p)).is_some_and(|v| !v.is_empty()) {
                continue;
            }
            if let Some(id) = fronts.remove(&p) {
                self.d.occ.remove(id);
            }
            if self.stacked_named((root, p)) {
                continue;
            }
            self.name_group((root, p));
        }
        for (_, id) in fronts {
            self.d.occ.remove(id);
        }
        let (order, lean) = self.root_order(root, st);
        for node in order {
            self.node(node, st, lean.get(&node).copied(), &mut corridors);
        }
    }

    /// Draw what hangs off one node, then (depth first) what hangs off each hanger.
    fn node(
        &mut self,
        node: (usize, usize),
        st: &Structure,
        lean: Option<Side>,
        corridors: &mut BTreeMap<(usize, usize), u32>,
    ) {
        if let Some(id) = corridors.remove(&node) {
            self.d.occ.remove(id);
        }
        if let Some(ids) = self.rooms.remove(&node) {
            for id in ids {
                self.d.occ.remove(id);
            }
        }
        let Some(kids) = st.children.get(&node) else { return };
        let kids = kids.clone();
        let Some(placed) = self.d.placed.get(&node.0).cloned() else { return };
        let pg = pin_geo(self.sym(node.0), node.1, placed.at, placed.orient);
        let ns = NodeState { end: pg.end, out: pg.out, tail: pg.end, reach: 0.0 };
        self.group(node);
        // Two-pin drops first, then larger symbols, then a series part (one with its own hangers) in line at the end.
        let board = self.board;
        let series = |c: &(usize, usize)| {
            (0..board.syms[c.0].pins.len())
                .any(|p| p != c.1 && st.children.get(&(c.0, p)).is_some_and(|v| !v.is_empty()))
        };
        let boxed = |c: &(usize, usize)| !board.syms[c.0].two_pin() || board.syms[c.0].connector();
        let mut order: Vec<(usize, usize)> = kids.iter().copied().filter(|c| !series(c) && !boxed(c)).collect();
        order.extend(kids.iter().copied().filter(|c| !series(c) && boxed(c)));
        order.extend(kids.iter().copied().filter(|c| series(c)));
        let snap = self.snapshot();
        // A pass: the name first or last, the core's pose and side/gap lines applied or not. Whether the node is
        // named at its end, and what hung.
        let pass = |me: &mut Self, locks: bool, name_first: bool| -> (bool, Vec<(usize, usize)>) {
            let mut ns = ns;
            if name_first {
                // Unnamed here, the group may still be named once its hangers join it: the region's last pass over
                // every group (`draw`) says which stay unnamed.
                me.quiet += 1;
                me.name_group(node);
                me.quiet -= 1;
            }
            if !locks {
                me.no_locks += 1;
            }
            let mut hung = Vec::new();
            for (i, &(c, own)) in order.iter().enumerate() {
                let last = i + 1 == order.len();
                let inline_first = series(&(c, own)) || boxed(&(c, own));
                if me.hang(node, &mut ns, c, own, last, inline_first, lean, st) {
                    me.d.how.entry(c).or_insert(How::Hang { parent: node.0, pin: node.1, own });
                    hung.push((c, own));
                }
            }
            if !locks {
                me.no_locks -= 1;
            }
            let g = me.group(node);
            let named = name_first || me.pins.named(g) || {
                me.quiet += 1;
                let ok = me.name_group(node);
                me.quiet -= 1;
                ok
            };
            (named, hung)
        };
        // The layout's own pass first, the core's lines left out, so a line copied from gen meets the decisions it
        // was copied from (a pass that is then drawn again never saw it). It stands when it names the node and every
        // hanger stands where its line says; else the lines are applied, the name last, then first: when the
        // hangers box the node's name in, they are drawn again around it.
        let (named, mut hung) = pass(self, false, false);
        let honoured = order.iter().all(|&(c, _)| {
            let pose_ok = self.locks.pose.get(&c).is_none_or(|(at, o, _)| {
                self.d.placed.get(&c).is_some_and(|p| crate::geom::near(p.at, *at) && p.orient == *o)
            });
            let rel_free = !matches!(
                self.locks.relation.get(&c).map(|x| &x.0),
                Some(Relation::To { side: Some(_), .. }) | Some(Relation::To { gap: Some(_), .. })
            );
            pose_ok && rel_free
        });
        if !(named && honoured) {
            let mut done = false;
            if named {
                self.restore_snapshot(snap.clone());
                let (named2, hung2) = pass(self, true, false);
                if named2 {
                    hung = hung2;
                    done = true;
                }
            }
            if !done {
                self.restore_snapshot(snap);
                hung = pass(self, true, true).1;
            }
        }
        for (c, own) in hung {
            for p in 0..self.sym(c).pins.len() {
                if p != own {
                    self.node((c, p), st, None, corridors);
                }
            }
        }
    }

    /// Hang `c` by its pin `own` off a node: first clean of (distance out, form, turn); else free near the node,
    /// named at both ends.
    #[allow(clippy::too_many_arguments)]
    fn hang(
        &mut self,
        node: (usize, usize),
        ns: &mut NodeState,
        c: usize,
        own: usize,
        last: bool,
        inline_first: bool,
        lean: Option<Side>,
        st: &Structure,
    ) -> bool {
        let net = self.sym(node.0).pins[node.1].net.unwrap_or(0);
        let limit = self.board.net(net).wire_mm;
        let far = if own == 0 { 1 } else { 0 };
        let far_net = self.sym(c).pins.get(far).and_then(|p| p.net);
        let (mut d1, mut d2) = perpendiculars(ns.out, far_net.map(|n| self.board.net(n).kind));
        // A pin among others on its side drops its hangers its lean's way only, so they never cross a neighbour's row.
        let mut only_lean = false;
        if let Some(l) = lean {
            if l != d1 {
                std::mem::swap(&mut d1, &mut d2);
            }
            only_lean = true;
        }
        let first = if ns.reach < 0.01 {
            if self.sym(node.0).two_pin() {
                PITCH
            } else {
                2.0 * PITCH
            }
        } else {
            ns.reach + PITCH
        };
        let lines = self.no_locks == 0;
        let gap_lock = match self.locks.relation.get(&c).map(|x| &x.0).filter(|_| lines) {
            Some(Relation::To { gap: Some(g), .. }) => Some(*g),
            _ => None,
        };
        let first = gap_lock.map_or(first, |g| g.max(first));
        let mut forms: Vec<Option<Side>> = Vec::new();
        if inline_first && last {
            forms.push(None);
        }
        forms.push(Some(d1));
        if !only_lean {
            forms.push(Some(d2));
        }
        if !inline_first && last {
            forms.push(None);
        }
        let side_lock = match self.locks.relation.get(&c).map(|x| &x.0).filter(|_| lines) {
            Some(Relation::To { side: Some(s), .. }) => Some(*s),
            _ => None,
        };
        if let Some(sd) = side_lock {
            let offered: Vec<Side> = forms.iter().map(|f| f.unwrap_or(ns.out)).collect();
            if offered.contains(&sd) {
                forms.retain(|f| f.map_or(sd == ns.out, |d| d == sd));
            } else if let Some((_, span)) = self.locks.relation.get(&c) {
                // The node's wire offers no such side: the line's node is honoured, its side is not.
                let msg = format!(
                    "{}: side={:?}: the wire of {} runs {}, so a part hung off it goes {}; it hangs on that wire without the side",
                    self.sym(c).key,
                    sd.word(),
                    self.board.pin_name(node.0, node.1),
                    ns.out.word(),
                    offered.iter().map(|s| s.word()).collect::<Vec<_>>().join(" or ")
                );
                let span = span.clone();
                self.unmet(&span, msg);
            }
        }
        // Every wired candidate, in the order they are tried: out along the node's wire, each form, each turn.
        let mut cands: Vec<(f64, Pt, Pt, Orient)> = Vec::new();
        let mut g = first;
        while g <= MAX_REACH.min(limit) + 1e-6 {
            let tap = q(step(ns.end, ns.out, g));
            for &form in &forms {
                let want = match form {
                    None => ns.out.opposite(),
                    Some(d) => d.opposite(),
                };
                for o in self.turns(c, own, want) {
                    let pin_off = o.apply(self.sym(c).pins[own].at);
                    cands.push((g, tap, q((tap.0 - pin_off.0, tap.1 - pin_off.1)), o));
                }
            }
            g += PITCH;
        }
        // A pose line is tried first, as the layout would have drawn the part there: as the wired candidate it is,
        // else apart and named at both ends. So a pose copied from gen draws what the layout drew. Where neither is
        // clean the line is unmet and the layout chooses.
        if let Some((at, o, span)) = self.locks.pose.get(&c).cloned().filter(|_| lines) {
            if let Some(&(g, tap, _, _)) = cands.iter().find(|x| crate::geom::near(x.2, at) && x.3 == o) {
                let mark = self.d.occ.mark();
                if self.try_hang(node, ns, c, own, at, o, tap, st, last) {
                    ns.tail = tap;
                    ns.reach = g;
                    return true;
                }
                self.d.occ.rollback(mark);
            }
            if self.try_free(node, c, own, at, o, st) {
                self.apart_fact(c, node);
                return true;
            }
            self.unmet(
                &span,
                format!(
                    "{}: its pose is not clean on the drawing, wired to its node or apart; the layout places it",
                    self.sym(c).key
                ),
            );
        }
        for (g, tap, at, o) in cands {
            let mark = self.d.occ.mark();
            if self.try_hang(node, ns, c, own, at, o, tap, st, last) {
                ns.tail = tap;
                ns.reach = g;
                return true;
            }
            self.d.occ.rollback(mark);
        }
        // Free: near the node, named at both ends.
        let hung = self.hang_free(node, ns, c, own, st);
        if hung {
            self.apart_fact(c, node);
        }
        hung
    }

    /// A part drawn apart from its node: a relation line that asked for a wire there is unmet, and says so; without
    /// one the layout says it drew the part apart.
    fn apart_fact(&mut self, c: usize, node: (usize, usize)) {
        if self.quiet > 0 {
            return;
        }
        let at_node = self.board.pin_name(node.0, node.1);
        let key = &self.sym(c).key;
        match self.locks.relation.get(&c) {
            Some((Relation::To { .. }, span)) => {
                let msg = format!(
                    "{key}: its relation line found no clean spot on a wire from {at_node}; it is drawn apart, named at both ends"
                );
                self.unmet(&span.clone(), msg);
            }
            _ => self.d.facts.push(Fact::warning(
                "sch.drawn_apart",
                format!("{key}: no clean spot on a wire from {at_node}; it is drawn apart, named at both ends"),
            )),
        }
    }

    /// One candidate: the symbol at `at`, a wire from the node's tail to `tap`, its fields, and its far pins named.
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn try_hang(
        &mut self,
        node: (usize, usize),
        ns: &NodeState,
        c: usize,
        own: usize,
        at: Pt,
        o: Orient,
        tap: Pt,
        st: &Structure,
        last: bool,
    ) -> bool {
        let net = self.sym(node.0).pins[node.1].net.unwrap_or(0);
        if !self.body_clear(c, at, o) {
            return false;
        }
        let wire = Seg::new(ns.tail, tap);
        if !wire.is_point() && !self.d.occ.seg_clear(&wire, net) {
            return false;
        }
        // The new part's own pin must land exactly on the tap (it does by construction).
        let saved = self.save();
        self.commit_sym(c, at, o);
        if !wire.is_point() {
            self.add_wire(wire, net);
        }
        self.quiet += 1;
        let texts = self.place_texts(c, at, o);
        self.quiet -= 1;
        let Some(texts) = texts else {
            self.back(saved);
            return false;
        };
        self.join(node, (c, own));
        self.d.placed.insert(c, Placed { at, orient: o, texts });
        self.quiet += 1;
        let mut named = self.name_free_pins(c, st);
        // The last hanger of a node leaves room for the node's own name.
        if named && last {
            let g = self.group(node);
            if !self.pins.named(g) {
                named = self.name_group(node);
            }
        }
        self.quiet -= 1;
        named = named && self.series_named(c, own, st);
        if !named {
            self.d.placed.remove(&c);
            self.back(saved);
            return false;
        }
        self.d.order.push(c);
        true
    }

    fn save(&self) -> Saved {
        Saved {
            mark: self.d.occ.mark(),
            labels: self.d.labels.len(),
            powers: self.d.powers.len(),
            ncs: self.d.ncs.len(),
            wires: self.d.wires.len(),
            drawn: self.d.drawn,
            groups: self.pins.mark(),
            rooms: self.rooms.clone(),
        }
    }

    fn back(&mut self, s: Saved) {
        self.d.occ.rollback(s.mark);
        self.d.labels.truncate(s.labels);
        self.d.powers.truncate(s.powers);
        self.d.ncs.truncate(s.ncs);
        self.d.wires.truncate(s.wires);
        self.d.drawn = s.drawn;
        self.pins.undo(s.groups);
        self.rooms = s.rooms;
    }

    /// Everything drawn so far, to draw a node's hangers again.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            saved: self.save(),
            order: self.d.order.len(),
            facts: self.d.facts.len(),
            placed: self.d.placed.clone(),
            how: self.d.how.clone(),
        }
    }

    fn restore_snapshot(&mut self, s: Snapshot) {
        self.d.order.truncate(s.order);
        self.d.facts.truncate(s.facts);
        self.d.placed = s.placed;
        self.d.how = s.how;
        self.back(s.saved);
    }

    /// A series part's pins that carry hangers of their own are named when their node is drawn (`node`): here a name
    /// is tried for each, taken back, and its room held until then, so no later part takes the only room a far node
    /// had and leaves its net unnamed.
    fn series_named(&mut self, c: usize, own: usize, st: &Structure) -> bool {
        for p in 0..self.sym(c).pins.len() {
            if p == own || st.children.get(&(c, p)).is_none_or(|v| v.is_empty()) || self.sym(c).pins[p].net.is_none() {
                continue;
            }
            if !self.hold_name_room((c, p)) {
                return false;
            }
        }
        true
    }

    /// Try a name for `pin`'s group, take it back, and hold its room (`Kind::NameRoom`, with the air a name keeps
    /// from another net's wire, `Occ::rect_clear`) until the pin's node is drawn. False, holding nothing, when no
    /// name has room.
    fn hold_name_room(&mut self, pin: PinKey) -> bool {
        let saved = self.save();
        self.quiet += 1;
        let ok = self.name_group(pin);
        self.quiet -= 1;
        let mut room: Vec<Rect> = Vec::new();
        if ok {
            let made = self.d.labels[saved.labels..]
                .iter()
                .map(|l| &l.made)
                .chain(self.d.powers[saved.powers..].iter().map(|p| &p.made));
            for m in made {
                room.extend(m.ids.iter().map(|&id| {
                    let it = &self.d.occ.items[id as usize];
                    it.rect.grow(crate::occ::air(it.kind) + 0.05)
                }));
                room.extend(m.wires.iter().map(|(w, _)| w.padded(TEXT_AIR + 0.05)));
            }
        }
        let net = self.sym(pin.0).pins[pin.1].net;
        self.back(saved);
        if ok {
            let ids = room.into_iter().map(|r| self.d.occ.add(Kind::NameRoom, r, None, net, NONE)).collect();
            self.rooms.insert(pin, ids);
        }
        ok
    }

    /// One place apart from the node: the symbol clean at `at`, its fields placed, its pin on the node's net and its
    /// other free pins named. Taken back whole when any of it is not clean.
    fn try_free(&mut self, node: (usize, usize), c: usize, own: usize, at: Pt, o: Orient, st: &Structure) -> bool {
        let saved = self.save();
        if self.body_clear(c, at, o) {
            self.commit_sym(c, at, o);
            self.quiet += 1;
            let texts = self.place_texts(c, at, o);
            self.quiet -= 1;
            if let Some(texts) = texts {
                self.d.placed.insert(c, Placed { at, orient: o, texts });
                self.quiet += 1;
                let named = self.name_group((c, own)) && self.name_free_pins(c, st) && self.series_named(c, own, st);
                self.quiet -= 1;
                if named {
                    self.d.order.push(c);
                    self.d.how.insert(c, How::Free { parent: node.0, pin: node.1, own });
                    return true;
                }
                self.d.placed.remove(&c);
            }
        }
        self.back(saved);
        false
    }

    /// No wired place within reach: the part goes free near the node (clean), and both ends carry the net's name.
    fn hang_free(&mut self, node: (usize, usize), ns: &mut NodeState, c: usize, own: usize, st: &Structure) -> bool {
        let base = ns.end;
        let out = ns.out;
        let across = match out {
            Side::Left | Side::Right => Side::Bottom,
            _ => Side::Right,
        };
        for g in 2..40 {
            for k in [0i32, 1, -1, 2, -2, 3, -3, 4, -4, 6, -6] {
                let p0 = step(step(base, out, g as f64 * PITCH), across, k as f64 * 2.0 * PITCH);
                for want in [out.opposite(), Side::Top, Side::Bottom, Side::Left, Side::Right] {
                    for o in self.turns(c, own, want) {
                        let off = o.apply(self.sym(c).pins[own].at);
                        let at = q((p0.0 - off.0, p0.1 - off.1));
                        if self.try_free(node, c, own, at, o, st) {
                            return true;
                        }
                    }
                }
            }
        }
        // Nothing clean near the node: under the region's drawing, where the sheet is empty, row by row across its
        // width. The rows start where the drawing ended the first time a part went there, so parts sent there fill
        // the rows rather than each starting a new one under the last.
        if self.apart.is_none() {
            if let Some(d) = self.d.drawn {
                let cols = (((d.x1 - d.x0) / (4.0 * PITCH)).floor() as usize).max(1);
                self.apart = Some((crate::geom::snap(d.x0, G), crate::geom::snap(d.y1, G) + 3.0 * PITCH, cols));
            }
        }
        if let Some((x0, y0, cols)) = self.apart {
            for k in 0..ROWS_BELOW {
                for i in 0..cols {
                    let p0 = (x0 + i as f64 * 4.0 * PITCH, y0 + k as f64 * PITCH);
                    for want in [Side::Top, Side::Left] {
                        for o in self.turns(c, own, want) {
                            let off = o.apply(self.sym(c).pins[own].at);
                            let at = q((p0.0 - off.0, p0.1 - off.1));
                            if self.try_free(node, c, own, at, o, st) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
        self.d.facts.push(Fact::error(
            "sch.unplaced",
            format!(
                "{}: no clean place near {} within 100 mm, nor in {ROWS_BELOW} rows under the region's drawing; the sheet leaves it out",
                self.sym(c).key,
                self.board.pin_name(node.0, node.1)
            ),
        ));
        false
    }

    /// A lock line the drawing could not honour: a fact at its line.
    fn unmet(&mut self, span: &Span, msg: String) {
        self.d.facts.push(Fact::warning("sch.lock_unmet", msg).at(Some(span.clone())));
    }

    /// Draw a wire: its occupancy id and the wire as drawn (on the grid).
    fn add_wire(&mut self, w: Seg, net: u32) -> (Seg, u32) {
        let w = Seg::new(q(w.a), q(w.b));
        if !w.horizontal() && !w.vertical() {
            self.d.facts.push(Fact::error(
                "sch.generator",
                format!("the layout drew a wire that is neither horizontal nor vertical: {:?} to {:?}", w.a, w.b),
            ));
        }
        let id = self.d.occ.add_seg(Kind::Wire, w, Some(net), NONE);
        self.d.occ.add_point(w.a, net, PointKind::WireEnd, NONE);
        self.d.occ.add_point(w.b, net, PointKind::WireEnd, NONE);
        self.grow(w.bounds());
        self.d.wires.push((w, net));
        (w, id)
    }

    /// Take a name off the drawing: its boxes, its connection point, and its stub's wires unless something else of
    /// the net now ends on the stub's far end or its corner.
    fn take_back(&mut self, made: &Made, net: u32) {
        for &id in &made.ids {
            self.d.occ.remove(id);
        }
        if let Some((p, k)) = made.point {
            self.d.occ.remove_point(p, net, k);
        }
        // Each leg's far end carries the stub's own wire ends (one at the name's end, two at a corner) and nothing else.
        let alone = made.wires.iter().enumerate().all(|(i, (w, _))| {
            let own = if i + 1 == made.wires.len() { 1 } else { 2 };
            let at = self.d.occ.at_point(w.b);
            at.iter().filter(|e| e.1 != PointKind::WireEnd).count()
                + at.iter().filter(|e| e.1 == PointKind::WireEnd).count().saturating_sub(own)
                == 0
        });
        if alone {
            for &(w, id) in &made.wires {
                self.d.occ.remove(id);
                self.d.occ.remove_point(w.a, net, PointKind::WireEnd);
                self.d.occ.remove_point(w.b, net, PointKind::WireEnd);
                if let Some(i) = self.d.wires.iter().position(|x| x.0 == w && x.1 == net) {
                    self.d.wires.remove(i);
                }
            }
        }
    }

    /// Give the group of `pin` its name (a label, a power symbol) or an unbound pin its no-connect mark. False when
    /// no clean spot exists.
    fn name_group(&mut self, pin: (usize, usize)) -> bool {
        let (s, p) = pin;
        let Some(placed) = self.d.placed.get(&s).cloned() else { return false };
        let sym = self.sym(s);
        let pg = pin_geo(sym, p, placed.at, placed.orient);
        let Some(net) = sym.pins[p].net else {
            // An unbound pin: its no-connect mark.
            let r = rect(pg.end.0 - 0.7, pg.end.1 - 0.7, pg.end.0 + 0.7, pg.end.1 + 0.7);
            self.d.occ.add(Kind::NoConnect, r, None, None, s as u32);
            self.d.ncs.push(q(pg.end));
            return true;
        };
        let g = self.group(pin);
        // The group's pins (a group's pins are all on its net).
        let on_net: Vec<(usize, usize)> = self.board.pins_on[net as usize].clone();
        let mut mine = Vec::new();
        for k in on_net {
            if self.pins.has(k) && self.group(k) == g {
                mine.push(k);
            }
        }
        let kind = self.board.net(net).kind;
        let ok = if kind == NetKind::Signal { self.auto_label(&mine, net) } else { self.auto_power(&mine, net, false) };
        if ok {
            let g = self.group(pin);
            self.pins.set_named(g);
        } else if self.quiet == 0 {
            self.d.facts.push(Fact::error(
                "sch.unnamed",
                format!(
                    "{}: no clean spot for {}'s {} on the group's wires or at the end of a stub off its pins (straight, or turned once, each leg up to {:.2} mm); the sheet leaves the group unnamed",
                    self.board.pin_name(s, p),
                    self.net_name(net),
                    if kind == NetKind::Signal { "label" } else { "power symbol" },
                    (STUB_STEPS - 1) as f64 * PITCH
                ),
            ));
        }
        ok
    }

    /// The group's pins whose outward side carries no wire yet: the ports a stub may leave from.
    fn ports(&self, mine: &[(usize, usize)]) -> Vec<(usize, usize, PinGeo)> {
        let mut out = Vec::new();
        for &(s, p) in mine {
            let Some(pl) = self.d.placed.get(&s) else { continue };
            let pg = pin_geo(self.sym(s), p, pl.at, pl.orient);
            out.push((s, p, pg));
        }
        out
    }

    fn auto_label(&mut self, mine: &[(usize, usize)], net: u32) -> bool {
        let name = self.net_label(net).to_string();
        // On a wire of the group, reading along it, nearest its first pin.
        let wires: Vec<Seg> = self.group_wires(mine, net);
        let anchor_pin = mine.first().copied();
        for w in &wires {
            let (lo, hi) = if w.horizontal() {
                (w.a.0.min(w.b.0), w.a.0.max(w.b.0))
            } else {
                (w.a.1.min(w.b.1), w.a.1.max(w.b.1))
            };
            let runs_all: [Side; 2] =
                if w.horizontal() { [Side::Right, Side::Left] } else { [Side::Top, Side::Bottom] };
            for runs in runs_all {
                let mut t = lo;
                while t <= hi + 1e-6 {
                    // Reading right from the left end and on; reading left from the right end and back.
                    let along = if matches!(runs, Side::Right | Side::Bottom) { t } else { hi - (t - lo) };
                    let at = if w.horizontal() {
                        (along, w.a.1)
                    } else {
                        (w.a.0, if runs == Side::Top { hi - (t - lo) } else { t })
                    };
                    let at = q(at);
                    if let Some((s, p)) = anchor_pin {
                        if self.try_label(net, &name, at, runs, Some((s, p)), None) {
                            return true;
                        }
                    }
                    t += G;
                }
            }
        }
        // At the end of a stub off a pin, out past the group's wire on that line; then across it.
        for k in 0..STUB_STEPS {
            for (s, p, pg) in self.ports(mine) {
                let base = self.ray_reach(pg.end, pg.out, net);
                let stub = base + k as f64 * PITCH;
                let at = q(step(pg.end, pg.out, stub));
                if self.try_label(net, &name, at, pg.out, Some((s, p)), Some(Stub::straight(pg.end, pg.out, stub))) {
                    return true;
                }
            }
        }
        for k in 1..10 {
            for (s, p, pg) in self.ports(mine) {
                let across = match pg.out {
                    Side::Left | Side::Right => [Side::Top, Side::Bottom],
                    _ => [Side::Left, Side::Right],
                };
                for side in across {
                    let base = self.ray_reach(pg.end, side, net);
                    let stub = base + k as f64 * PITCH;
                    let at = q(step(pg.end, side, stub));
                    if self.try_label(net, &name, at, side, Some((s, p)), Some(Stub::straight(pg.end, side, stub))) {
                        return true;
                    }
                }
            }
        }
        // An L: out past the group's wire, then across to free room, the text still reading out. Only a name no
        // straight stub could give (never inside a candidate): see `turned_stubs`.
        if self.quiet == 0 {
            for (pin, st) in self.turned_stubs(mine, net) {
                if self.try_label(net, &name, st.end(), st.side, Some(pin), Some(st)) {
                    return true;
                }
            }
        }
        false
    }

    /// The turned stubs off the group's pins whose two legs are clean, shortest wire first: the first leg one to
    /// `STUB_STEPS - 1` pitches past the group's own wire on its line, then a turn either way across it of two to
    /// `2 (STUB_STEPS - 1)` grid steps (at least a pitch, so a name at its end keeps clear of the first leg), all on
    /// the grid. A leg not clean at one length is not clean longer, so each stops at its first dirty length.
    ///
    /// An L is the last resort for a name that would otherwise be missing: it is tried only outside a candidate (an
    /// anchor's free pin, the region's last pass over its unnamed groups, a PWR_FLAG), never in the name test a
    /// candidate makes (a series part's far node, a part apart, a node's pass), so a sheet whose every group is named
    /// straight is drawn exactly as before.
    fn turned_stubs(&self, mine: &[(usize, usize)], net: u32) -> Vec<((usize, usize), Stub)> {
        // (length in grid steps, first leg in pitches, pin, stub): sorted stably, so ties keep pin, then side order.
        let mut out: Vec<(usize, usize, (usize, usize), Stub)> = Vec::new();
        for (s, p, pg) in self.ports(mine) {
            let base = self.ray_reach(pg.end, pg.out, net);
            let from = q(step(pg.end, pg.out, base));
            for a in 1..STUB_STEPS {
                let len = base + a as f64 * PITCH;
                let corner = q(step(pg.end, pg.out, len));
                if !self.d.occ.seg_clear(&Seg::new(from, corner), net) {
                    break;
                }
                for side in pg.out.across() {
                    for b in 2..=2 * (STUB_STEPS - 1) {
                        let mm = b as f64 * G;
                        if !self.d.occ.seg_clear(&Seg::new(corner, q(step(corner, side, mm))), net) {
                            break;
                        }
                        let st = Stub { from: pg.end, side: pg.out, len, turn: Some(Turn { side, mm }) };
                        out.push((2 * a + b, a, (s, p), st));
                    }
                }
            }
        }
        out.sort_by_key(|x| (x.0, x.1));
        out.into_iter().map(|x| (x.2, x.3)).collect()
    }

    /// The wires a stub adds, from the pin out: its first leg past the group's own wire on that line, then its turned
    /// leg. None when one of them is not clean.
    fn stub_legs(&self, st: &Stub, net: u32) -> Option<Vec<Seg>> {
        let base = self.ray_reach(st.from, st.side, net);
        let mut legs = Vec::new();
        if st.len > base + 1e-6 {
            legs.push(Seg::new(q(step(st.from, st.side, base)), st.corner()));
        }
        if st.turn.is_some() {
            legs.push(Seg::new(st.corner(), st.end()));
        }
        legs.iter().all(|w| self.d.occ.seg_clear(w, net)).then_some(legs)
    }

    /// How far the group's own wire already runs from `end` toward `side` along that line.
    fn ray_reach(&self, end: Pt, side: Side, net: u32) -> f64 {
        let mut at = end;
        let mut reach = 0.0;
        loop {
            let next = self.d.wires.iter().find_map(|(w, n)| {
                if *n != net {
                    return None;
                }
                for (a, b) in [(w.a, w.b), (w.b, w.a)] {
                    if crate::geom::near(a, at) && side_from(a, b) == Some(side) {
                        return Some(b);
                    }
                }
                None
            });
            match next {
                Some(b) => {
                    reach += (b.0 - at.0).abs() + (b.1 - at.1).abs();
                    at = b;
                }
                None => return reach,
            }
        }
    }

    /// A point where a label or symbol may connect: nothing of another net there, and no other net's wire through it.
    fn anchor_free(&self, at: Pt, net: u32) -> bool {
        for (n, _, _) in self.d.occ.at_point(at) {
            if n != net {
                return false;
            }
        }
        let r = rect(at.0 - 0.01, at.1 - 0.01, at.0 + 0.01, at.1 + 0.01);
        for it in self.d.occ.near(&r) {
            if let (Kind::Wire | Kind::PinLine, Some(sg)) = (it.kind, it.seg) {
                if sg.touches(at) && (it.net != Some(net) || (it.kind == Kind::PinLine && !crate::geom::near(sg.a, at)))
                {
                    return false;
                }
            }
        }
        true
    }

    /// The wires of the group of `mine`'s pins, in drawing order: those joined to one of its pins through wires of
    /// its net (one walk over the net's wires from all the pins at once).
    fn group_wires(&self, mine: &[(usize, usize)], net: u32) -> Vec<Seg> {
        let net_wires: Vec<Seg> = self.d.wires.iter().filter(|(_, n)| *n == net).map(|(w, _)| *w).collect();
        let bins = crate::bins::Bins::of(net_wires.iter().map(Seg::bounds));
        let mut reached = vec![false; net_wires.len()];
        let mut frontier: Vec<Pt> = Vec::new();
        for &(s, p) in mine {
            if let Some(pl) = self.d.placed.get(&s) {
                frontier.push(pin_geo(self.sym(s), p, pl.at, pl.orient).end);
            }
        }
        while let Some(pt) = frontier.pop() {
            for i in bins.near(&rect(pt.0, pt.1, pt.0, pt.1)) {
                if !reached[i] && net_wires[i].touches(pt) {
                    reached[i] = true;
                    frontier.push(net_wires[i].a);
                    frontier.push(net_wires[i].b);
                }
            }
        }
        net_wires.into_iter().zip(reached).filter(|(_, r)| *r).map(|(w, _)| w).collect()
    }

    /// Try a label at `at` (with its stub from a pin when `stub` is given); commit when clean.
    fn try_label(
        &mut self,
        net: u32,
        name: &str,
        at: Pt,
        runs: Side,
        pin: Option<(usize, usize)>,
        stub: Option<Stub>,
    ) -> bool {
        let r = font::label_box(name, at, runs);
        if !self.d.occ.rect_clear(&r, Kind::Label, NONE, Some(net)) {
            return false;
        }
        // Its anchor may sit on nothing of another net.
        if !self.anchor_free(at, net) {
            return false;
        }
        for (_, k, _) in self.d.occ.at_point(at) {
            if k == PointKind::Label {
                return false;
            }
        }
        let mut made = Made::default();
        if let Some(st) = &stub {
            let Some(legs) = self.stub_legs(st, net) else { return false };
            // A leg before the last may not run through the label it leads to.
            if legs.iter().rev().skip(1).any(|w| w.through(&r)) {
                return false;
            }
            made.wires = legs.into_iter().map(|w| self.add_wire(w, net)).collect();
        }
        made.ids.push(self.d.occ.add(Kind::Label, r, None, Some(net), NONE));
        self.d.occ.add_point(at, net, PointKind::Label, NONE);
        made.point = Some((at, PointKind::Label));
        self.grow(r);
        let (s, p) = pin.unwrap_or((0, 0));
        let port = match stub {
            Some(st) => Port::Stub { sym: s, pin: p, side: st.side, stub: st.len, turn: st.turn },
            None => {
                let pl = &self.d.placed[&s];
                let end = pin_geo(self.sym(s), p, pl.at, pl.orient).end;
                Port::Wire { sym: s, pin: p, offset: q((at.0 - end.0, at.1 - end.1)) }
            }
        };
        self.d.labels.push(LabelOut { net, at, runs, port, locked: None, made });
        true
    }

    fn auto_power(&mut self, mine: &[(usize, usize)], net: u32, flag: bool) -> bool {
        let ground = self.board.net(net).kind == NetKind::Ground;
        let natural = if flag || !ground { Side::Top } else { Side::Bottom };
        // Upright at the pin or one grid step out first, then pointing out along the pin, then the rest, farther.
        let mut tries: Vec<(f64, Option<Side>)> =
            vec![(0.0, Some(natural)), (PITCH, Some(natural)), (0.0, None), (PITCH, None)];
        for k in 2..STUB_STEPS {
            tries.push((k as f64 * PITCH, Some(natural)));
            tries.push((k as f64 * PITCH, None));
        }
        for (k, want) in tries {
            for (s, p, pg) in self.ports(mine) {
                let base = self.ray_reach(pg.end, pg.out, net);
                let stub = base + k;
                let at = q(step(pg.end, pg.out, stub));
                let sides: Vec<Side> = match want {
                    Some(n) => vec![n],
                    None => {
                        let mut v = vec![pg.out];
                        for x in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
                            if !v.contains(&x) && x != natural {
                                v.push(x);
                            }
                        }
                        v
                    }
                };
                for points in sides {
                    // A symbol pointing back along its own stub, or into its own pin, would sit on it.
                    if points == pg.out.opposite() {
                        continue;
                    }
                    if self.try_power(net, at, points, flag, (s, p), Stub::straight(pg.end, pg.out, stub)) {
                        return true;
                    }
                }
            }
        }
        // Across the pin, as a last resort.
        for k in 1..10 {
            for (s, p, pg) in self.ports(mine) {
                let across = match pg.out {
                    Side::Left | Side::Right => [Side::Top, Side::Bottom],
                    _ => [Side::Left, Side::Right],
                };
                for side in across {
                    let base = self.ray_reach(pg.end, side, net);
                    let stub = base + k as f64 * PITCH;
                    let at = q(step(pg.end, side, stub));
                    for points in [natural, side] {
                        if points == side.opposite() {
                            continue;
                        }
                        if self.try_power(net, at, points, flag, (s, p), Stub::straight(pg.end, side, stub)) {
                            return true;
                        }
                    }
                }
            }
        }
        // An L: out past the group's wire, then across to free room; the symbol upright, else pointing out, else on
        // along its turn (never back along it). Only a name no straight stub could give: see `turned_stubs`.
        let turned = if self.quiet == 0 { self.turned_stubs(mine, net) } else { Vec::new() };
        for (pin, st) in turned {
            let Some(turn) = st.turn else { continue };
            let mut sides = vec![natural];
            for x in [st.side, turn.side] {
                if !sides.contains(&x) {
                    sides.push(x);
                }
            }
            for points in sides {
                if points != turn.side.opposite() && self.try_power(net, st.end(), points, flag, pin, st) {
                    return true;
                }
            }
        }
        false
    }

    fn try_power(&mut self, net: u32, at: Pt, points: Side, flag: bool, pin: (usize, usize), stub: Stub) -> bool {
        let ground = self.board.net(net).kind == NetKind::Ground;
        let name = if flag { "PWR_FLAG".to_string() } else { self.net_label(net).to_string() };
        let (graphic, text, _) = power_boxes(at, points, &name, ground && !flag, flag);
        if !self.d.occ.rect_clear(&graphic, Kind::Power, NONE, Some(net))
            || !self.d.occ.rect_clear(&text, Kind::PowerText, NONE, Some(net))
        {
            return false;
        }
        if overlaps(&graphic, &text) {
            return false;
        }
        if !self.anchor_free(at, net) {
            return false;
        }
        for (_, k, _) in self.d.occ.at_point(at) {
            if matches!(k, PointKind::PowerPin | PointKind::Label) {
                return false;
            }
        }
        let Some(legs) = self.stub_legs(&stub, net) else { return false };
        // The stub may not run through its own symbol's graphic or name.
        if legs.iter().any(|w| w.through(&graphic) || w.through(&text)) {
            return false;
        }
        let mut made = Made { wires: legs.into_iter().map(|w| self.add_wire(w, net)).collect(), ..Made::default() };
        made.ids.push(self.d.occ.add(Kind::Power, graphic, None, Some(net), NONE));
        made.ids.push(self.d.occ.add(Kind::PowerText, text, None, Some(net), NONE));
        self.d.occ.add_point(at, net, PointKind::PowerPin, NONE);
        made.point = Some((at, PointKind::PowerPin));
        self.grow(graphic.union(text));
        let lib = if flag {
            self.board.flag_lib
        } else if ground {
            self.board.ground_lib
        } else {
            self.board.supply_lib
        };
        self.d.powers.push(PowerOut {
            net,
            at,
            points,
            lib,
            flag,
            port: Port::Stub { sym: pin.0, pin: pin.1, side: stub.side, stub: stub.len, turn: stub.turn },
            locked: None,
            ground: ground && !flag,
            island: false,
            made,
        });
        true
    }

    /// Each `SchText` line over the field the layout placed: the line's spot when it is clean on the drawing, else
    /// the layout's spot and the line is unmet. Fields join nothing, so a line equal to the layout's spot changes
    /// nothing and a line that differs moves only its own field.
    fn apply_text_locks(&mut self) {
        let lines: Vec<((usize, FieldName), pcbc_model::sch::SchText)> = self
            .locks
            .text
            .iter()
            .filter(|((s, _), _)| self.d.placed.contains_key(s))
            .map(|(k, t)| (*k, t.clone()))
            .collect();
        for ((s, f), t) in lines {
            let k = match f {
                FieldName::Reference => 0,
                FieldName::Value => 1,
            };
            let pl = self.d.placed[&s].clone();
            let want = TextSpot {
                at: q(add(pl.at, t.offset)),
                vertical: t.rotate == 90,
                just: match t.justify {
                    Some(pcbc_model::sch::Justify::Left) => HJust::Left,
                    Some(pcbc_model::sch::Justify::Right) => HJust::Right,
                    None => HJust::Center,
                },
                hide: t.hide,
            };
            let cur = pl.texts[k];
            if crate::geom::near(cur.at, want.at)
                && (cur.vertical, cur.just, cur.hide) == (want.vertical, want.just, want.hide)
            {
                continue;
            }
            let names = self.texts_of(s);
            let mark = self.d.occ.mark();
            if !cur.hide {
                let b = text_box(&names[k], &cur);
                self.remove_field(s, &b);
            }
            let ok = want.hide || {
                let b = text_box(&names[k], &want);
                let fronts = self.pin_fronts(s, pl.at, pl.orient);
                self.field_clean(s, &b, &fronts)
            };
            if ok {
                if !want.hide {
                    let b = text_box(&names[k], &want);
                    self.d.occ.add(Kind::Field, b, None, None, s as u32);
                    self.grow(b);
                }
                if let Some(p) = self.d.placed.get_mut(&s) {
                    p.texts[k] = want;
                }
            } else {
                self.d.occ.rollback(mark);
                self.unmet(
                    &t.at,
                    format!(
                        "{}'s {}: its spot is not clean on the drawing; the layout's spot stands",
                        self.sym(s).key,
                        f.word()
                    ),
                );
            }
        }
    }

    /// Take symbol `s`'s field box `b` off the occupancy index.
    fn remove_field(&mut self, s: usize, b: &Rect) {
        let id = self.d.occ.near_ids(b).into_iter().find(|&i| {
            let it = &self.d.occ.items[i as usize];
            it.kind == Kind::Field && it.owner == s as u32 && it.rect == *b
        });
        if let Some(i) = id {
            self.d.occ.remove(i);
        }
    }

    /// Each `SchLabel` and `SchPower` line over the names the layout drew: a line equal to a drawn name marks it
    /// locked and changes nothing; one that differs takes the place of its group's name when its spot is clean on the
    /// drawing (a label on a wire must touch the group's wire), else the layout's name stands and the line is unmet.
    /// Names are applied after the layout, never inside a candidate, so a line can never change what the layout
    /// accepts: a line copied from gen redraws the same sheet.
    fn apply_name_locks(&mut self) {
        let mut lines: Vec<(PinKey, NameLine)> = Vec::new();
        for (&pin, l) in &self.locks.label {
            if self.d.placed.contains_key(&pin.0) {
                lines.push((pin, NameLine::Label(l.clone())));
            }
        }
        for (&pin, l) in &self.locks.power {
            if self.d.placed.contains_key(&pin.0) {
                lines.push((pin, NameLine::Power(l.clone())));
            }
        }
        lines.sort_by_key(|(_, l)| l.span().line);
        for (pin, line) in lines {
            self.apply_name_lock(pin, &line);
        }
    }

    fn apply_name_lock(&mut self, pin: PinKey, line: &NameLine) {
        let Some(net) = self.sym(pin.0).pins[pin.1].net else { return };
        let pl = self.d.placed[&pin.0].clone();
        let pg = pin_geo(self.sym(pin.0), pin.1, pl.at, pl.orient);
        let ground = self.board.net(net).kind == NetKind::Ground;
        let span = line.span().clone();
        let points = |rotate: u32| {
            [Side::Top, Side::Bottom, Side::Left, Side::Right]
                .into_iter()
                .find(|&s| power_rotate(s, ground) == rotate % 360)
                .unwrap_or(if ground { Side::Bottom } else { Side::Top })
        };
        let (sym, p) = pin;
        // The drawn name the line describes, if there is one.
        let same = match line {
            NameLine::Label(l) => {
                let want = match l.on_wire {
                    Some(off) => Port::Wire { sym, pin: p, offset: q(off) },
                    None => Port::Stub { sym, pin: p, side: l.side, stub: l.stub, turn: l.turn },
                };
                self.d
                    .labels
                    .iter()
                    .position(|x| x.net == net && x.locked.is_none() && x.runs == l.side && port_eq(&x.port, &want))
                    .map(|i| (true, i))
            }
            NameLine::Power(l) => {
                let want = Port::Stub { sym, pin: p, side: l.side, stub: l.stub, turn: l.turn };
                let pts = points(l.rotate);
                self.d
                    .powers
                    .iter()
                    .position(|x| {
                        x.net == net
                            && !x.flag
                            && !x.island
                            && x.locked.is_none()
                            && x.points == pts
                            && port_eq(&x.port, &want)
                    })
                    .map(|i| (false, i))
            }
        };
        if let Some((is_label, i)) = same {
            if is_label {
                self.d.labels[i].locked = Some(span.line);
            } else {
                self.d.powers[i].locked = Some(span.line);
            }
            return;
        }
        // The group's own name it replaces: one at this pin, else one at another pin of the group.
        let g = self.group(pin);
        let mut mine = Vec::new();
        for k in self.board.pins_on[net as usize].clone() {
            if self.pins.has(k) && self.group(k) == g {
                mine.push(k);
            }
        }
        let at_pin = |port: &Port| match port {
            Port::Stub { sym, pin, .. } | Port::Wire { sym, pin, .. } => (*sym, *pin),
        };
        let pick = |at: &dyn Fn(PinKey) -> bool, labels: &[LabelOut], powers: &[PowerOut]| -> Option<(bool, usize)> {
            match line {
                NameLine::Label(_) => labels
                    .iter()
                    .position(|x| x.net == net && x.locked.is_none() && at(at_pin(&x.port)))
                    .map(|i| (true, i)),
                NameLine::Power(_) => powers
                    .iter()
                    .position(|x| x.net == net && !x.flag && !x.island && x.locked.is_none() && at(at_pin(&x.port)))
                    .map(|i| (false, i)),
            }
        };
        let victim = pick(&|k| k == pin, &self.d.labels, &self.d.powers)
            .or_else(|| pick(&|k| mine.contains(&k), &self.d.labels, &self.d.powers));
        let kept = (self.d.labels.clone(), self.d.powers.clone(), self.d.wires.clone(), self.d.drawn);
        let mark = self.d.occ.mark();
        if let Some((is_label, i)) = victim {
            let made = if is_label { self.d.labels.remove(i).made } else { self.d.powers.remove(i).made };
            self.take_back(&made, net);
        }
        let name = self.net_label(net).to_string();
        let ok = match line {
            NameLine::Label(l) => match l.on_wire {
                Some(off) => {
                    let at = q(add(pg.end, off));
                    let on_group =
                        crate::geom::near(at, pg.end) || self.group_wires(&mine, net).iter().any(|w| w.touches(at));
                    on_group && self.try_label(net, &name, at, l.side, Some(pin), None)
                }
                None => {
                    let st = Stub { from: pg.end, side: l.side, len: l.stub, turn: l.turn };
                    self.try_label(net, &name, st.end(), l.side, Some(pin), Some(st))
                }
            },
            NameLine::Power(l) => {
                let st = Stub { from: pg.end, side: l.side, len: l.stub, turn: l.turn };
                self.try_power(net, st.end(), points(l.rotate), false, pin, st)
            }
        };
        if ok {
            match line {
                NameLine::Label(_) => {
                    if let Some(x) = self.d.labels.last_mut() {
                        x.locked = Some(span.line);
                    }
                }
                NameLine::Power(_) => {
                    if let Some(x) = self.d.powers.last_mut() {
                        x.locked = Some(span.line);
                    }
                }
            }
            self.pins.set_named(g);
        } else {
            self.d.occ.rollback(mark);
            (self.d.labels, self.d.powers, self.d.wires, self.d.drawn) = kept;
            let what = match line {
                NameLine::Label(_) => "label",
                NameLine::Power(_) => "power symbol",
            };
            self.unmet(
                &span,
                format!(
                    "{}: the {what} it places is not clean on the drawing{}; the layout's name stands",
                    self.board.pin_name(sym, p),
                    if matches!(line, NameLine::Label(l) if l.on_wire.is_some()) {
                        " or not on the group's wire"
                    } else {
                        ""
                    }
                ),
            );
        }
    }

    /// A PWR_FLAG on each supply net this region draws first, so KiCad's ERC knows the net is driven (a net with a
    /// power output pin of its own needs none).
    fn flags(&mut self, region: &Region) {
        // A net KiCad's ERC wants driven: a supply (its power symbols carry a power input pin) or one a part's power
        // input pin is on. A power output drives it; else a PWR_FLAG does.
        let mut nets: Vec<u32> = Vec::new();
        for &s in &region.members {
            for p in &self.sym(s).pins {
                if let Some(n) = p.net {
                    if (self.board.net(n).kind.is_supply() || p.etype == "power_in") && !nets.contains(&n) {
                        nets.push(n);
                    }
                }
            }
        }
        for n in nets {
            if self.flagged.contains(&n) {
                continue;
            }
            let driven =
                self.board.pins_on[n as usize].iter().any(|&(s, p)| self.board.syms[s].pins[p].etype == "power_out");
            if driven {
                self.flagged.insert(n);
                continue;
            }
            let mine: Vec<(usize, usize)> = self.board.pins_on[n as usize]
                .iter()
                .copied()
                .filter(|k| self.pins.has(*k) && self.d.placed.contains_key(&k.0))
                .collect();
            if mine.is_empty() {
                continue;
            }
            // An island is a power symbol beside its flag: only a supply has one.
            let supply = self.board.net(n).kind.is_supply();
            if self.flag_off_symbol(n) || self.auto_power(&mine, n, true) || (supply && self.flag_island(n, mine[0])) {
                self.flagged.insert(n);
            } else {
                self.d.facts.push(Fact::error(
                    "sch.unflagged",
                    format!(
                        "{}: no clean spot for its PWR_FLAG, so KiCad's ERC finds its power pins undriven",
                        self.net_name(n)
                    ),
                ));
            }
        }
    }

    /// The net's power symbol wired to a PWR_FLAG, standing alone under the region's drawing: where no pin and no
    /// symbol of the net has room for the flag.
    fn flag_island(&mut self, net: u32, pin: (usize, usize)) -> bool {
        let Some(d) = self.d.drawn else { return false };
        let ground = self.board.net(net).kind == NetKind::Ground;
        let natural = if ground { Side::Bottom } else { Side::Top };
        for k in 0..40 {
            for i in 0..20 {
                let p = q((
                    crate::geom::snap(d.x0, G) + i as f64 * 2.0 * PITCH,
                    crate::geom::snap(d.y1, G) + PITCH * (2 + k) as f64,
                ));
                let saved = self.save();
                // Far enough apart that the two names do not meet.
                let gap =
                    crate::geom::snap((font::width(self.net_label(net)) + font::width("PWR_FLAG")) / 2.0 + 1.5, PITCH);
                if self.try_power(net, p, natural, false, pin, Stub::straight(p, Side::Right, 0.0)) {
                    let q2 = q(step(p, Side::Right, gap));
                    if self.try_power(net, q2, Side::Top, true, pin, Stub::straight(p, Side::Right, gap)) {
                        if let Some(sym) = self.d.powers.iter_mut().rev().find(|x| !x.flag) {
                            sym.island = true;
                        }
                        return true;
                    }
                }
                self.back(saved);
            }
        }
        false
    }

    /// A flag on a branch off one of the net's power symbols' stubs, where no pin has room.
    fn flag_off_symbol(&mut self, net: u32) -> bool {
        let spots: Vec<(Pt, Side, (usize, usize))> = self
            .d
            .powers
            .iter()
            .filter(|p| p.net == net && !p.flag)
            .filter_map(|p| match p.port {
                // The way the stub's last leg runs.
                Port::Stub { sym, pin, side, turn, .. } => Some((p.at, turn.map_or(side, |t| t.side), (sym, pin))),
                _ => None,
            })
            .collect();
        for len in [PITCH, 2.0 * PITCH, 3.0 * PITCH, 4.0 * PITCH] {
            for &(at, side, pin) in &spots {
                let ways = match side {
                    Side::Left | Side::Right => [Side::Top, Side::Bottom, side],
                    _ => [Side::Left, Side::Right, side],
                };
                for a in ways {
                    if a == side.opposite() {
                        continue;
                    }
                    let end = q(step(at, a, len));
                    for points in [Side::Top, a] {
                        if points == a.opposite() {
                            continue;
                        }
                        if self.try_power(net, end, points, true, pin, Stub::straight(at, a, len)) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

/// A `SchLabel` or `SchPower` line, applied over the drawing.
enum NameLine {
    Label(pcbc_model::sch::SchLabel),
    Power(pcbc_model::sch::SchPower),
}

impl NameLine {
    fn span(&self) -> &Span {
        match self {
            NameLine::Label(l) => &l.at,
            NameLine::Power(l) => &l.at,
        }
    }
}

/// Two ports the same within the file's precision.
fn port_eq(a: &Port, b: &Port) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() < 1e-3;
    match (a, b) {
        (
            Port::Stub { sym: s1, pin: p1, side: d1, stub: l1, turn: t1 },
            Port::Stub { sym: s2, pin: p2, side: d2, stub: l2, turn: t2 },
        ) => {
            let turns = match (t1, t2) {
                (None, None) => true,
                (Some(a), Some(b)) => a.side == b.side && close(a.mm, b.mm),
                _ => false,
            };
            (s1, p1, d1) == (s2, p2, d2) && close(*l1, *l2) && turns
        }
        (Port::Wire { sym: s1, pin: p1, offset: o1 }, Port::Wire { sym: s2, pin: p2, offset: o2 }) => {
            (s1, p1) == (s2, p2) && close(o1.0, o2.0) && close(o1.1, o2.1)
        }
        _ => false,
    }
}

/// The two sides across a node's wire, in the order a hanger tries them: toward its far net's rail (a supply up, a
/// ground down) first.
fn perpendiculars(out: Side, far: Option<NetKind>) -> (Side, Side) {
    match out {
        Side::Left | Side::Right => match far {
            Some(NetKind::Power) => (Side::Top, Side::Bottom),
            _ => (Side::Bottom, Side::Top),
        },
        _ => (Side::Right, Side::Left),
    }
}
