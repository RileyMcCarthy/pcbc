//! The placed board as the copper judge reads it (docs/rust-architecture.md §24.1): every placed pad in the frame with
//! its net, pin, layers, copper and hole, the keepouts and the outline. The place stage writes it from its own scene
//! (`pcbc-place`), so the two stages judge one board; it is plain data, cached between runs by the stage.

use crate::geom::Convex;
use crate::layout::{Keepout, Nm, Rect};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A pad's hole on the board: its centre and size (mm, in the frame), its turn (degrees counter-clockwise), and whether
/// it is plated.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacedHole {
    pub at: (f64, f64),
    pub size: (f64, f64),
    pub angle: f64,
    pub plated: bool,
}

/// One placed pad.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacedPad {
    pub reference: String,
    pub number: String,
    /// The symbol pin it lands, when one does.
    pub pin: Option<String>,
    /// The net it is on (the design's name); None: no net.
    pub net: Option<String>,
    /// Its centre in the frame, nm.
    pub at: (Nm, Nm),
    /// Its axes' turn in the frame: the pad's own angle plus its footprint's, degrees counter-clockwise (KiCad's sense,
    /// y down).
    pub angle: f64,
    /// The copper layers it is on.
    pub layers: Vec<String>,
    /// Its copper in the frame, mm, as convex pieces (§3.1's `Convex`); empty for a hole with no copper.
    pub copper: Vec<Convex>,
    /// The pieces are the copper exactly (else a superset).
    pub exact: bool,
    pub hole: Option<PlacedHole>,
}

impl PlacedPad {
    /// `REF.PAD`.
    pub fn name(&self) -> String {
        format!("{}.{}", self.reference, self.number)
    }
}

/// The placed board.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlacedBoard {
    /// The fab profile's copper layers, top to bottom.
    pub copper_layers: Vec<String>,
    pub outline: Option<Rect>,
    pub pads: Vec<PlacedPad>,
    pub keepouts: Vec<Keepout>,
    /// The name KiCad's netlist of the sheet gives each net (`/LED`), by the design's name.
    pub net_names: BTreeMap<String, String>,
}

impl PlacedBoard {
    /// KiCad's name for a net.
    pub fn kicad_net(&self, net: &str) -> String {
        self.net_names.get(net).cloned().unwrap_or_else(|| net.to_string())
    }
}

/// The copper layers a footprint's layer word names on a board with `copper` (top to bottom): `*.Cu` every one,
/// `F&B.Cu` the outer two, a layer by its name.
pub fn copper_of(words: &[String], copper: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in words {
        let add: Vec<String> = match w.as_str() {
            "*.Cu" => copper.to_vec(),
            "F&B.Cu" => [copper.first(), copper.last()].into_iter().flatten().cloned().collect(),
            l if copper.iter().any(|c| c == l) => vec![l.to_string()],
            _ => Vec::new(),
        };
        for l in add {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    // In the stack's order.
    out.sort_by_key(|l| copper.iter().position(|c| c == l));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_words_expand_on_the_stack() {
        let cu: Vec<String> = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"].iter().map(|s| s.to_string()).collect();
        let w = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(copper_of(&w(&["*.Cu", "*.Mask"]), &cu), cu);
        assert_eq!(copper_of(&w(&["F&B.Cu"]), &cu), w(&["F.Cu", "B.Cu"]));
        assert_eq!(copper_of(&w(&["F.Mask", "F.Cu", "F.Paste"]), &cu), w(&["F.Cu"]));
        assert_eq!(copper_of(&w(&["B.Cu"]), &w(&["F.Cu", "B.Cu"])), w(&["B.Cu"]));
    }
}
