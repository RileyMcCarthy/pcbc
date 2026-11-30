//! Verdicts: every requirement property ends pass, fail or not_checked, with its evidence and the lines that affect
//! it (direction §0.1 layer 6).
//!
//! The property and the stage are closed sets: check's plan (`pcbc_check::verdicts::plan`) and compile's refinement
//! match on them, so a property one adds is a type error in the other until it says what it does with it. The JSON
//! spells each in snake_case (`not_checked`, `compile`, `clearance`), as the text output does.

use crate::num::Quantity;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Spell a unit-only enum by its serde (snake_case) name, so the text output and the JSON use one word.
macro_rules! words {
    ($t:ident { $($v:ident => $w:literal),+ $(,)? }) => {
        impl $t {
            pub const ALL: &'static [$t] = &[$($t::$v),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($t::$v => $w),+
                }
            }
        }

        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    NotChecked,
}

words!(Status { Pass => "pass", Fail => "fail", NotChecked => "not_checked" });

/// Who judged a verdict that passed or failed: pcbc's own measure, KiCad's DRC under the rules compiled from the
/// requirement, or both. The KiCad plugin says *verified* only for a pass KiCad's DRC backs (direction §8,
/// docs/window-redesign.md §2), from this and never from the checker's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Kicad,
    Pcbc,
}

/// The pipeline stage that judges a property (docs/rust-architecture.md §1), or that stopped it: `spec` (check: a
/// missing input or a subject that does not resolve), `compile` (a number compile does not derive).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Spec,
    Compile,
    Place,
    Route,
    Verify,
}

words!(Stage { Spec => "spec", Compile => "compile", Place => "place", Route => "route", Verify => "verify" });

/// A requirement property a verdict judges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Property {
    /// Spacing to other nets, from the voltage between them (`NetReq(volts=)`, `Rail()`, `Isolation(volts=)`).
    Clearance,
    Edge,
    Capacitance,
    Span,
    Noise,
    Tolerance,
    Ripple,
    Transient,
    Topology,
    Current,
    Impedance,
    Length,
    Vias,
    Skew,
    Uncoupled,
    Inductance,
    Thermal,
    Separation,
    Creepage,
    /// What runs under a part: a datasheet layout rule (`Under`).
    Under,
    /// A requirement that states nothing a stage judges: its one verdict says why.
    Statement,
}

words!(Property {
    Clearance => "clearance",
    Edge => "edge",
    Capacitance => "capacitance",
    Span => "span",
    Noise => "noise",
    Tolerance => "tolerance",
    Ripple => "ripple",
    Transient => "transient",
    Topology => "topology",
    Current => "current",
    Impedance => "impedance",
    Length => "length",
    Vias => "vias",
    Skew => "skew",
    Uncoupled => "uncoupled",
    Inductance => "inductance",
    Thermal => "thermal",
    Separation => "separation",
    Creepage => "creepage",
    Under => "under",
    Statement => "statement",
});

/// Which side of its limit a measure keeps: what "past its limit" and "worse" mean for it (`pcbc_verify::baseline` and
/// `pcbc_verify::record` read it).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// At most the limit (a span, an inductance, a length under a part).
    AtMost,
    /// At least the limit (a width, a current, the links joined).
    AtLeast,
    /// Inside the band [lo, hi] around its limit, the target (an impedance and its tolerance).
    Within { lo: f64, hi: f64 },
    /// As near the limit as it can be, with no band stated (a width compile derives for an impedance target): never past
    /// it, and worse only farther from it.
    Near,
}

/// One number a verdict rests on. `lo` and `hi` bound the measured value in its own unit: the method's resolution
/// (exact geometry ±1 nm, a raster ± its cell, a closed form ± its validated deviation) or the interval an upper-bound
/// method spans (docs/rust-architecture.md §25.7). Both are null when nothing is measured or the method states no
/// interval; `pcbc_verify::decide` reads them. `keep` says which side of `limit` the measure keeps (null with no
/// limit), and `items` names the board items it was measured on (pads as `REF.PAD`, tracks and vias by uuid), so a
/// reader finds them on the board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub name: String,
    pub measured: Option<Quantity>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub limit: Option<Quantity>,
    pub keep: Option<Keep>,
    pub items: Vec<String>,
    pub at: Option<Span>,
}

impl Measure {
    /// A measure with no interval.
    pub fn new(name: impl Into<String>, measured: Option<Quantity>, limit: Option<Quantity>) -> Measure {
        Measure { name: name.into(), measured, lo: None, hi: None, limit, keep: None, items: Vec::new(), at: None }
    }

    /// The same measure, its value known to lie in [lo, hi].
    pub fn within(mut self, lo: f64, hi: f64) -> Measure {
        self.lo = Some(lo);
        self.hi = Some(hi);
        self
    }

    /// The same measure, keeping `keep` of its limit.
    pub fn keeps(mut self, keep: Keep) -> Measure {
        self.keep = Some(keep);
        self
    }

    /// The same measure, measured on these board items.
    pub fn on<I: IntoIterator<Item = S>, S: Into<String>>(mut self, items: I) -> Measure {
        self.items = items.into_iter().map(Into::into).collect();
        self
    }

    /// How far `v` lies past `limit` on the side `keep` must not cross, in the measure's unit: 0 on its side (for
    /// `Within`, inside the band). `Near` states no side, so it is never past.
    pub fn past(keep: Keep, limit: f64, v: f64) -> f64 {
        match keep {
            Keep::AtMost => (v - limit).max(0.0),
            Keep::AtLeast => (limit - v).max(0.0),
            Keep::Within { lo, hi } => (lo - v).max(v - hi).max(0.0),
            Keep::Near => 0.0,
        }
    }

    /// Whether `now` is worse than `then` for this measure: farther past its limit than it was (a value that moves on
    /// its side of the limit, or inside its band, is never worse), or for `Near`, farther from its target.
    pub fn worse(keep: Keep, limit: f64, then: f64, now: f64) -> bool {
        match keep {
            Keep::Near => (now - limit).abs() > (then - limit).abs(),
            _ => Measure::past(keep, limit, now) > Measure::past(keep, limit, then),
        }
    }

    /// Whether this measure breaks its limit: its value is past it on the side it keeps.
    pub fn breaks(&self) -> bool {
        match (self.keep, &self.measured, &self.limit) {
            (Some(k), Some(v), Some(l)) => Measure::past(k, l.value, v.value) > 0.0,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// `Requirement::id`.
    pub req: String,
    /// The property judged.
    pub property: Property,
    pub status: Status,
    /// The pipeline stage that judges it, or that stopped it (`spec`, `compile`).
    pub stage: Stage,
    /// The tool and version that judged it, once one has.
    pub checker: Option<String>,
    /// Who judged it, once it passed or failed (`By`, sorted, each once); empty while it is not checked, and then not
    /// written, so a record or check output of an unjudged verdict reads as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<By>,
    pub evidence: Vec<Measure>,
    pub affects: Vec<Span>,
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `past` and `worse`, by hand: a span 7.5 mm against at most 6 mm is 1.5 mm past it; a width 0.4 mm against at
    /// least 0.78 mm is 0.38 mm short; an impedance 110 ohm against 76.5-103.5 is 6.5 ohm out, 95 ohm is in. A value
    /// that moves on its side of the limit or inside its band is never worse; an equal value is never worse.
    #[test]
    fn past_and_worse_by_hand() {
        let band = Keep::Within { lo: 76.5, hi: 103.5 };
        assert_eq!(Measure::past(Keep::AtMost, 6.0, 7.5), 1.5);
        assert_eq!(Measure::past(Keep::AtMost, 6.0, 5.0), 0.0);
        assert!((Measure::past(Keep::AtLeast, 0.78, 0.4) - 0.38).abs() < 1e-12);
        assert_eq!(Measure::past(band, 90.0, 110.0), 6.5);
        assert_eq!(Measure::past(band, 90.0, 72.0), 4.5);
        assert_eq!(Measure::past(band, 90.0, 95.0), 0.0);
        assert_eq!(Measure::past(Keep::Near, 90.0, 120.0), 0.0);
        assert!(Measure::worse(Keep::AtMost, 6.0, 5.0, 6.5));
        assert!(!Measure::worse(Keep::AtMost, 6.0, 5.0, 5.5));
        assert!(Measure::worse(Keep::AtLeast, 0.78, 0.5, 0.4));
        assert!(!Measure::worse(band, 90.0, 95.0, 80.0), "inside the band both times");
        assert!(Measure::worse(band, 90.0, 95.0, 110.0));
        assert!(!Measure::worse(band, 90.0, 110.0, 72.0));
        assert!(Measure::worse(Keep::Near, 90.0, 95.0, 80.0));
        for k in [Keep::AtMost, Keep::AtLeast, band, Keep::Near] {
            assert!(!Measure::worse(k, 90.0, 95.0, 95.0), "{k:?}");
            assert!(!Measure::worse(k, 90.0, 110.0, 110.0), "{k:?}");
        }
        let m = |v: f64, k: Keep| Measure::new("m", Some(Quantity { value: v, unit: crate::Unit::Ohm }), Some(Quantity { value: 90.0, unit: crate::Unit::Ohm })).keeps(k);
        assert!(m(110.0, band).breaks() && !m(95.0, band).breaks() && !m(120.0, Keep::Near).breaks());
        assert_eq!(serde_json::to_value(band).unwrap(), serde_json::json!({ "within": { "lo": 76.5, "hi": 103.5 } }));
    }

    /// The words the text output prints are the JSON's: one spelling per value.
    #[test]
    fn display_is_the_json_spelling() {
        for s in Status::ALL {
            assert_eq!(serde_json::to_value(s).unwrap(), s.to_string());
        }
        for s in Stage::ALL {
            assert_eq!(serde_json::to_value(s).unwrap(), s.to_string());
        }
        for p in Property::ALL {
            assert_eq!(serde_json::to_value(p).unwrap(), p.to_string());
        }
    }
}
