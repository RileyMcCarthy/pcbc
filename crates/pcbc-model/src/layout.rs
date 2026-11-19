//! `layout.core.star`: the board's placement decisions (docs/rust-architecture.md §18.2), and the placed board as KiCad
//! primitives (`BoardPrim`, one value per primitive with every field explicit, direction §4). A decision carries no
//! physics; the primitives are build output, never locks.
//!
//! Coordinates are the frame's: x right, y down, in integer nanometres (`Nm`), the unit the 0.05 mm grid (direction
//! §5d, an owner preference) is decided on. Box terms are courtyard edges at frame coordinates in both outline modes.

use crate::Span;
use serde::{Deserialize, Serialize};

pub use crate::sch::Side;

/// A length in integer nanometres.
pub type Nm = i64;

/// The outline's stroke pcbc draws on Edge.Cuts (KiCad's default line width there, a drawing's choice, not a fab
/// number). The fab cuts along the outline's centre line, and KiCad measures copper's edge clearance from that line
/// (KiCad 10.0.6: a fill 0.3005 mm from a 0.05 mm stroke's centre line reads "actual 0.3005 mm",
/// docs/rust-architecture.md §31). A `silk_clearance` rule against an Edge.Cuts item (the placer's `silk_to_edge`) it
/// measures to the stroke's edge (ink 0.2 mm from the centre line reads "actual 0.1750 mm", §32.20), so the placer
/// keeps ink its tolerance off the stroke.
pub const OUTLINE_STROKE: Nm = 50_000;

/// The placement grid (direction §5d, owner, 2026-10-17): every part's origin on multiples of it.
pub const GRID_NM: Nm = 50_000;
pub const GRID_MM: f64 = 0.05;

/// mm as written → nm, rounded to the nearest nanometre.
pub fn nm(mm: f64) -> Nm {
    (mm * 1e6).round() as Nm
}

/// nm → mm.
pub fn mm(v: Nm) -> f64 {
    v as f64 / 1e6
}

/// mm as KiCad and the gen file write it: at most 6 decimals (1 nm), no trailing zeros.
pub fn mm_text(v: Nm) -> String {
    let s = format!("{:.6}", mm(v));
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// On the placement grid.
pub fn on_grid(v: Nm) -> bool {
    v.rem_euclid(GRID_NM) == 0
}

/// The grid line nearest `v` (half a step rounds up).
pub fn grid_nearest(v: Nm) -> Nm {
    (v as f64 / GRID_NM as f64).round() as Nm * GRID_NM
}

/// The first grid line at or past `v` going `dir` (+1 up, -1 down); `dir` 0 is the nearest.
pub fn grid_toward(v: Nm, dir: i32) -> Nm {
    match dir.signum() {
        1 => v.div_euclid(GRID_NM) * GRID_NM + if v.rem_euclid(GRID_NM) == 0 { 0 } else { GRID_NM },
        -1 => v.div_euclid(GRID_NM) * GRID_NM,
        _ => grid_nearest(v),
    }
}

/// A quarter turn, counter-clockwise on screen (KiCad's sense, y down).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Turn {
    R0,
    R90,
    R180,
    R270,
}

impl Turn {
    pub const ALL: [Turn; 4] = [Turn::R0, Turn::R90, Turn::R180, Turn::R270];

    pub fn of_degrees(d: i64) -> Option<Turn> {
        match d.rem_euclid(360) {
            0 => Some(Turn::R0),
            90 => Some(Turn::R90),
            180 => Some(Turn::R180),
            270 => Some(Turn::R270),
            _ => None,
        }
    }

    pub fn degrees(self) -> u32 {
        match self {
            Turn::R0 => 0,
            Turn::R90 => 90,
            Turn::R180 => 180,
            Turn::R270 => 270,
        }
    }

    /// A footprint-frame point turned as KiCad turns a footprint by this angle (y down: 90 takes (1, 0) to (0, -1)).
    pub fn apply(self, (x, y): (Nm, Nm)) -> (Nm, Nm) {
        match self {
            Turn::R0 => (x, y),
            Turn::R90 => (y, -x),
            Turn::R180 => (-x, -y),
            Turn::R270 => (-y, x),
        }
    }

    /// The turn that undoes this one.
    pub fn inverse(self) -> Turn {
        match self {
            Turn::R0 => Turn::R0,
            Turn::R90 => Turn::R270,
            Turn::R180 => Turn::R180,
            Turn::R270 => Turn::R90,
        }
    }

    /// The same for mm.
    pub fn apply_mm(self, (x, y): (f64, f64)) -> (f64, f64) {
        match self {
            Turn::R0 => (x, y),
            Turn::R90 => (y, -x),
            Turn::R180 => (-x, -y),
            Turn::R270 => (-y, x),
        }
    }

    /// The side a footprint-frame side lands on after this turn.
    pub fn side(self, s: Side) -> Side {
        let (x, y) = s.vector();
        let (x, y) = self.apply_mm((x, y));
        Side::of_vector((x, y)).unwrap_or(s)
    }
}

/// An axis-aligned box in nm: x0 <= x1, y0 <= y1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x0: Nm,
    pub y0: Nm,
    pub x1: Nm,
    pub y1: Nm,
}

impl Rect {
    pub fn new(x0: Nm, y0: Nm, x1: Nm, y1: Nm) -> Rect {
        Rect { x0: x0.min(x1), y0: y0.min(y1), x1: x0.max(x1), y1: y0.max(y1) }
    }

    pub fn of_mm(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
        Rect::new(nm(x0), nm(y0), nm(x1), nm(y1))
    }

    pub fn moved(&self, (dx, dy): (Nm, Nm)) -> Rect {
        Rect { x0: self.x0 + dx, y0: self.y0 + dy, x1: self.x1 + dx, y1: self.y1 + dy }
    }

    /// Turned about the origin.
    pub fn turned(&self, t: Turn) -> Rect {
        let a = t.apply((self.x0, self.y0));
        let b = t.apply((self.x1, self.y1));
        Rect::new(a.0, a.1, b.0, b.1)
    }

    pub fn union(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn grown(&self, by: Nm) -> Rect {
        Rect { x0: self.x0 - by, y0: self.y0 - by, x1: self.x1 + by, y1: self.y1 + by }
    }

    /// The box both share, when they share one (touching edges give a box with no area).
    pub fn intersection(&self, o: &Rect) -> Option<Rect> {
        let r = Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) };
        (r.x0 <= r.x1 && r.y0 <= r.y1).then_some(r)
    }

    /// The two boxes share area (touching edges do not).
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }

    pub fn contains(&self, o: &Rect) -> bool {
        o.x0 >= self.x0 && o.y0 >= self.y0 && o.x1 <= self.x1 && o.y1 <= self.y1
    }

    pub fn width(&self) -> Nm {
        self.x1 - self.x0
    }

    pub fn height(&self) -> Nm {
        self.y1 - self.y0
    }

    pub fn centre(&self) -> (Nm, Nm) {
        ((self.x0 + self.x1) / 2, (self.y0 + self.y1) / 2)
    }

    /// The coordinate of one side.
    pub fn side(&self, s: Side) -> Nm {
        match s {
            Side::Left => self.x0,
            Side::Right => self.x1,
            Side::Top => self.y0,
            Side::Bottom => self.y1,
        }
    }

    /// The gap between two boxes (0 when they touch or overlap): the larger of the axis gaps, Chebyshev.
    pub fn gap(&self, o: &Rect) -> Nm {
        let gx = (o.x0 - self.x1).max(self.x0 - o.x1).max(0);
        let gy = (o.y0 - self.y1).max(self.y0 - o.y1).max(0);
        gx.max(gy)
    }

    pub fn text(&self) -> String {
        format!("({}, {})-({}, {})", mm_text(self.x0), mm_text(self.y0), mm_text(self.x1), mm_text(self.y1))
    }
}

/// A part's pose: its origin in the frame and its quarter turn. Front side only (§4c: no back silk or CPL yet).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Pose {
    pub at: (Nm, Nm),
    pub turn: Turn,
}

impl Pose {
    /// A footprint-frame point in the frame.
    pub fn place(&self, p: (Nm, Nm)) -> (Nm, Nm) {
        let (x, y) = self.turn.apply(p);
        (self.at.0 + x, self.at.1 + y)
    }

    pub fn place_rect(&self, r: &Rect) -> Rect {
        r.turned(self.turn).moved(self.at)
    }

    pub fn text(&self) -> String {
        format!("at=({}, {}), rotate={}", mm_text(self.at.0), mm_text(self.at.1), self.turn.degrees())
    }
}

/// One axis term of a box: the courtyard's edge on `side` at frame coordinate `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxTerm {
    pub side: Side,
    pub at: Nm,
}

/// What a `Place()` fixes the part by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// `at=(x, y)`: the origin, on the grid.
    At { x: Nm, y: Nm },
    /// `left=`/`right=` and `top=`/`bottom=`: one term per axis.
    Box { x: BoxTerm, y: BoxTerm },
    /// `edge=SIDE` with an optional along-edge term.
    Edge { side: Side, along: Option<BoxTerm> },
    /// `to="REF.PIN"`, standing on `side` of the target when given.
    To { target: String, side: Option<Side> },
}

impl Anchor {
    /// A lock: the pose is the line's alone.
    pub fn is_lock(&self) -> bool {
        matches!(self, Anchor::At { .. } | Anchor::Box { .. })
    }
}

/// `Place(KEY, …, rotate=)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub key: String,
    pub anchor: Anchor,
    pub rotate: Option<Turn>,
    pub at: Span,
}

/// KiCad's rule-area words (`(keepout (tracks not_allowed) …)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepoutWord {
    Tracks,
    Vias,
    Pads,
    Copperpour,
    Footprints,
}

impl KeepoutWord {
    pub const WORDS: &'static [&'static str] = &["tracks", "vias", "pads", "copperpour", "footprints"];
    pub const ALL: [KeepoutWord; 5] =
        [KeepoutWord::Tracks, KeepoutWord::Vias, KeepoutWord::Pads, KeepoutWord::Copperpour, KeepoutWord::Footprints];

    pub fn parse(s: &str) -> Option<KeepoutWord> {
        KeepoutWord::WORDS.iter().position(|w| *w == s).map(|i| KeepoutWord::ALL[i])
    }

    pub fn word(self) -> &'static str {
        KeepoutWord::WORDS[self as usize]
    }
}

/// `Keepout(NAME, box=, no=, layers=)`: a KiCad rule area.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keepout {
    pub name: String,
    pub rect: Rect,
    pub no: Vec<KeepoutWord>,
    /// The copper layers it holds on; empty is every copper layer (`layers="all"`).
    pub layers: Vec<String>,
    /// `edge=`: the side of the board this keepout's face is (an antenna's keep-out at the board's edge): a derived
    /// outline's side stands at that face, and a declared outline's side must reach it.
    pub edge: Option<Side>,
    pub at: Span,
}

impl Keepout {
    pub fn blocks_footprints(&self) -> bool {
        self.no.contains(&KeepoutWord::Footprints)
    }
}

/// `Outline(at=, width=, height=)`: a declared rectangle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutlineDecl {
    pub rect: Rect,
    pub at: Span,
}

/// `Fiducial(NAME, at=)`: one fiducial pinned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FiducialDecl {
    pub name: String,
    pub at_nm: (Nm, Nm),
    pub at: Span,
}

/// `Ref(KEY, at=, rotate=)`: where a part's reference designator prints (its centre), reading across (0) or up (90).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefDecl {
    pub key: String,
    pub at_nm: (Nm, Nm),
    pub rotate: u32,
    pub at: Span,
}

/// A silk drawing on F.SilkS, filled: a dot or a polygon (an orientation mark, or decoration).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SilkShape {
    /// `SilkCircle(at=, diameter=)`.
    Circle { center: (Nm, Nm), diameter: Nm },
    /// `SilkPoly(pts=[…])`.
    Poly { pts: Vec<(Nm, Nm)> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SilkDecl {
    pub shape: SilkShape,
    pub at: Span,
}

/// Everything `layout.core.star` decides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutCore {
    /// The file it was read from, when there is one.
    pub file: Option<String>,
    pub places: Vec<Place>,
    pub keepouts: Vec<Keepout>,
    pub outline: Option<OutlineDecl>,
    pub fiducials: Vec<FiducialDecl>,
    #[serde(default)]
    pub refs: Vec<RefDecl>,
    #[serde(default)]
    pub silk: Vec<SilkDecl>,
    /// The AI's copper (§24.2).
    #[serde(default)]
    pub tracks: Vec<crate::copper::Track>,
    #[serde(default)]
    pub vias: Vec<crate::copper::ViaDecl>,
    #[serde(default)]
    pub angles: Option<crate::copper::Angles>,
}

impl LayoutCore {
    pub fn place(&self, key: &str) -> Option<&Place> {
        self.places.iter().find(|p| p.key == key)
    }
}

// ----------------------------------------------------------------------------------------------- board primitives

/// `(footprint "lib:name" (layer "F.Cu") (uuid) (at x y angle) [(locked yes)] (path "/uuid") … (property "Reference")
/// (property "Value") (property "MPN") … (pad … (net "NAME")) …)`: one placed footprint. The body (pads, graphics, the library's own
/// properties) is the library footprint's, read from `source`; these are the fields the placement gives it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardFootprint {
    /// `pcbc:<footprint name>`.
    pub lib_id: String,
    /// The library footprint the body comes from (`PartDef::footprint_file`, or `@pcbc//footprints/…`).
    pub source: String,
    pub reference: String,
    pub value: String,
    /// Its part's BOM fields (`part::BOM_FIELDS`), the ones its sheet symbol carries: KiCad's schematic parity holds a
    /// footprint to every field of its symbol.
    pub fields: Vec<(String, String)>,
    pub at: (Nm, Nm),
    pub angle: u32,
    pub locked: bool,
    pub uuid: String,
    /// The sheet symbol it is (`/<uuid>`), empty for a part the sheet does not draw (a fiducial).
    pub path: String,
    /// (pad number, net name) for every pad on a net, in pad order.
    pub nets: Vec<(String, String)>,
    /// Its Reference field as the board prints it.
    pub ref_text: RefText,
    /// The library's `F.SilkS` drawings left out, by their index among the footprint's silk drawings in file order (a
    /// library mark that names another pin, another part or no pin: direction §4c G6).
    pub omit: Vec<u32>,
    /// The library's line drawings printed otherwise than the library draws them: cut clear of the mask openings and
    /// the edge, or widened to the fab's thinnest line (direction §4c, "silkscreen to mask, all of it").
    pub cut: Vec<SilkCut>,
}

/// A library line drawing as the board prints it: its index among the footprint's silk drawings, its stroke, and the
/// pieces (start, end) in the footprint's frame, each one written as an `fp_line`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SilkCut {
    pub index: u32,
    pub width: Nm,
    pub pieces: Vec<((Nm, Nm), (Nm, Nm))>,
}

/// A footprint's Reference field on the board: its centre in the frame, its angle on the board (0 reads across, 90
/// reads up), its height and stroke, and whether it prints. Written on F.SilkS, centred.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefText {
    pub at: (Nm, Nm),
    pub angle: u32,
    pub size: Nm,
    pub thickness: Nm,
    pub hide: bool,
}

/// `(gr_circle (center) (end) (stroke (width 0) (type solid)) (fill yes) (layer) (uuid))`: a filled dot, a silk mark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardCircle {
    pub center: (Nm, Nm),
    pub radius: Nm,
    pub layer: String,
    pub uuid: String,
}

/// `(gr_poly (pts …) (stroke (width 0) (type solid)) (fill yes) (layer) (uuid))`: a filled polygon, a silk mark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardPoly {
    pub pts: Vec<(Nm, Nm)>,
    pub layer: String,
    pub uuid: String,
}

/// `(gr_rect (start) (end) (stroke (width) (type default)) (fill no) (layer) (uuid))`: the outline on Edge.Cuts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardRect {
    pub start: (Nm, Nm),
    pub end: (Nm, Nm),
    pub width: Nm,
    pub layer: String,
    pub uuid: String,
}

/// A rule area: `(zone (net 0) (net_name "") (layers …) (uuid) (name) (hatch edge 0.5) (connect_pads (clearance 0))
/// (min_thickness 0.25) (filled_areas_thickness no) (keepout …) (placement (enabled no) (sheetname "")) (fill
/// (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts …)))`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardRuleArea {
    pub name: String,
    pub layers: Vec<String>,
    pub no: Vec<KeepoutWord>,
    pub pts: Vec<(Nm, Nm)>,
    pub uuid: String,
}

/// `(segment (start) (end) (width) [(locked yes)] (layer) (net "NAME") (uuid))`: one leg of a track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardSegment {
    pub start: (Nm, Nm),
    pub end: (Nm, Nm),
    pub width: Nm,
    pub layer: String,
    pub locked: bool,
    pub net: String,
    pub uuid: String,
}

/// `(via (at) (size) (drill) (layers "F.Cu" "B.Cu") [(locked yes)] (net "NAME") (uuid))`: a through via.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardVia {
    pub at: (Nm, Nm),
    pub size: Nm,
    pub drill: Nm,
    /// Its two outer layers (a through via spans every layer between).
    pub layers: (String, String),
    pub locked: bool,
    pub net: String,
    pub uuid: String,
}

/// A pour: `(zone (net "NAME") (layer) (uuid) (name) (hatch edge 0.5) (connect_pads yes (clearance)) (min_thickness)
/// (fill (island_removal_mode 0)) (polygon (pts …)))`, filled by KiCad.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardZone {
    pub net: String,
    pub layer: String,
    pub name: String,
    /// The zone's own clearance (the custom rules raise it per class pair).
    pub clearance: Nm,
    pub min_thickness: Nm,
    pub pts: Vec<(Nm, Nm)>,
    pub uuid: String,
}

/// `(group "name" (uuid) (members "uuid" …))`: the copper of one link, so a rule can name it (`memberOfGroup`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardGroup {
    pub name: String,
    pub uuid: String,
    pub members: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardPrim {
    Footprint(BoardFootprint),
    Rect(BoardRect),
    RuleArea(BoardRuleArea),
    Circle(BoardCircle),
    Poly(BoardPoly),
    Segment(BoardSegment),
    Via(BoardVia),
    Zone(BoardZone),
    Group(BoardGroup),
}

impl BoardPrim {
    pub fn uuid(&self) -> &str {
        match self {
            BoardPrim::Footprint(p) => &p.uuid,
            BoardPrim::Rect(p) => &p.uuid,
            BoardPrim::RuleArea(p) => &p.uuid,
            BoardPrim::Circle(p) => &p.uuid,
            BoardPrim::Poly(p) => &p.uuid,
            BoardPrim::Segment(p) => &p.uuid,
            BoardPrim::Via(p) => &p.uuid,
            BoardPrim::Zone(p) => &p.uuid,
            BoardPrim::Group(p) => &p.uuid,
        }
    }

    /// The order the board writer puts kinds in (footprints, zones, graphics, tracks and vias, groups), each by uuid.
    pub fn kind_rank(&self) -> usize {
        match self {
            BoardPrim::Footprint(_) => 0,
            BoardPrim::RuleArea(_) | BoardPrim::Zone(_) => 1,
            BoardPrim::Rect(_) | BoardPrim::Circle(_) | BoardPrim::Poly(_) => 2,
            BoardPrim::Segment(_) | BoardPrim::Via(_) => 3,
            BoardPrim::Group(_) => 4,
        }
    }
}

/// The board's header: the format version, the title, the copper layers and the stack the writer states.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardHeader {
    pub version: String,
    pub title: String,
    /// Copper layer names, top to bottom.
    pub copper: Vec<String>,
    /// The board's thickness, mm (the stack's sum).
    pub thickness_mm: f64,
    /// The fab profile's stack, top to bottom, as the board's `(stackup …)`: KiCad measures a via's length through
    /// it (docs/rust-architecture.md §24.5, measured), and its tools read the dielectrics.
    #[serde(default)]
    pub stackup: Vec<StackLayer>,
}

/// One layer of the board's stackup: copper, or a dielectric (`core` or `prepreg`) with its material and permittivity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StackLayer {
    pub name: String,
    /// `copper`, `core` or `prepreg`.
    pub kind: String,
    pub thickness_mm: f64,
    pub material: Option<String>,
    pub epsilon_r: Option<f64>,
}

impl BoardHeader {
    /// A board's header from its fab profile: its copper, its thickness and its stack.
    pub fn of(title: &str, fab: &crate::FabProfile) -> BoardHeader {
        let mut d = 0;
        let stackup: Vec<StackLayer> = fab
            .stack
            .iter()
            .map(|s| match s {
                crate::StackItem::Copper { layer, thickness } => {
                    StackLayer { name: layer.clone(), kind: "copper".into(), thickness_mm: thickness.value, material: None, epsilon_r: None }
                }
                crate::StackItem::Dielectric { material, thickness, dk } => {
                    d += 1;
                    StackLayer {
                        name: format!("dielectric {d}"),
                        kind: if material.to_lowercase().contains("core") { "core" } else { "prepreg" }.into(),
                        thickness_mm: thickness.value,
                        material: Some(material.clone()),
                        epsilon_r: Some(dk.value),
                    }
                }
            })
            .collect();
        BoardHeader {
            version: BOARD_VERSION.into(),
            title: title.into(),
            copper: fab.copper_layers().into_iter().map(str::to_string).collect(),
            thickness_mm: crate::num::round_to(stackup.iter().map(|l| l.thickness_mm).sum(), 4),
            stackup,
        }
    }
}

/// A footprint's library id on the board and in the sheet's Footprint field (one name, so KiCad's schematic parity
/// matches them): the project library `pcbc`, the footprint's own name.
pub fn footprint_id(name: &str) -> String {
    format!("pcbc:{name}")
}

/// KiCad 10's board format version (what KiCad 10.0.6 writes).
pub const BOARD_VERSION: &str = "20260206";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_is_decided_on_integer_nanometres() {
        assert!(on_grid(nm(8.95)) && !on_grid(nm(8.93)));
        assert_eq!(grid_toward(nm(8.93), 1), nm(8.95));
        assert_eq!(grid_toward(nm(8.93), -1), nm(8.9));
        assert_eq!(grid_toward(nm(8.95), 1), nm(8.95));
        assert_eq!(grid_toward(nm(-0.01), 1), 0);
        assert_eq!(grid_toward(nm(-0.01), -1), nm(-0.05));
        assert_eq!(grid_nearest(nm(1.024)), nm(1.0));
        assert_eq!(mm_text(nm(12.03)), "12.03");
        assert_eq!(mm_text(-1), "-0.000001");
        assert_eq!(mm_text(0), "0");
    }

    #[test]
    fn a_turn_is_kicads() {
        // KiCad turns counter-clockwise on screen with y down: (1, 0) at 90 is (0, -1).
        assert_eq!(Turn::R90.apply((1, 0)), (0, -1));
        assert_eq!(Turn::R270.apply((1, 0)), (0, 1));
        assert_eq!(Turn::R90.side(Side::Right), Side::Top);
        let r = Rect::new(-2, -1, 4, 1).turned(Turn::R90);
        assert_eq!(r, Rect::new(-1, -4, 1, 2));
        assert!(!Rect::new(0, 0, 1, 1).overlaps(&Rect::new(1, 0, 2, 1)), "touching edges share no area");
    }
}
