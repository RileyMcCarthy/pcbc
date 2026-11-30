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
    Net {
        net: String,
    },
    Rail {
        net: String,
    },
    Path {
        net: String,
        stations: Vec<PadRef>,
    },
    Pair {
        p: String,
        n: String,
    },
    Bus {
        nets: Vec<String>,
    },
    Loop {
        pads: Vec<PadRef>,
    },
    Pad {
        pad: PadRef,
    },
    NetToNet {
        victim: String,
        aggressor: String,
    },
    Domains {
        a: Vec<String>,
        b: Vec<String>,
    },
    Grounds {
        a: String,
        b: String,
    },
    Part {
        reference: String,
    },
    Library {
        part: String,
    },
    File {
        path: String,
    },
    /// A requirement statement that did not bind or build: its subject is not known, and it is the spec's.
    Spec {
        statement: String,
    },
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
            Subject::Spec { statement } => statement.clone(),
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
        /// The highest voltage the node reaches against its ground, signed (DC, or an AC or switching peak). On a
        /// signal or switch net it overrides the voltage derived from the parts that drive it (direction §0.7); a
        /// supply's voltage is its `Rail()`'s.
        volts: Option<Num>,
        rise_ps: Option<Num>,
        pf_max: Option<Num>,
        span_mm: Option<Num>,
        noise_mv: Option<Num>,
    },
    Rail {
        /// The rail's nominal voltage, signed (direction §0.7: every rail declares its voltage).
        nominal: Option<Num>,
        tol_pct: Option<Num>,
        /// A peak the rail reaches above its nominal plus tolerance (an AC line, a rail that rings); its magnitude.
        peak: Option<Num>,
        /// Allowed ripple, peak to peak: a steady-state quantity (the PDN's AC sweep judges it).
        ripple_mv: Option<Num>,
        /// The rail's allowed one-sided excursion while `step_a` arrives in `step_ns` (the transient V = L di/dt spends):
        /// the decoupling-loop budget derives from it.
        transient_mv: Option<Num>,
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
        /// Layers whose impedance pcbc has no closed form for, on which the line may run all the same: each requires
        /// the openEMS check at validation (owner, 2026-10-31).
        em_layers: Option<Vec<String>>,
        reference: Option<String>,
        z_se_ohm: Option<Num>,
        /// The single-ended impedance's band.
        z_tol_pct: Option<Num>,
        length_mm: Option<Num>,
        /// A Kelvin path: it meets its net only inside its first station's pad.
        sense: bool,
    },
    Pair {
        z_diff_ohm: Option<Num>,
        z_tol_pct: Option<Num>,
        skew_ps: Option<Num>,
        uncoupled_mm: Option<Num>,
        gap_mm: Option<Num>,
        layers: Option<Vec<String>>,
        /// As a Path's: layers with no closed form, opted into, each requiring openEMS at validation.
        em_layers: Option<Vec<String>>,
        reference: Option<String>,
        length_mm: Option<Num>,
        vias_max: Option<Num>,
    },
    Bus {
        clock_hz: Option<Num>,
        skew_ps: Option<Num>,
        length_mm: Option<Num>,
    },
    Loop {
        max_nh: Option<Num>,
    },
    /// Heat out of one land: what it must carry and the limit it is judged against, never how (owner, 2026-10-31: the
    /// via array is a layout choice).
    Thermal {
        watts: Option<Num>,
        /// The land's temperature rise allowed over the board's ambient.
        rise_c: Option<Num>,
        /// The junction temperature allowed: with `Board(ambient_c=)`, a rise.
        tj_max_c: Option<Num>,
    },
    KeepAway {
        mm: Option<Num>,
    },
    /// A datasheet layout rule on one part: what may not run under it (docs/rust-architecture.md §25.8 V9). The region is
    /// the part's body (`body`, the datasheet's package outline) less its own pads, or a region of its own (`region`, an
    /// antenna's keep-out); both are polygons in the part's footprint frame, mm, cited by the statement's `source=`.
    Under {
        /// The nets whose copper may not run there; None: every net.
        nets: Option<Vec<String>>,
        /// Declared Loops (by their pads in order, the Loop's key) whose routes may not run there.
        routes: Vec<Vec<PadRef>>,
        /// The copper layers the rule holds on; None: every copper layer.
        layers: Option<Vec<String>>,
        body: Option<Vec<(f64, f64)>>,
        region: Option<Vec<(f64, f64)>>,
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
            ReqBody::Under { .. } => "Under",
            ReqBody::Isolation { .. } => "Isolation",
        }
    }

    /// The numeric fields this statement takes, in the order it lists them.
    pub fn number_fields(&self) -> &'static [&'static str] {
        match self {
            ReqBody::NetReq { .. } => &["volts", "rise_ps", "pf_max", "span_mm", "noise_mv"],
            ReqBody::Rail { .. } => &["nominal", "tol_pct", "peak", "ripple_mv", "transient_mv", "step_a", "step_ns"],
            ReqBody::Path { .. } => &["amps", "temp_rise_c", "z_se_ohm", "z_tol_pct", "length_mm", "vias_max"],
            ReqBody::Pair { .. } => {
                &["z_diff_ohm", "z_tol_pct", "skew_ps", "uncoupled_mm", "gap_mm", "length_mm", "vias_max"]
            }
            ReqBody::Bus { .. } => &["clock_hz", "skew_ps", "length_mm"],
            ReqBody::Loop { .. } => &["max_nh"],
            ReqBody::Thermal { .. } => &["watts", "rise_c", "tj_max_c"],
            ReqBody::KeepAway { .. } => &["mm"],
            ReqBody::Under { .. } => &[],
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
            (ReqBody::NetReq { rise_ps, .. }, "rise_ps") => rise_ps.as_ref(),
            (ReqBody::NetReq { pf_max, .. }, "pf_max") => pf_max.as_ref(),
            (ReqBody::NetReq { span_mm, .. }, "span_mm") => span_mm.as_ref(),
            (ReqBody::NetReq { noise_mv, .. }, "noise_mv") => noise_mv.as_ref(),
            (ReqBody::Rail { nominal, .. }, "nominal") => nominal.as_ref(),
            (ReqBody::Rail { tol_pct, .. }, "tol_pct") => tol_pct.as_ref(),
            (ReqBody::Rail { peak, .. }, "peak") => peak.as_ref(),
            (ReqBody::Rail { ripple_mv, .. }, "ripple_mv") => ripple_mv.as_ref(),
            (ReqBody::Rail { transient_mv, .. }, "transient_mv") => transient_mv.as_ref(),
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
            (ReqBody::Thermal { tj_max_c, .. }, "tj_max_c") => tj_max_c.as_ref(),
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
    /// Other statements of the same kind on the same subject, merged into this one (their ids and lines): one home
    /// per property, so two lines that give different fields of one Pair state one requirement (`merged`).
    #[serde(default)]
    pub merges: Vec<(String, Span)>,
}

impl Requirement {
    /// The statement as written, the name its id starts with: `Net` in a physics file where the body is a NetReq's.
    pub fn statement(&self) -> &str {
        self.id.split_once('(').map_or(self.id.as_str(), |(s, _)| s)
    }

    /// Every id this requirement answers for: its own and those merged into it.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.id.as_str()).chain(self.merges.iter().map(|(id, _)| id.as_str()))
    }
}

impl ReqBody {
    /// This body with every field it leaves out taken from `other` (of the same statement); a field both give keeps
    /// this one's (the conflict is `spec.conflict`'s, reported on the lines).
    pub fn merged(&self, other: &ReqBody) -> ReqBody {
        fn or<T: Clone>(a: &Option<T>, b: &Option<T>) -> Option<T> {
            a.clone().or_else(|| b.clone())
        }
        match (self, other) {
            (
                ReqBody::NetReq { volts, rise_ps, pf_max, span_mm, noise_mv },
                ReqBody::NetReq { volts: v2, rise_ps: r2, pf_max: p2, span_mm: s2, noise_mv: n2 },
            ) => ReqBody::NetReq {
                volts: or(volts, v2),
                rise_ps: or(rise_ps, r2),
                pf_max: or(pf_max, p2),
                span_mm: or(span_mm, s2),
                noise_mv: or(noise_mv, n2),
            },
            (
                ReqBody::Rail { nominal, tol_pct, peak, ripple_mv, transient_mv, step_a, step_ns },
                ReqBody::Rail { nominal: a, tol_pct: b, peak: c, ripple_mv: d, transient_mv: g, step_a: e, step_ns: f },
            ) => ReqBody::Rail {
                nominal: or(nominal, a),
                tol_pct: or(tol_pct, b),
                peak: or(peak, c),
                ripple_mv: or(ripple_mv, d),
                transient_mv: or(transient_mv, g),
                step_a: or(step_a, e),
                step_ns: or(step_ns, f),
            },
            (
                ReqBody::Pair {
                    z_diff_ohm,
                    z_tol_pct,
                    skew_ps,
                    uncoupled_mm,
                    gap_mm,
                    layers,
                    em_layers,
                    reference,
                    length_mm,
                    vias_max,
                },
                ReqBody::Pair {
                    z_diff_ohm: a,
                    z_tol_pct: b,
                    skew_ps: c,
                    uncoupled_mm: d,
                    gap_mm: e,
                    layers: f,
                    em_layers: em,
                    reference: g,
                    length_mm: h,
                    vias_max: i,
                },
            ) => ReqBody::Pair {
                z_diff_ohm: or(z_diff_ohm, a),
                z_tol_pct: or(z_tol_pct, b),
                skew_ps: or(skew_ps, c),
                uncoupled_mm: or(uncoupled_mm, d),
                gap_mm: or(gap_mm, e),
                layers: or(layers, f),
                em_layers: or(em_layers, em),
                reference: or(reference, g),
                length_mm: or(length_mm, h),
                vias_max: or(vias_max, i),
            },
            (ReqBody::Bus { clock_hz, skew_ps, length_mm }, ReqBody::Bus { clock_hz: a, skew_ps: b, length_mm: c }) => {
                ReqBody::Bus { clock_hz: or(clock_hz, a), skew_ps: or(skew_ps, b), length_mm: or(length_mm, c) }
            }
            (ReqBody::Loop { max_nh }, ReqBody::Loop { max_nh: a }) => ReqBody::Loop { max_nh: or(max_nh, a) },
            (ReqBody::Thermal { watts, rise_c, tj_max_c }, ReqBody::Thermal { watts: a, rise_c: b, tj_max_c: c }) => {
                ReqBody::Thermal { watts: or(watts, a), rise_c: or(rise_c, b), tj_max_c: or(tj_max_c, c) }
            }
            (ReqBody::KeepAway { mm }, ReqBody::KeepAway { mm: a }) => ReqBody::KeepAway { mm: or(mm, a) },
            (
                ReqBody::Isolation { volts, volts_rms, insulation },
                ReqBody::Isolation { volts: a, volts_rms: b, insulation: c },
            ) => ReqBody::Isolation { volts: or(volts, a), volts_rms: or(volts_rms, b), insulation: or(insulation, c) },
            // A Path names its stations: two Paths on one subject are two copper runs the paths rules judge
            // (`path.link_twice`), never merged; two Unders on one part are two rules, each its own region; and
            // statements of two kinds never share a key.
            _ => self.clone(),
        }
    }
}

/// The spec with every group of statements of one kind on one subject merged into its first (one home per property:
/// `Pair(p, n, **usb2_hs)` and `Pair(p, n, skew_ps=…)` state one pair). Paths are never merged: two Paths on one
/// subject are two copper runs; nor are Unders: two on one part are two regions.
pub fn merged(spec: &[Requirement]) -> Vec<Requirement> {
    let mut out: Vec<Requirement> = Vec::new();
    let mut at: std::collections::BTreeMap<(String, &'static str), usize> = std::collections::BTreeMap::new();
    for r in spec {
        let key = (r.subject.key(), r.body.statement());
        match at.get(&key) {
            Some(&i) if !matches!(r.body, ReqBody::Path { .. } | ReqBody::Under { .. }) => {
                let first = &mut out[i];
                first.body = first.body.merged(&r.body);
                first.merges.push((r.id.clone(), r.at.clone()));
            }
            _ => {
                at.insert(key, out.len());
                out.push(r.clone());
            }
        }
    }
    out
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
            em_layers: None,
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
