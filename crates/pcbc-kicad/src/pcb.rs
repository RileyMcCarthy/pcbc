//! A KiCad board as placed, read whole: any board KiCad 9, 10 or the pinned 11 nightly wrote, whoever edited it
//! (docs/rust-architecture.md §25.3, §34.9). Coordinates are read from KiCad's decimal text straight to nanometres; angles are exact decimals
//! normalised mod 360; every object keeps its line and bytes in the file (`sexp::spans`), so a fact names its place and
//! `patch` can edit it.
//!
//! **Closed field lists.** Every object kind lists the fields it maps and the fields it ignores, each ignored field with
//! the reason no verdict reads it (`kinds`). A field on no list is `kicad.unmapped`: an error on a copper object (a
//! pad, a track, a via, a copper zone, a drawing on a copper layer), whose verdicts are then not checked, and a warning
//! anywhere else. A list is what protects against a format the reader was not written for; `kicad.version` only says
//! that the file's version has no known-answer test here.
//!
//! **Frames.** A footprint's pose is `(at x y a)`, or KiCad 11's `(transform (translate x y) (rotate a) (scale sx sy))`;
//! a footprint KiCad scales (a scale other than 1) is not read, since KiCad scales its copper. A footprint's children
//! are written in its own frame: positions relative to the footprint, unturned. A pad's angle is the exception: KiCad
//! writes it absolute, so its local angle is the written one less the footprint's.
//! A footprint on the back is written as KiCad flipped it, mirrored in y within its frame; `KFootprint::to_board` turns
//! and moves a point of the written frame onto the board, and `PadGeom::flipped` undoes the mirror, giving the pad as
//! its library footprint draws it.

use crate::dec::{Angle, Dec, DecError};
use crate::footprint::read_pad;
use crate::sexp::{self, Lines, Sexp};
use pcbc_model::layout::Nm;
use pcbc_model::{Fact, Pad, Span};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

pub mod kinds;

use kinds::{Kind, Use};

pub type Pt = (Nm, Nm);

/// Where an object is in the board file: its first line and its bytes, `(` to `)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loc {
    pub line: u32,
    pub bytes: Range<usize>,
}

/// The file versions a known-answer test here was read from: KiCad 9.0, KiCad 10.0, and the pinned KiCad 11 nightly
/// (`pcbc_ext::PINNED_KICAD`).
pub const KNOWN_VERSIONS: &[u32] = &[20241229, 20260206, 20261031];

#[derive(Clone, Debug, PartialEq)]
pub struct KicadBoard {
    pub file: String,
    pub version: u32,
    pub generator: String,
    pub generator_version: Option<String>,
    /// Every layer the board declares, in file order.
    pub layers: Vec<BoardLayer>,
    /// The copper layers in stack order: F.Cu, In1.Cu, …, B.Cu.
    pub copper: Vec<String>,
    /// The board's finished thickness (`general`).
    pub thickness: Nm,
    pub stackup: Option<Stackup>,
    pub setup: Setup,
    /// Every net the file names, by name; the empty net is no net.
    pub nets: Vec<String>,
    pub footprints: Vec<KFootprint>,
    pub tracks: Vec<KTrack>,
    pub vias: Vec<KVia>,
    pub zones: Vec<KZone>,
    /// The board's own drawings (`gr_*`), on every layer.
    pub drawings: Vec<KDrawing>,
    /// Edge.Cuts, the board's and its footprints', chained into closed loops.
    pub outline: Vec<OutlineLoop>,
    pub groups: Vec<KGroup>,
    pub facts: Vec<Fact>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardLayer {
    pub ordinal: u32,
    pub name: String,
    /// `signal`, `power`, `mixed`, `jumper` or `user`.
    pub kind: String,
    pub user_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stackup {
    pub layers: Vec<StackLayer>,
    pub copper_finish: Option<String>,
    pub dielectric_constraints: bool,
    pub edge_connector: Option<String>,
    pub castellated_pads: bool,
    pub edge_plating: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StackLayer {
    pub name: String,
    /// KiCad's type word: `copper`, `core`, `prepreg`, `Top Solder Mask`, …
    pub kind: String,
    pub thickness: Option<Nm>,
    pub material: Option<String>,
    pub epsilon_r: Option<Dec>,
    pub loss_tangent: Option<Dec>,
    /// The frequency, in hertz, `epsilon_r` and `loss_tangent` are stated at (KiCad 11).
    pub spec_frequency: Option<Dec>,
    /// How KiCad carries `epsilon_r` to other frequencies: `constant` or `djordjevic_sarkar` (KiCad 11).
    pub dielectric_model: Option<String>,
}

/// The board-wide settings a verdict or the arbiter reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setup {
    pub pad_to_mask_clearance: Option<Nm>,
    pub solder_mask_min_width: Option<Nm>,
    pub pad_to_paste_clearance: Option<Nm>,
    pub pad_to_paste_clearance_ratio: Option<Dec>,
    pub allow_soldermask_bridges_in_footprints: bool,
    pub tenting: Option<Tenting>,
    /// The line of `(setup …)`; 0 when the board writes none.
    pub line: u32,
}

/// Which sides' mask covers a via (or, in `Setup`, the board's default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tenting {
    pub front: bool,
    pub back: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Front,
    Back,
}

/// Settings a footprint or a pad may set for itself (each `None` when it inherits).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub clearance: Option<Nm>,
    pub solder_mask_margin: Option<Nm>,
    pub solder_paste_margin: Option<Nm>,
    pub solder_paste_margin_ratio: Option<Dec>,
    /// KiCad's zone-connection number: 0 none, 1 thermal relief, 2 solid, 3 thermal relief for through-hole only.
    pub zone_connect: Option<u8>,
    pub thermal_bridge_width: Option<Nm>,
    pub thermal_bridge_angle: Option<Angle>,
    pub thermal_gap: Option<Nm>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        *self == Overrides::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FootprintAttrs {
    pub smd: bool,
    pub through_hole: bool,
    pub board_only: bool,
    pub exclude_from_pos_files: bool,
    pub exclude_from_bom: bool,
    pub allow_missing_courtyard: bool,
    pub dnp: bool,
    pub allow_soldermask_bridges: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KFootprint {
    pub lib_id: String,
    pub reference: String,
    pub value: String,
    pub uuid: Option<String>,
    pub side: Side,
    pub at: Pt,
    pub angle: Angle,
    pub locked: bool,
    pub placed: bool,
    /// The symbol's path in the sheet hierarchy, and the sheet that holds it.
    pub path: Option<String>,
    pub sheetname: Option<String>,
    pub sheetfile: Option<String>,
    pub attrs: FootprintAttrs,
    pub properties: BTreeMap<String, String>,
    pub overrides: Overrides,
    /// Pads joined on purpose: a net tie's groups, and a jumper's.
    pub net_tie_pad_groups: Vec<Vec<String>>,
    pub jumper_pad_groups: Vec<Vec<String>>,
    pub duplicate_pad_numbers_are_jumpers: bool,
    pub pads: Vec<KPad>,
    /// Its drawings on every layer (courtyard, fab body, silk, copper), in its written frame.
    pub graphics: Vec<KDrawing>,
    pub models: Vec<String>,
    pub loc: Loc,
    pub unmapped: Vec<String>,
}

impl KFootprint {
    /// A point of the footprint's written frame, on the board.
    pub fn to_board(&self, p: Pt) -> Pt {
        let (x, y) = self.angle.turn(p);
        (self.at.0 + x, self.at.1 + y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadKind {
    Smd,
    ThruHole,
    NpThruHole,
    Connect,
    /// Copper with no solder joint: KiCad 11's `non_component`, no part's pin (a test point drawn as copper, a pad of
    /// a logo).
    NonComponent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadShape {
    Rect,
    Circle,
    Oval,
    Trapezoid,
    RoundRect,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KDrill {
    pub oval: bool,
    /// Across, and (for an oval hole) along; equal for a round hole.
    pub size: (Nm, Nm),
    pub offset: Pt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomPad {
    /// `rect` or `circle`: the anchor pad the primitives are drawn on.
    pub anchor: String,
    /// `outline` or `convexhull`: the shape a clearance is measured from.
    pub clearance: String,
    pub primitives: Vec<Graphic>,
}

/// A pad's geometry, exactly as written: every field the land's copper, hole and layers depend on. Two pads with
/// equal `PadGeom` are the same land (part parity, §25.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadGeom {
    pub number: String,
    pub kind: PadKind,
    pub shape: PadShape,
    /// The pad's centre in its footprint's frame.
    pub at: Pt,
    /// Its turn in its footprint's frame.
    pub angle: Angle,
    pub size: (Nm, Nm),
    pub roundrect_rratio: Option<Dec>,
    pub chamfer_ratio: Option<Dec>,
    /// The chamfered corners, as a set in KiCad's order (top_left, top_right, bottom_left, bottom_right).
    pub chamfer: Vec<String>,
    pub rect_delta: Option<Pt>,
    pub drill: Option<KDrill>,
    pub layers: Vec<String>,
    pub custom: Option<CustomPad>,
    pub remove_unused_layers: bool,
    pub keep_end_layers: bool,
}

/// KiCad's order of a pad's corners, the order it writes `(chamfer …)` in.
const CORNERS: [&str; 4] = ["top_left", "top_right", "bottom_left", "bottom_right"];

/// Chamfered corners (each one of `CORNERS`) as a set, in KiCad's order.
fn corner_set(words: Vec<String>) -> Vec<String> {
    let mut w = words;
    w.sort_by_key(|c| CORNERS.iter().position(|k| k == c));
    w.dedup();
    w
}

/// A size or width is not negative: KiCad draws none.
fn positive(v: Nm, field: &str) -> R<Nm> {
    if v < 0 {
        return Err(Bad::new(field, format!("{} mm is negative", Dec::from_nm(v))));
    }
    Ok(v)
}

/// One field in which two pads differ, with both values as KiCad writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDiff {
    pub field: String,
    pub this: String,
    pub other: String,
}

impl PadGeom {
    /// The pad as its library footprint draws it, read from a footprint KiCad flipped to the back. KiCad mirrors a
    /// flipped footprint's children in y within its frame (so a chamfered corner moves top ↔ bottom), negates their
    /// angles, gives an arc's ends in the other order, and swaps each layer for its counterpart on the other side
    /// (`copper` is the board's copper stack, for the inner layers). Checked against pcbnew's own flip
    /// (`flipped_footprint_matches_library`).
    pub fn flipped(&self, copper: &[String]) -> PadGeom {
        let my = |(x, y): Pt| (x, -y);
        let corner = |c: &String| -> String {
            match c.as_str() {
                "top_left" => "bottom_left",
                "top_right" => "bottom_right",
                "bottom_left" => "top_left",
                "bottom_right" => "top_right",
                other => other,
            }
            .to_string()
        };
        PadGeom {
            at: my(self.at),
            angle: -self.angle,
            rect_delta: self.rect_delta.map(my),
            chamfer: corner_set(self.chamfer.iter().map(corner).collect()),
            drill: self.drill.as_ref().map(|d| KDrill { offset: my(d.offset), ..d.clone() }),
            layers: self.layers.iter().map(|l| flip_layer(l, copper)).collect(),
            custom: self
                .custom
                .as_ref()
                .map(|c| CustomPad { primitives: c.primitives.iter().map(Graphic::mirrored).collect(), ..c.clone() }),
            ..self.clone()
        }
    }

    /// Every geometry field in which this pad differs from `other`, compared exactly in KiCad's own units. Two
    /// primitives are compared as the shapes they draw: KiCad recomputes an arc's middle point from its centre when it
    /// flips a footprint, so two arcs are one when their ends are equal and each one's middle point lies within
    /// `ARC_MID_SLACK_NM` of the circle through the other's three points, on the same side of the chord; and a
    /// rectangle is its box, whichever two opposite corners are written (KiCad 11 writes a flipped rectangle's
    /// corners in the other order, `tests/fixtures/kicad11/flipped.kicad_pcb`).
    pub fn differences(&self, other: &PadGeom) -> Vec<FieldDiff> {
        let mut out = Vec::new();
        let mut field = |name: &str, a: String, b: String| {
            if a != b {
                out.push(FieldDiff { field: name.to_string(), this: a, other: b });
            }
        };
        let pt = |p: Pt| format!("{} {}", Dec::from_nm(p.0), Dec::from_nm(p.1));
        let opt = |v: Option<String>| v.unwrap_or_else(|| "none".into());
        field("number", self.number.clone(), other.number.clone());
        field("type", format!("{:?}", self.kind), format!("{:?}", other.kind));
        field("shape", format!("{:?}", self.shape), format!("{:?}", other.shape));
        field("at", pt(self.at), pt(other.at));
        field("angle", self.angle.to_string(), other.angle.to_string());
        field("size", pt(self.size), pt(other.size));
        field(
            "roundrect_rratio",
            opt(self.roundrect_rratio.map(|d| d.to_string())),
            opt(other.roundrect_rratio.map(|d| d.to_string())),
        );
        field(
            "chamfer_ratio",
            opt(self.chamfer_ratio.map(|d| d.to_string())),
            opt(other.chamfer_ratio.map(|d| d.to_string())),
        );
        field("chamfer", self.chamfer.join(" "), other.chamfer.join(" "));
        field("rect_delta", opt(self.rect_delta.map(pt)), opt(other.rect_delta.map(pt)));
        let drill = |d: &Option<KDrill>| {
            opt(d
                .as_ref()
                .map(|d| format!("{}{} offset {}", if d.oval { "oval " } else { "" }, pt(d.size), pt(d.offset))))
        };
        field("drill", drill(&self.drill), drill(&other.drill));
        field("layers", self.layers.join(" "), other.layers.join(" "));
        field("remove_unused_layers", self.remove_unused_layers.to_string(), other.remove_unused_layers.to_string());
        field("keep_end_layers", self.keep_end_layers.to_string(), other.keep_end_layers.to_string());
        match (&self.custom, &other.custom) {
            (Some(a), Some(b)) => {
                field("options/anchor", a.anchor.clone(), b.anchor.clone());
                field("options/clearance", a.clearance.clone(), b.clearance.clone());
                field("primitives", a.primitives.len().to_string(), b.primitives.len().to_string());
                for (i, (x, y)) in a.primitives.iter().zip(&b.primitives).enumerate() {
                    if !same_primitive(x, y) {
                        field(&format!("primitives/{i}"), format!("{x:?}"), format!("{y:?}"));
                    }
                }
            }
            (a, b) => field("custom", a.is_some().to_string(), b.is_some().to_string()),
        }
        out
    }
}

fn same_primitive(a: &Graphic, b: &Graphic) -> bool {
    match (&a.geom, &b.geom) {
        (Geom::Arc { start: s1, mid: m1, end: e1 }, Geom::Arc { start: s2, mid: m2, end: e2 }) => {
            a.width == b.width
                && a.fill == b.fill
                && s1 == s2
                && e1 == e2
                && mid_on_arc(*s1, *m1, *e1, *m2)
                && mid_on_arc(*s2, *m2, *e2, *m1)
        }
        (Geom::Rect(p1, q1), Geom::Rect(p2, q2)) => {
            let boxed = |p: &Pt, q: &Pt| ((p.0.min(q.0), p.1.min(q.1)), (p.0.max(q.0), p.1.max(q.1)));
            a.width == b.width && a.fill == b.fill && boxed(p1, q1) == boxed(p2, q2)
        }
        _ => a == b,
    }
}

/// How far KiCad's recomputed middle point of a flipped arc can lie from the arc's true circle. KiCad holds an arc's
/// centre as integer nanometres: the centre it computes from the three written points is rounded, by at most √2/2 nm.
/// The middle point it writes back is the start turned about that rounded centre, so it lies on a circle whose centre
/// is off by that much and whose radius (the start's distance from it) is off by as much again; the point itself is
/// then rounded, by √2/2 nm more. So 3·√2/2 ≈ 2.12 nm bounds the distance; the fixture measured 0.29 nm.
pub const ARC_MID_SLACK_NM: f64 = 1.5 * std::f64::consts::SQRT_2;

/// `p` lies within `ARC_MID_SLACK_NM` of the circle through `s`, `m`, `e`, on the same side of the chord `s`–`e` as
/// `m`.
fn mid_on_arc(s: Pt, m: Pt, e: Pt, p: Pt) -> bool {
    let f = |q: Pt| (q.0 as f64, q.1 as f64);
    let (s, m, e, p) = (f(s), f(m), f(e), f(p));
    let d = 2.0 * (s.0 * (m.1 - e.1) + m.0 * (e.1 - s.1) + e.0 * (s.1 - m.1));
    if d == 0.0 {
        return false;
    }
    let sq = |q: (f64, f64)| q.0 * q.0 + q.1 * q.1;
    let cx = (sq(s) * (m.1 - e.1) + sq(m) * (e.1 - s.1) + sq(e) * (s.1 - m.1)) / d;
    let cy = (sq(s) * (e.0 - m.0) + sq(m) * (s.0 - e.0) + sq(e) * (m.0 - s.0)) / d;
    let r = (s.0 - cx).hypot(s.1 - cy);
    let side = |q: (f64, f64)| ((e.0 - s.0) * (q.1 - s.1) - (e.1 - s.1) * (q.0 - s.0)).signum();
    ((p.0 - cx).hypot(p.1 - cy) - r).abs() <= ARC_MID_SLACK_NM && side(p) == side(m)
}

/// A layer's counterpart on the other side: F.x ↔ B.x, and InK.Cu ↔ the inner layer as far from the back.
pub fn flip_layer(layer: &str, copper: &[String]) -> String {
    if let Some(rest) = layer.strip_prefix("F.") {
        return format!("B.{rest}");
    }
    if let Some(rest) = layer.strip_prefix("B.") {
        return format!("F.{rest}");
    }
    if let Some(i) = copper.iter().position(|c| c == layer) {
        if i > 0 && i + 1 < copper.len() {
            return copper[copper.len() - 1 - i].clone();
        }
    }
    layer.to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct KPad {
    pub geom: PadGeom,
    /// Its centre and turn on the board.
    pub board_at: Pt,
    pub board_angle: Angle,
    pub overrides: Overrides,
    /// KiCad's fabrication property (`pad_prop_heatsink`, `pad_prop_castellated`, …).
    pub fab_property: Option<String>,
    pub die_length: Option<Nm>,
    pub zone_layer_connections: Option<Vec<String>>,
    pub net: Option<String>,
    pub uuid: Option<String>,
    pub locked: bool,
    /// The copper as convex pieces in the footprint's written frame (`footprint::read_pad`).
    pub copper: Pad,
    pub loc: Loc,
    pub unmapped: Vec<String>,
}

/// A drawing's geometry. Points are in the frame of what holds it (the board, a footprint, a pad).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Geom {
    Line(Pt, Pt),
    Rect(Pt, Pt),
    Circle { center: Pt, end: Pt },
    Arc { start: Pt, mid: Pt, end: Pt },
    Poly(Vec<Pt>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graphic {
    pub geom: Geom,
    /// The stroke width (zero: no stroke).
    pub width: Nm,
    pub fill: bool,
}

impl Graphic {
    fn map(&self, f: impl Fn(Pt) -> Pt) -> Graphic {
        let geom = match &self.geom {
            Geom::Line(a, b) => Geom::Line(f(*a), f(*b)),
            Geom::Rect(a, b) => Geom::Rect(f(*a), f(*b)),
            Geom::Circle { center, end } => Geom::Circle { center: f(*center), end: f(*end) },
            Geom::Arc { start, mid, end } => Geom::Arc { start: f(*start), mid: f(*mid), end: f(*end) },
            Geom::Poly(pts) => Geom::Poly(pts.iter().map(|p| f(*p)).collect()),
        };
        Graphic { geom, ..self.clone() }
    }

    /// Mirrored in y, as KiCad flips a footprint's drawing: an arc's ends trade places so it still runs the way
    /// KiCad draws arcs.
    pub fn mirrored(&self) -> Graphic {
        let g = self.map(|(x, y)| (x, -y));
        match g.geom {
            Geom::Arc { start, mid, end } => Graphic { geom: Geom::Arc { start: end, mid, end: start }, ..g },
            _ => g,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KDrawing {
    pub graphic: Graphic,
    pub layer: String,
    /// A copper drawing's net (KiCad 7 and later let a drawing on copper carry one).
    pub net: Option<String>,
    pub uuid: Option<String>,
    pub loc: Loc,
    pub unmapped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KTrack {
    pub start: Pt,
    /// An arc track's point between its ends; `None` for a straight segment.
    pub mid: Option<Pt>,
    pub end: Pt,
    pub width: Nm,
    pub layer: String,
    pub net: Option<String>,
    pub uuid: Option<String>,
    pub locked: bool,
    pub loc: Loc,
    pub unmapped: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViaKind {
    Through,
    Blind,
    Micro,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KVia {
    pub kind: ViaKind,
    pub at: Pt,
    pub size: Nm,
    pub drill: Nm,
    /// Its first and last copper layer.
    pub layers: (String, String),
    pub net: Option<String>,
    pub uuid: Option<String>,
    pub locked: bool,
    /// Placed free of any track (KiCad keeps its net when nothing connects it).
    pub free: bool,
    pub remove_unused_layers: bool,
    pub keep_end_layers: bool,
    pub zone_layer_connections: Option<Vec<String>>,
    pub tenting: Option<Tenting>,
    pub loc: Loc,
    pub unmapped: Vec<String>,
}

/// What a zone joins pads with: `connect_pads` (KiCad's words; absent means thermal relief).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneConnect {
    Thermal,
    Solid,
    None,
    ThruHoleOnly,
}

/// A rule area's prohibitions: true where the area forbids the thing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleArea {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    pub copperpour: bool,
    pub footprints: bool,
}

/// One saved `filled_polygon`: one island of copper on one layer, its outline as KiCad fractured it (holes joined to
/// the outside by zero-width bridges), read even-odd.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Island {
    pub layer: String,
    pub pts: Vec<Pt>,
    /// KiCad marked it an island: a piece not joined to the zone's net (kept by the island removal mode).
    pub island: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KZone {
    pub net: Option<String>,
    pub name: Option<String>,
    /// The layers as written (`F.Cu`, `F&B.Cu`, `*.Cu`); `KicadBoard::copper_of` expands them.
    pub layers: Vec<String>,
    pub uuid: Option<String>,
    pub priority: u32,
    pub connect: ZoneConnect,
    pub clearance: Option<Nm>,
    pub min_thickness: Option<Nm>,
    /// The zone was filled when saved (`fill yes`): `fills` is its copper.
    pub filled: bool,
    pub thermal_gap: Option<Nm>,
    pub thermal_bridge_width: Option<Nm>,
    pub rule_area: Option<RuleArea>,
    /// A teardrop KiCad drew (`attr (teardrop (type …))`): copper like any zone.
    pub teardrop: Option<String>,
    pub locked: bool,
    /// The outline, one point list per `polygon`.
    pub outline: Vec<Vec<Pt>>,
    pub fills: Vec<Island>,
    pub loc: Loc,
    pub unmapped: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KGroup {
    pub name: String,
    pub uuid: Option<String>,
    pub members: Vec<String>,
    pub locked: bool,
    pub loc: Loc,
}

/// One edge of an outline loop, on the board, oriented along the loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineEdge {
    pub geom: Geom,
    pub width: Nm,
    pub uuid: Option<String>,
    pub line: u32,
}

/// A closed loop of Edge.Cuts: lines and arcs end to end, or one circle, rectangle or polygon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineLoop {
    pub edges: Vec<OutlineEdge>,
}

impl KicadBoard {
    /// How far a pad's solder-mask opening stands past its copper on this board, KiCad's order: the pad's own
    /// `solder_mask_margin`, else its footprint's, else the board's `pad_to_mask_clearance`, else none.
    pub fn mask_margin(&self, f: &KFootprint, p: &KPad) -> Nm {
        p.overrides.solder_mask_margin.or(f.overrides.solder_mask_margin).or(self.setup.pad_to_mask_clearance).unwrap_or(0)
    }

    /// The copper layers a list of layer words names, in stack order: `*.Cu` is all of them, `F&B.Cu` the outer two.
    pub fn copper_of(&self, words: &[String]) -> Vec<String> {
        let n = self.copper.len();
        self.copper
            .iter()
            .enumerate()
            .filter(|(i, c)| words.iter().any(|w| w == "*.Cu" || w == *c || (w == "F&B.Cu" && (*i == 0 || i + 1 == n))))
            .map(|(_, c)| c.clone())
            .collect()
    }

    pub fn is_copper_zone(&self, z: &KZone) -> bool {
        z.rule_area.is_none() && !self.copper_of(&z.layers).is_empty()
    }
}

/// Why an object could not be read: the field, and what is wrong with it.
struct Bad {
    field: String,
    why: String,
    /// The value is one the reader does not map (finer than it holds, or a scaled footprint), not a malformed one.
    unmapped: bool,
}

impl Bad {
    fn new(field: &str, why: impl Into<String>) -> Bad {
        Bad { field: field.to_string(), why: why.into(), unmapped: false }
    }

    fn unmapped(field: &str, why: impl Into<String>) -> Bad {
        Bad { field: field.to_string(), why: why.into(), unmapped: true }
    }

    fn dec(field: &str, e: DecError) -> Bad {
        Bad { field: field.to_string(), why: e.to_string(), unmapped: e.is_finer() }
    }
}

type R<T> = Result<T, Bad>;

fn nm_item(node: &Sexp, i: usize, field: &str) -> R<Nm> {
    let v = node.items().get(i).ok_or_else(|| Bad::new(field, "a number is missing"))?;
    v.nm().map_err(|e| Bad::dec(field, e))
}

fn dec_item(node: &Sexp, i: usize, field: &str) -> R<Dec> {
    let v = node.items().get(i).ok_or_else(|| Bad::new(field, "a number is missing"))?;
    v.dec().map_err(|e| Bad::dec(field, e))
}

/// `(head x y …)` as a point.
fn pt_of(node: &Sexp, field: &str) -> R<Pt> {
    Ok((nm_item(node, 1, field)?, nm_item(node, 2, field)?))
}

fn pt(node: &Sexp, head: &str) -> R<Pt> {
    pt_of(node.child(head).ok_or_else(|| Bad::new(head, "absent"))?, head)
}

fn opt_pt(node: &Sexp, head: &str) -> R<Option<Pt>> {
    node.child(head).map(|c| pt_of(c, head)).transpose()
}

fn nm(node: &Sexp, head: &str) -> R<Nm> {
    nm_item(node.child(head).ok_or_else(|| Bad::new(head, "absent"))?, 1, head)
}

fn opt_nm(node: &Sexp, head: &str) -> R<Option<Nm>> {
    node.child(head).map(|c| nm_item(c, 1, head)).transpose()
}

fn opt_dec(node: &Sexp, head: &str) -> R<Option<Dec>> {
    node.child(head).map(|c| dec_item(c, 1, head)).transpose()
}

fn opt_text(node: &Sexp, head: &str) -> Option<String> {
    node.child(head).and_then(|c| c.arg(0)).map(str::to_string)
}

fn text(node: &Sexp, head: &str) -> R<String> {
    opt_text(node, head).ok_or_else(|| Bad::new(head, "absent"))
}

/// A yes/no field: `(head yes)`, `(head no)`, or `(head)` alone for yes; absent is no.
fn flag(node: &Sexp, head: &str) -> R<bool> {
    match node.child(head) {
        None => Ok(false),
        Some(c) => match c.arg(0) {
            None | Some("yes") | Some("true") => Ok(true),
            Some("no") | Some("false") => Ok(false),
            Some(o) => Err(Bad::new(head, format!("{o:?} is not yes or no"))),
        },
    }
}

fn words(node: &Sexp, head: &str) -> Vec<String> {
    node.child(head)
        .map(|c| c.items().iter().skip(1).filter_map(Sexp::text).map(str::to_string).collect())
        .unwrap_or_default()
}

fn angle_item(node: &Sexp, i: usize, field: &str) -> R<Angle> {
    match node.items().get(i) {
        None => Ok(Angle::ZERO),
        Some(v) => v.dec().map(Angle::new).map_err(|e| Bad::dec(field, e)),
    }
}

fn pts_of(node: &Sexp) -> R<Vec<Pt>> {
    let pts = node.child("pts").ok_or_else(|| Bad::new("pts", "absent"))?;
    pts.children("xy").map(|xy| pt_of(xy, "xy")).collect()
}

fn tenting(node: &Sexp) -> R<Option<Tenting>> {
    let Some(t) = node.child("tenting") else { return Ok(None) };
    // KiCad 10: (tenting (front yes) (back yes)); KiCad 9: (tenting front back), each word a tented side.
    if t.child("front").is_some() || t.child("back").is_some() {
        return Ok(Some(Tenting { front: flag(t, "front")?, back: flag(t, "back")? }));
    }
    let w: Vec<&str> = t.items().iter().skip(1).filter_map(Sexp::text).collect();
    Ok(Some(Tenting { front: w.contains(&"front"), back: w.contains(&"back") }))
}

fn overrides(node: &Sexp) -> R<Overrides> {
    let zone_connect = match node.child("zone_connect") {
        None => None,
        Some(z) => {
            let v = dec_item(z, 1, "zone_connect")?;
            match v.to_string().as_str() {
                "0" => Some(0),
                "1" => Some(1),
                "2" => Some(2),
                "3" => Some(3),
                o => return Err(Bad::new("zone_connect", format!("{o} is not 0 to 3"))),
            }
        }
    };
    Ok(Overrides {
        clearance: opt_nm(node, "clearance")?,
        solder_mask_margin: opt_nm(node, "solder_mask_margin")?,
        solder_paste_margin: opt_nm(node, "solder_paste_margin")?,
        solder_paste_margin_ratio: match node
            .child("solder_paste_margin_ratio")
            .or_else(|| node.child("solder_paste_ratio"))
        {
            Some(c) => Some(dec_item(c, 1, "solder_paste_margin_ratio")?),
            None => None,
        },
        zone_connect,
        thermal_bridge_width: opt_nm(node, "thermal_bridge_width")?.or(opt_nm(node, "thermal_width")?),
        thermal_bridge_angle: node
            .child("thermal_bridge_angle")
            .map(|c| angle_item(c, 1, "thermal_bridge_angle"))
            .transpose()?,
        thermal_gap: opt_nm(node, "thermal_gap")?,
    })
}

/// A drawing's stroke width: `(stroke (width w) …)`, or a pad primitive's `(width w)`.
fn stroke_width(node: &Sexp) -> R<Nm> {
    if let Some(s) = node.child("stroke") {
        return Ok(opt_nm(s, "width")?.unwrap_or(0));
    }
    Ok(opt_nm(node, "width")?.unwrap_or(0))
}

fn fill_of(node: &Sexp) -> R<bool> {
    match node.child("fill").and_then(|f| f.arg(0)) {
        None | Some("no") | Some("none") => Ok(false),
        Some("yes") | Some("solid") => Ok(true),
        Some(o) => Err(Bad::new("fill", format!("{o:?} is not a fill KiCad writes for a solid or empty shape"))),
    }
}

/// A `gr_*`, `fp_*` or pad primitive's geometry; None for a kind that has none the reader maps (text).
fn graphic(node: &Sexp) -> R<Option<Graphic>> {
    let head = node.head().unwrap_or_default();
    let kind = head.trim_start_matches("gr_").trim_start_matches("fp_");
    let geom = match kind {
        "line" => Geom::Line(pt(node, "start")?, pt(node, "end")?),
        "rect" => Geom::Rect(pt(node, "start")?, pt(node, "end")?),
        "circle" => Geom::Circle { center: pt(node, "center")?, end: pt(node, "end")? },
        "arc" => Geom::Arc { start: pt(node, "start")?, mid: pt(node, "mid")?, end: pt(node, "end")? },
        "poly" => Geom::Poly(pts_of(node)?),
        _ => return Ok(None),
    };
    Ok(Some(Graphic { geom, width: stroke_width(node)?, fill: fill_of(node)? }))
}

/// The reader's state while it walks one file.
struct Reader<'a> {
    file: &'a str,
    spans: Vec<Range<usize>>,
    lines: Lines,
    facts: Vec<Fact>,
    /// KiCad 9's net table: number → name.
    net_table: HashMap<String, String>,
    nets: Vec<String>,
    /// The board's copper layers, in stack order.
    copper: Vec<String>,
}

/// One field a kind does not list (or lists as drawn on a layer it maps), the line it is on, and whether it lies on a
/// layer the reader maps (copper or Edge.Cuts).
struct Unmapped {
    path: String,
    line: u32,
    mapped: bool,
}

/// What an audit found: the fields no list names, and the single fields written more than once (with the count).
#[derive(Default)]
struct Audit {
    unmapped: Vec<Unmapped>,
    twice: Vec<(String, usize)>,
}

/// The layer that text, a drawing or an unknown object lies on, when it is one the reader maps: a copper layer of the
/// board (`*.Cu` and `F&B.Cu` name them all and the outer two) or Edge.Cuts.
fn mapped_layer(node: &Sexp, copper: &[String]) -> Option<String> {
    let mut named = words(node, "layers");
    if let Some(l) = opt_text(node, "layer") {
        named.insert(0, l);
    }
    named.into_iter().find(|l| l == "Edge.Cuts" || l == "*.Cu" || l == "F&B.Cu" || copper.contains(l))
}

/// Footprint text or a property marked hidden: `(hide yes)`, a bare `hide`, or either inside its `effects`.
fn hidden(node: &Sexp) -> bool {
    let says = |n: &Sexp| {
        n.child("hide").is_some_and(|h| h.arg(0) != Some("no"))
            || n.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == "hide"))
    };
    says(node) || node.child("effects").is_some_and(says)
}

impl<'a> Reader<'a> {
    fn loc(&self, idx: usize) -> Loc {
        let bytes = self.spans[idx].clone();
        Loc { line: self.lines.line(bytes.start), bytes }
    }

    fn span(&self, line: u32) -> Option<Span> {
        Some(Span::new(self.file, line, 1))
    }

    /// Every field of `node` (index `idx`) and of its nested kinds that `kind` does not list, every field it lists as
    /// off-mapped when `mapped` (the object lies on a layer the reader maps: copper or Edge.Cuts), and every single
    /// field written more than once. An unknown object is mapped when the object holding it is, or when it lies on a
    /// layer the reader maps.
    fn audit(&self, node: &Sexp, idx: usize, kind: &Kind, path: &str, mapped: bool, out: &mut Audit) {
        let line = self.lines.line(self.spans[idx].start);
        let mut atoms = 0;
        for item in node.items().iter().skip(1) {
            if let Sexp::List(_) = item {
                continue;
            }
            atoms += 1;
            let word = item.text().unwrap_or_default();
            if atoms > kind.positional && !kind.flags.contains(&word) {
                out.unmapped.push(Unmapped { path: format!("{path} {word:?}"), line, mapped });
            }
        }
        let mut count: Vec<(&str, usize)> = Vec::new();
        for (ci, child) in node.indexed_children(idx) {
            let head = child.head().unwrap_or("()");
            let unmapped = |mapped: bool| Unmapped {
                path: format!("{path}/{head}"),
                line: self.lines.line(self.spans[ci].start),
                mapped,
            };
            match kind.field(head) {
                Some(Use::Read) | Some(Use::Ignored(_)) => {}
                Some(Use::OffMapped(_)) if mapped => out.unmapped.push(unmapped(true)),
                Some(Use::OffMapped(_)) => {}
                Some(Use::Nested(k)) => self.audit(child, ci, k, &format!("{path}/{head}"), mapped, out),
                None => out.unmapped.push(unmapped(mapped || mapped_layer(child, &self.copper).is_some())),
            }
            if kind.field(head).is_some() && !kind.repeats.contains(&head) {
                match count.iter_mut().find(|(h, _)| *h == head) {
                    Some((_, n)) => *n += 1,
                    None => count.push((head, 1)),
                }
            }
        }
        out.twice.extend(count.into_iter().filter(|(_, n)| *n > 1).map(|(h, n)| (format!("{path}/{h}"), n)));
    }

    /// Audit an object and turn what it does not map into facts: errors on a layer the reader maps, warnings elsewhere. Gives the
    /// unmapped fields' paths, or the first single field written more than once: KiCad writes each once and reads the
    /// last of several, so such an object is malformed and is not read.
    fn check(
        &mut self,
        node: &Sexp,
        idx: usize,
        kind: &Kind,
        mapped: bool,
        what: &str,
        uuid: Option<&str>,
    ) -> R<Vec<String>> {
        let mut found = Audit::default();
        self.audit(node, idx, kind, kind.name, mapped, &mut found);
        for u in &found.unmapped {
            let message = format!("{what} has {} that the reader does not map", u.path);
            let items = [what.to_string(), u.path.clone(), uuid.unwrap_or_default().to_string()];
            let fact = if u.mapped {
                Fact::error("kicad.unmapped", format!("{message}; the verdicts that read it are not checked"))
            } else {
                Fact::warning("kicad.unmapped", message)
            };
            self.facts.push(fact.at(self.span(u.line)).items(items));
        }
        if let Some((path, n)) = found.twice.first() {
            return Err(Bad::new(path, format!("is written {n} times; KiCad writes it once")));
        }
        Ok(found.unmapped.into_iter().map(|u| u.path).collect())
    }

    /// An object the reader knows and does not map (text, an annotation, a curve): on a layer it maps, KiCad plots it
    /// there, so it is `kicad.unmapped`, an error. Hidden footprint text is not plotted (kicad-cli 10.0.6 plots a
    /// visible Reference on F.Cu and not a hidden one), so `hidden_is_undrawn` passes it.
    fn off_mapped(&mut self, node: &Sexp, idx: usize, what: &str, hidden_is_undrawn: bool) {
        if hidden_is_undrawn && hidden(node) {
            return;
        }
        let Some(layer) = mapped_layer(node, &self.copper) else { return };
        let line = self.loc(idx).line;
        let head = node.head().unwrap_or_default().to_string();
        self.facts.push(
            Fact::error(
                "kicad.unmapped",
                format!(
                    "{what} ({head} …) is on {layer}, a layer the reader maps, and the reader does not read it; the \
                     verdicts that read {layer} are not checked"
                ),
            )
            .at(self.span(line))
            .items([what.to_string(), head, opt_text(node, "uuid").unwrap_or_default()]),
        );
    }

    /// A layer a track or via names must be one of the board's copper layers.
    fn copper_layer(&self, layer: &str) -> R<()> {
        if self.copper.iter().any(|c| c == layer) {
            Ok(())
        } else {
            Err(Bad::new("layer", format!("{layer:?} is not a copper layer of this board ({})", self.copper.join(" "))))
        }
    }

    /// A value the reader cannot take: one it does not map (finer than a nanometre, a scaled footprint) is
    /// `kicad.unmapped`, anything else `kicad.malformed`; the object is not read.
    fn bad(&mut self, b: Bad, what: &str, line: u32, copper: bool) {
        let message = format!("{what}: ({} …) {}; the object is not read", b.field, b.why);
        let fact = match (b.unmapped, copper) {
            (true, true) => Fact::error("kicad.unmapped", message),
            (true, false) => Fact::warning("kicad.unmapped", message),
            (false, _) => Fact::error("kicad.malformed", message),
        };
        self.facts.push(fact.at(self.span(line)).items([what.to_string(), b.field]));
    }

    /// A net field: KiCad 10's `(net "NAME")`, or KiCad 9's `(net N)` / `(net N "NAME")` against its table.
    fn net(&mut self, node: &Sexp) -> R<Option<String>> {
        let Some(n) = node.child("net") else { return Ok(None) };
        let name = match (n.items().get(1), n.items().get(2)) {
            (Some(Sexp::Str(name)), None) => name.clone(),
            (Some(Sexp::Atom(k)), written) => {
                let name = self
                    .net_table
                    .get(k)
                    .cloned()
                    .ok_or_else(|| Bad::new("net", format!("net {k} is not in the file's net table")))?;
                if let Some(w) = written.and_then(Sexp::text) {
                    if w != name {
                        return Err(Bad::new("net", format!("net {k} is {name:?} in the table and {w:?} here")));
                    }
                }
                name
            }
            _ => return Err(Bad::new("net", "neither a name nor a table number")),
        };
        if let Some(w) = node.child("net_name").and_then(|c| c.arg(0)) {
            if w != name {
                return Err(Bad::new("net_name", format!("{w:?} differs from the net, {name:?}")));
            }
        }
        if name.is_empty() {
            return Ok(None);
        }
        if !self.nets.contains(&name) {
            self.nets.push(name.clone());
        }
        Ok(Some(name))
    }
}

/// Read a board file. `file` names it in facts. Text KiCad could not have written as a board is one `kicad.malformed`
/// fact: not one `(kicad_pcb …)` S-expression, no whole-number `(version …)`, or a board-level field that KiCad writes
/// once written more than once. Anything else reads, with its facts on the board.
pub fn read(text: &str, file: &str) -> Result<KicadBoard, Box<Fact>> {
    let malformed =
        |line: u32, m: String| Box::new(Fact::error("kicad.malformed", m).at(Some(Span::new(file, line, 1))));
    let root = sexp::parse(text).map_err(|e| malformed(e.line, format!("not an S-expression: {}", e.message)))?;
    let spans = sexp::spans(text).map_err(|e| malformed(e.line, format!("not an S-expression: {}", e.message)))?;
    if root.head() != Some("kicad_pcb") {
        return Err(malformed(1, "not a KiCad board: the file's list is not (kicad_pcb …)".into()));
    }
    let mut r = Reader {
        file,
        spans,
        lines: Lines::new(text),
        facts: Vec::new(),
        net_table: HashMap::new(),
        nets: Vec::new(),
        copper: Vec::new(),
    };
    let top = root.indexed_children(0);

    let version_text = root.child("version").and_then(|v| v.arg(0)).unwrap_or_default().to_string();
    let version: u32 = version_text
        .parse()
        .map_err(|_| malformed(1, format!("the file's version {version_text:?} is not a number")))?;
    if !KNOWN_VERSIONS.contains(&version) {
        r.facts.push(
            Fact::warning(
                "kicad.version",
                format!("file version {version} has no reader known-answer test (known: {KNOWN_VERSIONS:?})"),
            )
            .at(r.span(1))
            .items([version.to_string()]),
        );
    }
    let mut board = KicadBoard {
        file: file.to_string(),
        version,
        generator: opt_text(&root, "generator").unwrap_or_default(),
        generator_version: opt_text(&root, "generator_version"),
        layers: Vec::new(),
        copper: Vec::new(),
        thickness: 0,
        stackup: None,
        setup: Setup::default(),
        nets: Vec::new(),
        footprints: Vec::new(),
        tracks: Vec::new(),
        vias: Vec::new(),
        zones: Vec::new(),
        drawings: Vec::new(),
        outline: Vec::new(),
        groups: Vec::new(),
        facts: Vec::new(),
    };

    // The layer table and KiCad 9's net table come first: every object refers to them.
    for &(idx, node) in &top {
        match node.head() {
            Some("layers") => board.layers = layers(node),
            Some("net") => {
                if let (Some(k), Some(name)) = (node.arg(0), node.arg(1)) {
                    r.net_table.insert(k.to_string(), name.to_string());
                    if !name.is_empty() && !r.nets.contains(&name.to_string()) {
                        r.nets.push(name.to_string());
                    }
                } else {
                    let line = r.loc(idx).line;
                    r.bad(
                        Bad::new("net", "a net table entry is not a number and a name"),
                        "the net table",
                        line,
                        false,
                    );
                }
            }
            _ => {}
        }
    }
    board.copper = copper_stack(&board.layers);
    r.copper = board.copper.clone();

    r.check(&root, 0, &kinds::TOP, false, "the board", None)
        .map_err(|b| malformed(1, format!("the board's ({} …) {}", b.field, b.why)))?;
    let mut outline_parts: Vec<(Graphic, Option<String>, u32)> = Vec::new();
    for (idx, node) in top {
        let head = node.head().unwrap_or("()");
        let line = r.loc(idx).line;
        match kinds::TOP.field(head) {
            Some(Use::Read) => {}
            Some(Use::OffMapped(_)) => {
                r.off_mapped(node, idx, &format!("the board's {head} at line {line}"), false);
                continue;
            }
            _ => continue,
        }
        match head {
            "general" => {
                let read =
                    r.check(node, idx, &kinds::GENERAL, false, "general", None).and_then(|_| opt_nm(node, "thickness"));
                match read {
                    Ok(t) => board.thickness = t.unwrap_or(0),
                    Err(b) => r.bad(b, "general", line, false),
                }
            }
            "setup" => match r.check(node, idx, &kinds::SETUP, false, "setup", None).and_then(|_| setup(node)) {
                Ok((s, st)) => {
                    board.setup = Setup { line, ..s };
                    board.stackup = st;
                }
                Err(b) => r.bad(b, "setup", line, false),
            },
            "footprint" => {
                if let Some(fp) = footprint(&mut r, node, idx) {
                    for g in &fp.graphics {
                        if g.layer == "Edge.Cuts" {
                            outline_parts.push((g.graphic.map(|p| fp.to_board(p)), g.uuid.clone(), g.loc.line));
                        }
                    }
                    board.footprints.push(fp);
                }
            }
            "segment" | "arc" => {
                if let Some(t) = track(&mut r, node, idx) {
                    board.tracks.push(t);
                }
            }
            "via" => {
                if let Some(v) = via(&mut r, node, idx) {
                    board.vias.push(v);
                }
            }
            "zone" => {
                if let Some(z) = zone(&mut r, node, idx, &board) {
                    board.zones.push(z);
                }
            }
            "gr_line" | "gr_rect" | "gr_circle" | "gr_arc" | "gr_poly" => {
                if let Some(d) = drawing(&mut r, node, idx, &kinds::GR, "board drawing") {
                    if d.layer == "Edge.Cuts" {
                        outline_parts.push((d.graphic.clone(), d.uuid.clone(), d.loc.line));
                    }
                    board.drawings.push(d);
                }
            }
            "group" => {
                match r.check(node, idx, &kinds::GROUP, false, "group", None).and_then(|_| flag(node, "locked")) {
                    Ok(locked) => board.groups.push(KGroup {
                        name: node.arg(0).unwrap_or_default().to_string(),
                        uuid: opt_text(node, "uuid"),
                        members: words(node, "members"),
                        locked: locked || node.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == "locked")),
                        loc: r.loc(idx),
                    }),
                    Err(b) => r.bad(b, "group", line, false),
                }
            }
            // Read before this pass (`version`, `generator`, `generator_version`, `layers`).
            _ => {}
        }
    }
    board.outline = outline(&mut r, outline_parts);
    board.nets = r.nets;
    board.facts = r.facts;
    Ok(board)
}

fn layers(node: &Sexp) -> Vec<BoardLayer> {
    node.items()
        .iter()
        .skip(1)
        .filter_map(|l| {
            let ordinal = l.head()?.parse().ok()?;
            Some(BoardLayer {
                ordinal,
                name: l.arg(0)?.to_string(),
                kind: l.arg(1).unwrap_or_default().to_string(),
                user_name: l.arg(2).map(str::to_string),
            })
        })
        .collect()
}

/// The copper layers in stack order: F.Cu, the inner layers by number, B.Cu.
fn copper_stack(layers: &[BoardLayer]) -> Vec<String> {
    let mut cu: Vec<(u32, String)> = layers
        .iter()
        .filter(|l| l.name.ends_with(".Cu") && l.kind != "user")
        .map(|l| {
            let rank = match l.name.as_str() {
                "F.Cu" => 0,
                "B.Cu" => u32::MAX,
                inner => inner.trim_start_matches("In").trim_end_matches(".Cu").parse().unwrap_or(u32::MAX - 1),
            };
            (rank, l.name.clone())
        })
        .collect();
    cu.sort();
    cu.into_iter().map(|(_, n)| n).collect()
}

fn setup(node: &Sexp) -> R<(Setup, Option<Stackup>)> {
    let s = Setup {
        pad_to_mask_clearance: opt_nm(node, "pad_to_mask_clearance")?,
        solder_mask_min_width: opt_nm(node, "solder_mask_min_width")?,
        pad_to_paste_clearance: opt_nm(node, "pad_to_paste_clearance")?,
        pad_to_paste_clearance_ratio: opt_dec(node, "pad_to_paste_clearance_ratio")?,
        allow_soldermask_bridges_in_footprints: flag(node, "allow_soldermask_bridges_in_footprints")?,
        tenting: tenting(node)?,
        line: 0,
    };
    let stackup = match node.child("stackup") {
        None => None,
        Some(st) => Some(Stackup {
            layers: st
                .children("layer")
                .map(|l| {
                    Ok(StackLayer {
                        name: l.arg(0).unwrap_or_default().to_string(),
                        kind: opt_text(l, "type").unwrap_or_default(),
                        thickness: opt_nm(l, "thickness")?,
                        material: opt_text(l, "material"),
                        epsilon_r: opt_dec(l, "epsilon_r")?,
                        loss_tangent: opt_dec(l, "loss_tangent")?,
                        spec_frequency: opt_dec(l, "spec_frequency")?,
                        dielectric_model: match opt_text(l, "dielectric_model") {
                            None => None,
                            Some(m) if m == "constant" || m == "djordjevic_sarkar" => Some(m),
                            Some(m) => {
                                return Err(Bad::new(
                                    "dielectric_model",
                                    format!("{m:?} is neither constant nor djordjevic_sarkar"),
                                ))
                            }
                        },
                    })
                })
                .collect::<R<Vec<_>>>()?,
            copper_finish: opt_text(st, "copper_finish"),
            dielectric_constraints: flag(st, "dielectric_constraints")?,
            edge_connector: opt_text(st, "edge_connector"),
            castellated_pads: flag(st, "castellated_pads")?,
            edge_plating: flag(st, "edge_plating")?,
        }),
    };
    Ok((s, stackup))
}

/// A `gr_*` or `fp_*` drawing; on a layer the reader maps when it is on a copper layer or Edge.Cuts, where what it
/// does not map is an error.
fn drawing(r: &mut Reader, node: &Sexp, idx: usize, kind: &Kind, what: &str) -> Option<KDrawing> {
    let loc = r.loc(idx);
    let layer = opt_text(node, "layer").unwrap_or_default();
    let mapped = r.copper.contains(&layer) || layer == "Edge.Cuts";
    let uuid = opt_text(node, "uuid");
    let what = format!("{what} at line {}", loc.line);
    let read = r
        .check(node, idx, kind, mapped, &what, uuid.as_deref())
        .and_then(|unmapped| Ok((unmapped, graphic(node)?, r.net(node)?)));
    match read {
        Ok((unmapped, Some(graphic), net)) => Some(KDrawing { graphic, layer, net, uuid, loc, unmapped }),
        Ok((_, None, _)) => None,
        Err(b) => {
            r.bad(b, &what, loc.line, mapped);
            None
        }
    }
}

fn footprint(r: &mut Reader, node: &Sexp, idx: usize) -> Option<KFootprint> {
    let loc = r.loc(idx);
    let properties: BTreeMap<String, String> = node
        .children("property")
        .filter_map(|p| Some((p.arg(0)?.to_string(), p.arg(1).unwrap_or_default().to_string())))
        .collect();
    let reference = properties.get("Reference").cloned().unwrap_or_default();
    let uuid = opt_text(node, "uuid");
    let what = format!("footprint {reference}");
    // A footprint that is not read loses its pads and copper drawings: an error then, whatever its fault.
    let holds_copper = node.items().iter().any(|c| c.head() == Some("pad") || mapped_layer(c, &r.copper).is_some());
    let unmapped = match r.check(node, idx, &kinds::FOOTPRINT, false, &what, uuid.as_deref()) {
        Ok(u) => u,
        Err(b) => {
            r.bad(b, &what, loc.line, holds_copper);
            return None;
        }
    };
    let mut defaulted = None;
    let head = (|| -> R<(Side, Pt, Angle, FootprintAttrs, Overrides, [bool; 3])> {
        let side = match text(node, "layer")?.as_str() {
            "F.Cu" => Side::Front,
            "B.Cu" => Side::Back,
            o => return Err(Bad::new("layer", format!("{o:?} is neither F.Cu nor B.Cu"))),
        };
        let (at, angle, scale_read_as_one) = pose(node)?;
        defaulted = scale_read_as_one;
        let attr_words = words(node, "attr");
        let has = |w: &str| attr_words.iter().any(|a| a == w);
        let attrs = FootprintAttrs {
            smd: has("smd"),
            through_hole: has("through_hole"),
            board_only: has("board_only"),
            exclude_from_pos_files: has("exclude_from_pos_files"),
            exclude_from_bom: has("exclude_from_bom"),
            allow_missing_courtyard: has("allow_missing_courtyard"),
            dnp: has("dnp"),
            allow_soldermask_bridges: has("allow_soldermask_bridges"),
        };
        let atom = |w: &str| node.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == w));
        Ok((
            side,
            at,
            angle,
            attrs,
            overrides(node)?,
            [
                flag(node, "locked")? || atom("locked"),
                flag(node, "placed")? || atom("placed"),
                flag(node, "duplicate_pad_numbers_are_jumpers")?,
            ],
        ))
    })();
    let (side, at, angle, attrs, overrides, [locked, placed, duplicate_pad_numbers_are_jumpers]) = match head {
        Ok(h) => h,
        Err(b) => {
            r.bad(b, &what, loc.line, holds_copper);
            return None;
        }
    };
    if let Some(written) = defaulted {
        let line = node
            .indexed_children(idx)
            .into_iter()
            .find(|(_, c)| c.head() == Some("transform"))
            .map_or(loc.line, |(ci, _)| r.loc(ci).line);
        r.facts.push(
            Fact::warning(
                "kicad.malformed",
                format!(
                    "{what}: (scale {written}) is no scale KiCad writes; KiCad reads a scale of 0 or less as 1, and \
                     the footprint is read so"
                ),
            )
            .at(r.span(line))
            .items([what.clone(), "transform/scale".to_string(), uuid.clone().unwrap_or_default()]),
        );
    }
    let unknown_attrs: Vec<String> = words(node, "attr")
        .into_iter()
        .filter(|w| !kinds::FOOTPRINT_ATTRS.contains(&w.as_str()) && !kinds::IGNORED_ATTRS.iter().any(|(a, _)| a == w))
        .collect();
    for w in unknown_attrs {
        r.facts.push(
            Fact::warning("kicad.unmapped", format!("{what} has the attribute {w:?} that the reader does not map"))
                .at(r.span(loc.line))
                .items([what.clone(), format!("footprint/attr {w:?}"), uuid.clone().unwrap_or_default()]),
        );
    }
    let groups = |head: &str| -> Vec<Vec<String>> {
        node.child(head)
            .map(|g| {
                g.items()
                    .iter()
                    .skip(1)
                    .filter_map(|x| match x {
                        Sexp::Str(s) => {
                            Some(s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
                        }
                        Sexp::List(l) => Some(l.iter().filter_map(Sexp::text).map(str::to_string).collect()),
                        Sexp::Atom(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut fp = KFootprint {
        lib_id: node.arg(0).unwrap_or_default().to_string(),
        value: properties.get("Value").cloned().unwrap_or_default(),
        reference,
        uuid,
        side,
        at,
        angle,
        locked,
        placed,
        path: opt_text(node, "path"),
        sheetname: opt_text(node, "sheetname"),
        sheetfile: opt_text(node, "sheetfile"),
        attrs,
        properties,
        overrides,
        net_tie_pad_groups: groups("net_tie_pad_groups"),
        jumper_pad_groups: groups("jumper_pad_groups"),
        duplicate_pad_numbers_are_jumpers,
        pads: Vec::new(),
        graphics: Vec::new(),
        models: node.children("model").filter_map(|m| m.arg(0)).map(str::to_string).collect(),
        loc,
        unmapped,
    };
    for (ci, child) in node.indexed_children(idx) {
        match child.head() {
            Some("pad") => {
                if let Some(p) = pad(r, child, ci, &fp) {
                    fp.pads.push(p);
                }
            }
            Some("fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly") => {
                if let Some(d) = drawing(r, child, ci, &kinds::FP_GRAPHIC, &format!("{what} drawing")) {
                    fp.graphics.push(d);
                }
            }
            Some("property") => {
                let name = child.arg(0).unwrap_or_default();
                r.off_mapped(child, ci, &format!("{what} property {name:?}"), true);
            }
            Some(h) if matches!(kinds::FOOTPRINT.field(h), Some(Use::OffMapped(_))) => {
                let line = r.loc(ci).line;
                r.off_mapped(child, ci, &format!("{what} {h} at line {line}"), true);
            }
            Some("zone") => {
                // KiCad lets a footprint carry a zone or rule area; the reader does not map one.
                let line = r.loc(ci).line;
                let rule_area = child.child("keepout").is_some();
                let message =
                    format!("{what} holds a {} the reader does not map", if rule_area { "rule area" } else { "zone" });
                let items = [what.clone(), "footprint/zone".to_string(), opt_text(child, "uuid").unwrap_or_default()];
                let fact = if rule_area {
                    Fact::warning("kicad.unmapped", message)
                } else {
                    Fact::error(
                        "kicad.unmapped",
                        format!("{message}; the verdicts that read its copper are not checked"),
                    )
                };
                r.facts.push(fact.at(r.span(line)).items(items));
            }
            _ => {}
        }
    }
    Some(fp)
}

/// The fields of a footprint's `(transform …)`, each with the count of numbers it holds: all the pinned KiCad reads there.
const TRANSFORM: [(&str, usize); 3] = [("translate", 2), ("rotate", 1), ("scale", 2)];

/// A footprint's pose: `(at x y a)`, or KiCad 11's `(transform (translate x y) (rotate a) (scale sx sy))`, never both.
/// A transform is read as the pinned KiCad reads it (`tests/fixtures/kicad11/transforms.txt`): its fields in any order, an
/// absent translate the origin, an absent rotate 0 and an absent scale 1. KiCad refuses the board on any other item in
/// it (a word, another field), and on a field with a number more or fewer than it holds, so each is malformed and the
/// footprint is not read. A field written twice is malformed, as a field KiCad writes once is everywhere (KiCad reads the
/// last). Each axis of the scale reads as the pinned KiCad reads it (`tests/fixtures/kicad11/scales.txt`): a number that
/// is 0 or negative is 1, and the written text is given back to be reported; a word that is no number (`inf`) is
/// malformed, since KiCad refuses the board. A scale other than 1 after that is a footprint whose copper KiCad scales,
/// which the reader does not map: the footprint is not read.
fn pose(node: &Sexp) -> R<(Pt, Angle, Option<String>)> {
    let (at, transform) = (node.child("at"), node.child("transform"));
    let t = match (at, transform) {
        (Some(at), None) => return Ok((pt_of(at, "at")?, angle_item(at, 3, "at")?, None)),
        (None, Some(t)) => t,
        (Some(_), Some(_)) => return Err(Bad::new("transform", "is written beside (at …); KiCad writes one pose")),
        (None, None) => return Err(Bad::new("at", "absent, and no (transform …)")),
    };
    let mut seen: Vec<&str> = Vec::new();
    for item in t.items().iter().skip(1) {
        let head = item.head().ok_or_else(|| {
            let what = item.text().map_or_else(|| "a list with no name".to_string(), |w| format!("the word {w:?}"));
            Bad::new("transform", format!("holds {what}; KiCad refuses the board, reading only a field there"))
        })?;
        let (field, n) = TRANSFORM.iter().find(|(f, _)| *f == head).ok_or_else(|| {
            Bad::new(
                "transform",
                format!("holds ({head} …); KiCad refuses the board, reading only translate, rotate and scale there"),
            )
        })?;
        if seen.contains(field) {
            return Err(Bad::new(&format!("transform/{field}"), "is written twice; KiCad writes it once"));
        }
        seen.push(field);
        let written = item.items().len() - 1;
        if written != *n {
            return Err(Bad::new(field, format!("holds {written} values, not {n}; KiCad refuses the board")));
        }
    }
    let at = opt_pt(t, "translate")?.unwrap_or((0, 0));
    let angle = t.child("rotate").map(|r| dec_item(r, 1, "rotate").map(Angle::new)).transpose()?.unwrap_or(Angle::ZERO);
    let Some(sc) = t.child("scale") else { return Ok((at, angle, None)) };
    let one = Dec::from_int(1);
    let axis = |i: usize| -> R<(Dec, bool)> {
        let d = dec_item(sc, i, "scale")?;
        Ok(if d <= Dec::ZERO { (one, true) } else { (d, false) })
    };
    let ((sx, dx), (sy, dy)) = (axis(1)?, axis(2)?);
    if sx != one || sy != one {
        return Err(Bad::unmapped(
            "scale",
            format!("is {sx} {sy}: KiCad scales the footprint's copper by it, and the reader does not read a scaled footprint"),
        ));
    }
    let written = (dx || dy).then(|| sc.items().iter().skip(1).filter_map(Sexp::text).collect::<Vec<_>>().join(" "));
    Ok((at, angle, written))
}

/// Every pad of a library footprint (`.kicad_mod` text), exactly as written: what a board's pads are compared with.
pub fn library_pads(text: &str) -> Result<Vec<PadGeom>, String> {
    let fp = sexp::parse(text).map_err(|e| format!("not an S-expression: {e}"))?;
    if fp.head() != Some("footprint") {
        return Err("not a footprint".into());
    }
    fp.children("pad").map(|p| pad_geom(p, Angle::ZERO)).collect()
}

/// A pad's exact geometry. `frame` is the angle its frame is turned by: KiCad writes a pad's angle absolute on a board
/// and relative in a library footprint.
pub fn pad_geom(p: &Sexp, frame: Angle) -> Result<PadGeom, String> {
    read_pad_geom(p, frame).map_err(|b| format!("({} …) {}", b.field, b.why))
}

fn read_pad_geom(p: &Sexp, frame: Angle) -> R<PadGeom> {
    let kind = match p.arg(1).unwrap_or_default() {
        "smd" => PadKind::Smd,
        "thru_hole" => PadKind::ThruHole,
        "np_thru_hole" => PadKind::NpThruHole,
        "connect" => PadKind::Connect,
        "non_component" => PadKind::NonComponent,
        o => return Err(Bad::new("pad", format!("type {o:?} is not one KiCad writes"))),
    };
    let shape = match p.arg(2).unwrap_or_default() {
        "rect" => PadShape::Rect,
        "circle" => PadShape::Circle,
        "oval" => PadShape::Oval,
        "trapezoid" => PadShape::Trapezoid,
        "roundrect" => PadShape::RoundRect,
        "custom" => PadShape::Custom,
        o => return Err(Bad::new("pad", format!("shape {o:?} is not one KiCad writes"))),
    };
    let at = p.child("at").ok_or_else(|| Bad::new("at", "absent"))?;
    let drill = match p.child("drill") {
        None => None,
        Some(d) => {
            // KiCad writes `(drill D)` for a round hole and `(drill oval W H)` for a slot.
            let oval = d.arg(0) == Some("oval");
            let nums: Vec<Nm> = d
                .items()
                .iter()
                .skip(if oval { 2 } else { 1 })
                .filter(|x| !matches!(x, Sexp::List(_)))
                .map(|x| x.nm().map_err(|e| Bad::dec("drill", e)).and_then(|v| positive(v, "drill")))
                .collect::<R<_>>()?;
            let size = match (oval, nums.as_slice()) {
                (true, [w, h]) => (*w, *h),
                (false, [d]) => (*d, *d),
                (true, _) => return Err(Bad::new("drill", format!("an oval hole gives 2 sizes, not {}", nums.len()))),
                (false, _) => return Err(Bad::new("drill", format!("a round hole gives 1 size, not {}", nums.len()))),
            };
            Some(KDrill { oval, size, offset: opt_pt(d, "offset")?.unwrap_or((0, 0)) })
        }
    };
    let custom = match shape {
        PadShape::Custom => {
            let opts = p.child("options");
            let prims = p.child("primitives");
            // KiCad's defaults where `options` leaves them out (pcbnew 10.0.6 on a custom pad written without
            // options: anchor PAD_SHAPE_CIRCLE, clearance CUSTOM_SHAPE_ZONE_MODE_OUTLINE).
            Some(CustomPad {
                anchor: opts.and_then(|o| opt_text(o, "anchor")).unwrap_or_else(|| "circle".into()),
                clearance: opts.and_then(|o| opt_text(o, "clearance")).unwrap_or_else(|| "outline".into()),
                primitives: prims
                    .map(|ps| ps.items().iter().skip(1).filter_map(|g| graphic(g).transpose()).collect::<R<Vec<_>>>())
                    .transpose()?
                    .unwrap_or_default(),
            })
        }
        _ => None,
    };
    let size = pt(p, "size")?;
    positive(size.0.min(size.1), "size")?;
    let chamfer = words(p, "chamfer");
    if let Some(w) = chamfer.iter().find(|w| !CORNERS.contains(&w.as_str())) {
        return Err(Bad::new("chamfer", format!("{w:?} is not a corner ({})", CORNERS.join(" "))));
    }
    Ok(PadGeom {
        number: p.arg(0).unwrap_or_default().to_string(),
        kind,
        shape,
        at: pt_of(at, "at")?,
        angle: angle_item(at, 3, "at")? - frame,
        size,
        roundrect_rratio: opt_dec(p, "roundrect_rratio")?,
        chamfer_ratio: opt_dec(p, "chamfer_ratio")?,
        chamfer: corner_set(chamfer),
        rect_delta: opt_pt(p, "rect_delta")?,
        drill,
        layers: words(p, "layers"),
        custom,
        remove_unused_layers: flag(p, "remove_unused_layers")?
            || p.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == "remove_unused_layers")),
        keep_end_layers: flag(p, "keep_end_layers")?
            || p.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == "keep_end_layers")),
    })
}

fn pad(r: &mut Reader, p: &Sexp, idx: usize, fp: &KFootprint) -> Option<KPad> {
    let loc = r.loc(idx);
    let uuid = opt_text(p, "uuid");
    let what = format!("pad {} of {}", p.arg(0).unwrap_or_default(), fp.reference);
    let read = (|| -> R<KPad> {
        let unmapped = r.check(p, idx, &kinds::PAD, true, &what, uuid.as_deref())?;
        let geom = read_pad_geom(p, fp.angle)?;
        let copper = read_pad(p, fp.angle).map_err(|e| Bad::new("pad", e.0))?;
        Ok(KPad {
            board_at: fp.to_board(geom.at),
            board_angle: geom.angle + fp.angle,
            overrides: overrides(p)?,
            fab_property: opt_text(p, "property"),
            die_length: opt_nm(p, "die_length")?,
            zone_layer_connections: p.child("zone_layer_connections").map(|_| words(p, "zone_layer_connections")),
            net: r.net(p)?,
            uuid: uuid.clone(),
            locked: flag(p, "locked")? || p.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == "locked")),
            copper,
            loc: loc.clone(),
            unmapped,
            geom,
        })
    })();
    match read {
        Ok(k) => Some(k),
        Err(b) => {
            r.bad(b, &what, loc.line, true);
            None
        }
    }
}

fn track(r: &mut Reader, node: &Sexp, idx: usize) -> Option<KTrack> {
    let loc = r.loc(idx);
    let uuid = opt_text(node, "uuid");
    let arc = node.head() == Some("arc");
    let what = format!("{} at line {}", if arc { "arc track" } else { "segment" }, loc.line);
    let read = (|| -> R<KTrack> {
        let unmapped =
            r.check(node, idx, if arc { &kinds::ARC } else { &kinds::SEGMENT }, true, &what, uuid.as_deref())?;
        let layer = text(node, "layer")?;
        r.copper_layer(&layer)?;
        Ok(KTrack {
            start: pt(node, "start")?,
            mid: if arc { Some(pt(node, "mid")?) } else { None },
            end: pt(node, "end")?,
            width: positive(nm(node, "width")?, "width")?,
            layer,
            net: r.net(node)?,
            uuid: uuid.clone(),
            locked: flag(node, "locked")? || node.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == "locked")),
            loc: loc.clone(),
            unmapped,
        })
    })();
    match read {
        Ok(t) => Some(t),
        Err(b) => {
            r.bad(b, &what, loc.line, true);
            None
        }
    }
}

fn via(r: &mut Reader, node: &Sexp, idx: usize) -> Option<KVia> {
    let loc = r.loc(idx);
    let uuid = opt_text(node, "uuid");
    let what = format!("via at line {}", loc.line);
    let read = (|| -> R<KVia> {
        let unmapped = r.check(node, idx, &kinds::VIA, true, &what, uuid.as_deref())?;
        let atom = |w: &str| node.items().iter().any(|i| matches!(i, Sexp::Atom(a) if a == w));
        let ls = words(node, "layers");
        let [a, b] = ls.as_slice() else { return Err(Bad::new("layers", "a via names its two end layers")) };
        r.copper_layer(a)?;
        r.copper_layer(b)?;
        Ok(KVia {
            kind: if atom("blind") {
                ViaKind::Blind
            } else if atom("micro") {
                ViaKind::Micro
            } else {
                ViaKind::Through
            },
            at: pt(node, "at")?,
            size: positive(nm(node, "size")?, "size")?,
            drill: positive(nm(node, "drill")?, "drill")?,
            layers: (a.clone(), b.clone()),
            net: r.net(node)?,
            uuid: uuid.clone(),
            locked: flag(node, "locked")? || atom("locked"),
            free: flag(node, "free")? || atom("free"),
            remove_unused_layers: flag(node, "remove_unused_layers")? || atom("remove_unused_layers"),
            keep_end_layers: flag(node, "keep_end_layers")? || atom("keep_end_layers"),
            zone_layer_connections: node.child("zone_layer_connections").map(|_| words(node, "zone_layer_connections")),
            tenting: tenting(node)?,
            loc: loc.clone(),
            unmapped,
        })
    })();
    match read {
        Ok(v) => Some(v),
        Err(b) => {
            r.bad(b, &what, loc.line, true);
            None
        }
    }
}

fn zone(r: &mut Reader, node: &Sexp, idx: usize, board: &KicadBoard) -> Option<KZone> {
    let loc = r.loc(idx);
    let uuid = opt_text(node, "uuid");
    let mut layers = words(node, "layers");
    if let Some(l) = opt_text(node, "layer") {
        layers.insert(0, l);
    }
    let rule_area = node.child("keepout").is_some();
    let copper = !rule_area && !board.copper_of(&layers).is_empty();
    let what = format!("{} at line {}", if rule_area { "rule area" } else { "zone" }, loc.line);
    let read = (|| -> R<KZone> {
        let unmapped = r.check(node, idx, &kinds::ZONE, copper, &what, uuid.as_deref())?;
        for l in layers.iter().filter(|l| l.ends_with(".Cu") && *l != "*.Cu" && *l != "F&B.Cu") {
            r.copper_layer(l)?;
        }
        let cp = node.child("connect_pads");
        let connect = match cp.and_then(|c| c.items().get(1)).and_then(|x| match x {
            Sexp::Atom(a) => Some(a.as_str()),
            _ => None,
        }) {
            None => ZoneConnect::Thermal,
            Some("yes") => ZoneConnect::Solid,
            Some("no") => ZoneConnect::None,
            Some("thru_hole_only") => ZoneConnect::ThruHoleOnly,
            Some(o) => return Err(Bad::new("connect_pads", format!("{o:?} is not a connection KiCad writes"))),
        };
        let fill = node.child("fill");
        let rule = match node.child("keepout") {
            None => None,
            Some(k) => {
                let banned = |w: &str| -> R<bool> {
                    match opt_text(k, w).as_deref() {
                        Some("not_allowed") => Ok(true),
                        Some("allowed") | None => Ok(false),
                        Some(o) => Err(Bad::new("keepout", format!("({w} {o}) is neither allowed nor not_allowed"))),
                    }
                };
                Some(RuleArea {
                    tracks: banned("tracks")?,
                    vias: banned("vias")?,
                    pads: banned("pads")?,
                    copperpour: banned("copperpour")?,
                    footprints: banned("footprints")?,
                })
            }
        };
        let priority = match node.child("priority") {
            None => 0,
            Some(p) => {
                p.arg(0).and_then(|v| v.parse().ok()).ok_or_else(|| Bad::new("priority", "not a whole number"))?
            }
        };
        Ok(KZone {
            net: r.net(node)?,
            name: opt_text(node, "name"),
            layers: layers.clone(),
            uuid: uuid.clone(),
            priority,
            connect,
            clearance: cp.map(|c| opt_nm(c, "clearance")).transpose()?.flatten(),
            min_thickness: opt_nm(node, "min_thickness")?,
            filled: fill.is_some_and(|f| f.arg(0) == Some("yes")),
            thermal_gap: fill.map(|f| opt_nm(f, "thermal_gap")).transpose()?.flatten(),
            thermal_bridge_width: fill.map(|f| opt_nm(f, "thermal_bridge_width")).transpose()?.flatten(),
            rule_area: rule,
            teardrop: node
                .child("attr")
                .and_then(|a| a.child("teardrop"))
                .map(|t| opt_text(t, "type").unwrap_or_default()),
            locked: flag(node, "locked")?,
            outline: node.children("polygon").map(pts_of).collect::<R<Vec<_>>>()?,
            fills: node
                .children("filled_polygon")
                .map(|f| Ok(Island { layer: text(f, "layer")?, pts: pts_of(f)?, island: f.child("island").is_some() }))
                .collect::<R<Vec<_>>>()?,
            loc: loc.clone(),
            unmapped,
        })
    })();
    match read {
        Ok(z) => {
            if copper && !z.filled {
                r.facts.push(
                    Fact::warning(
                        "kicad.unfilled",
                        format!(
                            "{what} on {} (net {}) was saved unfilled: the board as saved holds no copper for it",
                            z.layers.join(" "),
                            z.net.clone().unwrap_or_default()
                        ),
                    )
                    .at(r.span(loc.line))
                    .items([z.net.clone().unwrap_or_default(), z.uuid.clone().unwrap_or_default()]),
                );
            }
            Some(z)
        }
        Err(b) => {
            r.bad(b, &what, loc.line, copper);
            None
        }
    }
}

fn mm(p: Pt) -> String {
    format!("({}, {})", Dec::from_nm(p.0), Dec::from_nm(p.1))
}

/// Edge.Cuts chained into loops by exact endpoint equality. Circles, rectangles and polygons are loops by themselves;
/// lines and arcs join where an end of one is an end of another. A point where an end meets no other, or more than
/// one, is `kicad.outline_open`; the edges through it are in no loop. A board with no Edge.Cuts at all has no outline
/// to judge an edge against, and is the same fact.
fn outline(r: &mut Reader, parts: Vec<(Graphic, Option<String>, u32)>) -> Vec<OutlineLoop> {
    if parts.is_empty() {
        r.facts.push(
            Fact::error("kicad.outline_open", "the board draws no outline on Edge.Cuts")
                .at(r.span(1))
                .items(["Edge.Cuts"]),
        );
        return Vec::new();
    }
    let mut loops = Vec::new();
    let mut open: Vec<OutlineEdge> = Vec::new();
    let edge = |geom: Geom, g: &Graphic, uuid: &Option<String>, line: u32| OutlineEdge {
        geom,
        width: g.width,
        uuid: uuid.clone(),
        line,
    };
    for (g, uuid, line) in &parts {
        match &g.geom {
            Geom::Line(..) | Geom::Arc { .. } => open.push(edge(g.geom.clone(), g, uuid, *line)),
            Geom::Circle { .. } => loops.push(OutlineLoop { edges: vec![edge(g.geom.clone(), g, uuid, *line)] }),
            Geom::Rect(a, b) => {
                let c = [*a, (b.0, a.1), *b, (a.0, b.1)];
                loops.push(OutlineLoop {
                    edges: (0..4).map(|i| edge(Geom::Line(c[i], c[(i + 1) % 4]), g, uuid, *line)).collect(),
                });
            }
            Geom::Poly(pts) => {
                let n = pts.len();
                loops.push(OutlineLoop {
                    edges: (0..n).map(|i| edge(Geom::Line(pts[i], pts[(i + 1) % n]), g, uuid, *line)).collect(),
                });
            }
        }
    }
    let ends = |e: &OutlineEdge| match e.geom {
        Geom::Line(a, b) => (a, b),
        Geom::Arc { start, end, .. } => (start, end),
        _ => unreachable!("only lines and arcs chain"),
    };
    let mut at: BTreeMap<Pt, Vec<usize>> = BTreeMap::new();
    for (i, e) in open.iter().enumerate() {
        let (a, b) = ends(e);
        at.entry(a).or_default().push(i);
        at.entry(b).or_default().push(i);
    }
    let mut bad_edge = vec![false; open.len()];
    for (p, es) in &at {
        if es.len() != 2 {
            for &i in es {
                bad_edge[i] = true;
            }
            let lines: Vec<String> = es.iter().map(|&i| open[i].line.to_string()).collect();
            let message = if es.len() == 1 {
                format!(
                    "the outline is open at {} mm: the edge at line {} ends there and no other edge does",
                    mm(*p),
                    lines[0]
                )
            } else {
                format!(
                    "the outline branches at {} mm: {} edges end there (lines {})",
                    mm(*p),
                    es.len(),
                    lines.join(", ")
                )
            };
            r.facts.push(Fact::error("kicad.outline_open", message).at(r.span(open[es[0]].line)).items([mm(*p)]));
        }
    }
    // Every edge of a component that touches a bad point stays out of the loops.
    let mut used = vec![false; open.len()];
    for start in 0..open.len() {
        if used[start] {
            continue;
        }
        let mut comp = vec![start];
        used[start] = true;
        let mut k = 0;
        while k < comp.len() {
            let (a, b) = ends(&open[comp[k]]);
            for p in [a, b] {
                for &j in &at[&p] {
                    if !used[j] {
                        used[j] = true;
                        comp.push(j);
                    }
                }
            }
            k += 1;
        }
        if comp.iter().any(|&i| bad_edge[i]) {
            continue;
        }
        // Walk the cycle from its first edge, turning each next edge to run on from where the last one ended.
        let mut edges = Vec::with_capacity(comp.len());
        let mut here = ends(&open[comp[0]]).1;
        let mut taken = vec![false; open.len()];
        taken[comp[0]] = true;
        edges.push(open[comp[0]].clone());
        while let Some(&next) = at[&here].iter().find(|&&j| !taken[j]) {
            taken[next] = true;
            let (a, b) = ends(&open[next]);
            let mut e = open[next].clone();
            if a != here {
                e.geom = match e.geom {
                    Geom::Line(a, b) => Geom::Line(b, a),
                    Geom::Arc { start, mid, end } => Geom::Arc { start: end, mid, end: start },
                    g => g,
                };
                here = a;
            } else {
                here = b;
            }
            edges.push(e);
        }
        loops.push(OutlineLoop { edges });
    }
    loops
}

#[cfg(test)]
mod tests;
