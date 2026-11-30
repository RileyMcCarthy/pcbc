//! The placed board as the copper judge reads it (`pcbc_model::placed::PlacedBoard`, docs/rust-architecture.md §24.1):
//! every placed pad in the frame with its net, layers, copper and hole, written from the place stage's own scene so
//! the two stages judge one board.

use crate::scene::Scene;
use pcbc_model::geom::Convex;
use pcbc_model::layout::{mm, Pose, Rect};
use pcbc_model::placed::{copper_of, PlacedBoard, PlacedHole, PlacedPad};
use pcbc_model::{Design, Pad};
use std::collections::BTreeMap;

/// A footprint-frame point (mm) at `pose`.
fn world(pose: &Pose, p: (f64, f64)) -> (f64, f64) {
    let (x, y) = pose.turn.apply_mm(p);
    (x + mm(pose.at.0), y + mm(pose.at.1))
}

/// One library pad placed at `pose`.
fn placed_pad(reference: &str, pad: &Pad, net: Option<String>, pin: Option<String>, pose: &Pose, copper: &[String]) -> PlacedPad {
    let npth = pad.kind == "np_thru_hole";
    let words: Vec<String> = if pad.layers.is_empty() && pad.kind == "smd" { vec!["F.Cu".into()] } else { pad.layers.clone() };
    let layers = if npth { Vec::new() } else { copper_of(&words, copper) };
    let pieces: Vec<Convex> = if npth {
        Vec::new()
    } else {
        pad.copper.iter().map(|c| Convex::new(c.pts.iter().map(|p| world(pose, *p)).collect(), c.r)).collect()
    };
    let hole = pad.drill.as_ref().map(|d| {
        // The offset turns with the pad, then the footprint.
        let centre = Convex::new(vec![d.offset], 0.0).placed(pad.angle, pad.at).pts[0];
        PlacedHole {
            at: world(pose, centre),
            size: d.size,
            angle: (pad.angle + f64::from(pose.turn.degrees())).rem_euclid(360.0),
            plated: !npth,
        }
    });
    let at = pose.place((pcbc_model::layout::nm(pad.at.0), pcbc_model::layout::nm(pad.at.1)));
    PlacedPad {
        reference: reference.to_string(),
        number: pad.number.clone(),
        pin,
        net,
        at,
        angle: (pad.angle + f64::from(pose.turn.degrees())).rem_euclid(360.0),
        layers,
        copper: pieces,
        exact: pad.exact,
        hole,
    }
}

/// The placed board: every placed part's and fiducial's pads, the keepouts, the outline.
pub fn board(design: &Design, scene: &Scene, outline: Option<Rect>, net_names: &BTreeMap<String, String>) -> PlacedBoard {
    let copper: Vec<String> =
        design.board.as_ref().map(|b| b.fab.copper_layers().into_iter().map(str::to_string).collect()).unwrap_or_default();
    let mut pads = Vec::new();
    for (i, f) in scene.feet.iter().enumerate() {
        let Some(pose) = scene.poses[i].filter(|_| scene.placed[i]) else { continue };
        let lib: Vec<Pad> = match design.library.iter().find(|p| p.key == f.part) {
            Some(part) => part.pads.clone(),
            // A fiducial: its land's own pads.
            None => pcbc_kicad::read_footprint_pads(&f.text).unwrap_or_default(),
        };
        for (k, pad) in lib.iter().enumerate() {
            let fp = f.pads.get(k);
            pads.push(placed_pad(
                &f.reference,
                pad,
                fp.and_then(|p| p.net.clone()),
                fp.and_then(|p| p.pin.clone()),
                &pose,
                &copper,
            ));
        }
    }
    PlacedBoard { copper_layers: copper, outline, pads, keepouts: scene.keepouts.clone(), net_names: net_names.clone() }
}
