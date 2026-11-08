//! Numbers with units and sources (direction §0.3: every number is a physics requirement, a fab limit or an owner
//! preference, and says which).

use serde::{Deserialize, Serialize};
use std::fmt;

/// The units pcbc's statements take. A keyword's suffix names its unit (`volts=`, `amps=`, `_mm`, `_ps`), so a value
/// arrives already typed; there is no unit arithmetic in the language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Unit {
    #[serde(rename = "V")]
    V,
    #[serde(rename = "A")]
    A,
    #[serde(rename = "ohm")]
    Ohm,
    #[serde(rename = "mm")]
    Mm,
    #[serde(rename = "mm2")]
    Mm2,
    #[serde(rename = "ps")]
    Ps,
    #[serde(rename = "ns")]
    Ns,
    #[serde(rename = "C")]
    C,
    #[serde(rename = "W")]
    W,
    #[serde(rename = "Hz")]
    Hz,
    #[serde(rename = "nH")]
    NH,
    #[serde(rename = "pF")]
    PF,
    #[serde(rename = "mV")]
    MV,
    #[serde(rename = "%")]
    Pct,
    #[serde(rename = "m")]
    M,
    #[serde(rename = "count")]
    Count,
    #[serde(rename = "Dk")]
    Dk,
    #[serde(rename = "ratio")]
    Ratio,
    #[serde(rename = "F")]
    F,
    #[serde(rename = "mm/ps")]
    MmPerPs,
    #[serde(rename = "ps/mm")]
    PsPerMm,
    /// An angle, degrees.
    #[serde(rename = "deg")]
    Deg,
    /// IPC-2221B eq. 6-2's k: amps per (°C^0.44 · mil²^0.725).
    #[serde(rename = "A/(C^0.44 mil2^0.725)")]
    Ipc2221K,
}

impl Unit {
    pub fn symbol(self) -> &'static str {
        match self {
            Unit::V => "V",
            Unit::A => "A",
            Unit::Ohm => "ohm",
            Unit::Mm => "mm",
            Unit::Mm2 => "mm2",
            Unit::Ps => "ps",
            Unit::Ns => "ns",
            Unit::C => "C",
            Unit::W => "W",
            Unit::Hz => "Hz",
            Unit::NH => "nH",
            Unit::PF => "pF",
            Unit::MV => "mV",
            Unit::Pct => "%",
            Unit::M => "m",
            Unit::Count => "",
            Unit::Dk => "Dk",
            Unit::Ratio => "ratio",
            Unit::F => "F",
            Unit::MmPerPs => "mm/ps",
            Unit::PsPerMm => "ps/mm",
            Unit::Deg => "deg",
            Unit::Ipc2221K => "A/(C^0.44 mil2^0.725)",
        }
    }
}

/// `v` rounded to `places` decimals, with -0 written 0: the one rounding every record uses.
pub fn round_to(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    let r = (v * k).round() / k;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// Where a number came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// Written on a board statement; `cite` is the statement's `source=` (None when the line gives none).
    Written { cite: Option<String> },
    /// A fab limit from the board's fab profile.
    Fab { profile: String, cite: String },
    /// An owner preference written in docs/direction.md.
    Owner { cite: String },
}

impl Source {
    pub fn is_cited(&self) -> bool {
        !matches!(self, Source::Written { cite: None })
    }
}

/// A number, its unit and its source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Num {
    pub value: f64,
    pub unit: Unit,
    pub source: Source,
}

impl Num {
    pub fn new(value: f64, unit: Unit, source: Source) -> Self {
        Num { value, unit, source }
    }
}

/// A plain quantity, for facts and measures (the number a fact states, without provenance).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quantity {
    pub value: f64,
    pub unit: Unit,
}

impl fmt::Display for Quantity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sym = self.unit.symbol();
        if sym.is_empty() {
            write!(f, "{}", self.value)
        } else {
            write!(f, "{} {}", self.value, sym)
        }
    }
}

impl From<&Num> for Quantity {
    fn from(n: &Num) -> Self {
        Quantity { value: n.value, unit: n.unit }
    }
}
