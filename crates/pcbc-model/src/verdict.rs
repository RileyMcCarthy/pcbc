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

/// Which side of its limit a measure keeps: what "worse" means for it (`pcbc_verify::baseline` reads it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    /// At most the limit (a span, an inductance, a length under a part).
    AtMost,
    /// At least the limit (a width, a current, the links joined).
    AtLeast,
    /// As near the limit as it can be (an impedance against its target).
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

    /// Whether `now` is worse than `then` for this measure: farther past its limit on the side it must not cross, or
    /// for `Near`, farther from it. A measure with no limit or no side is never worse.
    pub fn worse(keep: Keep, limit: f64, then: f64, now: f64) -> bool {
        match keep {
            Keep::AtMost => now > then && now > limit,
            Keep::AtLeast => now < then && now < limit,
            Keep::Near => (now - limit).abs() > (then - limit).abs(),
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
    pub evidence: Vec<Measure>,
    pub affects: Vec<Span>,
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;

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
