//! A region's drawing, in the region's own frame (its lead anchor's origin at (0, 0)).
//!
//! **One pass, first clean candidate.** Every object is decided once, in a fixed order (the region's anchors, each
//! followed by what hangs off it, breadth first), by trying candidates in a fixed order and keeping the first one the
//! occupancy index (`occ`) finds clean: nothing is pushed, flipped or repaired afterwards. So the hard readability
//! numbers are zero by construction, and a lock is a fixed point by construction: a core line is applied at the turn
//! the layout would decide its object, so a line equal to what the layout decides changes nothing; a pose a line fixes
//! is held from the start, and the objects decided before it never needed its room (it was placed after them, clear
//! of them).
//!
//! **What hangs where.** Each anchor's pins, in pin order, are nodes. A two-pin part on a node's signal net hangs off
//! it; its other pin is a node in turn (a passive unit: R6 off J2.3, C7 and C8 off R6.2). A part on supplies only (a
//! decoupling bank) hangs off the node a `Path()` names beside it, else the first node on its rail. A part reached by
//! no node is an anchor of its own. Off a node the hangers drop across its wire (a resistor to a rail, a capacitor
//! to ground), one tap after another out from the pin, and a series part with its own hangers continues the wire in
//! line. A wire is drawn only where it is clean and within the net's wire limit; otherwise the two ends are named.
//!
//! **Names.** Every connected group of a net carries its name: a label on its wire or at the end of a stub off one of
//! its pins (a signal), a power symbol at the end of a stub (a supply), a no-connect mark (an unbound pin).

use crate::font::{self, HJust};
use crate::geom::{add, overlaps, q, rect, side_from, step, translate, Orient, Pt, Rect, Seg};
use crate::locks::{Locks, Relation};
use crate::net::{Board, Kind as NetKind, Sym};
use crate::occ::{Kind, Occ, PointKind, NONE};
use crate::regions::Region;
use pcbc_model::sch::{FieldName, Mirror, Side};
use pcbc_model::Fact;
use std::collections::{BTreeMap, BTreeSet};

pub const G: f64 = 1.27;
const PITCH: f64 = 2.54;
/// How far out a hanger may go from its node before it is drawn free and named at both ends.
const MAX_REACH: f64 = 60.96;
/// The clearance kept between two bodies (a grid step).
const BODY_GAP: f64 = 1.27;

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

/// Where a label or power symbol stands: at the end of a stub off a pin, or on its group's wire.
#[derive(Clone, Debug, PartialEq)]
pub enum Port {
    Stub { sym: usize, pin: usize, side: Side, stub: f64 },
    Wire { sym: usize, pin: usize, offset: Pt },
}

#[derive(Clone, Debug)]
pub struct LabelOut {
    pub net: u32,
    pub at: Pt,
    pub runs: Side,
    pub port: Port,
    pub locked: Option<u32>,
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
        Side::Bottom => step(at, points, if ground { 3.81 } else { 3.81 }),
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
            Some(Relation::Below { .. }) | Some(Relation::Anchor) | None => {
                if !roots.contains(&m) && !st.parent.contains_key(&m) {
                    roots.push(m);
                }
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

/// The drawing of one region.
pub struct Layout<'a> {
    pub board: &'a Board,
    pub locks: &'a Locks,
    pub d: Drawing,
    /// Union-find over pin groups: (symbol, pin) → group id.
    group_of: BTreeMap<(usize, usize), usize>,
    parent: Vec<usize>,
    named: Vec<bool>,
    /// Locked poses held before their turn: their occupancy ids.
    held: BTreeMap<usize, Vec<u32>>,
    /// Supply nets that already have their PWR_FLAG (across regions).
    pub flagged: &'a mut BTreeSet<u32>,
    /// Inside a candidate: a failure is the candidate's, not a fact.
    quiet: u32,
    /// `PCBC_SCH_TRACE=REF.PIN`: print why each spot for that pin's name is refused.
    trace_pin: bool,
    /// The side the region's connectors face (toward its hub).
    pub face: Option<Side>,
}

/// What a node's hangers changed, so they can be drawn again.
struct Snapshot {
    mark: crate::occ::Mark,
    labels: usize,
    powers: usize,
    ncs: usize,
    wires: usize,
    order: usize,
    facts: usize,
    drawn: Option<Rect>,
    placed: BTreeMap<usize, Placed>,
    how: BTreeMap<usize, How>,
    #[allow(clippy::type_complexity)]
    groups: (BTreeMap<(usize, usize), usize>, Vec<usize>, Vec<bool>),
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
            group_of: BTreeMap::new(),
            parent: Vec::new(),
            named: Vec::new(),
            held: BTreeMap::new(),
            flagged,
            quiet: 0,
            trace_pin: false,
            face: None,
        }
    }

    fn find(&mut self, g: usize) -> usize {
        let mut r = g;
        while self.parent[r] != r {
            r = self.parent[r];
        }
        let mut c = g;
        while self.parent[c] != r {
            let n = self.parent[c];
            self.parent[c] = r;
            c = n;
        }
        r
    }

    fn group(&mut self, pin: (usize, usize)) -> usize {
        if let Some(&g) = self.group_of.get(&pin) {
            return self.find(g);
        }
        let g = self.parent.len();
        self.parent.push(g);
        self.named.push(false);
        self.group_of.insert(pin, g);
        g
    }

    fn join(&mut self, a: (usize, usize), b: (usize, usize)) {
        let (ga, gb) = (self.group(a), self.group(b));
        if ga != gb {
            self.parent[gb] = ga;
            self.named[ga] = self.named[ga] || self.named[gb];
        }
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

    /// Hold a locked pose's room before its turn.
    pub fn hold(&mut self, s: usize) {
        if let Some((at, o, _)) = self.locks.pose.get(&s) {
            let sym = self.sym(s);
            let mut ids = vec![self.d.occ.add(Kind::Body, graphics(sym, *at, *o), None, None, s as u32)];
            for i in 0..sym.pins.len() {
                let g = pin_geo(sym, i, *at, *o);
                ids.push(self.d.occ.add_seg(Kind::PinLine, g.line, sym.pins[i].net, s as u32));
            }
            self.held.insert(s, ids);
        }
    }

    fn release(&mut self, s: usize) {
        if let Some(ids) = self.held.remove(&s) {
            for id in ids {
                self.d.occ.remove(id);
            }
        }
    }

    /// The symbol's body and pin lines, if clean (nothing within a grid step of its graphics).
    fn body_clear(&self, s: usize, at: Pt, o: Orient) -> bool {
        let sym = self.sym(s);
        let dbg = std::env::var_os("PCBC_SCH_TRACE").is_some_and(|k| k.to_string_lossy() == sym.key);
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
                if dbg {
                    eprintln!("   body {:?} meets {:?} {:?} owner {}", g, it.kind, it.rect, it.owner);
                }
                return false;
            }
        }
        for i in 0..sym.pins.len() {
            let pg = pin_geo(sym, i, at, o);
            if !self.pin_line_clear(&pg, sym.pins[i].net, s) {
                if dbg {
                    eprintln!("   pin {} line {:?} not clear", sym.pins[i].number, pg.line);
                }
                return false;
            }
        }
        for t in pin_texts(self.board, sym, at, o) {
            if !self.d.occ.rect_clear(&t, Kind::PinText, s as u32, None) {
                if dbg {
                    eprintln!("   pin text {t:?} not clear");
                }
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

    /// Commit a symbol: body, pin lines, pin ends, pin texts.
    fn commit_sym(&mut self, s: usize, at: Pt, o: Orient) {
        let sym = self.sym(s);
        let g = graphics(sym, at, o);
        self.d.occ.add(Kind::Body, g, None, None, s as u32);
        self.grow(g);
        for i in 0..sym.pins.len() {
            let pg = pin_geo(sym, i, at, o);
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

    /// Place a symbol's two fields: their core lines, else the first clean candidate. False when none is clean.
    fn place_texts(&mut self, s: usize, at: Pt, o: Orient) -> Option<[TextSpot; 2]> {
        let names = self.texts_of(s);
        let locked: [Option<TextSpot>; 2] = [FieldName::Reference, FieldName::Value].map(|f| {
            self.locks.text.get(&(s, f)).map(|t| TextSpot {
                at: q(add(at, t.offset)),
                vertical: t.rotate == 90,
                just: match t.justify {
                    Some(pcbc_model::sch::Justify::Left) => HJust::Left,
                    Some(pcbc_model::sch::Justify::Right) => HJust::Right,
                    None => HJust::Center,
                },
                hide: t.hide,
            })
        });
        // A field never stands in front of its own symbol's pins: that is where their wires and names go.
        let sym = self.sym(s);
        let fronts: Vec<Rect> = (0..sym.pins.len())
            .map(|i| {
                let pg = pin_geo(sym, i, at, o);
                Seg::new(step(pg.end, pg.out, 0.3), step(pg.end, pg.out, PITCH)).padded(0.9)
            })
            .collect();
        let mut cands = self.text_candidates(s, at, o);
        for c in cands.iter_mut() {
            for spot in c.iter_mut() {
                spot.at = q(spot.at);
            }
        }
        let clean = |me: &Self, c: &[TextSpot; 2], skip: [bool; 2]| {
            let boxes = [text_box(&names[0], &c[0]), text_box(&names[1], &c[1])];
            (0..2).all(|k| {
                c[k].hide || skip[k] || (me.text_clear(&boxes[k], s) && !fronts.iter().any(|f| overlaps(f, &boxes[k])))
            }) && (c[0].hide || c[1].hide || !overlaps(&boxes[0], &boxes[1]))
        };
        // The layout's own choice first; a locked field then takes its place in that choice. Inside a candidate the
        // locked field must be clean like any spot, so a line equal to the layout's field changes nothing.
        let chosen = cands.iter().find(|c| clean(self, c, [false, false])).copied();
        let pick = match (chosen, locked[0].is_some() || locked[1].is_some()) {
            (Some(c), false) => Some(c),
            (chosen, true) => {
                let mut c = chosen.unwrap_or(cands[0]);
                for k in 0..2 {
                    if let Some(l) = locked[k] {
                        c[k] = l;
                    }
                }
                let forced = [locked[0].is_some() && self.quiet == 0, locked[1].is_some() && self.quiet == 0];
                (chosen.is_some() || forced[0] && forced[1]).then_some(c).filter(|c| clean(self, c, forced))
            }
            (None, false) => None,
        };
        let c = pick?;
        for k in 0..2 {
            if !c[k].hide {
                let b = text_box(&names[k], &c[k]);
                self.d.occ.add(Kind::Field, b, None, None, s as u32);
                self.grow(b);
            }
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
        for &m in &region.members {
            self.hold(m);
        }
        for (i, &(root, below)) in st.roots.iter().enumerate() {
            if !self.place_root(root, below, i == 0) {
                continue;
            }
            self.expand(root, st);
        }
        // Every pin group carries its name.
        let pins: Vec<(usize, usize)> = self.group_of.keys().copied().collect();
        for pin in pins {
            let g = self.group(pin);
            if !self.named[g] {
                self.name_group(pin);
            }
        }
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
        let lock = self.locks.pose.get(&s).cloned();
        self.release(s);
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
        let c = self.text_candidates(s, at, o)[0];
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

    /// The pins of a placed symbol not hanging anything: each named now (its own group).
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
            ok &= self.name_group((s, p));
        }
        ok
    }

    /// The order a root's hung pins are drawn in, and the side each one's hangers drop to: on each side, the pins
    /// whose hangers lean up (toward a supply) from the first pin down, then those that lean down from the last pin
    /// up, so a pin's hangers go out past its neighbours' (no wire crosses a hanger's body).
    fn root_order(&self, root: usize, st: &Structure) -> (Vec<(usize, usize)>, BTreeMap<(usize, usize), Side>) {
        let sym = self.sym(root);
        let Some(pl) = self.d.placed.get(&root) else { return (Vec::new(), BTreeMap::new()) };
        let mut lean = BTreeMap::new();
        let mut by_side: BTreeMap<Side, Vec<(f64, (usize, usize), Side)>> = BTreeMap::new();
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
                if !st.children.get(&(root, p)).is_some_and(|v| !v.is_empty()) {
                    continue;
                }
                let Some(net) = self.sym(root).pins[p].net else { continue };
                let pg = pin_geo(self.sym(root), p, pl.at, pl.orient);
                let len = self.board.net(net).wire_mm.min(25.4);
                if len < PITCH {
                    continue;
                }
                let far = step(pg.end, pg.out, len);
                let r = Seg::new(step(pg.end, pg.out, 0.3), far).padded(0.6);
                corridors.insert((root, p), self.d.occ.add(Kind::Reserve, r, None, Some(net), NONE));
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
                    NetKind::Signal => font::width(self.net_name(net)) + 0.6,
                    _ => 2.0 * PITCH,
                };
                let r = Seg::new(step(pg.end, pg.out, 0.3), step(pg.end, pg.out, len)).padded(0.9);
                fronts.insert(p, self.d.occ.add(Kind::Reserve, r, None, Some(net), NONE));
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
        let Some(kids) = st.children.get(&node) else { return };
        let kids = kids.clone();
        let Some(placed) = self.d.placed.get(&node.0).cloned() else { return };
        let pg = pin_geo(self.sym(node.0), node.1, placed.at, placed.orient);
        let mut ns = NodeState { end: pg.end, out: pg.out, tail: pg.end, reach: 0.0 };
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
        let n = order.len();
        if std::env::var_os("PCBC_SCH_TRACE").is_some_and(|k| k == "ORDER") {
            eprintln!(
                "node {} -> {:?}",
                self.board.pin_name(node.0, node.1),
                order.iter().map(|(c, o)| self.board.pin_name(*c, *o)).collect::<Vec<_>>()
            );
        }
        let snap = self.snapshot();
        let start = ns;
        let mut hung = Vec::new();
        for (i, &(c, own)) in order.iter().enumerate() {
            let last = i + 1 == n;
            let inline_first = series(&(c, own)) || boxed(&(c, own));
            if self.hang(node, &mut ns, c, own, last, inline_first, lean, st) {
                self.d.how.entry(c).or_insert(How::Hang { parent: node.0, pin: node.1, own });
                hung.push((c, own));
            }
        }
        let g = self.group(node);
        if !self.named[g] {
            self.quiet += 1;
            let named = self.name_group(node);
            self.quiet -= 1;
            if !named {
                // The hangers boxed the node's name in: draw again, the name first.
                self.restore_snapshot(snap);
                ns = start;
                self.name_group(node);
                hung.clear();
                for (i, &(c, own)) in order.iter().enumerate() {
                    let last = i + 1 == n;
                    let inline_first = series(&(c, own)) || boxed(&(c, own));
                    if self.hang(node, &mut ns, c, own, last, inline_first, lean, st) {
                        self.d.how.entry(c).or_insert(How::Hang { parent: node.0, pin: node.1, own });
                        hung.push((c, own));
                    }
                }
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
        if let Some((at, o, _)) = self.locks.pose.get(&c).cloned() {
            self.release(c);
            return self.hang_at(node, ns, c, own, at, o, limit, st);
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
        let gap_lock = match self.locks.relation.get(&c).map(|x| &x.0) {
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
        let side_lock = match self.locks.relation.get(&c).map(|x| &x.0) {
            Some(Relation::To { side: Some(s), .. }) => Some(*s),
            _ => None,
        };
        if let Some(sd) = side_lock {
            forms.retain(|f| f.map_or(sd == ns.out, |d| d == sd));
        }
        let mut g = first;
        while g <= MAX_REACH + 1e-6 {
            if g > limit + 1e-6 {
                break;
            }
            let tap = q(step(ns.end, ns.out, g));
            for &form in &forms {
                let want = match form {
                    None => ns.out.opposite(),
                    Some(d) => d.opposite(),
                };
                for o in self.turns(c, own, want) {
                    let pin_off = o.apply(self.sym(c).pins[own].at);
                    let at = q((tap.0 - pin_off.0, tap.1 - pin_off.1));
                    let mark = self.d.occ.mark();
                    if self.try_hang(node, ns, c, own, at, o, tap, st, last) {
                        ns.tail = tap;
                        ns.reach = g;
                        return true;
                    }
                    self.d.occ.rollback(mark);
                }
            }
            g += PITCH;
        }
        // Free: near the node, named at both ends.
        self.hang_free(node, ns, c, own, st)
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
        let dbg = std::env::var_os("PCBC_SCH_TRACE").is_some_and(|k| k.to_string_lossy() == self.sym(c).key);
        if !self.body_clear(c, at, o) {
            if dbg {
                eprintln!("{} at {:?} {:?}: body", self.sym(c).key, at, o);
            }
            return false;
        }
        let wire = Seg::new(ns.tail, tap);
        if !wire.is_point() && !self.d.occ.seg_clear(&wire, net) {
            if dbg {
                eprintln!("{} at {:?} {:?}: wire {:?}", self.sym(c).key, at, o, wire);
            }
            return false;
        }
        // The new part's own pin must land exactly on the tap (it does by construction).
        let saved_labels = self.d.labels.len();
        let saved_powers = self.d.powers.len();
        let saved_ncs = self.d.ncs.len();
        let saved_wires = self.d.wires.len();
        let saved_drawn = self.d.drawn;
        let saved_groups = (self.group_of.clone(), self.parent.clone(), self.named.clone());
        self.commit_sym(c, at, o);
        if !wire.is_point() {
            self.add_wire(wire, net);
        }
        self.quiet += 1;
        let texts = self.place_texts(c, at, o);
        self.quiet -= 1;
        let Some(texts) = texts else {
            if dbg {
                eprintln!("{} at {:?} {:?}: texts", self.sym(c).key, at, o);
            }
            self.restore(saved_labels, saved_powers, saved_ncs, saved_wires, saved_drawn, saved_groups);
            return false;
        };
        self.join(node, (c, own));
        self.d.placed.insert(c, Placed { at, orient: o, texts });
        self.quiet += 1;
        let mut named = self.name_free_pins(c, st);
        // The last hanger of a node leaves room for the node's own name.
        if named && last {
            let g = self.group(node);
            if !self.named[g] {
                named = self.name_group(node);
            }
        }
        self.quiet -= 1;
        if !named {
            if dbg {
                eprintln!("{} at {:?} {:?}: far pins unnamed", self.sym(c).key, at, o);
            }
            self.d.placed.remove(&c);
            self.restore(saved_labels, saved_powers, saved_ncs, saved_wires, saved_drawn, saved_groups);
            return false;
        }
        self.d.order.push(c);
        true
    }

    /// Everything drawn so far, to draw a node's hangers again.
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            mark: self.d.occ.mark(),
            labels: self.d.labels.len(),
            powers: self.d.powers.len(),
            ncs: self.d.ncs.len(),
            wires: self.d.wires.len(),
            order: self.d.order.len(),
            facts: self.d.facts.len(),
            drawn: self.d.drawn,
            placed: self.d.placed.clone(),
            how: self.d.how.clone(),
            groups: (self.group_of.clone(), self.parent.clone(), self.named.clone()),
        }
    }

    fn restore_snapshot(&mut self, s: Snapshot) {
        self.d.occ.rollback(s.mark);
        self.d.order.truncate(s.order);
        self.d.facts.truncate(s.facts);
        self.d.placed = s.placed;
        self.d.how = s.how;
        self.restore(s.labels, s.powers, s.ncs, s.wires, s.drawn, s.groups);
    }

    #[allow(clippy::type_complexity)]
    fn restore(
        &mut self,
        labels: usize,
        powers: usize,
        ncs: usize,
        wires: usize,
        drawn: Option<Rect>,
        groups: (BTreeMap<(usize, usize), usize>, Vec<usize>, Vec<bool>),
    ) {
        self.d.labels.truncate(labels);
        self.d.powers.truncate(powers);
        self.d.ncs.truncate(ncs);
        self.d.wires.truncate(wires);
        self.d.drawn = drawn;
        self.group_of = groups.0;
        self.parent = groups.1;
        self.named = groups.2;
    }

    /// A hanger at a locked pose: a wire from the node to it when one is clean (straight, or one bend), else both
    /// ends named.
    #[allow(clippy::too_many_arguments)]
    fn hang_at(
        &mut self,
        node: (usize, usize),
        ns: &mut NodeState,
        c: usize,
        own: usize,
        at: Pt,
        o: Orient,
        limit: f64,
        st: &Structure,
    ) -> bool {
        let net = self.sym(node.0).pins[node.1].net.unwrap_or(0);
        self.commit_sym(c, at, o);
        let pin = pin_geo(self.sym(c), own, at, o).end;
        // The wire the layout draws for a hanger there: on the node's line, out past the last tap, within the limit.
        let on_line = side_from(ns.end, pin) == Some(ns.out);
        let dist = (pin.0 - ns.end.0).abs() + (pin.1 - ns.end.1).abs();
        let mut wired = false;
        if on_line && dist <= limit + 1e-6 && dist > ns.reach + 1e-6 {
            let w = Seg::new(ns.tail, pin);
            if self.d.occ.seg_clear(&w, net) {
                self.add_wire(w, net);
                wired = true;
            }
        }
        let texts = self.place_texts(c, at, o).unwrap_or_else(|| self.forced_texts(c, at, o));
        self.d.placed.insert(c, Placed { at, orient: o, texts });
        if wired {
            self.join(node, (c, own));
            ns.tail = pin;
            ns.reach = dist;
        } else {
            self.name_group((c, own));
            self.d.how.insert(c, How::Free { parent: node.0, pin: node.1, own });
        }
        self.name_free_pins(c, st);
        self.d.order.push(c);
        true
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
                        let mark = self.d.occ.mark();
                        let saved = (
                            self.d.labels.len(),
                            self.d.powers.len(),
                            self.d.ncs.len(),
                            self.d.wires.len(),
                            self.d.drawn,
                        );
                        let groups = (self.group_of.clone(), self.parent.clone(), self.named.clone());
                        if self.body_clear(c, at, o) {
                            self.commit_sym(c, at, o);
                            self.quiet += 1;
                            let texts = self.place_texts(c, at, o);
                            self.quiet -= 1;
                            if let Some(texts) = texts {
                                self.d.placed.insert(c, Placed { at, orient: o, texts });
                                self.quiet += 1;
                                let named = self.name_group((c, own)) && self.name_free_pins(c, st);
                                self.quiet -= 1;
                                if named {
                                    self.d.order.push(c);
                                    self.d.how.insert(c, How::Free { parent: node.0, pin: node.1, own });
                                    let _ = ns;
                                    return true;
                                }
                                self.d.placed.remove(&c);
                            }
                        }
                        self.d.occ.rollback(mark);
                        self.restore(saved.0, saved.1, saved.2, saved.3, saved.4, groups);
                    }
                }
            }
        }
        self.d.facts.push(Fact::error(
            "sch.unplaced",
            format!(
                "{}: no clean place near {} within 100 mm; the sheet leaves it out",
                self.sym(c).key,
                self.board.pin_name(node.0, node.1)
            ),
        ));
        false
    }

    fn add_wire(&mut self, w: Seg, net: u32) {
        let w = Seg::new(q(w.a), q(w.b));
        self.d.occ.add_seg(Kind::Wire, w, Some(net), NONE);
        self.d.occ.add_point(w.a, net, PointKind::WireEnd, NONE);
        self.d.occ.add_point(w.b, net, PointKind::WireEnd, NONE);
        self.grow(w.bounds());
        self.d.wires.push((w, net));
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
        // Locks on any pin of the group.
        let members: Vec<(usize, usize)> =
            self.group_of.keys().copied().filter(|&k| self.group_of.get(&k).is_some()).collect::<Vec<_>>();
        let mut mine = Vec::new();
        for k in members {
            if self.group(k) == g {
                mine.push(k);
            }
        }
        let mut locked = false;
        let mut lines = 0;
        for &k in &mine {
            if let Some(l) = self.locks.label.get(&k).cloned() {
                lines += 1;
                if self.apply_label_lock(k, &l, net) {
                    locked = true;
                }
            }
            if let Some(l) = self.locks.power.get(&k).cloned() {
                lines += 1;
                if self.apply_power_lock(k, &l, net) {
                    locked = true;
                }
            }
        }
        if locked {
            self.named[g] = true;
            return true;
        }
        if lines > 0 && self.quiet > 0 {
            // Inside a candidate, the group's locked name has no clean spot: the candidate is refused.
            return false;
        }
        let kind = self.board.net(net).kind;
        self.trace_pin =
            std::env::var_os("PCBC_SCH_TRACE").is_some_and(|k| k.to_string_lossy() == self.board.pin_name(s, p));
        let ok = if kind == NetKind::Signal { self.auto_label(&mine, net) } else { self.auto_power(&mine, net, false) };
        if ok {
            let g = self.group(pin);
            self.named[g] = true;
        } else if self.quiet == 0 {
            self.d.facts.push(Fact::error(
                "sch.unnamed",
                format!(
                    "{}: no clean spot for {}'s {} within 12.7 mm of its pins; the sheet leaves the group unnamed",
                    self.board.pin_name(s, p),
                    self.net_name(net),
                    if kind == NetKind::Signal { "label" } else { "power symbol" }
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
        let name = self.net_name(net).to_string();
        // On a wire of the group, reading along it, nearest its first pin.
        let wires: Vec<Seg> = self
            .d
            .wires
            .iter()
            .filter(|(w, n)| *n == net && mine.iter().any(|&(s, p)| self.wire_in_group(w, s, p)))
            .map(|(w, _)| *w)
            .collect();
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
        for k in 0..12 {
            for (s, p, pg) in self.ports(mine) {
                let base = self.ray_reach(pg.end, pg.out, net);
                let stub = base + k as f64 * PITCH;
                let at = q(step(pg.end, pg.out, stub));
                if self.try_label(net, &name, at, pg.out, Some((s, p)), Some((pg.end, pg.out, stub))) {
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
                    if self.try_label(net, &name, at, side, Some((s, p)), Some((pg.end, side, stub))) {
                        return true;
                    }
                }
            }
        }
        false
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

    /// Whether a wire belongs to the group of pin (s, p): it is joined to it through wires of its net.
    fn wire_in_group(&self, w: &Seg, s: usize, p: usize) -> bool {
        let Some(pl) = self.d.placed.get(&s) else { return false };
        let start = pin_geo(self.sym(s), p, pl.at, pl.orient).end;
        let net = self.sym(s).pins[p].net;
        let mine: Vec<Seg> = self.d.wires.iter().filter(|(_, n)| Some(*n) == net).map(|(w, _)| *w).collect();
        let mut reached: Vec<Seg> = Vec::new();
        let mut frontier: Vec<Pt> = vec![start];
        while let Some(pt) = frontier.pop() {
            for x in &mine {
                if reached.contains(x) {
                    continue;
                }
                if x.touches(pt) {
                    reached.push(*x);
                    frontier.push(x.a);
                    frontier.push(x.b);
                }
            }
        }
        reached.contains(w)
    }

    /// Try a label at `at` (with its stub from a pin when `stub` is given); commit when clean.
    fn try_label(
        &mut self,
        net: u32,
        name: &str,
        at: Pt,
        runs: Side,
        pin: Option<(usize, usize)>,
        stub: Option<(Pt, Side, f64)>,
    ) -> bool {
        let r = font::label_box(name, at, runs);
        if !self.d.occ.rect_clear(&r, Kind::Label, NONE, Some(net)) {
            if self.trace_pin {
                let hits: Vec<String> = self
                    .d
                    .occ
                    .near(&r)
                    .iter()
                    .filter(|it| overlaps(&r.grow(0.3), &it.rect))
                    .map(|it| format!("{:?}@{:?} owner {} net {:?}", it.kind, it.rect, it.owner, it.net))
                    .collect();
                eprintln!("label {name} at {at:?} runs {runs:?}: {hits:?}");
            }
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
        if let Some((from, side, len)) = stub {
            let base = self.ray_reach(from, side, net);
            if len > base + 1e-6 {
                let w = Seg::new(q(step(from, side, base)), at);
                if !self.d.occ.seg_clear(&w, net) {
                    return false;
                }
                self.add_wire(w, net);
            }
        }
        self.d.occ.add(Kind::Label, r, None, Some(net), NONE);
        self.d.occ.add_point(at, net, PointKind::Label, NONE);
        self.grow(r);
        let (s, p) = pin.unwrap_or((0, 0));
        let port = match stub {
            Some((_, side, len)) => Port::Stub { sym: s, pin: p, side, stub: len },
            None => {
                let pl = &self.d.placed[&s];
                let end = pin_geo(self.sym(s), p, pl.at, pl.orient).end;
                Port::Wire { sym: s, pin: p, offset: q((at.0 - end.0, at.1 - end.1)) }
            }
        };
        self.d.labels.push(LabelOut { net, at, runs, port, locked: None });
        true
    }

    fn auto_power(&mut self, mine: &[(usize, usize)], net: u32, flag: bool) -> bool {
        let ground = self.board.net(net).kind == NetKind::Ground;
        let natural = if flag || !ground { Side::Top } else { Side::Bottom };
        // Upright at the pin or one grid step out first, then pointing out along the pin, then the rest, farther.
        let mut tries: Vec<(f64, Option<Side>)> =
            vec![(0.0, Some(natural)), (PITCH, Some(natural)), (0.0, None), (PITCH, None)];
        for k in 2..12 {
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
                    if self.try_power(net, at, points, flag, (s, p), (pg.end, pg.out, stub)) {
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
                        if self.try_power(net, at, points, flag, (s, p), (pg.end, side, stub)) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn try_power(
        &mut self,
        net: u32,
        at: Pt,
        points: Side,
        flag: bool,
        pin: (usize, usize),
        stub: (Pt, Side, f64),
    ) -> bool {
        let ground = self.board.net(net).kind == NetKind::Ground;
        let name = if flag { "PWR_FLAG".to_string() } else { self.net_name(net).to_string() };
        let (graphic, text, _) = power_boxes(at, points, &name, ground && !flag, flag);
        if !self.d.occ.rect_clear(&graphic, Kind::Power, NONE, Some(net))
            || !self.d.occ.rect_clear(&text, Kind::PowerText, NONE, Some(net))
        {
            if self.trace_pin {
                let both = graphic.union(text);
                let hits: Vec<String> = self
                    .d
                    .occ
                    .near(&both)
                    .iter()
                    .filter(|it| overlaps(&graphic.grow(0.3), &it.rect) || overlaps(&text.grow(0.3), &it.rect))
                    .map(|it| format!("{:?}@{:?} owner {} net {:?}", it.kind, it.rect, it.owner, it.net))
                    .collect();
                eprintln!("power {name} at {at:?} points {points:?}: {hits:?}");
            }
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
        let (from, side, len) = stub;
        let base = self.ray_reach(from, side, net);
        if len > base + 1e-6 {
            let w = Seg::new(q(step(from, side, base)), at);
            if !self.d.occ.seg_clear(&w, net) {
                return false;
            }
            // The stub may not run through its own symbol's graphic or name.
            if w.through(&graphic) || w.through(&text) {
                return false;
            }
            self.add_wire(w, net);
        }
        self.d.occ.add(Kind::Power, graphic, None, Some(net), NONE);
        self.d.occ.add(Kind::PowerText, text, None, Some(net), NONE);
        self.d.occ.add_point(at, net, PointKind::PowerPin, NONE);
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
            port: Port::Stub { sym: pin.0, pin: pin.1, side, stub: len },
            locked: None,
            ground: ground && !flag,
            island: false,
        });
        true
    }

    fn apply_label_lock(&mut self, pin: (usize, usize), l: &pcbc_model::sch::SchLabel, net: u32) -> bool {
        let Some(pl) = self.d.placed.get(&pin.0).cloned() else { return false };
        let pg = pin_geo(self.sym(pin.0), pin.1, pl.at, pl.orient);
        let at = match l.on_wire {
            Some(off) => q(add(pg.end, off)),
            None => q(step(pg.end, l.side, l.stub)),
        };
        let name = self.net_name(net).to_string();
        if self.quiet > 0 {
            let stub = match l.on_wire {
                Some(_) => None,
                None => Some((pg.end, l.side, l.stub)),
            };
            if !self.try_label(net, &name, at, l.side, Some(pin), stub) {
                return false;
            }
            if let Some(last) = self.d.labels.last_mut() {
                last.locked = Some(l.at.line);
                if let Some(off) = l.on_wire {
                    last.port = Port::Wire { sym: pin.0, pin: pin.1, offset: off };
                }
            }
            return true;
        }
        let r = font::label_box(&name, at, l.side);
        let base = self.ray_reach(pg.end, l.side, net);
        if l.stub > base + 1e-6 && l.on_wire.is_none() {
            self.add_wire(Seg::new(q(step(pg.end, l.side, base)), at), net);
        }
        self.d.occ.add(Kind::Label, r, None, Some(net), NONE);
        self.d.occ.add_point(at, net, PointKind::Label, NONE);
        self.grow(r);
        self.d.labels.push(LabelOut {
            net,
            at,
            runs: l.side,
            port: match l.on_wire {
                Some(off) => Port::Wire { sym: pin.0, pin: pin.1, offset: off },
                None => Port::Stub { sym: pin.0, pin: pin.1, side: l.side, stub: l.stub },
            },
            locked: Some(l.at.line),
        });
        true
    }

    fn apply_power_lock(&mut self, pin: (usize, usize), l: &pcbc_model::sch::SchPower, net: u32) -> bool {
        let Some(pl) = self.d.placed.get(&pin.0).cloned() else { return false };
        let pg = pin_geo(self.sym(pin.0), pin.1, pl.at, pl.orient);
        let at = q(step(pg.end, l.side, l.stub));
        let ground = self.board.net(net).kind == NetKind::Ground;
        let points = [Side::Top, Side::Bottom, Side::Left, Side::Right]
            .into_iter()
            .find(|&s| power_rotate(s, ground) == l.rotate % 360)
            .unwrap_or(if ground { Side::Bottom } else { Side::Top });
        let name = self.net_name(net).to_string();
        if self.quiet > 0 {
            if !self.try_power(net, at, points, false, pin, (pg.end, l.side, l.stub)) {
                return false;
            }
            if let Some(last) = self.d.powers.last_mut() {
                last.locked = Some(l.at.line);
            }
            return true;
        }
        let (graphic, text, _) = power_boxes(at, points, &name, ground, false);
        let base = self.ray_reach(pg.end, l.side, net);
        if l.stub > base + 1e-6 {
            self.add_wire(Seg::new(q(step(pg.end, l.side, base)), at), net);
        }
        self.d.occ.add(Kind::Power, graphic, None, Some(net), NONE);
        self.d.occ.add(Kind::PowerText, text, None, Some(net), NONE);
        self.d.occ.add_point(at, net, PointKind::PowerPin, NONE);
        self.grow(graphic.union(text));
        self.d.powers.push(PowerOut {
            net,
            at,
            points,
            lib: if ground { self.board.ground_lib } else { self.board.supply_lib },
            flag: false,
            port: Port::Stub { sym: pin.0, pin: pin.1, side: l.side, stub: l.stub },
            locked: Some(l.at.line),
            ground,
            island: false,
        });
        true
    }

    /// A PWR_FLAG on each supply net this region draws first, so KiCad's ERC knows the net is driven (a net with a
    /// power output pin of its own needs none).
    fn flags(&mut self, region: &Region) {
        let mut nets: Vec<u32> = Vec::new();
        for &s in &region.members {
            for p in &self.sym(s).pins {
                if let Some(n) = p.net {
                    if self.board.net(n).kind.is_supply() && !nets.contains(&n) {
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
            let mine: Vec<(usize, usize)> = self
                .group_of
                .keys()
                .copied()
                .filter(|&(s, p)| self.board.syms[s].pins[p].net == Some(n) && self.d.placed.contains_key(&s))
                .collect();
            if mine.is_empty() {
                continue;
            }
            if self.flag_off_symbol(n) || self.auto_power(&mine, n, true) || self.flag_island(n, mine[0]) {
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
        self.trace_pin = std::env::var_os("PCBC_SCH_TRACE").is_some_and(|k| k == "ISLAND");
        let ground = self.board.net(net).kind == NetKind::Ground;
        let natural = if ground { Side::Bottom } else { Side::Top };
        for k in 0..40 {
            for i in 0..20 {
                let p = q((
                    crate::geom::snap(d.x0, G) + i as f64 * 2.0 * PITCH,
                    crate::geom::snap(d.y1, G) + PITCH * (2 + k) as f64,
                ));
                let mark = self.d.occ.mark();
                let saved =
                    (self.d.labels.len(), self.d.powers.len(), self.d.ncs.len(), self.d.wires.len(), self.d.drawn);
                let groups = (self.group_of.clone(), self.parent.clone(), self.named.clone());
                // Far enough apart that the two names do not meet.
                let gap =
                    crate::geom::snap((font::width(self.net_name(net)) + font::width("PWR_FLAG")) / 2.0 + 1.5, PITCH);
                if self.try_power(net, p, natural, false, pin, (p, Side::Right, 0.0)) {
                    let q2 = q(step(p, Side::Right, gap));
                    if self.try_power(net, q2, Side::Top, true, pin, (p, Side::Right, gap)) {
                        if let Some(sym) = self.d.powers.iter_mut().rev().find(|x| !x.flag) {
                            sym.island = true;
                        }
                        return true;
                    }
                }
                self.d.occ.rollback(mark);
                self.restore(saved.0, saved.1, saved.2, saved.3, saved.4, groups);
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
                Port::Stub { sym, pin, side, .. } => Some((p.at, side, (sym, pin))),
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
                        if self.try_power(net, end, points, true, pin, (at, a, len)) {
                            return true;
                        }
                    }
                }
            }
        }
        false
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
