//! V10 (docs/rust-architecture.md §25.8): the board's hygiene that no requirement names.
//!
//! - **Grid** (owner preference, direction §5d): every footprint's origin on the 0.05 mm grid and its rotation a quarter
//!   turn (`hygiene.grid`).
//! - **Fiducials** (the fab's assembly service, when the profile names one with a fiducial rule): at least its count,
//!   each a copper dot with its mask opening on the side the parts are assembled on (the front, unless every part with
//!   pads stands on the back), each its copper dot and mask opening across, each at least its edge distance from the
//!   board edge, read strictly
//!   (§25.20 question 13): the distance is the mask opening's edge's, so the centre stands the opening's radius further
//!   in (`hygiene.fiducial`).
//! - Track angles, the bend and pad entry are the judge's (`judge.angle`, `judge.bend`, `judge.entry`); silk is KiCad's
//!   DRC on the arbiter's copy (its silk and text checks are errors, §25.9.3).

use pcbc_geom::Shape;
use pcbc_judge::Judge;
use pcbc_kicad::pcb::{KFootprint, PadShape, Side};
use pcbc_kicad::KicadBoard;
use pcbc_model::layout::{mm, Nm, GRID_NM as GRID};
use pcbc_model::{Design, Fact};

/// A footprint that is a fiducial: its library or reference says so, or its one pad carries KiCad's fiducial property.
pub fn is_fiducial(f: &KFootprint) -> bool {
    f.lib_id.to_lowercase().contains("fiducial")
        || f.reference.starts_with("FID")
        || f.pads.iter().any(|p| p.fab_property.as_deref().is_some_and(|x| x.contains("fiducial")))
}

/// The distance from a point to the board's edge (the outline's centre lines), mm; None with no outline.
pub fn edge_distance(j: &Judge, c: (Nm, Nm)) -> Option<f64> {
    let o = j.scene.board.outline.as_ref()?;
    let p = Shape::point(c, 0);
    o.edges.iter().flat_map(|e| e.shapes.iter()).map(|s| (p.gap(s) + s.r as f64) / 1e6).reduce(f64::min)
}

/// The hygiene facts of a board.
pub fn facts(design: &Design, j: &Judge, k: &KicadBoard) -> Vec<Fact> {
    let mut out = Vec::new();
    for f in &k.footprints {
        let off = f.at.0 % GRID != 0 || f.at.1 % GRID != 0;
        let turned = f.angle.quarter().is_none();
        if off || turned {
            out.push(
                Fact::error(
                    "hygiene.grid",
                    format!(
                        "{} stands at ({}, {}) turned {}°: {}",
                        f.reference,
                        mm(f.at.0),
                        mm(f.at.1),
                        f.angle,
                        [off.then_some("off the 0.05 mm grid"), turned.then_some("not a quarter turn")].into_iter().flatten().collect::<Vec<_>>().join(" and ")
                    ),
                )
                .items([f.reference.clone()]),
            );
        }
    }
    let Some(rule) = design.board.as_ref().and_then(|b| b.fab.assembly.as_ref()).and_then(|a| a.fiducials.as_ref()) else { return out };
    let fids: Vec<&KFootprint> = k.footprints.iter().filter(|f| is_fiducial(f)).collect();
    let cite = &rule.cite;
    // The count stands on the board, the thing that is short: a fiducial added or removed changes its number, not what
    // it is about (the baseline keys a fact by what it stands on).
    if (fids.len() as u32) < rule.count_min {
        let found = if fids.is_empty() { String::new() } else { format!(" ({})", fids.iter().map(|f| f.reference.as_str()).collect::<Vec<_>>().join(", ")) };
        out.push(
            Fact::error(
                "hygiene.fiducial",
                format!("{} has {} fiducial(s){found}; the assembly service places by at least {} ({cite})", k.file, fids.len(), rule.count_min),
            )
            .items([k.file.clone()]),
        );
    }
    let back = k.footprints.iter().filter(|f| !is_fiducial(f) && !f.pads.is_empty()).all(|f| f.side == Side::Back) && k.footprints.iter().any(|f| !is_fiducial(f) && !f.pads.is_empty());
    let (cu, mask_layer) = if back { ("B.Cu", "B.Mask") } else { ("F.Cu", "F.Mask") };
    for f in fids {
        let Some(p) = f.pads.first() else {
            out.push(Fact::error("hygiene.fiducial", format!("{}: it has no pad, so no copper dot ({cite})", f.reference)).items([f.reference.clone()]));
            continue;
        };
        let copper = mm(p.geom.size.0.min(p.geom.size.1));
        let round = p.geom.shape == PadShape::Circle;
        let margin = k.mask_margin(f, p);
        let mask = copper + 2.0 * mm(margin);
        let mut wrong = Vec::new();
        let on = |l: &str| p.geom.layers.iter().any(|x| x == l || (x.starts_with("*.") && l.ends_with(&x[1..])) || (x.starts_with("F&B.") && l.ends_with(&x[3..])));
        if !on(cu) || !on(mask_layer) {
            wrong.push(format!("its pad is no copper dot with its mask opening on {cu} and {mask_layer}, the side the parts are assembled on (its layers: {})", p.geom.layers.join(", ")));
        }
        if !round || (copper - rule.copper_mm).abs() > 1e-9 {
            wrong.push(format!("its copper is {copper} mm {} against a {} mm dot", if round { "across" } else { "(not round)" }, rule.copper_mm));
        }
        if (mask - rule.mask_mm).abs() > 1e-9 {
            wrong.push(format!("its mask opening is {mask:.3} mm against {} mm", rule.mask_mm));
        }
        match edge_distance(j, p.board_at) {
            Some(d) if d - rule.mask_mm / 2.0 < rule.edge_min_mm - 1e-9 => wrong.push(format!(
                "its centre is {d:.3} mm from the board edge, so its mask opening's edge {:.3} mm, under {} mm (read from the opening's edge: §25.20 question 13)",
                d - rule.mask_mm / 2.0,
                rule.edge_min_mm
            )),
            None => wrong.push("the board has no outline to measure it from".into()),
            Some(_) => {}
        }
        if !wrong.is_empty() {
            out.push(Fact::error("hygiene.fiducial", format!("{}: {} ({cite})", f.reference, wrong.join("; "))).items([f.reference.clone()]));
        }
    }
    out
}
