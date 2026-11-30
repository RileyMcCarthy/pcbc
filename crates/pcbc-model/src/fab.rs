//! The fab profile: the stack and the manufacturer's limits (direction §0.3 kind 2), each number with its citation.
//! Profiles are Starlark data (`@pcbc//fab/jlcpcb.star`), never code.

use crate::num::{Num, Source};
use crate::Span;
use serde::{Deserialize, Serialize};

/// One layer of a stack. Every number carries its source (the layer's own `source=`, else the profile's).
///
/// Externally tagged on purpose: `starlark` turns on serde_json's `arbitrary_precision` for the whole binary, and an
/// internally tagged enum holding a number cannot be read back under it (pinned by pcbc-lang's round-trip test).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackItem {
    Copper { layer: String, thickness: Num },
    Dielectric { material: String, thickness: Num, dk: Num },
}

/// The manufacturer's limits (direction §0.3 kind 2, §0.7: each cited to the fab's published capability, or recorded
/// as an owner preference with its reason). Every field is required in a profile: a profile that omits one is refused
/// when it loads, so no stage falls back to a default. All in mm except `silk_stroke_ratio`, a ratio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabLimits {
    /// Narrowest track.
    pub track_min: Num,
    /// Narrowest gap between two tracks of different nets.
    pub clearance_min: Num,
    /// Narrowest gap between a pad and a track of another net.
    pub pad_track_clearance: Num,
    /// Narrowest gap between two SMD pads of different nets.
    pub smd_pad_clearance: Num,
    /// Smallest via hole the fab drills, and the smallest via pad it plates around one.
    pub via_drill_min: Num,
    pub via_diameter_min: Num,
    /// Narrowest ring of a via pad around its hole.
    pub via_annular_min: Num,
    /// Narrowest ring of a plated through-hole pad around its hole.
    pub pth_annular_min: Num,
    /// Copper of another net to a via's hole, and to a plated through-hole's hole.
    pub via_hole_clearance: Num,
    pub pth_hole_clearance: Num,
    /// Hole edge to hole edge, between vias and between pad holes.
    pub via_hole_to_hole: Num,
    pub pad_hole_to_hole: Num,
    /// Copper to a routed board edge.
    pub edge_clearance: Num,
    pub mask_bridge_min: Num,
    pub pour_min: Num,
    pub silk_text: Num,
    pub silk_line: Num,
    pub silk_clearance: Num,
    /// A silk character's stroke over its height (the fab's preferred width-to-height ratio): with `silk_text` it sets
    /// the stroke of the smallest legible text. A ratio, not mm.
    pub silk_stroke_ratio: Num,
    /// How far a routed board edge may land from where it is drawn: ink nearer the drawn edge than this may be cut off.
    pub outline_tolerance: Num,
    /// Average plating in a hole: the barrel a via's current and heat run in.
    pub via_plating: Num,
    /// Copper of another net to a non-plated hole's edge (a mechanical hole, a connector's peg).
    pub npth_hole_clearance: Num,
}

impl FabLimits {
    /// The keyword names `Fab()` takes for the limits, in the struct's order.
    pub const FIELDS: [&'static str; 22] = [
        "track_min_mm",
        "clearance_min_mm",
        "pad_track_clearance_mm",
        "smd_pad_clearance_mm",
        "via_drill_min_mm",
        "via_diameter_min_mm",
        "via_annular_min_mm",
        "pth_annular_min_mm",
        "via_hole_clearance_mm",
        "pth_hole_clearance_mm",
        "via_hole_to_hole_mm",
        "pad_hole_to_hole_mm",
        "edge_clearance_mm",
        "mask_bridge_min_mm",
        "pour_min_mm",
        "silk_text_mm",
        "silk_line_mm",
        "silk_clearance_mm",
        "silk_stroke_ratio",
        "outline_tolerance_mm",
        "via_plating_mm",
        "npth_hole_clearance_mm",
    ];

    /// Every limit by its keyword name, in `FIELDS` order.
    pub fn all(&self) -> [(&'static str, &Num); 22] {
        let f = Self::FIELDS;
        [
            (f[0], &self.track_min),
            (f[1], &self.clearance_min),
            (f[2], &self.pad_track_clearance),
            (f[3], &self.smd_pad_clearance),
            (f[4], &self.via_drill_min),
            (f[5], &self.via_diameter_min),
            (f[6], &self.via_annular_min),
            (f[7], &self.pth_annular_min),
            (f[8], &self.via_hole_clearance),
            (f[9], &self.pth_hole_clearance),
            (f[10], &self.via_hole_to_hole),
            (f[11], &self.pad_hole_to_hole),
            (f[12], &self.edge_clearance),
            (f[13], &self.mask_bridge_min),
            (f[14], &self.pour_min),
            (f[15], &self.silk_text),
            (f[16], &self.silk_line),
            (f[17], &self.silk_clearance),
            (f[18], &self.silk_stroke_ratio),
            (f[19], &self.outline_tolerance),
            (f[20], &self.via_plating),
            (f[21], &self.npth_hole_clearance),
        ]
    }
}

/// The via a profile places (its drill and pad), cited: what a via count is derived for. Not a limit: the limits are
/// `via_drill_min`/`via_diameter_min`, and the profile's via must meet them (checked when the profile loads).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Via {
    pub drill: Num,
    pub diameter: Num,
}

/// Which standard sizes a current-carrying width (direction §0.4b, §0.7: a fab-profile setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WidthStandard {
    Ipc2221,
    Ipc2152,
    /// The larger width of the two.
    Max,
}

impl WidthStandard {
    pub fn parse(s: &str) -> Option<WidthStandard> {
        match s {
            "ipc2221" => Some(WidthStandard::Ipc2221),
            "ipc2152" => Some(WidthStandard::Ipc2152),
            "max" => Some(WidthStandard::Max),
            _ => None,
        }
    }
}

/// What an impedance row describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Structure {
    /// One track over its reference: `gap_mm` absent.
    Se,
    /// A coupled pair: `gap_mm` given.
    Diff,
}

/// A calibrated impedance geometry the fab publishes for this stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpedanceRow {
    pub structure: Structure,
    pub z_ohm: f64,
    pub width_mm: f64,
    pub gap_mm: Option<f64>,
    /// The dielectric between the track and its reference plane the row was solved over: the row holds only on
    /// outer copper whose reference is that far (JLC's rows are JITX's layer 0, the outer layer over its prepreg).
    pub ref_h_mm: f64,
    pub cite: String,
}

impl ImpedanceRow {
    /// Whether the row holds on outer copper whose reference plane is `h_mm` away.
    pub fn holds_over(&self, h_mm: f64) -> bool {
        (self.ref_h_mm - h_mm).abs() < 1e-6
    }
}

/// What the assembly service needs on every placed part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assembly {
    pub service: String,
    /// Every SMT part carries the service's part number (`lcsc=` for JLCPCB).
    pub requires_lcsc: bool,
    pub cite: String,
    /// The fiducials the service places by; None when the profile states none.
    #[serde(default)]
    pub fiducials: Option<FiducialRule>,
}

/// The fiducials an assembly service places by, from its own page: the copper dot and its mask opening across, how
/// many, and the least distance from a centre to the board edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FiducialRule {
    pub copper_mm: f64,
    pub mask_mm: f64,
    pub count_min: u32,
    pub edge_min_mm: f64,
    pub cite: String,
}

/// What the fab puts inside a via barrel, as IPC-4761 names it (`VII`: filled and capped, the only type a pad may sit
/// on), with where that came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViaFill {
    /// `none`, or an IPC-4761 type `I` … `VII`.
    pub ipc4761: String,
    pub source: Source,
}

impl ViaFill {
    /// Filled and capped (IPC-4761 Type VII): pad copper is continuous over the barrel.
    pub fn filled_and_capped(&self) -> bool {
        self.ipc4761 == "VII"
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabProfile {
    pub name: String,
    pub manufacturer: String,
    /// The fab's own code for the stack (`JLC04161H-7628`), when it has one.
    pub code: Option<String>,
    pub cite: String,
    pub stack: Vec<StackItem>,
    pub limits: FabLimits,
    /// The via this profile places.
    pub via: Via,
    /// What sizes a current-carrying width, and where that choice comes from.
    pub width_standard: WidthStandard,
    pub width_standard_source: Source,
    /// The calibration of the closed-form impedance to the fab's own solver (`z_bias * Z_bare`); None when the
    /// profile has no calibration (the closed form alone, and the impedance verdict says so).
    pub z_bias_se: Option<Num>,
    pub z_bias_diff: Option<Num>,
    pub rows: Vec<ImpedanceRow>,
    pub via_fill: Option<ViaFill>,
    pub assembly: Option<Assembly>,
    /// The least angle between two consecutive legs of one track (direction §0.7: a fab-profile setting; absent from a
    /// profile, the owner's 90°, written there).
    #[serde(default = "FabProfile::owner_min_bend")]
    pub min_bend: Num,
    pub defined_at: Span,
}

impl FabProfile {
    /// The owner's minimum bend (direction §0.7, 2026-10-27): 90°, used where a profile states none.
    pub fn owner_min_bend() -> Num {
        Num::new(
            90.0,
            crate::num::Unit::Deg,
            Source::Owner {
                cite: "docs/direction.md §0.7, 2026-10-27: the minimum bend between consecutive segments of one track is a fab-profile setting, default 90°".into(),
            },
        )
    }

    pub fn copper_layers(&self) -> Vec<&str> {
        self.stack
            .iter()
            .filter_map(|s| match s {
                StackItem::Copper { layer, .. } => Some(layer.as_str()),
                StackItem::Dielectric { .. } => None,
            })
            .collect()
    }

    /// The profile's published differential row at `z_ohm` (its width and gap), when it publishes one.
    pub fn diff_row(&self, z_ohm: f64) -> Option<&ImpedanceRow> {
        self.rows
            .iter()
            .find(|r| r.structure == Structure::Diff && r.gap_mm.is_some() && (r.z_ohm - z_ohm).abs() < 1e-9)
    }

    pub fn layer_count(&self) -> usize {
        self.copper_layers().len()
    }

    /// Every number of the profile that carries a source, by name: the limits, the via, the stack's thicknesses and
    /// permittivities, and the calibration.
    pub fn numbers(&self) -> Vec<(String, &Num)> {
        let mut out: Vec<(String, &Num)> = self.limits.all().iter().map(|(k, n)| (k.to_string(), *n)).collect();
        out.push(("via_drill_mm".into(), &self.via.drill));
        out.push(("via_diameter_mm".into(), &self.via.diameter));
        for item in &self.stack {
            match item {
                StackItem::Copper { layer, thickness } => out.push((format!("{layer} thickness_mm"), thickness)),
                StackItem::Dielectric { material, thickness, dk } => {
                    out.push((format!("{material} thickness_mm"), thickness));
                    out.push((format!("{material} dk"), dk));
                }
            }
        }
        if let Some(b) = &self.z_bias_se {
            out.push(("z_bias_se".into(), b));
        }
        if let Some(b) = &self.z_bias_diff {
            out.push(("z_bias_diff".into(), b));
        }
        out
    }
}
