//! A board's current loops as conductors, measured by `inductance::loop_inductance` (docs/inductance.md, "On a routed
//! board"; the Python tree's `loop_measure.py`, ported with its known-answer tests). Two layers:
//!
//! - **`close`**, the judgement every caller shares: a loop's conductors in order (a `Chain`), on one side of its
//!   reference plane (a `Side`), screened against the plane's copper (`Cover`): more than `DISPLACED_MAX` of the ideal
//!   return current where the plane has no copper, or of a plate pair's field where either plate has none, and the
//!   number is withheld with the nearest such point; otherwise the image model's sum, plus each plate pair's term, with
//!   the nH each step holds. Placement's model (`pcbc-place::loops`) and the routed board below both close through it.
//! - **`measure`** on a routed board (`Board`): each net step is the shortest route through that net's copper on the
//!   loop's side of its plane (tracks, arcs as two chords, vias, pads' own copper); a via of the plane's net goes down
//!   to it; a route through its own plane beyond the reference plane crosses the plate pair. A part step is a straight
//!   bar between the two pad centres, as wide as the narrower pad across that line (the part's own ESL is its
//!   datasheet's, not counted).
//!
//! The number is an upper bound on the high-frequency loop inductance under the plane's idealisation: one route per net
//! step and a uniform current each store at least the least-energy distribution's energy (docs/inductance.md). The
//! caller names which loops to measure (the declared `Loop()`s and each decap's loop to the load it serves): the Python
//! tree's guess (a capacitor named `C…`, an IC by pad count) is not ported, since place knows each decap's load.

use crate::inductance::{cavity_pair, loop_inductance, Conductor, OutOfRange, Section};
use std::cell::RefCell;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};
use std::rc::Rc;

/// The image model's stated limit on the plane (docs/inductance.md): at most this share of the ideal return current
/// (the surface current a perfect, unbounded plane would carry under the loop's tracks) may fall where the plane has no
/// copper; the same limit holds a plate pair's field. A screen of the model's validity, not a board number: past it
/// the number is withheld (a fact naming the nearest uncovered point) and a field solver is the tool that answers.
pub const DISPLACED_MAX: f64 = 0.05;

/// How far either side of a track the return current is sampled, in heights above the plane: within 5 h lies
/// (2/pi) atan(5) = 87 % of a line current's image current; the tails beyond are left out of both the covered and the
/// total share alike.
pub const LORENTZ_REACH: f64 = 5.0;

/// Two copper ends this close are one point, mm (pcbc writes copper on a 1e-4 mm grid).
const TOUCH: f64 = 1e-3;

/// A point, mm.
type Pt = (f64, f64);
/// A box, mm: x0, y0, x1, y1.
type Box4 = (f64, f64, f64, f64);
/// A disc: its centre and radius, mm.
type Disc = (f64, f64, f64);
/// A track piece: its layer, its ends, its width.
type SegPiece = (String, Pt, Pt, f64);
/// A via: its centre, land size, drill, and the copper layers it spans.
type ViaPiece = (Pt, f64, f64, Vec<String>);
/// A track edge of the graph: its two nodes, its width, its box.
type SegEdge = (usize, usize, f64, Box4);

// ------------------------------------------------------------------------------------------------------ The stack

/// One item of the stack, top to bottom.
#[derive(Clone, Debug, PartialEq)]
pub enum Layer {
    Copper { name: String, t: f64 },
    Dielectric { t: f64 },
}

/// The board's stack and its via plating, mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub items: Vec<Layer>,
    pub via_plating: f64,
}

impl Stack {
    pub fn copper_layers(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter_map(|l| match l {
                Layer::Copper { name, .. } => Some(name.as_str()),
                Layer::Dielectric { .. } => None,
            })
            .collect()
    }

    fn index(&self, layer: &str) -> Option<usize> {
        self.items.iter().position(|l| matches!(l, Layer::Copper { name, .. } if name == layer))
    }

    pub fn copper_t(&self, layer: &str) -> f64 {
        match self.index(layer).map(|i| &self.items[i]) {
            Some(Layer::Copper { t, .. }) => *t,
            _ => 0.0,
        }
    }

    /// Each copper layer's (top, bottom) depth from the board's top surface.
    pub fn depth(&self) -> BTreeMap<String, (f64, f64)> {
        let mut out = BTreeMap::new();
        let mut z = 0.0;
        for l in &self.items {
            match l {
                Layer::Copper { name, t } => {
                    out.insert(name.clone(), (z, z + t));
                    z += t;
                }
                Layer::Dielectric { t } => z += t,
            }
        }
        out
    }

    /// The height between two copper layers: every item between them, 4 dp.
    pub fn between(&self, a: &str, b: &str) -> Option<f64> {
        let (i, j) = (self.index(a)?, self.index(b)?);
        let (i, j) = (i.min(j), i.max(j));
        let h: f64 = self.items[i + 1..j]
            .iter()
            .map(|l| match l {
                Layer::Copper { t, .. } | Layer::Dielectric { t } => *t,
            })
            .sum();
        Some((h * 1e4).round() / 1e4)
    }

    fn neighbour(&self, layer: &str, step: i32) -> Option<String> {
        let names = self.copper_layers();
        let i = names.iter().position(|n| *n == layer)? as i32 + step;
        (i >= 0).then(|| names.get(i as usize).map(|s| s.to_string())).flatten()
    }

    pub fn plane_below(&self, layer: &str) -> Option<String> {
        self.neighbour(layer, 1)
    }

    pub fn plane_above(&self, layer: &str) -> Option<String> {
        self.neighbour(layer, -1)
    }

    /// The adjacent copper layer a declared plane pours on, nearer first, the one below on a tie: (height, layer).
    pub fn reference(&self, layer: &str, planes: &[(String, String)]) -> Option<(f64, String)> {
        let declared: BTreeSet<&str> = planes.iter().map(|(_, l)| l.as_str()).collect();
        let mut found: Vec<(f64, u8, String)> = Vec::new();
        for (order, r) in [(0u8, self.plane_below(layer)), (1u8, self.plane_above(layer))] {
            if let Some(r) = r {
                if declared.contains(r.as_str()) {
                    found.push((self.between(layer, &r)?, order, r));
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        found.into_iter().next().map(|(h, _, r)| (h, r))
    }
}

// ------------------------------------------------------------------------------------------------------ The side

/// The half of the board a loop lives in: its reference plane (or none), each allowed layer's centre height above the
/// plane's facing surface (or above the board's bottom with no plane), and the planes beyond the reference plane that
/// a via may reach through it (net → (layer, the plate gap)).
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub plane: Option<(String, String)>,
    pub height: BTreeMap<String, f64>,
    pub words: String,
    pub cavity: BTreeMap<String, (String, f64)>,
}

impl Side {
    pub fn z(&self, layer: &str) -> f64 {
        self.height.get(layer).copied().unwrap_or(0.0)
    }

    /// The side of a loop whose first station is on `layer`.
    pub fn of(stack: &Stack, planes: &[(String, String)], layer: &str) -> Side {
        let depth = stack.depth();
        let centre = |l: &str| depth.get(l).map(|(t, b)| (t + b) / 2.0).unwrap_or(0.0);
        let r6 = |v: f64| (v * 1e6).round() / 1e6;
        let Some((_, rl)) = stack.reference(layer, planes) else {
            let bottom = depth.values().map(|(_, b)| *b).fold(0.0, f64::max);
            let height = depth.keys().map(|l| (l.clone(), r6(bottom - centre(l)))).collect();
            return Side { plane: None, height, words: format!("no plane above or below {layer}: free space"), cavity: BTreeMap::new() };
        };
        let mut sorted: Vec<&(String, String)> = planes.iter().collect();
        sorted.sort();
        let net = sorted.iter().find(|(_, l)| *l == rl).map(|(n, _)| n.clone()).unwrap_or_default();
        let (top, bot) = depth[&rl];
        let below = top > centre(layer);
        let surface = if below { top } else { bot };
        let mut height = BTreeMap::new();
        for l in depth.keys() {
            if *l == rl {
                continue;
            }
            let v = if below { surface - centre(l) } else { centre(l) - surface };
            if v > 0.0 {
                height.insert(l.clone(), r6(v));
            }
        }
        let beyond = if below { stack.plane_below(&rl) } else { stack.plane_above(&rl) };
        let mut cavity = BTreeMap::new();
        for (n, l) in &sorted {
            if Some(l) == beyond.as_ref() && *n != net {
                if let Some(gap) = stack.between(&rl, l) {
                    cavity.insert(n.clone(), (l.clone(), gap));
                }
            }
        }
        let words = format!(
            "{net} plane on {rl}, {} mm {} {layer}'s centre",
            g(height.get(layer).copied().unwrap_or(0.0)),
            if below { "under" } else { "over" }
        );
        Side { plane: Some((net, rl)), height, words, cavity }
    }
}

/// `v` as Python's `{:g}` writes it: six significant digits, no trailing zeros.
pub fn g(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return if v == 0.0 { "0".into() } else { format!("{v}") };
    }
    let e = v.abs().log10().floor() as i32;
    let decimals = (5 - e).max(0) as usize;
    let s = format!("{v:.decimals$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

// ------------------------------------------------------------------------------------------------- Chain and close

/// A plate pair a route crosses: the step, the net, the via down and the via up ((x, y), radius), the plate gap.
#[derive(Clone, Debug, PartialEq)]
pub struct Cavity {
    pub step: String,
    pub net: String,
    pub down: ((f64, f64), f64),
    pub up: ((f64, f64), f64),
    pub gap: f64,
}

/// A loop's conductors in order, the step each came from, its vias and the plate pairs it crosses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chain {
    pub bars: Vec<Conductor>,
    pub steps: Vec<String>,
    pub vias: usize,
    pub cavities: Vec<Cavity>,
}

impl Chain {
    /// Append a conductor, merged into the last one when it continues it in a straight line with the same section in
    /// the same step.
    pub fn add(&mut self, c: Conductor, step: &str) {
        if let (Some(last), Some(ls)) = (self.bars.last(), self.steps.last()) {
            if let (Section::Bar { w: w1, t: t1 }, Section::Bar { w: w2, t: t2 }) = (last.section, c.section) {
                let (u, v) = (last.unit(), c.unit());
                let joined = ((last.b[0] - c.a[0]).powi(2) + (last.b[1] - c.a[1]).powi(2) + (last.b[2] - c.a[2]).powi(2)).sqrt();
                if (w1 - w2).abs() < 1e-9
                    && (t1 - t2).abs() < 1e-9
                    && joined < 1e-9
                    && (u[0] * v[1] - u[1] * v[0]).abs() < 1e-9
                    && u[0] * v[0] + u[1] * v[1] > 0.0
                    && ls == step
                {
                    let merged = Conductor { a: last.a, b: c.b, section: last.section, label: last.label.clone() };
                    *self.bars.last_mut().expect("a last bar") = merged;
                    return;
                }
            }
        }
        self.bars.push(c);
        self.steps.push(step.to_string());
    }

    pub fn copper_mm(&self) -> f64 {
        self.bars.iter().map(Conductor::length).sum()
    }
}

/// Where a plane has copper: the reference plane, and a plane beyond it a plate pair runs in.
pub trait Cover {
    /// The reference plane holds copper (or an antipad, counted as copper) at (x, y).
    fn plane(&self, x: f64, y: f64) -> bool;
    /// The plane of `net` beyond the reference plane holds copper at (x, y).
    fn beyond(&self, net: &str, x: f64, y: f64) -> bool;
}

/// A loop closed: its number, the nH each step holds (in the steps' order), and the share of the return over no
/// plane copper.
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    pub nh: f64,
    pub by_step: Vec<(String, f64)>,
    pub displaced: Option<f64>,
    /// The side's words with each plate pair's term.
    pub reference: String,
}

/// Why a loop has no number: the fact, and the share displaced when that is why.
#[derive(Clone, Debug, PartialEq)]
pub struct Withheld {
    pub fact: String,
    pub displaced: Option<f64>,
}

impl From<OutOfRange> for Withheld {
    fn from(e: OutOfRange) -> Withheld {
        Withheld { fact: e.0, displaced: None }
    }
}

/// The share of the ideal return current that falls where the plane has no copper: under each horizontal conductor at
/// height h, a line current's image current per unit length is (1/pi) h / (h^2 + x^2) at lateral distance x; it is
/// sampled at equal-current offsets x = h tan(theta), theta uniform within `LORENTZ_REACH` heights, every h/2 along.
/// Also the uncovered sample nearest its conductor: (x, y, lateral mm, its label).
pub fn displaced(bars: &[Conductor], cover: &dyn Cover) -> (f64, Option<(f64, f64, f64, String)>) {
    let th = LORENTZ_REACH.atan();
    let n_across = 12;
    let offs: Vec<f64> = (0..n_across).map(|k| (-th + (k as f64 + 0.5) * 2.0 * th / n_across as f64).tan()).collect();
    let (mut total, mut miss) = (0.0, 0.0);
    let mut worst: Option<(f64, f64, f64, String)> = None;
    for b in bars {
        if !matches!(b.section, Section::Bar { .. }) {
            continue;
        }
        let h = b.a[2];
        if h <= 0.0 {
            // A horizontal conductor on the plane carries no image current to sample: all of it lies under the bar.
            continue;
        }
        let l = b.length();
        let n_along = ((l / (h / 2.0)).ceil() as usize).max(2);
        let u = b.unit();
        let (nx, ny) = (-u[1], u[0]);
        let wgt = l / n_along as f64 / n_across as f64;
        for i in 0..n_along {
            let s = (i as f64 + 0.5) * l / n_along as f64;
            let (cx, cy) = (b.a[0] + u[0] * s, b.a[1] + u[1] * s);
            for o in &offs {
                total += wgt;
                let (x, y) = (cx + nx * o * h, cy + ny * o * h);
                if !cover.plane(x, y) {
                    miss += wgt;
                    let lat = (o * h).abs();
                    if worst.as_ref().is_none_or(|w| lat < w.2) {
                        let r3 = |v: f64| (v * 1e3).round() / 1e3;
                        worst = Some((r3(x), r3(y), r3(lat), b.label.clone()));
                    }
                }
            }
        }
    }
    (if total > 0.0 { miss / total } else { 0.0 }, worst)
}

/// The share of a plate pair's field energy between two vias that lies where either plate has no copper: the field is
/// the two-wire line's, energy density proportional to |1/(p - a) - 1/(p - b)|^2, sampled on a grid of s/8 reaching
/// 1.5 s past the pair; inside a barrel the field is zero. The most energetic uncovered sample.
fn cavity_displaced(c: &Cavity, cover: &dyn Cover) -> (f64, Option<(f64, f64)>) {
    let ((a, ra), (b, rb)) = (c.down, c.up);
    let sep = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let cell = sep / 8.0;
    let (x0, x1) = (a.0.min(b.0) - 1.5 * sep, a.0.max(b.0) + 1.5 * sep);
    let (y0, y1) = (a.1.min(b.1) - 1.5 * sep, a.1.max(b.1) + 1.5 * sep);
    let (nx, ny) = (((x1 - x0) / cell).ceil() as usize, ((y1 - y0) / cell).ceil() as usize);
    let (mut total, mut miss) = (0.0, 0.0);
    let mut worst: Option<(f64, f64, f64)> = None;
    for i in 0..nx {
        for j in 0..ny {
            let (px, py) = (x0 + (i as f64 + 0.5) * cell, y0 + (j as f64 + 0.5) * cell);
            let (dax, day) = (px - a.0, py - a.1);
            let (dbx, dby) = (px - b.0, py - b.1);
            let (da2, db2) = (dax * dax + day * day, dbx * dbx + dby * dby);
            if da2.sqrt() < ra || db2.sqrt() < rb {
                continue;
            }
            // 1/(p - a) = conj(p - a) / |p - a|^2.
            let (re, im) = (dax / da2 - dbx / db2, -day / da2 + dby / db2);
            let wgt = re * re + im * im;
            total += wgt;
            if !(cover.plane(px, py) && cover.beyond(&c.net, px, py)) {
                miss += wgt;
                if worst.is_none_or(|w| wgt > w.2) {
                    let r3 = |v: f64| (v * 1e3).round() / 1e3;
                    worst = Some((r3(px), r3(py), wgt));
                }
            }
        }
    }
    (if total > 0.0 { miss / total } else { 0.0 }, worst.map(|w| (w.0, w.1)))
}

/// Close a loop: screened against the plane's copper (with a plane), each plate pair against both plates, then the
/// image model's sum (`loop_inductance`) and each plate pair's term.
pub fn close(chain: &Chain, side: &Side, cover: &dyn Cover) -> Result<Closed, Withheld> {
    let mut disp = None;
    if let Some((net, layer)) = &side.plane {
        let (d, worst) = displaced(&chain.bars, cover);
        if d > DISPLACED_MAX {
            let near = worst
                .map(|w| format!("; the nearest such point is ({},{}), {} mm beside the {}", g(w.0), g(w.1), g(w.2), w.3))
                .unwrap_or_default();
            return Err(Withheld {
                fact: format!(
                    "{:.1}% of the ideal return current under the loop falls where the {net} plane on {layer} has no copper (the image model holds to {}%){near}",
                    d * 100.0,
                    g(DISPLACED_MAX * 100.0)
                ),
                displaced: Some(d),
            });
        }
        disp = Some(d);
    }
    let mut cav_terms: Vec<(String, f64)> = Vec::new();
    let mut cav_nh = 0.0;
    let mut words = side.words.clone();
    let mut pairs = Vec::new();
    for c in &chain.cavities {
        let (frac, worst) = cavity_displaced(c, cover);
        let (a, b) = (c.down.0, c.up.0);
        if frac > DISPLACED_MAX {
            let (pn, pl) = side.plane.clone().unwrap_or_default();
            let beyond = side.cavity.get(&c.net).map(|x| x.0.clone()).unwrap_or_default();
            let near = worst.map(|w| format!("; the nearest such point is ({},{})", g(w.0), g(w.1))).unwrap_or_default();
            return Err(Withheld {
                fact: format!(
                    "{:.1}% of the field between the {} vias at ({},{}) and ({},{}) lies where the {pn} plane on {pl} or the {} plane on {beyond} has no copper (the plate-pair formula holds to {}%){near}",
                    frac * 100.0,
                    c.net,
                    g(a.0),
                    g(a.1),
                    g(b.0),
                    g(b.1),
                    c.net,
                    g(DISPLACED_MAX * 100.0)
                ),
                displaced: disp,
            });
        }
        let s = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
        let v = cavity_pair(s, c.down.1, c.up.1, c.gap)?;
        cav_nh += v;
        match cav_terms.iter_mut().find(|(st, _)| *st == c.step) {
            Some(e) => e.1 += v,
            None => cav_terms.push((c.step.clone(), v)),
        }
        let beyond = side.cavity.get(&c.net).map(|x| x.0.clone()).unwrap_or_default();
        pairs.push(format!("{} plane on {beyond} {} mm beyond it (plate pair {v:.3} nH)", c.net, g(c.gap)));
    }
    if !pairs.is_empty() {
        words = format!("{words}; {}", pairs.join(", "));
    }
    let res = loop_inductance(&chain.bars, side.plane.is_some())?;
    let mut by: Vec<(String, f64)> = cav_terms;
    for (st, r) in chain.steps.iter().zip(&res.rows) {
        match by.iter_mut().find(|(s, _)| s == st) {
            Some(e) => e.1 += r,
            None => by.push((st.clone(), *r)),
        }
    }
    let mut order: Vec<&String> = Vec::new();
    for s in &chain.steps {
        if !order.contains(&s) {
            order.push(s);
        }
    }
    for c in &chain.cavities {
        if !order.contains(&&c.step) {
            order.push(&c.step);
        }
    }
    let by_step = order.into_iter().filter_map(|s| by.iter().find(|(x, _)| x == s).cloned()).collect();
    Ok(Closed { nh: res.nh + cav_nh, by_step, displaced: disp, reference: words })
}

// ------------------------------------------------------------------------------------------------- The routed board

/// A convex copper shape: the hull of `pts` grown by the disc `r` (mm).
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub pts: Vec<(f64, f64)>,
    pub r: f64,
}

impl Shape {
    /// A rectangle `w` x `h` centred on (cx, cy).
    pub fn rect(cx: f64, cy: f64, w: f64, h: f64) -> Shape {
        let (hx, hy) = (w / 2.0, h / 2.0);
        Shape { pts: vec![(cx - hx, cy - hy), (cx + hx, cy - hy), (cx + hx, cy + hy), (cx - hx, cy + hy)], r: 0.0 }
    }

    pub fn aabb(&self) -> (f64, f64, f64, f64) {
        let f = |g: fn(f64, f64) -> f64, i: usize, init: f64| self.pts.iter().map(|p| if i == 0 { p.0 } else { p.1 }).fold(init, g);
        (
            f(f64::min, 0, f64::INFINITY) - self.r,
            f(f64::min, 1, f64::INFINITY) - self.r,
            f(f64::max, 0, f64::NEG_INFINITY) + self.r,
            f(f64::max, 1, f64::NEG_INFINITY) + self.r,
        )
    }

    /// (x, y) lies in the shape.
    pub fn inside(&self, p: (f64, f64)) -> bool {
        hull_dist(p, &self.pts) <= self.r + 1e-9
    }
}

/// The distance from `p` to the convex hull of `pts` (0 inside).
fn hull_dist(p: (f64, f64), pts: &[(f64, f64)]) -> f64 {
    match pts.len() {
        0 => f64::INFINITY,
        1 => ((p.0 - pts[0].0).powi(2) + (p.1 - pts[0].1).powi(2)).sqrt(),
        _ => {
            let n = pts.len();
            let mut sign = 0i8;
            let mut inside = n > 2;
            let mut best = f64::INFINITY;
            for k in 0..n {
                let (a, b) = (pts[k], pts[(k + 1) % n]);
                let cr = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
                let s = if cr > 0.0 {
                    1
                } else if cr < 0.0 {
                    -1
                } else {
                    0
                };
                if s != 0 {
                    if sign == 0 {
                        sign = s;
                    } else if s != sign {
                        inside = false;
                    }
                }
                best = best.min(seg_dist(p, a, b).0);
            }
            if inside {
                0.0
            } else {
                best
            }
        }
    }
}

/// (distance from p to segment ab, the parameter of the closest point).
fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    (((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt(), t)
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// One pad as the board holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct PadGeom {
    pub reference: String,
    pub number: String,
    pub net: String,
    pub at: (f64, f64),
    pub copper: Vec<Shape>,
    /// A plated or bare hole's radius.
    pub hole: Option<f64>,
    pub layers: BTreeSet<String>,
}

impl PadGeom {
    pub fn id(&self) -> String {
        format!("{}.{}", self.reference, self.number)
    }

    fn inside(&self, layer: &str, p: (f64, f64)) -> bool {
        self.layers.contains(layer) && self.copper.iter().any(|s| s.inside(p))
    }

    /// The pad's copper extent across the direction u (a unit vector).
    fn across(&self, u: (f64, f64)) -> f64 {
        let n = (-u.1, u.0);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in &self.copper {
            for p in &s.pts {
                let v = (p.0 - self.at.0) * n.0 + (p.1 - self.at.1) * n.1;
                lo = lo.min(v - s.r);
                hi = hi.max(v + s.r);
            }
        }
        if hi > lo {
            hi - lo
        } else {
            0.0
        }
    }
}

/// One piece of routed copper.
#[derive(Clone, Debug, PartialEq)]
pub enum Copper {
    Seg { net: String, layer: String, a: (f64, f64), b: (f64, f64), width: f64 },
    /// An arc, as two chords through its midpoint.
    Arc { net: String, layer: String, a: (f64, f64), mid: (f64, f64), b: (f64, f64), width: f64 },
    /// A via from one copper layer to another.
    Via { net: String, at: (f64, f64), size: f64, drill: f64, from: String, to: String },
}

impl Copper {
    fn net(&self) -> &str {
        match self {
            Copper::Seg { net, .. } | Copper::Arc { net, .. } | Copper::Via { net, .. } => net,
        }
    }
}

/// A filled zone: its net, its layer, its islands (each a polygon, filled even-odd).
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub net: String,
    pub layer: String,
    pub polys: Vec<Vec<(f64, f64)>>,
}

/// Even-odd point-in-polygon over a zone's islands, its edges bucketed by row.
#[derive(Debug, Default)]
struct PolyIndex {
    rows: HashMap<i64, Vec<(f64, f64, f64, f64)>>,
}

/// The row an index buckets edges by, mm: an indexing choice, it changes no answer.
const ROW: f64 = 0.25;

impl PolyIndex {
    fn new(polys: &[&Vec<(f64, f64)>]) -> PolyIndex {
        let mut rows: HashMap<i64, Vec<(f64, f64, f64, f64)>> = HashMap::new();
        for poly in polys {
            let n = poly.len();
            for k in 0..n {
                let ((x0, y0), (x1, y1)) = (poly[k], poly[(k + 1) % n]);
                if y0 == y1 {
                    continue;
                }
                let (lo, hi) = (y0.min(y1), y0.max(y1));
                for r in (lo / ROW).floor() as i64..=(hi / ROW).floor() as i64 {
                    rows.entry(r).or_default().push((x0, y0, x1, y1));
                }
            }
        }
        PolyIndex { rows }
    }

    fn inside(&self, x: f64, y: f64) -> bool {
        let mut c = false;
        for &(x0, y0, x1, y1) in self.rows.get(&((y / ROW).floor() as i64)).map(Vec::as_slice).unwrap_or(&[]) {
            if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
                c = !c;
            }
        }
        c
    }
}

/// Discs on a 1 mm grid: is a point inside any?
#[derive(Debug, Default)]
struct Discs {
    cells: HashMap<(i64, i64), Vec<Disc>>,
}

impl Discs {
    fn new(discs: &[((f64, f64), f64)]) -> Discs {
        let mut cells: HashMap<(i64, i64), Vec<Disc>> = HashMap::new();
        for &((x, y), r) in discs {
            for i in (x - r).floor() as i64..=(x + r).floor() as i64 {
                for j in (y - r).floor() as i64..=(y + r).floor() as i64 {
                    cells.entry((i, j)).or_default().push((x, y, r));
                }
            }
        }
        Discs { cells }
    }

    fn inside(&self, x: f64, y: f64) -> bool {
        self.cells
            .get(&(x.floor() as i64, y.floor() as i64))
            .is_some_and(|v| v.iter().any(|(cx, cy, r)| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() < *r))
    }
}

/// A routed board as the measure reads it.
#[derive(Debug)]
pub struct Board {
    pub stack: Stack,
    pub copper: Vec<Copper>,
    /// Pads by `REF.NUM` (a pad with no number is no station).
    pub pads: BTreeMap<String, Vec<PadGeom>>,
    pub zones: Vec<Zone>,
    /// (net, layer) of every filled zone: the planes.
    pub planes: Vec<(String, String)>,
    /// Where a via or through-hole pad of another net passes a plane, the antipad counted as copper: a disc of the
    /// land's radius plus this (mm), the zone's clearance the board was poured with. A small round hole perturbs the
    /// field only near itself; slots, voids and edges still count.
    pub antipad_mm: f64,
    graphs: RefCell<HashMap<String, Rc<Graph>>>,
    polys: RefCell<HashMap<(String, String), Rc<PolyIndex>>>,
    discs: RefCell<HashMap<(String, String), Rc<Discs>>>,
}

impl Board {
    pub fn new(stack: Stack, copper: Vec<Copper>, pads: Vec<PadGeom>, zones: Vec<Zone>, antipad_mm: f64) -> Board {
        let mut by: BTreeMap<String, Vec<PadGeom>> = BTreeMap::new();
        for p in pads {
            if !p.number.is_empty() {
                by.entry(p.id()).or_default().push(p);
            }
        }
        let mut planes: Vec<(String, String)> =
            zones.iter().filter(|z| !z.polys.is_empty() && !z.net.is_empty()).map(|z| (z.net.clone(), z.layer.clone())).collect();
        planes.sort();
        planes.dedup();
        Board {
            stack,
            copper,
            pads: by,
            zones,
            planes,
            antipad_mm,
            graphs: RefCell::default(),
            polys: RefCell::default(),
            discs: RefCell::default(),
        }
    }

    fn layers_between(&self, a: &str, b: &str) -> Vec<String> {
        let names = self.stack.copper_layers();
        let (Some(i), Some(j)) = (names.iter().position(|n| *n == a), names.iter().position(|n| *n == b)) else {
            return Vec::new();
        };
        names[i.min(j)..=i.max(j)].iter().map(|s| s.to_string()).collect()
    }

    fn poly(&self, net: &str, layer: &str) -> Rc<PolyIndex> {
        let key = (net.to_string(), layer.to_string());
        if let Some(p) = self.polys.borrow().get(&key) {
            return p.clone();
        }
        let polys: Vec<&Vec<(f64, f64)>> =
            self.zones.iter().filter(|z| z.net == net && z.layer == layer).flat_map(|z| z.polys.iter()).collect();
        let p = Rc::new(PolyIndex::new(&polys));
        self.polys.borrow_mut().insert(key, p.clone());
        p
    }

    /// The antipads of the plane `net` pours on `layer`.
    fn antipads(&self, net: &str, layer: &str) -> Rc<Discs> {
        let key = (net.to_string(), layer.to_string());
        if let Some(d) = self.discs.borrow().get(&key) {
            return d.clone();
        }
        let mut discs = Vec::new();
        for c in &self.copper {
            if let Copper::Via { net: n, at, size, from, to, .. } = c {
                if n != net && self.layers_between(from, to).iter().any(|l| l == layer) {
                    discs.push((*at, size / 2.0 + self.antipad_mm));
                }
            }
        }
        for g in self.pads.values().flatten() {
            if let Some(hole) = g.hole {
                if g.net != net && g.layers.contains(layer) {
                    let rad = g
                        .copper
                        .iter()
                        .map(|s| {
                            let b = s.aabb();
                            (b.2 - b.0).max(b.3 - b.1) / 2.0
                        })
                        .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |m| m.max(v))))
                        .unwrap_or(hole);
                    discs.push((g.at, rad + self.antipad_mm));
                }
            }
        }
        let d = Rc::new(Discs::new(&discs));
        self.discs.borrow_mut().insert(key, d.clone());
        d
    }
}

/// The board's zones as the cover the closing screen reads, on one side: the reference plane's islands and antipads,
/// read once.
struct BoardCover<'a> {
    board: &'a Board,
    side: &'a Side,
    plane: Option<(Rc<PolyIndex>, Rc<Discs>)>,
}

impl<'a> BoardCover<'a> {
    fn new(board: &'a Board, side: &'a Side) -> BoardCover<'a> {
        let plane = side.plane.as_ref().map(|(n, l)| (board.poly(n, l), board.antipads(n, l)));
        BoardCover { board, side, plane }
    }
}

impl Cover for BoardCover<'_> {
    fn plane(&self, x: f64, y: f64) -> bool {
        let Some((poly, holes)) = &self.plane else { return true };
        poly.inside(x, y) || holes.inside(x, y)
    }

    fn beyond(&self, net: &str, x: f64, y: f64) -> bool {
        let Some((layer, _)) = self.side.cavity.get(net) else { return false };
        self.board.poly(net, layer).inside(x, y) || self.board.antipads(net, layer).inside(x, y)
    }
}

// ---------------------------------------------------------------------------------- A net's copper as a graph

/// A node's layer: a copper layer, the reference plane, or the plane beyond it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum At {
    Layer(String),
    Plane,
    Cavity,
}

#[derive(Clone, Debug)]
enum Kind {
    Seg { w: f64 },
    Contact { w: f64 },
    Via { at: (f64, f64), r: f64 },
    /// A stub from a copper point to its pad's centre.
    Pad { pid: String, centre: (f64, f64) },
    /// A via through the reference plane's antipad to the net's own plane beyond it.
    CVia { at: (f64, f64), top: String, r: f64 },
}

#[derive(Clone, Debug)]
struct Edge {
    i: usize,
    j: usize,
    kind: Kind,
    length: f64,
}

#[derive(Debug, Default)]
struct Graph {
    nodes: Vec<(At, f64, f64)>,
    adj: Vec<Vec<(usize, usize)>>,
    edges: Vec<Edge>,
    pad_node: HashMap<(String, String), usize>,
    key: HashMap<(At, i64, i64), usize>,
}

impl Graph {
    fn node(&mut self, at: At, x: f64, y: f64) -> usize {
        let k = (at.clone(), (x * 1e4).round() as i64, (y * 1e4).round() as i64);
        if let Some(n) = self.key.get(&k) {
            return *n;
        }
        let n = self.nodes.len();
        self.key.insert(k, n);
        self.nodes.push((at, x, y));
        self.adj.push(Vec::new());
        n
    }

    fn edge(&mut self, i: usize, j: usize, kind: Kind, length: f64) {
        if i == j {
            return;
        }
        let e = self.edges.len();
        self.edges.push(Edge { i, j, kind, length });
        self.adj[i].push((j, e));
        self.adj[j].push((i, e));
    }

    fn xy(&self, n: usize) -> (f64, f64) {
        (self.nodes[n].1, self.nodes[n].2)
    }

    fn layer_nodes(&self) -> HashMap<String, Vec<usize>> {
        let mut by: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, (at, _, _)) in self.nodes.iter().enumerate() {
            if let At::Layer(l) = at {
                by.entry(l.clone()).or_default().push(i);
            }
        }
        by
    }

    /// The shortest route by copper length from `src` to `dst`, as edge ids, avoiding `banned`.
    fn route(&self, src: usize, dst: usize, banned: &BTreeSet<usize>) -> Option<Vec<usize>> {
        let mut dist: HashMap<usize, f64> = HashMap::from([(src, 0.0)]);
        let mut prev: HashMap<usize, usize> = HashMap::new();
        let mut heap = BinaryHeap::from([Reverse((Ord64(0.0), src))]);
        while let Some(Reverse((Ord64(d), n))) = heap.pop() {
            if n == dst {
                break;
            }
            if d > dist.get(&n).copied().unwrap_or(f64::INFINITY) {
                continue;
            }
            for &(m, e) in &self.adj[n] {
                if banned.contains(&e) {
                    continue;
                }
                let nd = d + self.edges[e].length;
                if nd < dist.get(&m).copied().unwrap_or(f64::INFINITY) - 1e-12 {
                    dist.insert(m, nd);
                    prev.insert(m, e);
                    heap.push(Reverse((Ord64(nd), m)));
                }
            }
        }
        if !dist.contains_key(&dst) {
            return None;
        }
        let mut out = Vec::new();
        let mut n = dst;
        while n != src {
            let e = prev[&n];
            out.push(e);
            let ed = &self.edges[e];
            n = if ed.j == n { ed.i } else { ed.j };
        }
        out.reverse();
        Some(out)
    }
}

/// An f64 ordered totally (the route's heap).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ord64(f64);

impl Eq for Ord64 {}

impl PartialOrd for Ord64 {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Ord64 {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.total_cmp(&o.0)
    }
}

fn bbox_has(b: (f64, f64, f64, f64), p: (f64, f64)) -> bool {
    b.0 <= p.0 && p.0 <= b.2 && b.1 <= p.1 && p.1 <= b.3
}

/// Net `net`'s copper on `side` as a graph (cached per net and side).
fn graph(board: &Board, net: &str, side: &Side) -> Rc<Graph> {
    let key = format!("{net}\u{0}{:?}\u{0}{:?}", side.plane, side.height.keys().collect::<Vec<_>>());
    if let Some(g) = board.graphs.borrow().get(&key) {
        return g.clone();
    }
    let mut gr = Graph::default();
    let allowed = &side.height;
    let plane_net = side.plane.as_ref().map(|p| p.0.as_str());
    let plane_layer = side.plane.as_ref().map(|p| p.1.as_str());
    let mut segs: Vec<SegPiece> = Vec::new();
    for c in board.copper.iter().filter(|c| c.net() == net) {
        match c {
            Copper::Seg { layer, a, b, width, .. } if allowed.contains_key(layer) => segs.push((layer.clone(), *a, *b, *width)),
            Copper::Arc { layer, a, mid, b, width, .. } if allowed.contains_key(layer) => {
                segs.push((layer.clone(), *a, *mid, *width));
                segs.push((layer.clone(), *mid, *b, *width));
            }
            _ => {}
        }
    }
    let vias: Vec<ViaPiece> = board
        .copper
        .iter()
        .filter_map(|c| match c {
            Copper::Via { net: n, at, size, drill, from, to } if n == net => Some((*at, *size, *drill, board.layers_between(from, to))),
            _ => None,
        })
        .collect();
    let pads: Vec<(String, &PadGeom)> =
        board.pads.iter().flat_map(|(pid, gs)| gs.iter().filter(|g| g.net == net).map(move |g| (pid.clone(), g))).collect();
    // Split points on each segment: its own ends plus every other end that lands inside its copper.
    let mut cuts: Vec<Vec<(f64, (f64, f64))>> = segs.iter().map(|s| vec![(0.0, s.1), (1.0, s.2)]).collect();
    let mut ends: Vec<(String, (f64, f64))> = segs.iter().flat_map(|s| [(s.0.clone(), s.1), (s.0.clone(), s.2)]).collect();
    for v in &vias {
        for l in &v.3 {
            if allowed.contains_key(l) {
                ends.push((l.clone(), v.0));
            }
        }
    }
    for (k, (lay, a, b, w)) in segs.iter().enumerate() {
        let bx = (a.0.min(b.0) - w, a.1.min(b.1) - w, a.0.max(b.0) + w, a.1.max(b.1) + w);
        for (lay2, p) in &ends {
            if lay2 != lay || p == a || p == b || !bbox_has(bx, *p) {
                continue;
            }
            let (d, t) = seg_dist(*p, *a, *b);
            if d <= w / 2.0 && 0.0 < t && t < 1.0 {
                cuts[k].push((t, (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))));
            }
        }
        // A track that runs through a pad (its ends outside it) joins it where it passes nearest the pad's centre.
        for (_, g) in &pads {
            if !g.layers.contains(lay) {
                continue;
            }
            let (_, t) = seg_dist(g.at, *a, *b);
            let q = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
            if 0.0 < t && t < 1.0 && q != *a && q != *b && g.inside(lay, q) {
                cuts[k].push((t, q));
            }
        }
    }
    for (k, (lay, _, _, w)) in segs.iter().enumerate() {
        let mut pts = cuts[k].clone();
        pts.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1 .0.total_cmp(&y.1 .0)).then(x.1 .1.total_cmp(&y.1 .1)));
        pts.dedup();
        for p in pts.windows(2) {
            let (p0, p1) = (p[0].1, p[1].1);
            let l = dist(p0, p1);
            if l > 0.0 {
                let (i, j) = (gr.node(At::Layer(lay.clone()), p0.0, p0.1), gr.node(At::Layer(lay.clone()), p1.0, p1.1));
                gr.edge(i, j, Kind::Seg { w: *w }, l);
            }
        }
    }
    // Contacts: a copper point on a layer that touches another track's end is joined to that end.
    let by_layer = gr.layer_nodes();
    let mut seg_on: HashMap<String, Vec<SegEdge>> = HashMap::new();
    for e in &gr.edges {
        if let Kind::Seg { w } = e.kind {
            let (a, b) = (gr.xy(e.i), gr.xy(e.j));
            let At::Layer(l) = &gr.nodes[e.i].0 else { continue };
            seg_on.entry(l.clone()).or_default().push((e.i, e.j, w, (a.0.min(b.0) - w, a.1.min(b.1) - w, a.0.max(b.0) + w, a.1.max(b.1) + w)));
        }
    }
    let mut layers: Vec<&String> = by_layer.keys().collect();
    layers.sort();
    for lay in layers {
        for &n1 in &by_layer[lay] {
            let p = gr.xy(n1);
            for &(i, j, w, bx) in seg_on.get(lay).map(Vec::as_slice).unwrap_or(&[]) {
                if n1 == i || n1 == j || !bbox_has(bx, p) {
                    continue;
                }
                let (d, t) = seg_dist(p, gr.xy(i), gr.xy(j));
                if d <= TOUCH.max(w / 2.0) && (t == 0.0 || t == 1.0) {
                    let m = if t == 0.0 { i } else { j };
                    gr.edge(n1, m, Kind::Contact { w }, d);
                }
            }
        }
    }
    // Vias: a node per allowed layer it spans, joined to what touches its land, and a barrel between allowed layers.
    for (at, size, drill, span) in &vias {
        let here: Vec<&String> = span.iter().filter(|l| allowed.contains_key(*l)).collect();
        let vn: HashMap<&String, usize> = here.iter().map(|l| (*l, gr.node(At::Layer((*l).clone()), at.0, at.1))).collect();
        for l in &here {
            for &n1 in by_layer.get(*l).map(Vec::as_slice).unwrap_or(&[]) {
                let d = dist(gr.xy(n1), *at);
                if n1 != vn[l] && d <= TOUCH.max(size / 2.0) {
                    gr.edge(n1, vn[l], Kind::Contact { w: *size }, d);
                }
            }
        }
        let r = drill / 2.0 + board.stack.via_plating / 2.0;
        for w in here.windows(2) {
            gr.edge(vn[w[0]], vn[w[1]], Kind::Via { at: *at, r }, (side.z(w[0]) - side.z(w[1])).abs());
        }
        let top = here.iter().min_by(|a, b| side.z(a).total_cmp(&side.z(b))).copied();
        if let (Some(top), Some(pl)) = (top, plane_layer) {
            if plane_net == Some(net) && span.iter().any(|l| l == pl) {
                let pn = gr.node(At::Plane, 0.0, 0.0);
                gr.edge(vn[top], pn, Kind::Via { at: *at, r }, side.z(top));
            }
            if let Some((cl, gap)) = side.cavity.get(net) {
                if span.contains(cl) && span.iter().any(|l| l == pl) {
                    let cn = gr.node(At::Cavity, 0.0, 0.0);
                    gr.edge(vn[top], cn, Kind::CVia { at: *at, top: top.clone(), r }, side.z(top) + gap);
                }
            }
        }
    }
    // Pads: a node at the centre on each allowed layer, joined by a stub to every copper point inside it.
    let by_layer = gr.layer_nodes();
    for (pid, g) in &pads {
        let boxes: Vec<(f64, f64, f64, f64)> = g.copper.iter().map(Shape::aabb).collect();
        if boxes.is_empty() {
            continue;
        }
        let bx = boxes.iter().fold((f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |a, b| {
            (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
        });
        for lay in &g.layers {
            if !allowed.contains_key(lay) {
                continue;
            }
            let pn = gr.node(At::Layer(lay.clone()), g.at.0, g.at.1);
            gr.pad_node.insert((pid.clone(), lay.clone()), pn);
            for &n1 in by_layer.get(lay).map(Vec::as_slice).unwrap_or(&[]) {
                let q = gr.xy(n1);
                if n1 == pn || !bbox_has(bx, q) {
                    continue;
                }
                if g.inside(lay, q) {
                    gr.edge(n1, pn, Kind::Pad { pid: pid.clone(), centre: g.at }, dist(q, g.at));
                }
            }
        }
        if let (Some(r), Some(pl)) = (g.hole, plane_layer) {
            if plane_net == Some(net) && g.layers.contains(pl) {
                let top = g.layers.iter().filter(|l| allowed.contains_key(*l)).min_by(|a, b| side.z(a).total_cmp(&side.z(b)));
                if let Some(top) = top {
                    let from = gr.pad_node[&(pid.clone(), top.clone())];
                    let pn = gr.node(At::Plane, 0.0, 0.0);
                    gr.edge(from, pn, Kind::Via { at: g.at, r }, side.z(top));
                }
            }
        }
    }
    let gr = Rc::new(gr);
    board.graphs.borrow_mut().insert(key, gr.clone());
    gr
}

// ------------------------------------------------------------------------------------------------------ Steps

/// How one station joins the next.
#[derive(Clone, Debug, PartialEq)]
pub enum StepKind {
    /// Through the named net's copper.
    Net(String),
    /// Through the named part.
    Part(String),
}

impl StepKind {
    pub fn text(&self) -> String {
        match self {
            StepKind::Net(n) => format!("net {n}"),
            StepKind::Part(p) => format!("part {p}"),
        }
    }
}

fn unit(p: (f64, f64), q: (f64, f64)) -> (f64, f64) {
    let d = dist(p, q);
    if d > 0.0 {
        ((q.0 - p.0) / d, (q.1 - p.1) / d)
    } else {
        (1.0, 0.0)
    }
}

/// The pad of station `pid` nearest `near` (its first with no `near`).
fn pad_of<'a>(board: &'a Board, pid: &str, near: Option<(f64, f64)>) -> Option<&'a PadGeom> {
    let gs = board.pads.get(pid)?;
    match near {
        Some(n) if gs.len() > 1 => gs.iter().min_by(|a, b| dist(a.at, n).total_cmp(&dist(b.at, n))),
        _ => gs.first(),
    }
}

/// Append the route of `net` from pad pa to pad pb; Ok(whether other copper joins them too) or the fact.
#[allow(clippy::too_many_arguments)]
fn net_step(board: &Board, side: &Side, net: &str, pa: &PadGeom, pb: &PadGeom, layer: &str, ch: &mut Chain, step: &str) -> Result<bool, Withheld> {
    let g = graph(board, net, side);
    let (Some(&a), Some(&b)) = (g.pad_node.get(&(pa.id(), layer.to_string())), g.pad_node.get(&(pb.id(), layer.to_string()))) else {
        return Err(Withheld { fact: format!("{} or {} is not on {layer}", pa.id(), pb.id()), displaced: None });
    };
    let Some(path) = g.route(a, b, &BTreeSet::new()) else {
        let mut layers: Vec<&String> = side.height.keys().collect();
        layers.sort();
        let through = match &side.plane {
            Some((pn, _)) if pn == net => format!(" or through the {pn} plane"),
            _ => String::new(),
        };
        let beyond = side.plane.as_ref().map(|p| p.1.clone()).unwrap_or_else(|| "another layer".into());
        return Err(Withheld {
            fact: format!(
                "no copper of {net} joins {} to {} on {}{through} (a route through {beyond} or beyond it is outside the model)",
                pa.id(),
                pb.id(),
                layers.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ),
            displaced: None,
        });
    };
    let t_of = |l: &str| board.stack.copper_t(l);
    let mut cur = a;
    let mut entry: Option<((f64, f64), f64)> = None;
    for &e in &path {
        let ed = &g.edges[e];
        let nxt = if ed.i == cur { ed.j } else { ed.i };
        let (p, q) = (&g.nodes[cur], &g.nodes[nxt]);
        let (pxy, qxy) = ((p.1, p.2), (q.1, q.2));
        let label_of = |what: &str, lay: &str| format!("{net} {what} on {lay}");
        match &ed.kind {
            Kind::Seg { .. } | Kind::Contact { .. } | Kind::Pad { .. } if ed.length > 0.0 => {
                let lay = match &p.0 {
                    At::Layer(l) => l.as_str(),
                    _ => "",
                };
                let (w, what) = match &ed.kind {
                    Kind::Seg { w } => (*w, "seg"),
                    Kind::Contact { w } => (*w, "contact"),
                    Kind::Pad { pid, centre } => {
                        let pad = pad_of(board, pid, Some(*centre)).ok_or_else(|| Withheld { fact: format!("{pid} is not a pad of the board"), displaced: None })?;
                        (pad.across(unit(pxy, qxy)), "pad")
                    }
                    _ => unreachable!("matched above"),
                };
                let z = side.z(lay);
                ch.add(Conductor::bar([pxy.0, pxy.1, z], [qxy.0, qxy.1, z], w, t_of(lay), &label_of(what, lay))?, step);
            }
            Kind::Via { at, r } => {
                let zf = |n: &(At, f64, f64)| match &n.0 {
                    At::Layer(l) => side.z(l),
                    _ => 0.0,
                };
                let (za, zb) = (zf(p), zf(q));
                if (za - zb).abs() > 0.0 {
                    ch.add(Conductor::tube([at.0, at.1, za], [at.0, at.1, zb], *r, &format!("{net} via at ({},{})", g_(at.0), g_(at.1)))?, step);
                    ch.vias += 1;
                }
            }
            Kind::CVia { at, top, r } => {
                let zt = side.z(top);
                let down = q.0 == At::Cavity;
                let (z0, z1) = if down { (zt, 0.0) } else { (0.0, zt) };
                ch.add(Conductor::tube([at.0, at.1, z0], [at.0, at.1, z1], *r, &format!("{net} via at ({},{})", g_(at.0), g_(at.1)))?, step);
                ch.vias += 1;
                if down {
                    entry = Some((*at, *r));
                } else if let (Some(d), Some((_, gap))) = (entry, side.cavity.get(net)) {
                    ch.cavities.push(Cavity { step: step.to_string(), net: net.to_string(), down: d, up: (*at, *r), gap: *gap });
                }
            }
            _ => {}
        }
        cur = nxt;
    }
    let banned: BTreeSet<usize> =
        path.iter().copied().filter(|e| matches!(g.edges[*e].kind, Kind::Seg { .. } | Kind::Via { .. } | Kind::Pad { .. })).collect();
    Ok(g.route(a, b, &banned).is_some())
}

fn g_(v: f64) -> String {
    g(v)
}

/// Append the straight bar through a part between two of its pads.
fn part_step(board: &Board, side: &Side, pa: &PadGeom, pb: &PadGeom, layer: &str, ch: &mut Chain, step: &str) -> Result<(), Withheld> {
    if dist(pa.at, pb.at) == 0.0 {
        return Err(Withheld { fact: format!("{} and {} share a centre", pa.id(), pb.id()), displaced: None });
    }
    let u = unit(pa.at, pb.at);
    let w = [pa.across(u), pb.across(u)].into_iter().filter(|x| *x > 0.0).fold(f64::INFINITY, f64::min);
    if !w.is_finite() {
        return Err(Withheld { fact: format!("{} and {} have no copper across the line between them", pa.id(), pb.id()), displaced: None });
    }
    let z = side.z(layer);
    ch.add(
        Conductor::bar([pa.at.0, pa.at.1, z], [pb.at.0, pb.at.1, z], w, board.stack.copper_t(layer), &format!("{} body", pa.reference))?,
        step,
    );
    Ok(())
}

// ------------------------------------------------------------------------------------------------------ Loops

/// One loop's inductance (nH), or the fact that stands in for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoopMeasure {
    /// `Loop line 52` or `decap C_MCU_HF`.
    pub name: String,
    pub stations: Vec<String>,
    pub nh: Option<f64>,
    pub fact: String,
    /// The side's words: the plane and its height, or no plane.
    pub reference: String,
    pub conductors: usize,
    pub vias: usize,
    pub copper_mm: f64,
    /// The net steps whose copper offers more than the route taken.
    pub parallel: Vec<String>,
    pub displaced: Option<f64>,
    pub line: Option<u32>,
    /// (step, its conductors' rows of the sum, nH): where the inductance sits.
    pub by_step: Vec<(String, f64)>,
    /// The area the closed chain encloses, projected onto the board (`chain_area`), mm²; None when no chain was built.
    pub area_mm2: Option<f64>,
    /// The conductors the loop closed through, each with its step (empty when no chain was built).
    pub chain: Chain,
}

impl LoopMeasure {
    pub fn text(&self) -> String {
        let head = format!("{}: {}", self.name, self.stations.join(" -> "));
        let Some(nh) = self.nh else { return format!("{head}: no number: {}", self.fact) };
        let par = if self.parallel.is_empty() { String::new() } else { format!("; parallel copper on {}", self.parallel.join(", ")) };
        let disp = self.displaced.map(|d| format!("; {:.1}% of the return over no plane copper", d * 100.0)).unwrap_or_default();
        let steps = self.by_step.iter().map(|(s, v)| format!("{s} {v:.3}")).collect::<Vec<_>>().join(", ");
        format!(
            "{head}: at most {nh:.3} nH ({steps}; {}; {} conductors, {} via{}, {:.2} mm of copper{par}{disp})",
            self.reference,
            self.conductors,
            self.vias,
            if self.vias == 1 { "" } else { "s" },
            self.copper_mm
        )
    }
}

/// One loop on a routed board: `stations` are pad ids in order, `steps[i]` joins station i to station i + 1 (the last
/// back to the first). A closed form asked outside its range anywhere on the way is the loop's fact.
pub fn measure(board: &Board, name: &str, stations: &[String], steps: &[StepKind], line: Option<u32>) -> LoopMeasure {
    let base = LoopMeasure { name: name.into(), stations: stations.to_vec(), line, ..LoopMeasure::default() };
    let fail = |m: &LoopMeasure, w: Withheld| LoopMeasure { fact: w.fact, displaced: w.displaced.or(m.displaced), nh: None, ..m.clone() };
    let mut pads: Vec<&PadGeom> = Vec::new();
    for pid in stations {
        match pad_of(board, pid, pads.last().map(|p| p.at)) {
            Some(g) => pads.push(g),
            None => return LoopMeasure { fact: format!("{pid} is not a pad of the board"), ..base },
        }
    }
    if steps.len() != pads.len() || pads.is_empty() {
        return LoopMeasure { fact: format!("{} stations and {} steps: each station needs the step to the next", pads.len(), steps.len()), ..base };
    }
    if let Some(bare) = pads.iter().find(|g| g.layers.is_empty()) {
        return LoopMeasure { fact: format!("{} has no copper layer", bare.id()), ..base };
    }
    let first = pads[0];
    let home = if first.layers.contains("F.Cu") { "F.Cu".to_string() } else { first.layers.iter().next().cloned().unwrap_or_default() };
    let side = Side::of(&board.stack, &board.planes, &home);
    let base = LoopMeasure { reference: side.words.clone(), ..base };
    for g in &pads {
        if !g.layers.iter().any(|l| side.height.contains_key(l)) {
            return LoopMeasure {
                fact: format!(
                    "{} is on {}, the other side of {}; one image plane cannot model it",
                    g.id(),
                    g.layers.iter().cloned().collect::<Vec<_>>().join(", "),
                    side.words
                ),
                ..base
            };
        }
    }
    let mut ch = Chain::default();
    let mut parallel = Vec::new();
    let n = pads.len();
    for k in 0..n {
        let (pa, pb) = (pads[k], pads[(k + 1) % n]);
        let lay = if pa.layers.contains(&home) && pb.layers.contains(&home) {
            home.clone()
        } else {
            pa.layers.iter().find(|l| pb.layers.contains(*l) && side.height.contains_key(*l)).cloned().unwrap_or_else(|| home.clone())
        };
        let st = steps[k].text();
        let got = match &steps[k] {
            StepKind::Net(net) => net_step(board, &side, net, pa, pb, &lay, &mut ch, &st).map(|other| {
                if other {
                    parallel.push(net.clone());
                }
            }),
            StepKind::Part(_) => part_step(board, &side, pa, pb, &lay, &mut ch, &st),
        };
        if let Err(w) = got {
            return fail(&base, w);
        }
    }
    let shaped =
        LoopMeasure { conductors: ch.bars.len(), vias: ch.vias, copper_mm: ch.copper_mm(), parallel, area_mm2: Some(chain_area(&ch.bars)), chain: ch.clone(), ..base };
    match close(&ch, &side, &BoardCover::new(board, &side)) {
        Ok(c) => LoopMeasure { nh: Some(c.nh), displaced: c.displaced, by_step: c.by_step, reference: c.reference, ..shaped },
        Err(w) => fail(&shaped, w),
    }
}

/// The area a loop's conductors enclose projected onto the board: the shoelace sum over the polygon their ends make
/// in order (each conductor's start, then its end where it does not meet the next one's start), closed back to the
/// first. A via projects to a point; the chain's own closure is the polygon's last edge.
pub fn chain_area(bars: &[Conductor]) -> f64 {
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for c in bars {
        for p in [(c.a[0], c.a[1]), (c.b[0], c.b[1])] {
            if pts.last() != Some(&p) {
                pts.push(p);
            }
        }
    }
    let n = pts.len();
    let twice: f64 = (0..n).map(|i| {
        let (p, q) = (pts[i], pts[(i + 1) % n]);
        p.0 * q.1 - q.0 * p.1
    }).sum();
    twice.abs() / 2.0
}

/// A loop to measure: its name, stations and steps, the parts it names, its line.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopSpec {
    pub name: String,
    pub stations: Vec<String>,
    pub steps: Vec<StepKind>,
    pub parts: Vec<String>,
    pub line: Option<u32>,
}

/// Every declared loop, then every decap loop (`decaps`, its capacitor its first part) whose capacitor no declared
/// loop names: a declared `Loop()` is the AI's word on that part's loop.
pub fn measure_all(board: &Board, declared: &[LoopSpec], decaps: &[LoopSpec]) -> Vec<LoopMeasure> {
    let mut out = Vec::new();
    let mut named: BTreeSet<&str> = BTreeSet::new();
    for l in declared {
        named.extend(l.parts.iter().map(String::as_str));
        out.push(measure(board, &l.name, &l.stations, &l.steps, l.line));
    }
    for l in decaps {
        if l.parts.first().is_some_and(|c| named.contains(c.as_str())) {
            continue;
        }
        out.push(measure(board, &l.name, &l.stations, &l.steps, l.line));
    }
    out
}

#[cfg(test)]
mod tests;
