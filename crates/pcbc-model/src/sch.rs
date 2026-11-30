//! `schematic.core.star`: the schematic's decisions (docs/rust-architecture.md §15). The sheet is laid out from the
//! netlist; each line here locks one fact of the drawing, and every line `schematic.gen.star` writes is a valid line
//! here. A key names a sheet symbol: a reference (`R1`), or for a part of several units the reference and the unit's
//! letter (`U1:B`). A pin is `KEY.PIN` (`U1.EN`, `U1:B.OUTB`), the pin by its name or its number.

use crate::Span;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const WORDS: &'static [&'static str] = &["left", "right", "top", "bottom"];

    pub fn parse(s: &str) -> Option<Side> {
        match s {
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            "top" => Some(Side::Top),
            "bottom" => Some(Side::Bottom),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }

    /// The unit step toward this side on the sheet (y grows down the sheet).
    pub fn vector(self) -> (f64, f64) {
        match self {
            Side::Left => (-1.0, 0.0),
            Side::Right => (1.0, 0.0),
            Side::Top => (0.0, -1.0),
            Side::Bottom => (0.0, 1.0),
        }
    }

    /// The side a unit step points to, when it is one of the four.
    pub fn of_vector(v: (f64, f64)) -> Option<Side> {
        let (x, y) = v;
        if x.abs() > 0.5 && y.abs() < 0.5 {
            Some(if x < 0.0 { Side::Left } else { Side::Right })
        } else if y.abs() > 0.5 && x.abs() < 0.5 {
            Some(if y < 0.0 { Side::Top } else { Side::Bottom })
        } else {
            None
        }
    }

    pub fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
        }
    }

    /// The two sides across this one, in a fixed order (top before bottom, left before right).
    pub fn across(self) -> [Side; 2] {
        match self {
            Side::Left | Side::Right => [Side::Top, Side::Bottom],
            Side::Top | Side::Bottom => [Side::Left, Side::Right],
        }
    }
}

/// A stub's turn: after its first leg the stub turns toward `side` (across the first leg) and runs on `mm`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub side: Side,
    pub mm: f64,
}

/// KiCad's symbol mirror: `x` flips top and bottom, `y` flips left and right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mirror {
    X,
    Y,
}

impl Mirror {
    pub fn parse(s: &str) -> Option<Mirror> {
        match s {
            "x" => Some(Mirror::X),
            "y" => Some(Mirror::Y),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Mirror::X => "x",
            Mirror::Y => "y",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Paper {
    A4,
    A3,
    A2,
    A1,
    A0,
}

impl Paper {
    pub const WORDS: &'static [&'static str] = &["A4", "A3", "A2", "A1", "A0"];
    pub const ALL: [Paper; 5] = [Paper::A4, Paper::A3, Paper::A2, Paper::A1, Paper::A0];

    pub fn parse(s: &str) -> Option<Paper> {
        Paper::ALL.into_iter().find(|p| p.word() == s)
    }

    pub fn word(self) -> &'static str {
        match self {
            Paper::A4 => "A4",
            Paper::A3 => "A3",
            Paper::A2 => "A2",
            Paper::A1 => "A1",
            Paper::A0 => "A0",
        }
    }

    /// Landscape width and height, mm (ISO 216).
    pub fn size(self) -> (f64, f64) {
        match self {
            Paper::A4 => (297.0, 210.0),
            Paper::A3 => (420.0, 297.0),
            Paper::A2 => (594.0, 420.0),
            Paper::A1 => (841.0, 594.0),
            Paper::A0 => (1189.0, 841.0),
        }
    }
}

/// `SchSheet(paper=, wire_mm=)`: the paper (absent: the smallest that holds the drawing) and the longest wire drawn
/// between two pins before their net is joined by labels instead (absent: the sheet's own, `SHEET_WIRE_MM`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchSheet {
    pub paper: Option<Paper>,
    pub wire_mm: Option<f64>,
    pub at: Span,
}

/// `SchNet(net, wire_mm=)`: one net's wire limit (0: labels only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchNet {
    pub net: String,
    pub wire_mm: f64,
    pub at: Span,
}

/// `SchRegion(name, members=, title=, at=, row=, col=, outline=)`: a titled group of sheet symbols. Membership is
/// closed and has this one home. The origin is `at=` in sheet millimetres, or a grid cell, or left to the layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchRegion {
    pub name: String,
    pub members: Vec<String>,
    pub title: Option<String>,
    pub origin: Option<(f64, f64)>,
    pub row: Option<u32>,
    pub col: Option<u32>,
    pub outline: Option<bool>,
    pub at: Span,
}

/// What a `SchPlace` fixes the part by: at most one of these.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaceAnchor {
    /// No anchor keyword: the part is its region's anchor.
    Region,
    /// `at=(x, y)`: the symbol origin relative to its region's origin.
    Pose { x: f64, y: f64 },
    /// `to="U1.EN"`: the part hangs off that pin, by its pin on that net (`pin=` names another).
    To { target: String, pin: Option<String>, side: Option<Side>, gap: Option<f64> },
    /// `along="C5.1"`: the part hangs beside that part, on the net of that pin.
    Along { target: String, side: Option<Side>, gap: Option<f64> },
    /// `below="J2"`: the part stands under that part.
    Below { target: String },
}

/// `SchPlace(key, …, rotate=, mirror=)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchPlace {
    pub key: String,
    pub anchor: PlaceAnchor,
    pub rotate: Option<u32>,
    pub mirror: Option<Mirror>,
    pub at: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FieldName {
    Reference,
    Value,
}

impl FieldName {
    pub fn word(self) -> &'static str {
        match self {
            FieldName::Reference => "Reference",
            FieldName::Value => "Value",
        }
    }

    pub fn parse(s: &str) -> Option<FieldName> {
        match s {
            "Reference" => Some(FieldName::Reference),
            "Value" => Some(FieldName::Value),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    Left,
    Right,
}

impl Justify {
    pub fn parse(s: &str) -> Option<Justify> {
        match s {
            "left" => Some(Justify::Left),
            "right" => Some(Justify::Right),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Justify::Left => "left",
            Justify::Right => "right",
        }
    }
}

/// `SchText(key, field, at=(dx, dy), rotate=, justify=, hide=)`: a Reference or Value as it is seen, `at` from the
/// symbol origin in sheet axes, `rotate` 0 (reads across) or 90 (reads up), `justify` as drawn (None: centred).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchText {
    pub key: String,
    pub field: FieldName,
    pub offset: (f64, f64),
    pub rotate: u32,
    pub justify: Option<Justify>,
    pub hide: bool,
    pub at: Span,
}

/// `SchLabel(net, pin=, side=, stub=)`: the label naming `net` at the end of a wire of `stub` mm that leaves `pin`
/// toward `side`, its text reading on toward `side`; with `turn=, run=` the wire then turns toward `turn` and runs on
/// `run` mm (an L), the label at its end still reading toward `side`. `SchLabel(net, pin=, at=(dx, dy), side=)`: the
/// label on the wire of `pin`'s group, `at` from the pin's end, its text reading toward `side`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchLabel {
    pub net: String,
    pub pin: String,
    pub side: Side,
    pub stub: f64,
    /// The stub's turn (`turn=`, `run=`), when it bends.
    pub turn: Option<Turn>,
    /// The on-wire form's offset from the pin's end.
    pub on_wire: Option<(f64, f64)>,
    pub at: Span,
}

/// `SchPower(net, pin=, side=, stub=, rotate=)`: the power symbol of `net` at the end of a wire of `stub` mm that
/// leaves `pin` toward `side` (with `turn=, run=`, then turns toward `turn` and runs on `run` mm), turned `rotate`
/// degrees from upright (a ground points down, a supply up, at 0).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SchPower {
    pub net: String,
    pub pin: String,
    pub side: Side,
    pub stub: f64,
    /// The stub's turn (`turn=`, `run=`), when it bends.
    pub turn: Option<Turn>,
    pub rotate: u32,
    pub at: Span,
}

/// Everything `schematic.core.star` holds, in file order within each kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SchCore {
    /// `schematic.core.star` when the board has one.
    pub file: Option<String>,
    pub sheet: Option<SchSheet>,
    pub nets: Vec<SchNet>,
    pub regions: Vec<SchRegion>,
    pub places: Vec<SchPlace>,
    pub texts: Vec<SchText>,
    pub labels: Vec<SchLabel>,
    pub powers: Vec<SchPower>,
}

impl SchCore {
    pub fn is_empty(&self) -> bool {
        self.sheet.is_none()
            && self.nets.is_empty()
            && self.regions.is_empty()
            && self.places.is_empty()
            && self.texts.is_empty()
            && self.labels.is_empty()
            && self.powers.is_empty()
    }

    /// How many lock lines it holds.
    pub fn len(&self) -> usize {
        usize::from(self.sheet.is_some())
            + self.nets.len()
            + self.regions.len()
            + self.places.len()
            + self.texts.len()
            + self.labels.len()
            + self.powers.len()
    }
}

/// The sheet's own wire limit when `SchSheet(wire_mm=)` gives none: the longest wire drawn between two pins before
/// their net is joined by labels. An owner preference of the Python tree (docs/schematic-layout.md §3.1), kept.
pub const SHEET_WIRE_MM: f64 = 25.4;
/// The schematic grid: every symbol origin and every lock position sits on it (KiCad's 50 mil).
pub const GRID_MM: f64 = 1.27;
