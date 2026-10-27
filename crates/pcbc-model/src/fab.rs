//! The fab profile: the stack and the manufacturer's limits (direction §0.3 kind 2), each number with its citation.
//! Profiles are Starlark data (`@pcbc//fab/jlcpcb.star`), never code.

use crate::num::Num;
use crate::Span;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StackItem {
    Copper { layer: String, thickness_mm: f64 },
    Dielectric { material: String, thickness_mm: f64, dk: f64 },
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

/// A calibrated impedance geometry the fab publishes for this stack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpedanceRow {
    /// `se` or `diff`.
    pub structure: String,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FabProfile {
    pub name: String,
    pub manufacturer: String,
    /// The fab's own code for the stack (`JLC04161H-7628`), when it has one.
    pub code: Option<String>,
    pub cite: String,
    pub stack: Vec<StackItem>,
    pub limits: FabLimits,
    /// The calibration of the closed-form impedance to the fab's own solver (`z_bias * Z_bare`).
    pub z_bias_se: Num,
    pub z_bias_diff: Num,
    pub rows: Vec<ImpedanceRow>,
    pub via_fill: Option<String>,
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
