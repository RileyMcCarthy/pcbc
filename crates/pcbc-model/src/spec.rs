//! The physics spec: typed requirements, each on exactly one subject (docs/physics-subjects.md), each number with its
//! source (direction §0.1 layer 2, §0.3).

use crate::num::Num;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::fmt;

/// `"REF.PIN"`: a part reference and one of its pin names or pad numbers. The reference holds no dot; the pin may
/// (`U3.I/O1`), so the split is at the first dot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct PadRef {
    pub part: String,
    pub pin: String,
}

impl PadRef {
    pub fn parse(text: &str) -> Option<PadRef> {
        let (part, pin) = text.split_once('.')?;
        if part.is_empty() || pin.is_empty() {
            return None;
        }
        Some(PadRef { part: part.to_string(), pin: pin.to_string() })
    }
}

impl From<PadRef> for String {
    fn from(p: PadRef) -> String {
        p.to_string()
    }
}

impl TryFrom<String> for PadRef {
    type Error = String;
    fn try_from(s: String) -> Result<PadRef, String> {
        PadRef::parse(&s).ok_or_else(|| format!("{s:?} is not REF.PIN"))
    }
}

impl fmt::Display for PadRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.part, self.pin)
    }
}

/// What a requirement or a fact is about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Subject {
    Board,
    Net { net: String },
    Rail { net: String },
    Path { net: String, stations: Vec<PadRef> },
    Pair { p: String, n: String },
    Bus { nets: Vec<String> },
    Loop { pads: Vec<PadRef> },
    Pad { pad: PadRef },
    NetToNet { victim: String, aggressor: String },
    Domains { a: Vec<String>, b: Vec<String> },
    Grounds { a: String, b: String },
    Part { reference: String },
    Library { part: String },
    File { path: String },
}

impl Subject {
    /// A short stable key naming the subject within its kind (`5V:L1.2>C_OUT1.1`); a requirement's id is its
    /// statement and this key, `Path(5V:L1.2>C_OUT1.1)`.
    pub fn key(&self) -> String {
        let join = |v: &[PadRef]| v.iter().map(ToString::to_string).collect::<Vec<_>>().join(">");
        match self {
            Subject::Board => "board".into(),
            Subject::Net { net } | Subject::Rail { net } => net.clone(),
            Subject::Path { net, stations } => format!("{net}:{}", join(stations)),
            Subject::Pair { p, n } => format!("{p}/{n}"),
            Subject::Bus { nets } => nets.join("/"),
            Subject::Loop { pads } => join(pads),
            Subject::Pad { pad } => pad.to_string(),
            Subject::NetToNet { victim, aggressor } => format!("{victim}<{aggressor}"),
            Subject::Domains { a, b } => format!("{}|{}", a.join(","), b.join(",")),
            Subject::Grounds { a, b } => format!("{a}/{b}"),
            Subject::Part { reference } => reference.clone(),
            Subject::Library { part } => part.clone(),
            Subject::File { path } => path.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Insulation {
    Functional,
    Basic,
    Supplementary,
    Reinforced,
}

impl Insulation {
    pub fn parse(s: &str) -> Option<Insulation> {
        match s {
            "functional" => Some(Insulation::Functional),
            "basic" => Some(Insulation::Basic),
            "supplementary" => Some(Insulation::Supplementary),
            "reinforced" => Some(Insulation::Reinforced),
            _ => None,
        }
    }
}

/// What a requirement asks, by statement. Every number is a `Num` (value, unit, source); a count (`vias_max`) is a
/// `Num` in `Unit::Count`, so it is source-checked and conflict-checked like any other number.
///
/// Externally tagged (`{"Path": {...}}`): serde_json's `arbitrary_precision`, which `starlark` turns on, cannot read
/// an internally tagged enum holding a number back (pinned by pcbc-lang's round-trip test).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ReqBody {
    NetReq {
        volts: Option<Num>,
        volts_rms: Option<Num>,
        rise_ps: Option<Num>,
        pf_max: Option<Num>,
        span_mm: Option<Num>,
        noise_mv: Option<Num>,
    },
    Rail {
        tol_pct: Option<Num>,
        ripple_mv: Option<Num>,
        step_a: Option<Num>,
        step_ns: Option<Num>,
    },
    Path {
        /// The current entering at the first station and leaving at the last; with `draws`, their sum.
        amps: Option<Num>,
        /// `amps={station: A}`: what each named station draws.
        draws: Vec<(PadRef, Num)>,
        temp_rise_c: Option<Num>,
        vias: Option<bool>,
        vias_max: Option<Num>,
        layers: Option<Vec<String>>,
        reference: Option<String>,
        z_se_ohm: Option<Num>,
        /// The single-ended impedance's band.
        z_tol_pct: Option<Num>,
        length_mm: Option<Num>,
        /// A Kelvin path: it meets its net only inside its first station's pad.
        sense: bool,
    },
    Pair {
        standard: Option<String>,
        z_diff_ohm: Option<Num>,
        z_tol_pct: Option<Num>,
        skew_ps: Option<Num>,
        uncoupled_mm: Option<Num>,
        gap_mm: Option<Num>,
        layers: Option<Vec<String>>,
        reference: Option<String>,
        length_mm: Option<Num>,
        vias_max: Option<Num>,
    },
    Bus {
        standard: Option<String>,
        clock_hz: Option<Num>,
        skew_ps: Option<Num>,
        length_mm: Option<Num>,
    },
    Loop {
        max_nh: Option<Num>,
    },
    Thermal {
        watts: Option<Num>,
        rise_c: Option<Num>,
    },
    KeepAway {
        mm: Option<Num>,
    },
    Isolation {
        /// Peak working voltage across the barrier: what clearance is sized from (IEC 60664-1).
        volts: Option<Num>,
        /// Rms working voltage across the barrier: what creepage is sized from (IEC 60664-1).
        volts_rms: Option<Num>,
        insulation: Option<Insulation>,
    },
}

impl ReqBody {
    pub fn statement(&self) -> &'static str {
        match self {
            ReqBody::NetReq { .. } => "NetReq",
            ReqBody::Rail { .. } => "Rail",
            ReqBody::Path { .. } => "Path",
            ReqBody::Pair { .. } => "Pair",
            ReqBody::Bus { .. } => "Bus",
            ReqBody::Loop { .. } => "Loop",
            ReqBody::Thermal { .. } => "Thermal",
            ReqBody::KeepAway { .. } => "KeepAway",
            ReqBody::Isolation { .. } => "Isolation",
        }
    }

    /// The numeric fields this statement takes, in the order it lists them.
    pub fn number_fields(&self) -> &'static [&'static str] {
        match self {
            ReqBody::NetReq { .. } => &["volts", "volts_rms", "rise_ps", "pf_max", "span_mm", "noise_mv"],
            ReqBody::Rail { .. } => &["tol_pct", "ripple_mv", "step_a", "step_ns"],
            ReqBody::Path { .. } => &["amps", "temp_rise_c", "z_se_ohm", "z_tol_pct", "length_mm", "vias_max"],
            ReqBody::Pair { .. } => {
                &["z_diff_ohm", "z_tol_pct", "skew_ps", "uncoupled_mm", "gap_mm", "length_mm", "vias_max"]
            }
            ReqBody::Bus { .. } => &["clock_hz", "skew_ps", "length_mm"],
            ReqBody::Loop { .. } => &["max_nh"],
            ReqBody::Thermal { .. } => &["watts", "rise_c"],
            ReqBody::KeepAway { .. } => &["mm"],
            ReqBody::Isolation { .. } => &["volts", "volts_rms"],
        }
    }

    /// Every number given on the requirement, by field name.
    pub fn numbers(&self) -> Vec<(&'static str, &Num)> {
        self.number_fields().iter().filter_map(|f| self.number(f).map(|n| (*f, n))).collect()
    }

    /// One number by field name.
    pub fn number(&self, name: &str) -> Option<&Num> {
        match (self, name) {
            (ReqBody::NetReq { volts, .. }, "volts") => volts.as_ref(),
            (ReqBody::NetReq { volts_rms, .. }, "volts_rms") => volts_rms.as_ref(),
            (ReqBody::NetReq { rise_ps, .. }, "rise_ps") => rise_ps.as_ref(),
            (ReqBody::NetReq { pf_max, .. }, "pf_max") => pf_max.as_ref(),
            (ReqBody::NetReq { span_mm, .. }, "span_mm") => span_mm.as_ref(),
            (ReqBody::NetReq { noise_mv, .. }, "noise_mv") => noise_mv.as_ref(),
            (ReqBody::Rail { tol_pct, .. }, "tol_pct") => tol_pct.as_ref(),
            (ReqBody::Rail { ripple_mv, .. }, "ripple_mv") => ripple_mv.as_ref(),
            (ReqBody::Rail { step_a, .. }, "step_a") => step_a.as_ref(),
            (ReqBody::Rail { step_ns, .. }, "step_ns") => step_ns.as_ref(),
            (ReqBody::Path { amps, .. }, "amps") => amps.as_ref(),
            (ReqBody::Path { temp_rise_c, .. }, "temp_rise_c") => temp_rise_c.as_ref(),
            (ReqBody::Path { z_se_ohm, .. }, "z_se_ohm") => z_se_ohm.as_ref(),
            (ReqBody::Path { z_tol_pct, .. }, "z_tol_pct") => z_tol_pct.as_ref(),
            (ReqBody::Path { length_mm, .. }, "length_mm") => length_mm.as_ref(),
            (ReqBody::Path { vias_max, .. }, "vias_max") => vias_max.as_ref(),
            (ReqBody::Pair { z_diff_ohm, .. }, "z_diff_ohm") => z_diff_ohm.as_ref(),
            (ReqBody::Pair { z_tol_pct, .. }, "z_tol_pct") => z_tol_pct.as_ref(),
            (ReqBody::Pair { skew_ps, .. }, "skew_ps") => skew_ps.as_ref(),
            (ReqBody::Pair { uncoupled_mm, .. }, "uncoupled_mm") => uncoupled_mm.as_ref(),
            (ReqBody::Pair { gap_mm, .. }, "gap_mm") => gap_mm.as_ref(),
            (ReqBody::Pair { length_mm, .. }, "length_mm") => length_mm.as_ref(),
            (ReqBody::Pair { vias_max, .. }, "vias_max") => vias_max.as_ref(),
            (ReqBody::Bus { clock_hz, .. }, "clock_hz") => clock_hz.as_ref(),
            (ReqBody::Bus { skew_ps, .. }, "skew_ps") => skew_ps.as_ref(),
            (ReqBody::Bus { length_mm, .. }, "length_mm") => length_mm.as_ref(),
            (ReqBody::Loop { max_nh }, "max_nh") => max_nh.as_ref(),
            (ReqBody::Thermal { watts, .. }, "watts") => watts.as_ref(),
            (ReqBody::Thermal { rise_c, .. }, "rise_c") => rise_c.as_ref(),
            (ReqBody::KeepAway { mm }, "mm") => mm.as_ref(),
            (ReqBody::Isolation { volts, .. }, "volts") => volts.as_ref(),
            (ReqBody::Isolation { volts_rms, .. }, "volts_rms") => volts_rms.as_ref(),
            _ => None,
        }
    }
}

/// One requirement statement, as written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Requirement {
    /// `Statement(subject key)` (`Path(5V:L1.2>C_OUT1.1>J_OUT.1)`), with `#2`… when one subject is named by more
    /// than one statement of the same kind.
    pub id: String,
    pub subject: Subject,
    pub body: ReqBody,
    /// The statement's `source=`.
    pub cite: Option<String>,
    pub at: Span,
    pub trace: Vec<Span>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::num::{Source, Unit};

    #[test]
    fn every_number_field_is_reachable_by_name() {
        let n = |v: f64| Some(Num::new(v, Unit::Count, Source::Written { cite: None }));
        let path = ReqBody::Path {
            amps: n(1.0),
            draws: Vec::new(),
            temp_rise_c: n(2.0),
            vias: None,
            vias_max: n(3.0),
            layers: None,
            reference: None,
            z_se_ohm: n(4.0),
            z_tol_pct: n(5.0),
            length_mm: n(6.0),
            sense: false,
        };
        let got: Vec<&str> = path.numbers().iter().map(|(k, _)| *k).collect();
        assert_eq!(
            got,
            path.number_fields(),
            "a field number_fields lists and number() cannot reach is never source-checked"
        );
    }
}
