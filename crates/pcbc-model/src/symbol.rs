//! A library symbol as the schematic draws it (docs/rust-architecture.md §15): read from a part's `.kicad_sym`, or from
//! KiCad's own library vendored under `@pcbc//symbols/` (the generic passives and the power symbols). The geometry is
//! KiCad's library frame (millimetres, y up); the sheet stage turns it into sheet coordinates.

use serde::{Deserialize, Serialize};

/// An axis-aligned box: `x0 <= x1`, `y0 <= y1`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Bounds {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Bounds {
        Bounds { x0: x0.min(x1), y0: y0.min(y1), x1: x0.max(x1), y1: y0.max(y1) }
    }

    pub fn point(x: f64, y: f64) -> Bounds {
        Bounds { x0: x, y0: y, x1: x, y1: y }
    }

    pub fn union(self, o: Bounds) -> Bounds {
        Bounds { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }

    pub fn grow(self, d: f64) -> Bounds {
        Bounds { x0: self.x0 - d, y0: self.y0 - d, x1: self.x1 + d, y1: self.y1 + d }
    }

    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}

/// One pin of a symbol unit, in the library frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolPin {
    pub number: String,
    /// As the symbol writes it (`~` and empty are kept: the sheet prints what KiCad prints).
    pub name: String,
    /// KiCad's electrical type (`power_in`, `passive`, `unspecified`, …).
    pub etype: String,
    /// The electrical end, where a wire connects.
    pub at: (f64, f64),
    /// The direction from the electrical end toward the body, degrees (0, 90, 180, 270), as KiCad writes `(at x y a)`.
    pub angle: u32,
    pub length: f64,
    /// `(hide yes)` on the pin: KiCad draws nothing, the pin still connects.
    pub hidden: bool,
    /// The other functions a placed symbol may choose for the pin (`(alternate "SDA" open_collector line)`).
    pub alternates: Vec<PinAlternate>,
}

/// An alternate function of a pin: its name and its electrical type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinAlternate {
    pub name: String,
    pub etype: String,
}

/// Where a power symbol's net reaches: `(power)` names a global net, `(power local)` a net of its sheet instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerScope {
    Global,
    Local,
}

/// What one unit draws (its own sub-symbols with the shared unit 0, body style 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolUnit {
    /// 1, 2, …; a one-unit symbol has unit 1.
    pub unit: u32,
    pub pins: Vec<SymbolPin>,
    /// The box of the unit's graphics (rectangles, lines, arcs, circles, text), pins excluded. None when it draws no
    /// graphic (a power symbol's lone pin).
    pub graphics: Option<Bounds>,
}

/// A field (property) of the symbol as the library places it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolField {
    pub name: String,
    pub value: String,
    pub at: (f64, f64),
    pub angle: f64,
    pub hidden: bool,
    /// `left`, `right` or empty (centred).
    pub justify: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolDef {
    /// The main symbol's name in its file.
    pub name: String,
    /// The main symbol, as an S-expression text (`(symbol "NAME" …)`), every unit and body style: what the sheet's
    /// library and the project library carry.
    pub text: String,
    /// `(power)` or `(power local)`: a power symbol, whose Value names the net its power input joins.
    pub power: Option<PowerScope>,
    pub units: Vec<SymbolUnit>,
    /// Pin names hidden (`(pin_names (hide yes))`).
    pub pin_names_hidden: bool,
    /// Where KiCad draws a pin's name: inside the body at this offset from the pin's root, or (0) above the pin line.
    pub pin_name_offset: f64,
    pub pin_numbers_hidden: bool,
    pub fields: Vec<SymbolField>,
}

impl SymbolDef {
    pub fn unit(&self, unit: u32) -> Option<&SymbolUnit> {
        self.units.iter().find(|u| u.unit == unit)
    }

    pub fn field(&self, name: &str) -> Option<&SymbolField> {
        self.fields.iter().find(|f| f.name == name)
    }
}

/// The letter KiCad shows after a reference for a unit (1 is A, 26 is Z, 27 is AA): what `schematic.core.star`
/// writes after the colon to name one unit (`"U1:B"`).
pub fn unit_letter(unit: u32) -> String {
    let mut n = unit;
    let mut out = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        out.push((b'A' + r as u8) as char);
        n = (n - 1) / 26;
    }
    out.iter().rev().collect()
}

/// The unit a letter names (`unit_letter`'s inverse); None for anything that is not upper-case letters.
pub fn unit_of_letter(letter: &str) -> Option<u32> {
    if letter.is_empty() || !letter.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    letter.bytes().try_fold(0u32, |n, b| n.checked_mul(26)?.checked_add(u32::from(b - b'A') + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_letters_count_as_kicad_does() {
        assert_eq!(unit_letter(1), "A");
        assert_eq!(unit_letter(26), "Z");
        assert_eq!(unit_letter(27), "AA");
        for u in 1..100 {
            assert_eq!(unit_of_letter(&unit_letter(u)), Some(u));
        }
        assert_eq!(unit_of_letter("a"), None);
    }
}
