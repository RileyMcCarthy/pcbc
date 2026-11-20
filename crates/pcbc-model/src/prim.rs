//! The schematic sheet as KiCad primitives, one value per primitive with every field explicit (direction §4 applied to
//! the sheet): what `schematic.gen.star` lists, what `pcbc-kicad` writes `schematic.kicad_sch` from, and what it reads
//! back from the written sheet. A primitive is build output, never a lock.

use serde::{Deserialize, Serialize};

/// One property of a placed symbol: `(property "name" "value" (at x y angle) [(hide yes)] (show_name ..)
/// (do_not_autoplace ..) (effects (font (size s s)) [(justify ..)]))`. `at` is in sheet coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetField {
    pub name: String,
    pub value: String,
    pub at: (f64, f64),
    pub angle: f64,
    pub hide: bool,
    pub size: f64,
    /// `left`/`right` and `top`/`bottom` words as KiCad writes them; empty: centred.
    pub justify: Vec<String>,
}

/// `(symbol (lib_id) (at x y angle) [(mirror x|y)] (unit) … (uuid) (property …)* (pin "n" (uuid))*)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetSymbol {
    pub lib_id: String,
    pub at: (f64, f64),
    pub angle: f64,
    /// `x` or `y`; empty: none.
    pub mirror: String,
    pub unit: u32,
    pub in_bom: bool,
    pub on_board: bool,
    pub uuid: String,
    pub fields: Vec<SheetField>,
    /// (pin number, uuid), in the library's pin order.
    pub pins: Vec<(String, String)>,
}

/// `(wire (pts (xy) (xy)) (stroke (width 0) (type default)) (uuid))`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetWire {
    pub a: (f64, f64),
    pub b: (f64, f64),
    pub uuid: String,
}

/// `(junction (at) (diameter 0) (color 0 0 0 0) (uuid))`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetJunction {
    pub at: (f64, f64),
    pub uuid: String,
}

/// `(no_connect (at) (uuid))`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetNoConnect {
    pub at: (f64, f64),
    pub uuid: String,
}

/// `(global_label "text" (shape passive) (at x y angle) (effects (font (size s s)) (justify h)) (uuid) (property
/// "Intersheetrefs" …))`: a net label. Global, so KiCad names its net by its text alone, with no sheet path.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetLabel {
    pub text: String,
    pub at: (f64, f64),
    pub angle: f64,
    pub size: f64,
    pub justify: Vec<String>,
    pub uuid: String,
}

/// `(rectangle (start) (end) (stroke (width) (type)) (fill (type none)) (uuid))`: a region's outline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetRect {
    pub start: (f64, f64),
    pub end: (f64, f64),
    pub width: f64,
    pub style: String,
    pub uuid: String,
}

/// `(text "text" (exclude_from_sim no) (at x y angle) (effects (font (size s s)) (justify ..)) (uuid))`: a region's
/// title.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetText {
    pub text: String,
    pub at: (f64, f64),
    pub angle: f64,
    pub size: f64,
    pub justify: Vec<String>,
    pub uuid: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Prim {
    Rect(SheetRect),
    Text(SheetText),
    Junction(SheetJunction),
    NoConnect(SheetNoConnect),
    Wire(SheetWire),
    Label(SheetLabel),
    Symbol(SheetSymbol),
}

impl Prim {
    /// KiCad's order of a sheet's top-level primitives (measured with `kicad-cli sch upgrade`, KiCad 10.0.6): by kind
    /// in this order, each kind by uuid.
    pub fn kind_rank(&self) -> usize {
        match self {
            Prim::Rect(_) => 0,
            Prim::Text(_) => 1,
            Prim::Junction(_) => 2,
            Prim::NoConnect(_) => 3,
            Prim::Wire(_) => 4,
            Prim::Label(_) => 5,
            Prim::Symbol(_) => 6,
        }
    }

    pub fn uuid(&self) -> &str {
        match self {
            Prim::Rect(p) => &p.uuid,
            Prim::Text(p) => &p.uuid,
            Prim::Junction(p) => &p.uuid,
            Prim::NoConnect(p) => &p.uuid,
            Prim::Wire(p) => &p.uuid,
            Prim::Label(p) => &p.uuid,
            Prim::Symbol(p) => &p.uuid,
        }
    }
}

/// The sheet's header: the format version KiCad reads, the sheet's uuid, the paper, the title, and the project its
/// symbols' instances name (KiCad matches an instance by its path, the sheet's uuid; the project is the file's own
/// record of whose sheet it is).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SheetHeader {
    pub version: String,
    pub uuid: String,
    pub paper: String,
    pub title: String,
    pub project: String,
}

/// KiCad 10's schematic format version (`kicad-cli sch upgrade`, 10.0.6, writes it).
pub const SHEET_VERSION: &str = "20260306";
