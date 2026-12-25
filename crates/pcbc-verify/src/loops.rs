//! V7 (docs/rust-architecture.md §25.8): a `Loop`'s inductance on a model's board. The read board (its pads as
//! placed, its tracks, arcs and vias, and its fills: the saved ones, or KiCad's refill once the arbiter has refilled
//! them) becomes `pcbc_physics::loop_measure`'s board, and the loop is measured there: each net step the shortest route
//! through its copper on the loop's side of the plane, each part step a bar between pad centres, the number withheld
//! past `DISPLACED_MAX` of displaced return. The measure is an upper bound (measured +12 to +19 % against openEMS), so
//! its interval is [L / 1.19, L] (§25.7).

use pcbc_judge::Judge;
use pcbc_kicad::KicadBoard;
use pcbc_model::layout::mm;
use pcbc_model::{Design, PadRef, StackItem};
use pcbc_physics::loop_measure::{self, Copper, LoopMeasure, PadGeom, Shape, Stack, StepKind, Zone};

/// The loop measure's stated overestimate against openEMS: at most +19 % (docs/inductance.md), so the true inductance
/// lies in [L / 1.19, L].
pub const UPPER_BOUND_FACTOR: f64 = 1.19;

fn pt(p: (i64, i64)) -> (f64, f64) {
    (mm(p.0), mm(p.1))
}

/// The fab profile's stack, as the loop measure reads it.
pub fn stack(design: &Design) -> Option<Stack> {
    let b = design.board.as_ref()?;
    let items = b
        .fab
        .stack
        .iter()
        .map(|i| match i {
            StackItem::Copper { layer, thickness } => loop_measure::Layer::Copper { name: layer.clone(), t: thickness.value },
            StackItem::Dielectric { thickness, .. } => loop_measure::Layer::Dielectric { t: thickness.value },
        })
        .collect();
    Some(Stack { items, via_plating: b.fab.limits.via_plating.value })
}

/// The read board as the loop measure holds it: the pads as the scene placed them, every track, arc and via, and every
/// fill of a copper zone with a net. A via or through-hole pad of another net passing a plane is held as copper out to
/// its land plus the least clearance a filled zone of the board was poured with (the zones' own number, else the fab's
/// floor).
pub fn board(design: &Design, j: &Judge, k: &KicadBoard) -> Option<loop_measure::Board> {
    let stack = stack(design)?;
    let mut copper = Vec::new();
    for t in &k.tracks {
        let Some(net) = t.net.clone().filter(|n| !n.is_empty()) else { continue };
        let width = mm(t.width);
        copper.push(match t.mid {
            Some(m) => Copper::Arc { net, layer: t.layer.clone(), a: pt(t.start), mid: pt(m), b: pt(t.end), width },
            None => Copper::Seg { net, layer: t.layer.clone(), a: pt(t.start), b: pt(t.end), width },
        });
    }
    for v in &k.vias {
        let Some(net) = v.net.clone().filter(|n| !n.is_empty()) else { continue };
        copper.push(Copper::Via { net, at: pt(v.at), size: mm(v.size), drill: mm(v.drill), from: v.layers.0.clone(), to: v.layers.1.clone() });
    }
    let pads = j
        .scene
        .board
        .pads
        .iter()
        .map(|p| PadGeom {
            reference: p.reference.clone(),
            number: p.number.clone(),
            net: p.net.clone().unwrap_or_default(),
            at: pt(p.at),
            copper: p.copper.iter().map(|c| Shape { pts: c.pts.clone(), r: c.r }).collect(),
            hole: p.hole.as_ref().map(|h| h.size.0.min(h.size.1) / 2.0),
            layers: p.layers.iter().cloned().collect(),
        })
        .collect();
    let mut zones = Vec::new();
    let mut clearance: Option<i64> = None;
    for z in k.zones.iter().filter(|z| z.rule_area.is_none() && z.filled) {
        let Some(net) = z.net.clone().filter(|n| !n.is_empty()) else { continue };
        if let Some(c) = z.clearance {
            clearance = Some(clearance.map_or(c, |x| x.min(c)));
        }
        for i in &z.fills {
            zones.push(Zone { net: net.clone(), layer: i.layer.clone(), polys: vec![i.pts.iter().map(|p| pt(*p)).collect()] });
        }
    }
    let antipad = clearance.map_or_else(|| design.board.as_ref().map_or(0.0, |b| b.fab.limits.clearance_min.value), mm);
    Some(loop_measure::Board::new(stack, copper, pads, zones, antipad))
}

/// A Loop's stations as the board's pads, and the step between each and the next: through one net where the two pads
/// share it, else through the part they share. None when a station names no pad of the board (parity's fact).
pub fn stations(design: &Design, j: &Judge, pads: &[PadRef]) -> Option<(Vec<String>, Vec<StepKind>)> {
    let ids: Vec<String> = pads.iter().map(|p| design.station_pads(p).into_iter().next()).collect::<Option<_>>()?;
    let net_of = |id: &str| j.scene.board.pads.iter().find(|p| p.name() == id).map(|p| (p.reference.clone(), p.net.clone()));
    let mut steps = Vec::new();
    for (i, a) in ids.iter().enumerate() {
        let b = &ids[(i + 1) % ids.len()];
        let ((ra, na), (rb, nb)) = (net_of(a)?, net_of(b)?);
        steps.push(match (na, nb) {
            (Some(x), Some(y)) if x == y && !x.is_empty() => StepKind::Net(x),
            _ if ra == rb => StepKind::Part(ra),
            _ => return None,
        });
    }
    Some((ids, steps))
}

/// The read board as the loop measure holds it, built once for every Loop and route judged on it (its routes and
/// plane cover are cached inside it).
pub struct Loops<'a> {
    design: &'a Design,
    j: &'a Judge,
    k: &'a KicadBoard,
    board: std::cell::OnceCell<Option<loop_measure::Board>>,
}

impl<'a> Loops<'a> {
    /// The board is built when a first Loop or route is measured on it.
    pub fn new(design: &'a Design, j: &'a Judge, k: &'a KicadBoard) -> Loops<'a> {
        Loops { design, j, k, board: std::cell::OnceCell::new() }
    }

    /// Measure one Loop; None when a station names no pad of the board or the profile has no stack.
    pub fn measure(&self, name: &str, pads: &[PadRef]) -> Option<LoopMeasure> {
        let (ids, steps) = stations(self.design, self.j, pads)?;
        let b = self.board.get_or_init(|| board(self.design, self.j, self.k)).as_ref()?;
        Some(loop_measure::measure(b, name, &ids, &steps, None))
    }
}

/// Measure one Loop on the read board.
pub fn measure(design: &Design, j: &Judge, k: &KicadBoard, name: &str, pads: &[PadRef]) -> Option<LoopMeasure> {
    Loops::new(design, j, k).measure(name, pads)
}
