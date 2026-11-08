//! Current loops as conductors on the placement model, closed by `pcbc_physics::loop_measure::close` (the one function
//! verify closes a routed board's loops with: the plane's coverage screened, then `loop_inductance`), and the octile
//! length bound (docs/rust-architecture.md §18.4, §22.2).
//!
//! The model, stated in every record:
//! - a net step is an octile path between the two pad centres (a diagonal, then a straight run: 0/45/90 copper, §5d)
//!   on F.Cu at the fab's narrowest track (`track_min`): a wider route lays less inductance, so the narrowest is the
//!   conservative width;
//! - a part step is a straight bar between its two pad centres, as wide as the narrower pad across that line; the
//!   part's own inductance (a capacitor's ESL, an IC's package) is its datasheet's and is not counted;
//! - on the net a declared `Plane` reference carries (a ground under F.Cu), each end of the net step is a via of the
//!   fab profile's down to the plane, and the plane carries the return (image theory: the chain breaks on the plane);
//!   with no such plane the step is a surface path and the loop closes in free space;
//! - the plane holds copper inside the outline (the declared one while drafting, the final one in the record) and
//!   outside every keepout that bars a pour on its layer: where more than `loop_measure::DISPLACED_MAX` of the ideal
//!   return current falls past that, the number is withheld with the fact (`PlaneCover`).

use pcbc_model::fab::{FabProfile, StackItem};
use pcbc_model::layout::{mm, Nm};
use pcbc_model::layout::{Keepout, KeepoutWord, Rect};
use pcbc_physics::inductance::{Conductor, OutOfRange};
use pcbc_physics::loop_measure::{close, Chain, Cover, Side};
use std::collections::BTreeMap;

/// The placement model's fixed inputs, from the fab profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// F.Cu's thickness, mm.
    pub t: f64,
    /// The track a net step is modelled at: the fab's narrowest, mm.
    pub width: f64,
    /// The profile's via barrel at mid-wall: drill/2 + plating/2, mm.
    pub via_r: f64,
}

impl Model {
    /// None when the stack has no copper layer: nothing is modelled (the stage says so, `place.no_copper`; no
    /// thickness is assumed).
    pub fn of(fab: &FabProfile) -> Option<Model> {
        let t = fab.stack.iter().find_map(|s| match s {
            StackItem::Copper { thickness, .. } => Some(thickness.value),
            StackItem::Dielectric { .. } => None,
        })?;
        Some(Model {
            t,
            width: fab.limits.track_min.value,
            via_r: fab.via.drill.value / 2.0 + fab.limits.via_plating.value / 2.0,
        })
    }

    /// How the record states the model.
    pub fn text(&self) -> String {
        format!(
            "pcbc closed-form loop inductance (Hoer-Love, Campbell, image theory) on the placement model: octile net steps on F.Cu {:.4} mm wide (the fab's narrowest track) and {:.4} mm thick, part steps straight between pad centres (no ESL), vias of radius {:.4} mm to a declared plane",
            self.width, self.t, self.via_r
        )
    }
}

/// The height (mm) of an F.Cu track's centre above the top surface of `layer`'s copper, when `layer` lies below F.Cu.
pub fn height_over(fab: &FabProfile, layer: &str) -> Option<f64> {
    let mut seen_top = false;
    let mut t_top = 0.0;
    let mut acc = 0.0;
    for s in &fab.stack {
        match s {
            StackItem::Copper { layer: l, thickness } => {
                if !seen_top {
                    seen_top = true;
                    t_top = thickness.value;
                    if l == layer {
                        return None;
                    }
                    continue;
                }
                if l == layer {
                    return Some(acc + t_top / 2.0);
                }
                acc += thickness.value;
            }
            StackItem::Dielectric { thickness, .. } => {
                if seen_top {
                    acc += thickness.value;
                }
            }
        }
    }
    None
}

/// One step of a loop between two consecutive stations (frame nm).
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Through a net's copper; `plane` when the plane under F.Cu is this net's.
    Net { a: (Nm, Nm), b: (Nm, Nm), plane: bool, label: String },
    /// Through a part, `width` mm wide.
    Part { a: (Nm, Nm), b: (Nm, Nm), width: f64, label: String },
}

fn p(v: (Nm, Nm)) -> (f64, f64) {
    (mm(v.0), mm(v.1))
}

/// The octile path from a to b: a diagonal for the shorter axis, then the straight rest.
pub fn octile_points(a: (f64, f64), b: (f64, f64)) -> Vec<(f64, f64)> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let d = dx.abs().min(dy.abs());
    let mid = (a.0 + d * dx.signum(), a.1 + d * dy.signum());
    let mut pts = vec![a];
    if (mid.0 - a.0).abs() > 1e-9 || (mid.1 - a.1).abs() > 1e-9 {
        pts.push(mid);
    }
    if (b.0 - mid.0).abs() > 1e-9 || (b.1 - mid.1).abs() > 1e-9 {
        pts.push(b);
    }
    pts
}

/// The octile distance between two points (mm): the length of the shortest 0/45/90 path.
pub fn octile(a: (Nm, Nm), b: (Nm, Nm)) -> f64 {
    let (dx, dy) = ((mm(b.0) - mm(a.0)).abs(), (mm(b.1) - mm(a.1)).abs());
    dx.max(dy) + (std::f64::consts::SQRT_2 - 1.0) * dx.min(dy)
}

/// The loop's conductors in order, each with the step it comes from (`net LABEL`, `part LABEL`); `plane_z`: the F.Cu
/// track centre's height above the plane the loop breaks on.
pub fn conductors(model: &Model, steps: &[Step], plane_z: Option<f64>) -> Result<Vec<(Conductor, String)>, OutOfRange> {
    let z = plane_z.unwrap_or(model.t / 2.0);
    let mut out = Vec::new();
    for s in steps {
        match s {
            Step::Net { a, b, plane, label } => {
                let step = format!("net {label}");
                if *plane && plane_z.is_some() {
                    let (a, b) = (p(*a), p(*b));
                    out.push((Conductor::tube([a.0, a.1, z], [a.0, a.1, 0.0], model.via_r, &format!("{label} via down"))?, step.clone()));
                    out.push((Conductor::tube([b.0, b.1, 0.0], [b.0, b.1, z], model.via_r, &format!("{label} via up"))?, step));
                } else {
                    let pts = octile_points(p(*a), p(*b));
                    for w in pts.windows(2) {
                        out.push((Conductor::bar([w[0].0, w[0].1, z], [w[1].0, w[1].1, z], model.width, model.t, label)?, step.clone()));
                    }
                }
            }
            Step::Part { a, b, width, label } => {
                let (a, b) = (p(*a), p(*b));
                if (a.0 - b.0).abs() > 1e-9 || (a.1 - b.1).abs() > 1e-9 {
                    out.push((Conductor::bar([a.0, a.1, z], [b.0, b.1, z], *width, model.t, label)?, format!("part {label}")));
                }
            }
        }
    }
    Ok(out)
}

/// Where a declared plane has copper while placing: inside the outline (when one is known) and outside every keepout
/// that bars a pour on its layer (mm boxes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaneCover {
    pub outline: Option<(f64, f64, f64, f64)>,
    pub holes: Vec<(f64, f64, f64, f64)>,
}

impl PlaneCover {
    /// The plane on `layer` with the outline `outline` and the core's keepouts.
    pub fn of(layer: &str, outline: Option<Rect>, keepouts: &[Keepout]) -> PlaneCover {
        let b = |r: &Rect| (mm(r.x0), mm(r.y0), mm(r.x1), mm(r.y1));
        PlaneCover {
            outline: outline.as_ref().map(b),
            holes: keepouts
                .iter()
                .filter(|k| k.no.contains(&KeepoutWord::Copperpour) && (k.layers.is_empty() || k.layers.iter().any(|l| l == layer)))
                .map(|k| b(&k.rect))
                .collect(),
        }
    }
}

impl Cover for PlaneCover {
    fn plane(&self, x: f64, y: f64) -> bool {
        let inside = |r: &(f64, f64, f64, f64)| r.0 <= x && x <= r.2 && r.1 <= y && y <= r.3;
        self.outline.as_ref().is_none_or(inside) && !self.holes.iter().any(|h| h.0 < x && x < h.2 && h.1 < y && y < h.3)
    }

    /// The placement model crosses no plate pair.
    fn beyond(&self, _net: &str, _x: f64, _y: f64) -> bool {
        false
    }
}

/// The plane a loop's return steps onto: its net, its layer, the F.Cu track centre's height over it, its copper.
#[derive(Clone, Debug, PartialEq)]
pub struct Plane {
    pub net: String,
    pub layer: String,
    pub z: f64,
    pub cover: PlaneCover,
}

/// The loop's inductance (nH) on the model, or why it has none (a closed form out of its range, the plane's copper not
/// under the loop).
pub fn estimate(model: &Model, steps: &[Step], plane: Option<&Plane>) -> Result<f64, String> {
    let mut chain = Chain::default();
    for (c, step) in conductors(model, steps, plane.map(|p| p.z)).map_err(|e| e.0)? {
        chain.add(c, &step);
    }
    let side = match plane {
        Some(pl) => Side {
            plane: Some((pl.net.clone(), pl.layer.clone())),
            height: BTreeMap::from([("F.Cu".to_string(), pl.z)]),
            words: format!("{} plane on {}, {:.4} mm under F.Cu's centre", pl.net, pl.layer, pl.z),
            cavity: BTreeMap::new(),
        },
        None => Side {
            plane: None,
            height: BTreeMap::from([("F.Cu".to_string(), model.t / 2.0)]),
            words: "no plane: free space".into(),
            cavity: BTreeMap::new(),
        },
    };
    let cover = plane.map(|p| p.cover.clone()).unwrap_or_default();
    close(&chain, &side, &cover).map(|c| c.nh).map_err(|w| w.fact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcbc_model::layout::nm;
    use pcbc_physics::inductance::{segment_over_plane, tube_self};

    fn model() -> Model {
        Model { t: 0.035, width: 0.1, via_r: 0.159 }
    }

    /// A GND plane `z` under F.Cu's centre with copper everywhere.
    fn plane(z: f64) -> Plane {
        Plane { net: "GND".into(), layer: "In1.Cu".into(), z, cover: PlaneCover::default() }
    }

    #[test]
    fn an_octile_path_is_a_diagonal_then_a_straight_run() {
        assert_eq!(octile_points((0.0, 0.0), (3.0, 1.0)), vec![(0.0, 0.0), (1.0, 1.0), (3.0, 1.0)]);
        assert_eq!(octile_points((0.0, 0.0), (2.0, 0.0)), vec![(0.0, 0.0), (2.0, 0.0)]);
        assert!((octile((0, 0), (nm(3.0), nm(1.0))) - (2.0 + 2f64.sqrt())).abs() < 1e-12);
    }

    /// A straight decap loop over a plane: the track's own term plus the two vias (each half its doubled tube) plus
    /// their mutual terms, as the physics crate's own test sums it; and the plane lowers it well under free space.
    #[test]
    fn a_loop_over_its_plane_is_the_physics_crates_trace_and_two_vias() {
        let m = model();
        let h = 0.2279;
        // One net step on the plane's net (two vias) and one track: a, b 10 mm apart.
        let steps = vec![
            Step::Net { a: (0, 0), b: (nm(10.0), 0), plane: true, label: "gnd".into() },
            Step::Part { a: (nm(10.0), 0), b: (0, 0), width: 0.1, label: "track".into() },
        ];
        let cs = conductors(&m, &steps, Some(h)).unwrap();
        assert_eq!(cs.len(), 3);
        let nh = estimate(&m, &steps, Some(&plane(h))).unwrap();
        let vias = tube_self(2.0 * h, m.via_r).unwrap();
        assert!(nh > segment_over_plane(10.0, 0.1, 0.035, h).unwrap() + 0.9 * vias, "{nh}");
        let free = estimate(
            &m,
            &[
                Step::Net { a: (0, 0), b: (nm(10.0), 0), plane: false, label: "a".into() },
                Step::Part { a: (nm(10.0), 0), b: (nm(10.0), nm(1.0)), width: 0.1, label: "b".into() },
                Step::Net { a: (nm(10.0), nm(1.0)), b: (0, nm(1.0)), plane: false, label: "c".into() },
                Step::Part { a: (0, nm(1.0)), b: (0, 0), width: 0.1, label: "d".into() },
            ],
            None,
        )
        .unwrap();
        assert!(free > nh, "{free} {nh}");
    }

    /// A loop drawn farther apart is larger: the objective's direction.
    #[test]
    fn a_cap_farther_from_its_pin_has_a_larger_loop() {
        let m = model();
        let at = |d: f64| {
            let steps = vec![
                Step::Net { a: (0, 0), b: (nm(d), 0), plane: false, label: "rail".into() },
                Step::Part { a: (nm(d), 0), b: (nm(d), nm(1.0)), width: 0.5, label: "cap".into() },
                Step::Net { a: (nm(d), nm(1.0)), b: (0, nm(1.0)), plane: true, label: "gnd".into() },
                Step::Part { a: (0, nm(1.0)), b: (0, 0), width: 0.3, label: "ic".into() },
            ];
            estimate(&m, &steps, Some(&plane(0.2))).unwrap()
        };
        assert!(at(1.0) < at(2.0) && at(2.0) < at(4.0));
    }

    #[test]
    fn the_height_over_a_plane_reads_the_stack() {
        use pcbc_model::{Num, Source, Unit};
        let n = |v| Num::new(v, Unit::Mm, Source::Written { cite: None });
        let stack = vec![
            StackItem::Copper { layer: "F.Cu".into(), thickness: n(0.035) },
            StackItem::Dielectric { material: "pp".into(), thickness: n(0.2104), dk: n(4.4) },
            StackItem::Copper { layer: "In1.Cu".into(), thickness: n(0.0152) },
            StackItem::Dielectric { material: "core".into(), thickness: n(1.065), dk: n(4.6) },
            StackItem::Copper { layer: "B.Cu".into(), thickness: n(0.035) },
        ];
        let mut fab = crate::tests::fab_for_tests();
        fab.stack = stack;
        assert!((height_over(&fab, "In1.Cu").unwrap() - (0.2104 + 0.0175)).abs() < 1e-12);
        assert!((height_over(&fab, "B.Cu").unwrap() - (0.2104 + 0.0152 + 1.065 + 0.0175)).abs() < 1e-12);
        assert_eq!(height_over(&fab, "F.Cu"), None);
    }
}
