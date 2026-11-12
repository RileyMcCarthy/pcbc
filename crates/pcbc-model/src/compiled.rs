//! The compiled record (docs/rust-architecture.md §2 `pcbc-compile`): every number the later stages need, derived from
//! the declared physics and the fab profile, each with the formula, the citation and every input it was computed
//! from. A number that cannot be derived is `NotDerived`, naming the missing input; it is never filled in.
//!
//! Enums holding numbers are externally tagged (serde's default), for the reason `spec.rs` gives, and spelled in
//! snake_case like every other word of the JSON (`{"derived": {…}}`, `{"not_derived": {…}}`).

use crate::fab::WidthStandard;
use crate::num::{Source, Unit};
use crate::verdict::Status;
use serde::{Deserialize, Serialize};

/// One input of a derivation: its value and where it came from (a requirement's field and source, a fab-profile
/// number and its citation, an owner preference, or another derived number).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub name: String,
    pub value: f64,
    pub unit: Unit,
    pub from: String,
}

impl Input {
    pub fn new(name: &str, value: f64, unit: Unit, from: impl Into<String>) -> Self {
        Input { name: name.to_string(), value, unit, from: from.into() }
    }
}

/// A number compile derived: its value, the formula (with the method's citation) and every input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Derived {
    pub value: f64,
    pub unit: Unit,
    /// The method, named and cited (`IPC-2221B eq. 6-2, external curve`).
    pub formula: String,
    pub inputs: Vec<Input>,
    /// What a reader must know to use the number: a fit extrapolated past its chart, an assumption the board files do
    /// not settle, a calibration that is absent.
    pub notes: Vec<String>,
}

impl Derived {
    pub fn new(value: f64, unit: Unit, formula: impl Into<String>, inputs: Vec<Input>) -> Self {
        Derived { value, unit, formula: formula.into(), inputs, notes: Vec::new() }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// This number as an input of another derivation.
    pub fn as_input(&self, name: &str) -> Input {
        Input::new(name, self.value, self.unit, format!("derived: {}", self.formula))
    }
}

/// A derived number, or why it is not: the missing inputs, named as the statement and keyword that would give them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Derived(Derived),
    NotDerived { missing: Vec<String>, reason: String },
}

impl Outcome {
    pub fn missing(missing: &[&str], reason: impl Into<String>) -> Self {
        Outcome::NotDerived { missing: missing.iter().map(|s| s.to_string()).collect(), reason: reason.into() }
    }

    pub fn derived(&self) -> Option<&Derived> {
        match self {
            Outcome::Derived(d) => Some(d),
            Outcome::NotDerived { .. } => None,
        }
    }
}

/// Where a net's voltage comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoltageBasis {
    /// A `Ground()`: the 0 V its domain is measured from.
    Ground,
    /// A supply's `Rail(nominal=, tol_pct=, peak=)`.
    Rail,
    /// `NetReq(volts=)` written on the net.
    Declared,
    /// From the supplies of the parts that drive it (direction §0.7).
    Derived,
    /// Nothing gives it.
    Unknown,
}

impl std::fmt::Display for VoltageBasis {
    /// The JSON's word (`derived`), so the text output and the JSON spell it one way.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            VoltageBasis::Ground => "ground",
            VoltageBasis::Rail => "rail",
            VoltageBasis::Declared => "declared",
            VoltageBasis::Derived => "derived",
            VoltageBasis::Unknown => "unknown",
        })
    }
}

/// The voltage range a net reaches against the board's ground, 0 V included (a board is also off), and how it was
/// found. Spacing between two nets is sized from the largest difference their ranges allow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NetVoltage {
    pub net: String,
    pub basis: VoltageBasis,
    /// Volts, lo <= 0 <= hi; None when unknown. An upper bound: the hull of the net's sources (or a resistive
    /// divider's tolerance corners), counting pins whose symbol does not say whether they drive at their part's
    /// supplies. Spacing is sized from it.
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// A range the net surely reaches: a fixed net's own; a resistive divider's at its tolerance corners least in its
    /// favour; or, for a net with one source and nothing that sinks DC between, that source's. A rating fails only on
    /// it; None when no such number is known.
    pub certain: Option<(f64, f64)>,
    /// The ground the range is measured from, on a board whose grounds are not all tied (None on a board with one).
    pub ground: Option<String>,
    /// The derivation in words: the rail and its tolerance, or the parts and rails it was derived through.
    pub how: String,
    pub inputs: Vec<Input>,
}

/// The clearance between every net of `a` and every net of `b` (two voltage classes; `a == b` for nets of one class),
/// from the voltage between them: IPC-2221C Table 6-1, never under the fab's own minimum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clearance {
    pub a: Vec<String>,
    pub b: Vec<String>,
    /// The largest voltage the two ranges allow between a net of `a` and a net of `b`.
    pub volts: Outcome,
    /// On inner copper (column B1); None on a board with no inner layers.
    pub internal: Option<Outcome>,
    /// On outer copper (column B2, B3 or B5 by the board's altitude and coating).
    pub external: Outcome,
}

/// One copper layer's width for a link: the width its current needs, the width its impedance needs, and the width that
/// governs (the larger of those and the fab's narrowest track; an impedance width is exact, so a current that needs
/// more than it is a fact).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerWidth {
    pub layer: String,
    /// The width the link's current needs; None only when the link carries no current (the Path has no `amps=`). A
    /// current whose width is not derived (no `temp_rise_c=`) is `NotDerived`, naming the missing input.
    pub current: Option<Outcome>,
    /// The width the Path's `z_se_ohm=` needs on this layer; None when it states no impedance.
    pub impedance: Option<Outcome>,
    /// The width that governs; None only when neither a current nor an impedance asks for one. When one does and it
    /// is not derived, this is `NotDerived` with the same missing input.
    pub width: Option<Outcome>,
}

/// One link of a Path (two consecutive stations), or one lead of a multi-pad end station's tee.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledLink {
    pub from: String,
    pub to: String,
    /// A tee lead: one pad of a multi-pad station to the tee point (direction §5b, "the tee").
    pub lead: bool,
    /// The link's current; None when the Path states none.
    pub amps: Option<Outcome>,
    pub layers: Vec<LayerWidth>,
    /// One via's current at the path's temperature rise, and how many of the profile's vias a layer change of this
    /// link needs.
    pub via_amps: Option<Derived>,
    pub vias_per_change: Option<Derived>,
    /// Where one via of the profile's does not carry the current: the drill of the one larger via that does (owner,
    /// 2026-10-31: a profile places its base-price via; a larger via only where the current needs it). Layout chooses
    /// between this and `vias_per_change`.
    pub one_via_drill: Option<Derived>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledPath {
    pub req: String,
    pub net: String,
    /// The layer the path's net is poured on: the pour is its copper, and no width is derived.
    pub pour: Option<String>,
    pub links: Vec<CompiledLink>,
}

/// An impedance-controlled line on one layer: a Path's single-ended or a Pair's differential geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledLine {
    pub req: String,
    pub layer: String,
    /// The plane net it is referenced to, and that plane's layer.
    pub reference: Option<(String, String)>,
    /// `microstrip`, `stripline` or `coupled microstrip`.
    pub structure: String,
    pub z_target: f64,
    pub width: Outcome,
    /// A pair's gap, as written.
    pub gap_mm: Option<f64>,
    /// The widths at the edges of the impedance band (`z_tol_pct=`): the narrower at the high impedance.
    pub band: Option<(f64, f64)>,
    /// A layer pcbc has no closed form for, opted into with `em_layers=`: its width is layout's, and validation must
    /// run openEMS on it (owner, 2026-10-31).
    pub em_check: bool,
    /// A Pair's ways to its impedance on this layer, one per structure that holds one (docs/rust-architecture.md
    /// §25.8.2): what layout may draw for verify to call the pair in its band.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<PairCandidate>,
}

/// One structure's way to a Pair's impedance: its geometry at the least gaps the fab and the nets' voltages allow,
/// inside the structure's validity, at or above the fab's narrowest track, and its interval inside the band.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairCandidate {
    pub structure: String,
    pub w_mm: f64,
    pub gap_mm: f64,
    /// The coplanar ground's gap beside each member, when the structure has one.
    pub side_mm: Option<f64>,
    pub z_ohm: f64,
    /// The impedance's interval at that geometry, by the structure's known answers.
    pub interval: (f64, f64),
    /// The widths at the band's two ends (the narrower at the high impedance), when both are inside the validity.
    pub band: Option<(f64, f64)>,
    /// The structure's validity and the source of its interval.
    pub validity: String,
}

/// A skew budget as a length: time × the slowest propagation velocity a line on the allowed layers can have. The length
/// bounds the skew of members that share one velocity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledTiming {
    pub req: String,
    pub skew_ps: f64,
    pub length: Outcome,
    /// The members share one velocity by construction (a Pair: coupled, one layer at a time, one cross-section), so the
    /// length is the whole budget. False for a Bus: its members may differ in velocity, and verify judges its skew as
    /// time.
    pub one_velocity: bool,
}

/// One rating of one placed part against the circuit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RatingCheck {
    pub reference: String,
    /// `volts_max`, `pin_volts_max[VIN]`, `amps_max`, `watts_max`.
    pub rating: String,
    pub limit: f64,
    pub unit: Unit,
    pub value: Outcome,
    pub status: Status,
}

/// Two pads of one placed part on different nets: the gap between their copper and the spacing the voltage between
/// their nets asks of component leads (IPC-2221C Table 6-1, A6 coated, A7/A8 uncoated by altitude).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinGap {
    /// The pins, as the part's symbol names them, and the pads.
    pub pins: (String, String),
    pub pads: (String, String),
    pub nets: (String, String),
    /// mm between the two pads' copper; a lower bound when `exact` is false (a pad drawn as a superset).
    pub gap_mm: f64,
    pub exact: bool,
    pub required: Derived,
}

/// A placed part's own pins against the voltages between them (owner, 2026-10-31: the component-lead columns apply
/// between a part's own pins; a part whose pins are too close for the voltage is an error naming them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinSpacing {
    pub reference: String,
    /// Pad pairs on two nets whose spacing was derived and judged.
    pub judged: usize,
    /// The judged pair with the least margin (gap less spacing).
    pub tightest: Option<PinGap>,
    /// Pairs whose gap is under the spacing (each named by `part.pin_spacing`), or, on a pad drawn as a superset,
    /// whose lower bound is (`part.pin_spacing_bound`).
    pub short: Vec<PinGap>,
    /// Pairs whose spacing is not derived, with why (a net's voltage, an altitude: their own facts stop the build).
    pub not_judged: Vec<String>,
    /// Each pair of nets two of its pads are on, with the spacing derived for it (the largest of its pad pairs).
    #[serde(default)]
    pub net_pairs: Vec<(String, String, Derived)>,
}

/// A rail's decoupling-loop budget: the inductance a loop between the rail and its return may have so a load step of
/// `step_a` within `step_ns` moves the rail by no more than `transient_mv` (V = L di/dt, so L <= dV dt / dI).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompiledRail {
    pub req: String,
    pub net: String,
    pub loop_max_nh: Outcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Compiled {
    pub width_standard: WidthStandard,
    pub width_standard_source: Source,
    pub nets: Vec<NetVoltage>,
    pub clearances: Vec<Clearance>,
    pub paths: Vec<CompiledPath>,
    pub lines: Vec<CompiledLine>,
    pub timing: Vec<CompiledTiming>,
    pub ratings: Vec<RatingCheck>,
    pub pin_spacing: Vec<PinSpacing>,
    /// Every rail's decoupling-loop budget.
    #[serde(default)]
    pub rails: Vec<CompiledRail>,
}
