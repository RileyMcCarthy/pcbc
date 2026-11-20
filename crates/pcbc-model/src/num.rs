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
    /// The source as a reader is shown it: `fab <profile>: <cite>`, `owner: <cite>`, or the statement's own cite.
    pub fn text(&self) -> String {
        match self {
            Source::Owner { cite } => format!("owner: {cite}"),
            Source::Fab { profile, cite } => format!("fab {profile}: {cite}"),
            Source::Written { cite } => cite.clone().unwrap_or_default(),
        }
    }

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

/// A passive's printed value as a number: ohms for `R` (`10k`, `4k7`, `100R`, `0R`, `1M`, `2.2 ohm`), farads for `C`
/// (`100nF`, `4u7`, `22pF`, `1 µF`). A capacitance needs its multiplier: a bare `100` is no capacitance. Words after
/// the quantity describe the part and are not read (`10k NTC`, `100nF X7R 50V`).
pub fn passive_value(prefix: &str, text: &str) -> Option<f64> {
    quantity(prefix, text).or_else(|| quantity(prefix, text.split_whitespace().next()?))
}

fn quantity(prefix: &str, text: &str) -> Option<f64> {
    let mut s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    s = s.replace(['µ', 'μ'], "u");
    let lower = s.to_lowercase();
    if prefix == "R" {
        for unit in ["ohms", "ohm", "Ω"] {
            if lower.ends_with(unit) {
                s.truncate(s.len() - unit.len());
                break;
            }
        }
    } else if s.ends_with(['F', 'f']) {
        s.pop();
    }
    // The multiplier as a power of ten, so `4u7` is read as the decimal 4.7e-6 (correctly rounded), never 4.7 * 1e-6.
    let exp = |c: char| -> Option<i32> {
        match (prefix, c) {
            ("R", 'R' | 'r') => Some(0),
            ("R", 'k' | 'K') => Some(3),
            ("R", 'M') => Some(6),
            ("R", 'G') => Some(9),
            ("R", 'm') => Some(-3),
            ("C", 'p') => Some(-12),
            ("C", 'n') => Some(-9),
            ("C", 'u') => Some(-6),
            ("C", 'm') => Some(-3),
            _ => None,
        }
    };
    let decimal =
        |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.') && s.matches('.').count() <= 1;
    let letters: Vec<(usize, char)> = s.char_indices().filter(|(_, c)| c.is_alphabetic()).collect();
    let value = match letters.as_slice() {
        [] if prefix == "R" && decimal(&s) => s.parse::<f64>().ok()?,
        [(i, c)] => {
            let e = exp(*c)?;
            let (head, tail) = (&s[..*i], &s[i + c.len_utf8()..]);
            if !decimal(head) {
                return None;
            }
            let number = if tail.is_empty() {
                head.to_string()
            } else {
                // `4k7`: the multiplier is the decimal point.
                if head.contains('.') || !tail.chars().all(|c| c.is_ascii_digit()) {
                    return None;
                }
                format!("{head}.{tail}")
            };
            format!("{number}e{e}").parse::<f64>().ok()?
        }
        _ => return None,
    };
    (value.is_finite() && value >= 0.0).then_some(value)
}

#[cfg(test)]
mod passive_tests {
    use super::passive_value;

    #[test]
    fn passive_values_read_as_numbers() {
        let r = |t| passive_value("R", t);
        let c = |t| passive_value("C", t);
        assert_eq!(r("10k"), Some(10e3));
        assert_eq!(r("4k7"), Some(4.7e3));
        assert_eq!(r("100R"), Some(100.0));
        assert_eq!(r("0R"), Some(0.0));
        assert_eq!(r("1M"), Some(1e6));
        assert_eq!(r("2.2 ohm"), Some(2.2));
        assert_eq!(r("47"), Some(47.0));
        assert_eq!(c("100nF"), Some(100e-9));
        assert_eq!(c("4u7"), Some(4.7e-6));
        assert_eq!(c("10 µF"), Some(10e-6), "read as a decimal, so 10 µF is exactly 1e-5");
        assert_eq!(c("22pF"), Some(22e-12));
        assert_eq!(r("1e3"), None, "an exponent is not a multiplier");
        assert_eq!(c("100"), None, "a capacitance needs its multiplier");
        assert_eq!(r("10k NTC"), Some(10e3), "words after the quantity describe the part");
        assert_eq!(c("100nF X7R 50V"), Some(100e-9));
        assert_eq!(c("banana"), None);
        assert_eq!(r("10kk"), None);
        assert_eq!(r("4.7k7"), None);
    }
}
