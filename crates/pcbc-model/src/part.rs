//! What a component is (direction §0.1 layer 1): its pins from the symbol, its pads from the footprint, the map
//! between them proven when it loads, and its sourcing.

use crate::Span;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// A part directory: `part.star` with the symbol and footprint `pcbc fetch` wrote.
    Fetched,
    /// `Resistor()` / `Capacitor()`: two pins on a vendored KiCad chip land chosen by `package=`.
    Passive,
}

/// One symbol pin name and the pads it lands on (`GND` on pads 1 and 44).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub name: String,
    pub pads: Vec<String>,
    /// KiCad's electrical type (`power_in`, `passive`, `no_connect`, …).
    pub etype: String,
    /// The symbol unit that draws it; 0 is shared by every unit.
    pub unit: u32,
    /// May be left unbound: `NC`/`DNC`, a `no_connect` pin, or named in `optional_pins`.
    pub optional: bool,
}

/// One footprint pad.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pad {
    pub number: String,
    /// `smd`, `thru_hole`, `np_thru_hole`, `connect`.
    pub kind: String,
    pub at: (f64, f64),
    pub size: (f64, f64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartDef {
    /// The library key: the part directory relative to the board (`components/TI/TPS54202DDCR`), or
    /// `passive:R:0402` for a generic chip part.
    pub key: String,
    pub kind: PartKind,
    pub name: String,
    /// The reference prefix (`U`, `R`, `J`).
    pub prefix: String,
    pub mpn: String,
    pub manufacturer: String,
    pub lcsc: Option<String>,
    pub package: Option<String>,
    /// The value printed on the sheet (`15uH`); a generic passive's is per instance.
    pub value: Option<String>,
    pub symbol_file: Option<String>,
    pub footprint_file: Option<String>,
    pub pins: Vec<Pin>,
    pub pads: Vec<Pad>,
    pub body_mm: Option<(f64, f64)>,
    /// Quarter turns at which the part is its own turned self (`part.star`'s `symmetric=`); None: measured later.
    pub symmetric: Option<Vec<u32>>,
    /// A vendor SPICE model file in the part directory, and where it came from.
    pub spice_model: Option<String>,
    pub defined_at: Span,
}

impl PartDef {
    pub fn pin(&self, name: &str) -> Option<&Pin> {
        self.pins.iter().find(|p| p.name == name)
    }

    /// Every pad with copper is plated through-hole: the part cannot be SMT-assembled. Read off the footprint, never
    /// declared (the Python tree's `kind="th"` was a copy of this fact).
    pub fn through_hole(&self) -> bool {
        let copper: Vec<&Pad> = self.pads.iter().filter(|p| p.kind != "np_thru_hole").collect();
        !copper.is_empty() && copper.iter().all(|p| p.kind == "thru_hole")
    }

    /// The pin a `REF.X` names: a pin name first, else the pin that owns pad number `X`.
    pub fn resolve(&self, name_or_pad: &str) -> Option<&Pin> {
        self.pin(name_or_pad).or_else(|| self.pins.iter().find(|p| p.pads.iter().any(|n| n == name_or_pad)))
    }
}
