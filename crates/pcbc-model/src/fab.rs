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

/// The manufacturer's limits. Every field is required in a profile: a profile that omits one is refused when it
/// loads, so no stage falls back to a default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabLimits {
    pub track_min: Num,
    pub clearance_min: Num,
    pub via_drill: Num,
    pub via_diameter: Num,
    pub annular_min: Num,
    pub hole_clearance: Num,
    pub hole_to_hole: Num,
    pub edge_clearance: Num,
    pub mask_bridge_min: Num,
    pub pour_min: Num,
    pub silk_text: Num,
    pub silk_line: Num,
    pub silk_clearance: Num,
    pub via_plating: Num,
}

impl FabLimits {
    /// The keyword names `Fab()` takes for the limits, all in mm.
    pub const FIELDS: [&'static str; 14] = [
        "track_min_mm",
        "clearance_min_mm",
        "via_drill_mm",
        "via_diameter_mm",
        "annular_min_mm",
        "hole_clearance_mm",
        "hole_to_hole_mm",
        "edge_clearance_mm",
        "mask_bridge_min_mm",
        "pour_min_mm",
        "silk_text_mm",
        "silk_line_mm",
        "silk_clearance_mm",
        "via_plating_mm",
    ];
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
    pub cite: String,
}

/// What the assembly service needs on every placed part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Assembly {
    pub service: String,
    /// Every SMT part carries the service's part number (`lcsc=` for JLCPCB).
    pub requires_lcsc: bool,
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
    /// The calibration of the closed-form impedance to the fab's own solver (`z_bias * Z_bare`); None when the
    /// profile has no calibration (the closed form alone, and the impedance verdict says so).
    pub z_bias_se: Option<Num>,
    pub z_bias_diff: Option<Num>,
    pub rows: Vec<ImpedanceRow>,
    pub via_fill: Option<ViaFill>,
    pub assembly: Option<Assembly>,
    pub defined_at: Span,
}

impl FabProfile {
    pub fn copper_layers(&self) -> Vec<&str> {
        self.stack
            .iter()
            .filter_map(|s| match s {
                StackItem::Copper { layer, .. } => Some(layer.as_str()),
                StackItem::Dielectric { .. } => None,
            })
            .collect()
    }

    pub fn layer_count(&self) -> usize {
        self.copper_layers().len()
    }
}
