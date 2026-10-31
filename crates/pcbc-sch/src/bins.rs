//! Grid bins: which boxes or points lie near a query, in time that follows the neighbours, not the sheet. Every pair
//! test the score and the writer make goes through one, so nothing in the sheet stage compares all pairs (the layout's
//! own index is `occ`).

use crate::geom::{near, rect, Pt, Rect, Seg};
use std::collections::HashMap;

/// A bin's side: four of the schematic's 1.27 mm grid steps (the layout's occupancy grid, `occ`, uses these cells).
pub const CELL: f64 = 4.0 * pcbc_model::sch::GRID_MM;

/// The cells a box covers.
pub fn cells(r: &Rect) -> impl Iterator<Item = (i64, i64)> {
    // A box touching a bin's edge is in both bins.
    let lo = |v: f64| ((v - 0.01) / CELL).floor() as i64;
    let hi = |v: f64| ((v + 0.01) / CELL).floor() as i64;
    let (x0, x1, y0, y1) = (lo(r.x0), hi(r.x1), lo(r.y0), hi(r.y1));
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

/// Boxes by the bins they cover; ids are the order they were added.
#[derive(Default)]
pub struct Bins {
    map: HashMap<(i64, i64), Vec<usize>>,
}

impl Bins {
    pub fn of(rects: impl IntoIterator<Item = Rect>) -> Bins {
        let mut b = Bins::default();
        for (i, r) in rects.into_iter().enumerate() {
            b.insert(i, &r);
        }
        b
    }

    pub fn insert(&mut self, id: usize, r: &Rect) {
        for c in cells(r) {
            self.map.entry(c).or_default().push(id);
        }
    }

    /// The ids whose box shares a bin with `r`, ascending, each once: every box that meets `r` is among them.
    pub fn near(&self, r: &Rect) -> Vec<usize> {
        let mut ids: Vec<usize> = cells(r).filter_map(|c| self.map.get(&c)).flatten().copied().collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// The ways that meet at a point of the sheet: a wire ending there is one, a wire passing through two, a pin's end or
/// a power symbol's pin one each. A junction belongs where three or more meet, and only there.
pub struct Meets<'a> {
    wires: &'a [(Seg, u32)],
    wire_bins: Bins,
    pins: Bins,
    pin_pts: &'a [Pt],
    powers: Bins,
    power_pts: &'a [Pt],
}

fn dot(p: Pt) -> Rect {
    rect(p.0, p.1, p.0, p.1)
}

impl<'a> Meets<'a> {
    pub fn new(wires: &'a [(Seg, u32)], pins: &'a [Pt], powers: &'a [Pt]) -> Meets<'a> {
        Meets {
            wires,
            wire_bins: Bins::of(wires.iter().map(|(w, _)| w.bounds())),
            pins: Bins::of(pins.iter().map(|&p| dot(p))),
            pin_pts: pins,
            powers: Bins::of(powers.iter().map(|&p| dot(p))),
            power_pts: powers,
        }
    }

    pub fn ways(&self, p: Pt) -> usize {
        let d = dot(p);
        let mut ways = 0;
        for i in self.wire_bins.near(&d) {
            let w = &self.wires[i].0;
            if near(w.a, p) || near(w.b, p) {
                ways += 1;
            } else if w.interior(p) {
                ways += 2;
            }
        }
        ways += self.pins.near(&d).into_iter().filter(|&i| near(self.pin_pts[i], p)).count();
        ways += self.powers.near(&d).into_iter().filter(|&i| near(self.power_pts[i], p)).count();
        ways
    }
}

/// The longest distance between two of `pts`: the convex hull's vertices compared (Andrew's monotone chain), so a
/// net of many labels costs its hull, not its square.
pub fn diameter(pts: &[Pt]) -> f64 {
    let mut p: Vec<Pt> = pts.to_vec();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup_by(|a, b| near(*a, *b));
    if p.len() < 2 {
        return 0.0;
    }
    let cross = |o: Pt, a: Pt, b: Pt| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<Pt> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &Pt>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    let mut best: f64 = 0.0;
    for (i, a) in hull.iter().enumerate() {
        for b in &hull[i + 1..] {
            best = best.max((a.0 - b.0).hypot(a.1 - b.1));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_near_every_box_it_meets_and_touches() {
        let b = Bins::of([rect(0.0, 0.0, 5.08, 5.08), rect(5.08, 0.0, 6.0, 1.0), rect(40.0, 40.0, 41.0, 41.0)]);
        assert_eq!(b.near(&rect(0.0, 0.0, 5.08, 5.08)), vec![0, 1]);
        assert_eq!(b.near(&rect(39.0, 39.0, 40.0, 40.0)), vec![2]);
    }

    #[test]
    fn the_diameter_is_the_farthest_pair() {
        let pts: Vec<Pt> = (0..50).map(|i| ((i as f64 * 0.7).sin() * 10.0, (i as f64 * 1.3).cos() * 7.0)).collect();
        let mut brute: f64 = 0.0;
        for a in &pts {
            for b in &pts {
                brute = brute.max((a.0 - b.0).hypot(a.1 - b.1));
            }
        }
        assert!((diameter(&pts) - brute).abs() < 1e-9);
        assert_eq!(diameter(&[(1.0, 1.0)]), 0.0);
        assert!((diameter(&[(0.0, 0.0), (3.0, 4.0), (1.5, 2.0)]) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn three_ways_meet_at_a_tee() {
        let wires = [(Seg::new((0.0, 0.0), (10.16, 0.0)), 0), (Seg::new((5.08, 0.0), (5.08, 5.08)), 0)];
        let m = Meets::new(&wires, &[], &[]);
        assert_eq!(m.ways((5.08, 0.0)), 3);
        assert_eq!(m.ways((0.0, 0.0)), 1);
        let m = Meets::new(&wires, &[(0.0, 0.0)], &[(5.08, 5.08)]);
        assert_eq!(m.ways((0.0, 0.0)), 2);
        assert_eq!(m.ways((5.08, 5.08)), 2);
    }
}
