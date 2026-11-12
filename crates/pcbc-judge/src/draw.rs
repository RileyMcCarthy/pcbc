//! `pcbc draw`, the AI's router (direction §0.4b: "draw is the AI's router; snapping is a guide, never an error";
//! docs/rust-architecture.md §25). The AI gives polylines; draw puts every point on the board's rules as a guide and
//! reports each change as a fact, then the stage judges the copper and refuses only what the snapped copper breaks.
//!
//! 1. **Points.** A pad named as a point (`R1.2`) is its centre. A coordinate inside a pad of the net, on a layer the
//!    copper uses there, goes to the pad's centre; inside a via of the net, to the via's centre; any other point to the
//!    nearest point of the 0.05 mm grid (direction §5d's grid, `GRID_NM`). Every move is a `draw.moved` fact.
//! 2. **Pad entry** (§5d): a leg out of or into a pad of the net runs along a pad axis through its centre, so where the
//!    AI's leg leaves a pad off its axes draw puts in an axis stub (the axis nearest the leg, out to the pad's edge,
//!    rounded out onto the grid), and the jog is outside the pad (`draw.stub`).
//! 3. **Legs** (direction §0.7): every leg exactly 0, 45 or 90 degrees on integer nm. A leg off them gets one corner
//!    (straight then diagonal, or diagonal then straight), the one whose turns are gentlest against the legs around it,
//!    so no turn under the profile's minimum bend is made where one can be avoided (`draw.corner`). Points that end up
//!    on one spot become one; a point straight on between its neighbours is dropped.
//! 4. **Layer changes.** `x,y@L` changes the copper's layer to L there. A via is placed (the profile's, or the larger
//!    drill compile derives for the link's current, or a line of the profile's vias at the fab's hole-to-hole pitch when
//!    the link needs several), except where the change is a through-hole pad's centre or an existing via of the net. A
//!    change at a pad on one layer only moves its via out along the pad's axis until its hole clears the pad (the fab
//!    profile fills no via in a pad unless it says IPC-4761 VII), the old layer running out to it (`draw.via`).
//!
//! Nothing here judges: the copper is laid as lines and the stage asks the judge what they break.

use crate::judge::Judge;
use crate::numbers::LinkSpec;
use crate::scene::What;
use pcbc_geom::Shape;
use pcbc_model::copper::{LinkKey, Track, ViaDecl};
use pcbc_model::layout::{grid_nearest, grid_toward, mm, mm_text, Nm, GRID_NM};
use pcbc_model::num::Quantity;
use pcbc_model::placed::PlacedPad;
use pcbc_model::{Fact, Span, Unit};
use serde::Serialize;
use std::collections::BTreeSet;

pub type P = (Nm, Nm);

/// A point as the AI writes it: a coordinate (mm, read to the nm) or a pad.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    Xy(P),
    Pad(String),
}

/// One point of a polyline: where, its text, and the layer the copper changes to there.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub at: At,
    pub text: String,
    pub change: Option<String>,
}

/// One polyline: its points and the layer it starts on (when written).
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    pub layer: Option<String>,
    pub points: Vec<Point>,
}

/// What the AI asks draw for.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub net: String,
    pub polylines: Vec<Polyline>,
    /// The layer every polyline starts on that names none.
    pub layer: Option<String>,
    /// A written width (else the line omits it: the link's compiled width).
    pub width: Option<Nm>,
    /// The compiled link the copper is (else inferred from its end pads).
    pub link: Option<LinkKey>,
    pub via_drill: Option<Nm>,
    pub via_diameter: Option<Nm>,
}

/// `--pts` text: `[LAYER:]POINT;POINT;...`, each point `x,y` (mm) or `REF.PAD`, either followed by `@LAYER` to change
/// layer there; `|` separates polylines.
pub fn parse_pts(text: &str) -> Result<Vec<Polyline>, String> {
    let mut out = Vec::new();
    for part in text.split('|') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        // A leading `LAYER:` (no `,` or `;` before the colon: a pad name has neither, and no colon).
        let (layer, rest) = match part.split_once(':') {
            Some((l, r)) if !l.contains(',') && !l.contains(';') && !l.contains('@') => (Some(l.trim().to_string()), r),
            _ => (None, part),
        };
        let mut points = Vec::new();
        for tok in rest.split(';').map(str::trim).filter(|t| !t.is_empty()) {
            let (pt, change) = match tok.split_once('@') {
                Some((p, l)) => (p.trim(), Some(l.trim().to_string())),
                None => (tok, None),
            };
            let at = if let Some((x, y)) = pt.split_once(',') {
                let num =
                    |s: &str| s.trim().parse::<f64>().map_err(|_| format!("{tok:?}: {s:?} is not a number of mm"));
                let (x, y) = (num(x)?, num(y)?);
                if !x.is_finite() || !y.is_finite() {
                    return Err(format!("{tok:?}: not a finite point"));
                }
                At::Xy(((x * 1e6).round() as Nm, (y * 1e6).round() as Nm))
            } else if pt.contains('.') && !pt.contains(' ') {
                At::Pad(pt.to_string())
            } else {
                return Err(format!("{tok:?} is neither x,y (mm) nor a pad REF.PAD"));
            };
            points.push(Point { at, text: tok.to_string(), change });
        }
        out.push(Polyline { layer, points });
    }
    Ok(out)
}

/// A point draw moved, as data (each is also a `draw.moved` fact).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Move {
    pub polyline: usize,
    pub point: usize,
    pub given: (f64, f64),
    pub to: (f64, f64),
    pub mm: f64,
    pub onto: String,
}

/// What draw lays: the lines (judged by the stage), the facts saying what it changed, the link of each polyline.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    pub tracks: Vec<Track>,
    pub vias: Vec<ViaDecl>,
    /// Each line's text in order (tracks and vias as they follow the copper).
    pub lines: Vec<String>,
    pub facts: Vec<Fact>,
    pub moves: Vec<Move>,
    pub links: Vec<Option<String>>,
}

/// What a vertex is: it decides what may move it and what may be dropped.
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    /// A pad's centre (fixed).
    Pad(String),
    /// An existing via's centre (fixed).
    Via,
    /// A via moved out of a pad (fixed).
    ViaOut,
    /// The AI's point on the grid.
    Grid,
    /// Put in by draw.
    Corner,
    Stub,
}

#[derive(Clone, Debug)]
struct V {
    at: P,
    /// The layer the copper arrives on and leaves on (they differ at a layer change).
    layer_in: usize,
    layer_out: usize,
    kind: Kind,
    /// A via is laid here.
    via: bool,
}

impl V {
    fn fixed(&self) -> bool {
        matches!(self.kind, Kind::Pad(_) | Kind::Via | Kind::ViaOut)
    }
}

fn pt(p: P) -> String {
    format!("({}, {})", mm_text(p.0), mm_text(p.1))
}

fn q_mm(v: f64) -> Quantity {
    Quantity { value: pcbc_model::num::round_to(v, 6), unit: Unit::Mm }
}

fn len(a: P, b: P) -> f64 {
    (((b.0 - a.0) as f64).powi(2) + ((b.1 - a.1) as f64).powi(2)).sqrt()
}

/// The octile directions, as the judge numbers them (`judge::octant`).
const DIRS: [P; 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

/// The 0/45/90 direction a→b runs, exactly, or None.
fn octile(a: P, b: P) -> Option<usize> {
    crate::judge::octant((b.0 - a.0, b.1 - a.1))
}

/// The 0/45/90 direction nearest a→b (for judging a turn against a leg not made yet).
fn near_dir(a: P, b: P) -> Option<usize> {
    if a == b {
        return None;
    }
    let ang = ((b.1 - a.1) as f64).atan2((b.0 - a.0) as f64);
    Some(((ang / std::f64::consts::FRAC_PI_4).round() as i64).rem_euclid(8) as usize)
}

/// The turn from travelling in `d1` to travelling in `d2`, in 45 degree steps (0 straight on, 4 back).
fn turn(d1: usize, d2: usize) -> usize {
    let d = (d1 as i64 - d2 as i64).rem_euclid(8) as usize;
    d.min(8 - d)
}

/// A turn of `steps` leaves less than `min_bend` degrees between the legs.
fn sharp(steps: usize, min_bend: f64) -> bool {
    180.0 - 45.0 * steps as f64 + 1e-9 < min_bend
}

/// A pad's axis directions in the frame, when they are octile (the pad turned by a multiple of 45 degrees; the judge's
/// `on_axis_through` takes the same view).
fn axes(pad: &PlacedPad) -> Option<[P; 4]> {
    let r = pad.angle.rem_euclid(90.0);
    if r.abs() < 1e-9 || (r - 90.0).abs() < 1e-9 {
        Some([(1, 0), (0, 1), (-1, 0), (0, -1)])
    } else if (r - 45.0).abs() < 1e-9 {
        Some([(1, 1), (-1, 1), (-1, -1), (1, -1)])
    } else {
        None
    }
}

/// a→b runs along an axis direction set exactly.
fn along(a: P, b: P, ax: &[P; 4]) -> bool {
    let (dx, dy) = (i128::from(b.0 - a.0), i128::from(b.1 - a.1));
    ax.iter().any(|u| dx * i128::from(u.1) - dy * i128::from(u.0) == 0)
}

struct Ctx<'a> {
    j: &'a Judge,
    net: &'a str,
    polyline: usize,
    facts: Vec<Fact>,
    moves: Vec<Move>,
}

impl Ctx<'_> {
    fn layer_name(&self, l: usize) -> &str {
        &self.j.numbers.copper[l]
    }

    /// The pad's copper pieces on a layer.
    fn pad_shapes(&self, name: &str, layer: usize) -> Vec<Shape> {
        self.j
            .scene
            .pad_item
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|i| self.j.scene.item(*i))
            .filter(|x| x.on(layer))
            .flat_map(|x| x.copper.clone())
            .collect()
    }

    fn pad_on(&self, name: &str, layer: usize) -> bool {
        self.j.scene.pad_item.get(name).into_iter().flatten().filter_map(|i| self.j.scene.item(*i)).any(|x| x.on(layer))
    }

    /// The pad of the net whose copper holds `p` on one of `layers`, nearest centre first.
    fn net_pad_at(&self, p: P, layers: &[usize]) -> Option<String> {
        let mut best: Option<(f64, String)> = None;
        for i in self.j.scene.pads_on(self.net) {
            let Some(it) = self.j.scene.item(i) else { continue };
            let What::Pad(k) = it.what else { continue };
            if !layers.iter().any(|l| it.on(*l)) || !it.copper.iter().any(|s| s.contains(p)) {
                continue;
            }
            let pad = &self.j.scene.board.pads[k];
            let d = len(p, pad.at);
            if best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((d, pad.name()));
            }
        }
        best.map(|b| b.1)
    }

    /// The centre of a via of the net whose land holds `p`.
    fn net_via_at(&self, p: P) -> Option<P> {
        self.j.scene.by_net.get(self.net).into_iter().flatten().find_map(|i| {
            let it = self.j.scene.item(*i)?;
            let What::Via(v) = it.what else { return None };
            it.copper.iter().any(|s| s.contains(p)).then(|| self.j.scene.copper.vias[v].at_nm)
        })
    }

    fn moved(&mut self, k: usize, given: P, to: P, onto: String) {
        let d = len(given, to) / 1e6;
        self.facts.push(
            Fact::note(
                "draw.moved",
                format!(
                    "polyline {} point {}: {} moved {} mm to {}: {onto}",
                    self.polyline,
                    k,
                    pt(given),
                    pcbc_model::num::round_to(d, 6),
                    pt(to)
                ),
            )
            .number("moved", q_mm(d)),
        );
        self.moves.push(Move {
            polyline: self.polyline,
            point: k,
            given: (mm(given.0), mm(given.1)),
            to: (mm(to.0), mm(to.1)),
            mm: pcbc_model::num::round_to(d, 6),
            onto,
        });
    }

    /// The first point along u from the pad's centre at which it is out of the pad's copper on `layer` (on its edge or
    /// past it), its along-axis coordinate rounded out onto the grid when the axis is horizontal or vertical.
    fn exit(&self, name: &str, layer: usize, c: P, u: P) -> P {
        let shapes = self.pad_shapes(name, layer);
        let at = |t: Nm| (c.0 + u.0 * t, c.1 + u.1 * t);
        let inside = |t: Nm| shapes.iter().any(|s| s.holds_strictly(at(t)));
        let mut hi: Nm = 1;
        while inside(hi) {
            hi *= 2;
        }
        let mut lo: Nm = 0;
        if !inside(0) {
            hi = 0;
        }
        // Least t not inside, inside being an interval from the centre (each piece convex, holding the centre).
        while hi - lo > 1 {
            let m = lo + (hi - lo) / 2;
            if inside(m) {
                lo = m;
            } else {
                hi = m;
            }
        }
        let mut s = at(hi);
        if u.1 == 0 {
            s.0 = grid_toward(s.0, u.0 as i32);
        } else if u.0 == 0 {
            s.1 = grid_toward(s.1, u.1 as i32);
        }
        s
    }

    /// The axis direction of the pad nearest the direction from its centre to `toward`.
    fn axis_toward(&self, pad: &PlacedPad, ax: &[P; 4], toward: P) -> P {
        let (dx, dy) = ((toward.0 - pad.at.0) as f64, (toward.1 - pad.at.1) as f64);
        let mut best = (f64::NEG_INFINITY, ax[0]);
        for u in ax {
            let n = ((u.0 * u.0 + u.1 * u.1) as f64).sqrt();
            let d = (dx * u.0 as f64 + dy * u.1 as f64) / n;
            if d > best.0 + 1e-9 {
                best = (d, *u);
            }
        }
        best.1
    }
}

/// A coordinate onto the grid line nearest it, or onto the nearest of `lines` (centres of the polyline) where that is
/// at least as near: the value, and the line's name when it is one.
fn snap_axis(v: Nm, lines: &[(Nm, String)]) -> (Nm, Option<String>) {
    let g = grid_nearest(v);
    let best = lines.iter().filter(|(c, _)| (c - v).abs() <= (g - v).abs()).min_by_key(|(c, _)| ((c - v).abs(), *c));
    match best {
        Some((c, name)) if *c != g => (*c, Some(name.clone())),
        _ => (g, None),
    }
}

/// The corner that makes a→b two 0/45/90 legs, the gentlest against the leg arriving at a (`before`) and the one
/// leaving b (`after`); None when a→b is 0/45/90 already.
fn corner(a: P, b: P, before: Option<usize>, after: Option<usize>, min_bend: f64) -> Option<P> {
    if octile(a, b).is_some() || a == b {
        return None;
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (ax, ay, sx, sy) = (dx.abs(), dy.abs(), dx.signum(), dy.signum());
    let (straight, diag) =
        if ax > ay { ((sx * (ax - ay), 0), (sx * ay, sy * ay)) } else { ((0, sy * (ay - ax)), (sx * ax, sy * ax)) };
    let cands = [(a.0 + straight.0, a.1 + straight.1), (a.0 + diag.0, a.1 + diag.1)];
    let score = |c: P| {
        let (d1, d2) = (octile(a, c).expect("octile"), octile(c, b).expect("octile"));
        let mut turns = vec![turn(d1, d2)];
        if let Some(p) = before {
            turns.push(turn(p, d1));
        }
        if let Some(n) = after {
            turns.push(turn(d2, n));
        }
        (turns.iter().filter(|t| sharp(**t, min_bend)).count(), turns.iter().sum::<usize>())
    };
    cands.into_iter().min_by_key(|c| score(*c))
}

/// Points that land on one spot become one; a free point straight on between its neighbours is dropped.
fn simplify(v: &mut Vec<V>) {
    let mut out: Vec<V> = Vec::with_capacity(v.len());
    for x in v.drain(..) {
        if let Some(last) = out.last_mut() {
            if last.at == x.at {
                last.layer_out = x.layer_out;
                last.via |= x.via;
                if !last.fixed() && x.fixed() {
                    last.kind = x.kind;
                }
                continue;
            }
        }
        out.push(x);
    }
    let mut k = 1;
    while k + 1 < out.len() {
        let (a, m, b) = (&out[k - 1], &out[k], &out[k + 1]);
        let free = !m.fixed() && !m.via && m.layer_in == m.layer_out && a.layer_out == m.layer_in;
        if free && octile(a.at, m.at).is_some() && octile(a.at, m.at) == octile(m.at, b.at) {
            out.remove(k);
        } else {
            k += 1;
        }
    }
    *v = out;
}

/// Draw the request's polylines on the judge's board: the lines (ids `PREFIX.k`, written from `first_line` on), and a
/// fact for each change. Err: facts about a request draw cannot read (a pad not on the board or not on the net, a
/// layer the profile has not, a link no compiled link of the net), nothing drawn.
pub fn draw(j: &Judge, req: &Request, prefix: &str, first_line: u32) -> Result<Drawn, Vec<Fact>> {
    let n = &j.numbers;
    let mut errors = Vec::new();
    let input = |m: String| Fact::error("draw.input", m);
    if !j.scene.by_net.contains_key(&req.net) && !n.links.iter().any(|l| l.net == req.net) {
        let known = j.scene.by_net.keys().cloned().collect::<Vec<_>>();
        return Err(vec![input(format!(
            "{} is no net of the board with copper (its nets: {})",
            req.net,
            known.join(", ")
        ))]);
    }
    let layer_of = |name: &str, errors: &mut Vec<Fact>| -> Option<usize> {
        let l = n.layer(name);
        if l.is_none() {
            errors
                .push(input(format!("layer {name:?} is no copper layer of the fab profile ({})", n.copper.join(", "))));
        }
        l
    };
    let explicit_link: Option<usize> = match &req.link {
        None => None,
        Some(k) => match n.link(&req.net, k) {
            Ok(i) => Some(i),
            Err(count) => {
                let known: Vec<String> =
                    n.links.iter().filter(|l| l.net == req.net).map(|l| l.key.to_string()).collect();
                return Err(vec![input(if count == 0 {
                    format!(
                        "--link {k} is no compiled link of {} (its links: {})",
                        req.net,
                        if known.is_empty() { "none".into() } else { known.join(", ") }
                    )
                } else {
                    format!("--link {k} names {count} compiled links of {} (two Paths share it)", req.net)
                })]);
            }
        },
    };
    if req.polylines.is_empty() {
        return Err(vec![input("no polyline: --pts gives the points".into())]);
    }
    let mut out = Drawn::default();
    let mut line = first_line;
    let mut k_line = 0usize;
    let mut next_id = || {
        k_line += 1;
        format!("{prefix}.{k_line}")
    };
    for (pi, poly) in req.polylines.iter().enumerate() {
        let mut cx = Ctx { j, net: &req.net, polyline: pi + 1, facts: Vec::new(), moves: Vec::new() };
        if poly.points.len() < 2 && poly.points.iter().all(|p| p.change.is_none()) {
            errors.push(input(format!(
                "polyline {}: {} point(s); a polyline needs two, or one with a layer change",
                pi + 1,
                poly.points.len()
            )));
            continue;
        }
        // Each pad named (`REF.PAD` or `REF.PIN`, as the language reads a pad reference): on the board and on the net.
        let mut pads: Vec<Option<String>> = Vec::new();
        for p in &poly.points {
            let At::Pad(token) = &p.at else {
                pads.push(None);
                continue;
            };
            match resolve_pad(j, token) {
                Err(e) => errors.push(input(format!("polyline {}: {e}", pi + 1))),
                Ok(name) => match j.scene.pad(&name) {
                    Some(pad) if pad.net.as_deref() != Some(req.net.as_str()) => errors.push(input(format!(
                        "polyline {}: {token} is on {}, not {}",
                        pi + 1,
                        pad.net.as_deref().unwrap_or("[no net]"),
                        req.net
                    ))),
                    _ => {}
                },
            }
            pads.push(resolve_pad(j, token).ok());
        }
        // The layer it starts on: written, else the first pad's (one the link may run on), else the link's first,
        // else the profile's first.
        let written = poly.layer.as_deref().or(req.layer.as_deref());
        let first_pad = poly.points.first().and_then(|p| match &p.at {
            At::Pad(_) => pads[0].clone(),
            At::Xy(xy) => cx.net_pad_at(*xy, &(0..n.copper.len()).collect::<Vec<_>>()),
        });
        let allowed = |l: usize| explicit_link.is_none_or(|k| n.links[k].widths.contains_key(&n.copper[l]));
        let start = match written {
            Some(name) => layer_of(name, &mut errors),
            None => {
                let pad_layers: Vec<usize> =
                    (0..n.copper.len()).filter(|l| first_pad.as_ref().is_none_or(|p| cx.pad_on(p, *l))).collect();
                pad_layers.iter().copied().find(|l| allowed(*l)).or(pad_layers.first().copied()).or(Some(0))
            }
        };
        let Some(start) = start else { continue };
        for p in &poly.points {
            if let Some(c) = &p.change {
                layer_of(c, &mut errors);
            }
        }
        if !errors.is_empty() {
            continue;
        }
        // 1. Points.
        let mut v: Vec<V> = Vec::new();
        let mut layer = start;
        for (k, p) in poly.points.iter().enumerate() {
            let to = p.change.as_deref().and_then(|c| n.layer(c)).unwrap_or(layer);
            let (at, kind) = match &p.at {
                At::Pad(_) => {
                    let name = pads[k].clone().unwrap_or_default();
                    if !cx.pad_on(&name, layer) && !cx.pad_on(&name, to) {
                        errors.push(input(format!(
                            "polyline {} point {}: {name} has no copper on {}, where the copper reaches it",
                            pi + 1,
                            k + 1,
                            cx.layer_name(layer)
                        )));
                    }
                    (j.scene.pad(&name).map(|x| x.at).unwrap_or_default(), Kind::Pad(name))
                }
                At::Xy(xy) => {
                    if let Some(name) = cx.net_pad_at(*xy, &[layer, to]) {
                        let c = j.scene.pad(&name).map(|x| x.at).unwrap_or(*xy);
                        if c != *xy {
                            cx.moved(
                                k + 1,
                                *xy,
                                c,
                                format!("onto pad {name}'s centre (a point inside a pad of the net)"),
                            );
                        }
                        (c, Kind::Pad(name))
                    } else if let Some(c) = cx.net_via_at(*xy) {
                        if c != *xy {
                            cx.moved(k + 1, *xy, c, "onto the centre of a via of the net".into());
                        }
                        (c, Kind::Via)
                    } else {
                        // Snapped below, once every centre of the polyline is known.
                        (*xy, Kind::Grid)
                    }
                }
            };
            v.push(V { at, layer_in: layer, layer_out: to, kind, via: false });
            layer = to;
        }
        if !errors.is_empty() {
            continue;
        }
        // Every other point onto the 0.05 mm grid, or onto the line through a centre of the polyline where that is as
        // near: a pad off the grid (its part's origin is on it, §5d, its pads need not be) is reached straight, not by
        // a jog of a fraction of a step.
        let lines = |axis: usize| -> Vec<(Nm, String)> {
            v.iter()
                .filter(|x| x.fixed())
                .map(|x| {
                    let c = if axis == 0 { x.at.0 } else { x.at.1 };
                    let name = match &x.kind {
                        Kind::Pad(p) => format!("{p}'s centre"),
                        _ => "a via's centre".to_string(),
                    };
                    (c, name)
                })
                .collect()
        };
        let (xs, ys) = (lines(0), lines(1));
        for (k, x) in v.iter_mut().enumerate() {
            if x.kind != Kind::Grid {
                continue;
            }
            let given = x.at;
            let (sx, ax) = snap_axis(given.0, &xs);
            let (sy, ay) = snap_axis(given.1, &ys);
            x.at = (sx, sy);
            if x.at != given {
                let grid = format!("the {} mm grid", mm_text(GRID_NM));
                let onto = match (ax, ay) {
                    (None, None) => format!("onto {grid} (direction §5d)"),
                    (a, b) => format!(
                        "onto {} in x and {} in y (direction §5d's grid, held in line with the centres it runs to)",
                        a.map_or(grid.clone(), |n| format!("the line of {n}")),
                        b.map_or(grid.clone(), |n| format!("the line of {n}"))
                    ),
                };
                cx.moved(k + 1, given, x.at, onto);
            }
        }
        // The link: written, else the one whose two stations are the polyline's end pads.
        let link = explicit_link.or_else(|| infer_link(&mut cx, &v, n.links.as_slice(), &req.net));
        let spec = link.map(|k| &n.links[k]);
        out.links.push(spec.map(|s| s.key.to_string()));
        // The via a layer change takes.
        let (drill, diameter, count) = via_spec(n, spec, req);
        // 2. Vias: at each layer change, unless a through-hole pad or a via of the net is the change; out of a pad on
        // one layer.
        let mut k = 0;
        while k < v.len() {
            if v[k].layer_in != v[k].layer_out {
                let both = matches!(&v[k].kind, Kind::Pad(name) if cx.pad_on(name, v[k].layer_in) && cx.pad_on(name, v[k].layer_out));
                if both || v[k].kind == Kind::Via {
                    k += 1;
                    continue;
                }
                if let Kind::Pad(name) = v[k].kind.clone() {
                    let pad = j.scene.pad(&name).expect("checked").clone();
                    let old = v[k].layer_in;
                    let Some(ax) = axes(&pad) else {
                        cx.facts.push(Fact::note("draw.via", format!("polyline {}: the change at {name} stays in the pad: it is turned {} degrees, so no 0/45/90 leg runs along its axes", pi + 1, pad.angle)));
                        v[k].via = true;
                        k += 1;
                        continue;
                    };
                    let (toward, after) = match (v.get(k + 1), k.checked_sub(1).map(|i| &v[i])) {
                        (Some(nx), _) => (nx.at, true),
                        (None, Some(pv)) => (pv.at, false),
                        (None, None) => {
                            errors.push(input(format!(
                                "polyline {}: a layer change at {name} with no leg to move its via along",
                                pi + 1
                            )));
                            break;
                        }
                    };
                    let u = cx.axis_toward(&pad, &ax, toward);
                    // Out to the pad's edge along the axis, then the hole's radius past it, onto the grid.
                    let edge = cx.exit(&name, old, pad.at, u);
                    let r = (drill + 1) / 2;
                    let unit = ((u.0 * u.0 + u.1 * u.1) as f64).sqrt();
                    let steps = (r as f64 / unit).ceil() as Nm;
                    let mut w = (edge.0 + u.0 * steps, edge.1 + u.1 * steps);
                    if u.1 == 0 {
                        w.0 = grid_toward(w.0, u.0 as i32);
                    } else if u.0 == 0 {
                        w.1 = grid_toward(w.1, u.1 as i32);
                    }
                    cx.facts.push(
                        Fact::note(
                            "draw.via",
                            format!(
                                "polyline {}: the layer change at {name} is in the pad, on {} only: its via goes {} mm out along the pad's axis to {}, where its {} mm hole clears the pad, the copper on {} running out to it",
                                pi + 1,
                                cx.layer_name(old),
                                pcbc_model::num::round_to(len(pad.at, w) / 1e6, 6),
                                pt(w),
                                mm_text(drill),
                                cx.layer_name(old)
                            ),
                        )
                        .number("moved", q_mm(len(pad.at, w) / 1e6)),
                    );
                    if after {
                        let new = v[k].layer_out;
                        v[k].layer_out = old;
                        v.insert(k + 1, V { at: w, layer_in: old, layer_out: new, kind: Kind::ViaOut, via: true });
                        k += 2;
                    } else {
                        // The last point: the via back along the leg arriving, nothing leaving on the new layer.
                        v[k].layer_out = old;
                        v.insert(k, V { at: w, layer_in: old, layer_out: old, kind: Kind::ViaOut, via: true });
                        k += 2;
                    }
                    continue;
                }
                v[k].via = true;
            }
            k += 1;
        }
        if !errors.is_empty() {
            continue;
        }
        // 3. Legs: pad entry stubs, then a corner on each leg off 0/45/90.
        let v = legs(&mut cx, v);
        // 4. Tracks and vias, in the order the copper runs: each track, then the vias on it.
        let mut items: Vec<Item> = Vec::new();
        let mut cur: Vec<P> = Vec::new();
        let mut cur_layer = v[0].layer_in;
        let mut pending: Vec<P> = Vec::new();
        for (i, x) in v.iter().enumerate() {
            cur.push(x.at);
            if x.via {
                pending.push(x.at);
            }
            if x.layer_in != x.layer_out || i + 1 == v.len() {
                items.push(Item::Track(cur_layer, std::mem::take(&mut cur)));
                items.extend(pending.drain(..).map(Item::Via));
                cur.push(x.at);
                cur_layer = x.layer_out;
            }
        }
        // Several vias per change: a line of them along the leg leaving (else the one arriving), both layers' copper
        // over it.
        if count > 1 {
            let at: Vec<usize> = (0..items.len()).filter(|k| matches!(items[*k], Item::Via(_))).collect();
            for k in at.into_iter().rev() {
                if let Err(f) = via_line(n, &mut items, k, count, drill) {
                    errors.push(*f);
                }
            }
        }
        let key = spec.map(|s| s.key.clone());
        let written_via = drill != n.fab.via_drill || diameter != n.fab.via_diameter;
        let mut laid = 0;
        for it in items {
            match it {
                Item::Track(layer, pts) if pts.len() >= 2 => {
                    let t = Track {
                        net: req.net.clone(),
                        id: next_id(),
                        layer: n.copper[layer].clone(),
                        pts,
                        width: req.width,
                        link: key.clone(),
                        at: Span::new(CORE_FILE, line, 1),
                    };
                    line += 1;
                    laid += 1;
                    out.lines.push(crate::lines::track_line(&t));
                    out.tracks.push(t);
                }
                Item::Track(..) => {}
                Item::Via(at) => {
                    let vd = ViaDecl {
                        net: req.net.clone(),
                        id: next_id(),
                        at_nm: at,
                        drill: written_via.then_some(drill),
                        diameter: written_via.then_some(diameter),
                        link: key.clone(),
                        at: Span::new(CORE_FILE, line, 1),
                    };
                    line += 1;
                    laid += 1;
                    out.lines.push(crate::lines::via_line(&vd));
                    out.vias.push(vd);
                }
            }
        }
        if laid == 0 {
            errors.push(input(format!("polyline {}: its points end on one spot: nothing to lay", pi + 1)));
        }
        out.facts.append(&mut cx.facts);
        out.moves.append(&mut cx.moves);
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

/// The file draw's lines go in (`pcbc_lang::LAYOUT_CORE_FILE`; this crate reads no files).
const CORE_FILE: &str = "layout.core.star";

/// A piece of the drawn copper, in order: a track on a layer, or a via.
enum Item {
    Track(usize, Vec<P>),
    Via(P),
}

/// A pad token as the language reads a pad reference (`pcbc lang`'s pad_ref): `REF.PAD` by its number, else `REF.PIN`
/// by the symbol pin it lands; a pin on several pads, or a token that is one pad's number and another's pin, is not one
/// pad.
fn resolve_pad(j: &Judge, token: &str) -> Result<String, String> {
    let Some((reference, x)) = token.split_once('.') else { return Err(format!("{token} is no pad REF.PAD")) };
    let by_number = j.scene.pad(token).map(|p| p.name());
    let by_pin: Vec<String> = j
        .scene
        .board
        .pads
        .iter()
        .filter(|p| p.reference == reference && p.pin.as_deref() == Some(x))
        .map(|p| p.name())
        .collect();
    match (by_number, by_pin.as_slice()) {
        (Some(n), []) => Ok(n),
        (Some(n), [p]) if *p == n => Ok(n),
        (Some(n), pins) => Err(format!(
            "{token} is pad {n} by its number and lands pin {x} on {} by its name: ambiguous",
            pins.join(", ")
        )),
        (None, [p]) => Ok(p.clone()),
        (None, []) => Err(format!("{token} is no pad of the board")),
        (None, many) => Err(format!("{token}: pin {x} lands on pads {}; name one", many.join(", "))),
    }
}

/// The link whose two stations are the polyline's end pads, either way round; a note either way.
fn infer_link(cx: &mut Ctx<'_>, v: &[V], links: &[LinkSpec], net: &str) -> Option<usize> {
    let end = |x: &V| match &x.kind {
        Kind::Pad(p) => Some(p.clone()),
        _ => None,
    };
    let (a, b) = (v.first().and_then(end), v.last().and_then(end));
    let on_net: Vec<usize> = (0..links.len()).filter(|k| links[*k].net == net).collect();
    if on_net.is_empty() {
        return None;
    }
    let hits: Vec<usize> = match (&a, &b) {
        (Some(a), Some(b)) => on_net
            .iter()
            .copied()
            .filter(|k| {
                let l = &links[*k];
                (l.from.contains(a) && l.to.contains(b)) || (l.from.contains(b) && l.to.contains(a))
            })
            .collect(),
        _ => Vec::new(),
    };
    let names = on_net.iter().map(|k| links[*k].key.to_string()).collect::<Vec<_>>().join(", ");
    match hits.as_slice() {
        [one] => {
            cx.facts.push(Fact::note(
                "draw.link",
                format!(
                    "polyline {}: link {} (its end pads are the link's two stations)",
                    cx.polyline, links[*one].key
                ),
            ));
            Some(*one)
        }
        [] => {
            cx.facts.push(Fact::note(
                "draw.link",
                format!(
                    "polyline {}: copper of no link (its ends {} and {} are not the two stations of one compiled link of {net}; its links: {names}); --link names one",
                    cx.polyline,
                    a.unwrap_or_else(|| "a point".into()),
                    b.unwrap_or_else(|| "a point".into())
                ),
            ));
            None
        }
        many => {
            cx.facts.push(Fact::note(
                "draw.link",
                format!("polyline {}: its end pads are the stations of {} links ({}); copper of no link unless --link names one", cx.polyline, many.len(), many.iter().map(|k| links[*k].key.to_string()).collect::<Vec<_>>().join(", ")),
            ));
            None
        }
    }
}

/// The via a layer change takes (drill, land) and how many: written, else the larger drill compile derives for the
/// link's current (one via, the profile's ring), else the profile's via, as many as the link's current needs.
fn via_spec(n: &crate::numbers::Numbers, spec: Option<&LinkSpec>, req: &Request) -> (Nm, Nm, u32) {
    let ring = n.fab.via_diameter - n.fab.via_drill;
    if let Some(d) = req.via_drill {
        return (d, req.via_diameter.unwrap_or(d + ring), 1);
    }
    if let Some(dia) = req.via_diameter {
        return (n.fab.via_drill, dia, spec.and_then(|s| s.vias_per_change).unwrap_or(1).max(1));
    }
    let need = spec.and_then(|s| s.vias_per_change).unwrap_or(1).max(1);
    match spec.and_then(|s| s.one_via_drill) {
        Some(d) if need > 1 => (d, d + ring, 1),
        _ => (n.fab.via_drill, n.fab.via_diameter, need),
    }
}

/// Pad entry stubs and corners on every leg.
fn legs(cx: &mut Ctx<'_>, v: Vec<V>) -> Vec<V> {
    let j = cx.j;
    let min_bend = j.numbers.fab.min_bend;
    let mut out: Vec<V> = vec![v[0].clone()];
    for i in 0..v.len() - 1 {
        let a = out.last().expect("one").clone();
        let b = v[i + 1].clone();
        let layer = a.layer_out;
        let pad_of = |x: &V| match &x.kind {
            Kind::Pad(name) if cx.pad_on(name, layer) => j.scene.pad(name).cloned(),
            _ => None,
        };
        let (pa, pb) = (pad_of(&a), pad_of(&b));
        let mut s_a = None;
        if let Some(pad) = &pa {
            match axes(pad) {
                Some(ax) if !along(a.at, b.at, &ax) => {
                    let u = cx.axis_toward(pad, &ax, b.at);
                    let s = cx.exit(&pad.name(), layer, pad.at, u);
                    cx.facts.push(Fact::note(
                        "draw.stub",
                        format!(
                            "polyline {}: the leg from {} left it off its axes; a stub along its axis to {}, its edge, leaves it straight (direction §5d)",
                            cx.polyline,
                            pad.name(),
                            pt(s)
                        ),
                    ));
                    s_a = Some(s);
                }
                None if octile(a.at, b.at).is_none() => cx.facts.push(Fact::note(
                    "draw.stub",
                    format!(
                        "polyline {}: {} is turned {} degrees: no 0/45/90 leg runs along its axes",
                        cx.polyline,
                        pad.name(),
                        pad.angle
                    ),
                )),
                _ => {}
            }
        }
        let from = s_a.unwrap_or(a.at);
        let mut s_b = None;
        if let Some(pad) = &pb {
            if let Some(ax) = axes(pad) {
                if !along(b.at, from, &ax) {
                    let u = cx.axis_toward(pad, &ax, from);
                    let s = cx.exit(&pad.name(), layer, pad.at, u);
                    cx.facts.push(Fact::note(
                        "draw.stub",
                        format!(
                            "polyline {}: the leg into {} reached it off its axes; a stub along its axis from {}, its edge, enters it straight (direction §5d)",
                            cx.polyline,
                            pad.name(),
                            pt(s)
                        ),
                    ));
                    s_b = Some(s);
                }
            }
        }
        let to = s_b.unwrap_or(b.at);
        // The legs around the corner: the one arriving at `from`, the one leaving `to`.
        let before = match s_a {
            Some(s) => octile(a.at, s),
            None => out
                .len()
                .checked_sub(2)
                .and_then(|k| (out[k].layer_out == layer).then(|| octile(out[k].at, a.at)).flatten()),
        };
        let after = match s_b {
            Some(s) => octile(s, b.at),
            None => v.get(i + 2).filter(|_| b.layer_out == layer).and_then(|nx| near_dir(b.at, nx.at)),
        };
        if let Some(s) = s_a {
            out.push(V { at: s, layer_in: layer, layer_out: layer, kind: Kind::Stub, via: false });
        }
        if let Some(c) = corner(from, to, before, after, min_bend) {
            let off = {
                let ang = ((to.1 - from.1) as f64).atan2((to.0 - from.0) as f64).to_degrees().rem_euclid(45.0);
                ang.min(45.0 - ang)
            };
            cx.facts.push(
                Fact::note(
                    "draw.corner",
                    format!(
                        "polyline {}: the leg from {} to {} ran {:.3} degrees off 0/45/90; a corner at {} makes both legs 0/45/90 (direction §0.7)",
                        cx.polyline,
                        pt(from),
                        pt(to),
                        off,
                        pt(c)
                    ),
                )
                .number("off", Quantity { value: pcbc_model::num::round_to(off, 6), unit: Unit::Deg }),
            );
            out.push(V { at: c, layer_in: layer, layer_out: layer, kind: Kind::Corner, via: false });
        }
        if let Some(s) = s_b {
            out.push(V { at: s, layer_in: layer, layer_out: layer, kind: Kind::Stub, via: false });
        }
        out.push(b);
    }
    simplify(&mut out);
    out
}

/// A line of `count` vias at the via `items[k]` (a layer change): along the leg leaving it (that track covers them, and
/// the arriving track runs on over them), else back along the leg arriving (the leaving track starts over them).
fn via_line(
    n: &crate::numbers::Numbers,
    items: &mut Vec<Item>,
    k: usize,
    count: u32,
    drill: Nm,
) -> Result<(), Box<Fact>> {
    let Item::Via(c) = items[k] else { return Ok(()) };
    let pitch = drill + n.fab.via_hole_to_hole;
    let step_of = |u: usize| -> P {
        let (ux, uy) = DIRS[u];
        let k = if ux != 0 && uy != 0 {
            grid_toward(((pitch as f64) / 2f64.sqrt()).ceil() as Nm, 1)
        } else {
            grid_toward(pitch, 1)
        };
        (ux * k, uy * k)
    };
    let span = |a: P, b: P| (b.0 - a.0).abs().max((b.1 - a.1).abs());
    let need = |s: P| s.0.abs().max(s.1.abs()) * Nm::from(count - 1);
    let arriving =
        (0..k).rev().find(|i| matches!(&items[*i], Item::Track(_, p) if p.len() >= 2 && p.last() == Some(&c)));
    let leaving =
        (k + 1..items.len()).find(|i| matches!(&items[*i], Item::Track(_, p) if p.len() >= 2 && p.first() == Some(&c)));
    let leg = |i: Option<usize>, last: bool| -> Option<P> {
        match &items[i?] {
            Item::Track(_, p) if last => Some(p[p.len() - 2]),
            Item::Track(_, p) => Some(p[1]),
            Item::Via(_) => None,
        }
    };
    // Leaving first, then arriving: the far point of each leg at the change.
    for (far, along_leaving) in [(leg(leaving, false), true), (leg(arriving, true), false)] {
        let Some(far) = far else { continue };
        let Some(u) = octile(c, far) else { continue };
        let s = step_of(u);
        if span(c, far) < need(s) {
            continue;
        }
        let pts: Vec<P> = (1..Nm::from(count)).map(|i| (c.0 + s.0 * i, c.1 + s.1 * i)).collect();
        let last = *pts.last().expect("count > 1");
        let other = if along_leaving { arriving } else { leaving };
        if let Some(o) = other {
            if let Item::Track(_, p) = &mut items[o] {
                if along_leaving {
                    p.push(last);
                } else {
                    p.insert(0, last);
                }
            }
        }
        for (i, at) in pts.into_iter().enumerate() {
            items.insert(k + 1 + i, Item::Via(at));
        }
        return Ok(());
    }
    let legs: Vec<String> = [leg(arriving, true), leg(leaving, false)]
        .into_iter()
        .flatten()
        .map(|p| format!("{} mm", mm_text(len(c, p) as Nm)))
        .collect();
    let line = grid_toward(pitch, 1) * Nm::from(count - 1);
    Err(Box::new(Fact::error(
        "draw.via_line",
        format!(
            "the layer change at {} needs {count} vias at the fab's hole-to-hole pitch ({} mm drill + {} mm), a line of {} mm, and no leg at it is that long and 0/45/90 ({})",
            pt(c),
            mm_text(drill),
            mm_text(n.fab.via_hole_to_hole),
            mm_text(line),
            if legs.is_empty() { "no leg".to_string() } else { legs.join(", ") }
        ),
    )
    .number("required", q_mm(mm(line)))))
}

/// What laying drawn copper on the judge's board found.
#[derive(Clone, Debug, Default)]
pub struct Laid {
    /// What the copper breaks that the board kept before: resolving its lines (`copper.*`), and each error the judge
    /// states after it that it did not state before, an open link aside (an unfinished route is the AI's to-do list).
    pub broke: Vec<Fact>,
    /// The judge's new notes and warnings (a pad neck).
    pub notes: Vec<Fact>,
}

/// Lay the drawn copper on the judge's board (incrementally: only what it touches is re-judged) and say what it breaks.
/// The judge holds the copper afterwards either way; the caller keeps the lines only when nothing broke.
pub fn lay(j: &mut Judge, drawn: &Drawn) -> Laid {
    let before: BTreeSet<(String, String)> = j.facts().into_iter().map(|f| (f.code, f.message)).collect();
    let nets: BTreeSet<String> =
        j.scene.by_net.keys().cloned().chain(j.numbers.links.iter().map(|l| l.net.clone())).collect();
    let (copper, resolved) = crate::resolve(&drawn.tracks, &drawn.vias, &nets, &j.numbers);
    j.apply(crate::Change { remove: Vec::new(), tracks: copper.tracks, vias: copper.vias, arcs: copper.arcs });
    let mut out = Laid { broke: resolved.into_iter().filter(Fact::is_error).collect(), notes: Vec::new() };
    for f in j.facts() {
        if before.contains(&(f.code.clone(), f.message.clone())) {
            continue;
        }
        if f.is_error() {
            if f.code != "judge.open" {
                out.broke.push(f);
            }
        } else {
            out.notes.push(f);
        }
    }
    out
}

/// The ids already taken (the core's copper lines), and the next free route id `NET-k` (no line is `NET-k` or
/// `NET-k.…`).
pub fn route_id(net: &str, taken: &BTreeSet<String>) -> String {
    let base: String = net.chars().map(|c| if c.is_alphanumeric() || "_+-".contains(c) { c } else { '_' }).collect();
    let mut k = 1;
    loop {
        let id = format!("{base}-{k}");
        let dot = format!("{id}.");
        if !taken.iter().any(|t| *t == id || t.starts_with(&dot)) {
            return id;
        }
        k += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The corner is the gentlest against the legs around it: never a turn under the minimum where the other corner
    /// has none, else the least turning. Fails when the score ignores the leg before, the leg after, or the minimum.
    #[test]
    fn the_corner_turns_least() {
        let (a, b) = ((0, 0), (3000, 1000));
        // Straight on alone: diagonal first (45 + 45) beats straight first (0 + 45 + ... ) only by the legs around.
        assert_eq!(corner(a, b, None, None, 90.0), Some((2000, 0)));
        // Arriving downward: diagonal first turns 45 then 45; straight first turns 90 then 45.
        assert_eq!(corner(a, b, Some(2), None, 90.0), Some((1000, 1000)));
        // Leaving down-left after b: diagonal first would turn 135 there (a 45 degree bend, under 90).
        assert_eq!(corner(a, b, Some(2), Some(3), 90.0), Some((2000, 0)));
        // 0/45/90 already: no corner.
        assert_eq!(corner(a, (3000, 3000), None, None, 90.0), None);
    }

    #[test]
    fn a_free_point_straight_on_is_dropped() {
        let v = |x: i64, y: i64, kind: Kind| V { at: (x, y), layer_in: 0, layer_out: 0, kind, via: false };
        let mut pts = vec![
            v(0, 0, Kind::Grid),
            v(1, 0, Kind::Grid),
            v(1, 0, Kind::Corner),
            v(2, 0, Kind::Pad("U1.1".into())),
            v(3, 0, Kind::Grid),
        ];
        simplify(&mut pts);
        assert_eq!(pts.iter().map(|x| x.at).collect::<Vec<_>>(), vec![(0, 0), (2, 0), (3, 0)], "a pad's centre stays");
    }
}
