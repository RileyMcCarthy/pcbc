//! A region as KiCad saves one: rings of points on integer nanometres, read even-odd (docs/rust-architecture.md §25.5).
//! A saved zone fill is one ring, its holes joined to the outside by zero-width cuts; a rule area or an outline with a
//! cutout is several rings. Every edge is indexed (`Bins`), so a question about a shape reads the few edges near it,
//! not the thousands a fill has. Every predicate is exact in `i128`, as in `exact`.

use crate::exact::{Pt, Shape};
use crate::Bins;
use pcbc_model::layout::{Nm, Rect};
use std::cmp::Ordering;

/// A region: rings of points (each closed back to its first point), inside where a ray crosses its edges an odd
/// number of times, or on an edge.
#[derive(Clone, Debug)]
pub struct Polygon {
    rings: Vec<Vec<Pt>>,
    /// Every edge (ring, index of its first point), by its box.
    edges: Bins,
    refs: Vec<(usize, usize)>,
    bbox: Rect,
}

/// The index's bin for a region's edges: 1 mm, near a track's width (an engine parameter: a query returns exactly
/// the edges whose boxes meet it, whatever the bin).
const EDGE_CELL: Nm = 1_000_000;

impl Polygon {
    /// The region of `rings`; a ring of fewer than three points bounds nothing and is dropped.
    pub fn new(rings: Vec<Vec<Pt>>) -> Polygon {
        let rings: Vec<Vec<Pt>> = rings.into_iter().filter(|r| r.len() >= 3).collect();
        let mut edges = Bins::with_cell(EDGE_CELL);
        let mut refs = Vec::new();
        let mut bbox: Option<Rect> = None;
        for (k, ring) in rings.iter().enumerate() {
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                let r = Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
                edges.insert(refs.len(), r);
                refs.push((k, i));
                bbox = Some(bbox.map_or(r, |x| x.union(&r)));
            }
        }
        Polygon { rings, edges, refs, bbox: bbox.unwrap_or(Rect::new(0, 0, 0, 0)) }
    }

    pub fn rings(&self) -> &[Vec<Pt>] {
        &self.rings
    }

    pub fn bbox(&self) -> Rect {
        self.bbox
    }

    fn edge(&self, k: usize) -> (Pt, Pt) {
        let (r, i) = self.refs[k];
        let ring = &self.rings[r];
        (ring[i], ring[(i + 1) % ring.len()])
    }

    /// The edges whose boxes meet `r`, as segments.
    pub fn edges_in(&self, r: &Rect) -> Vec<(Pt, Pt)> {
        self.edges_near(r).collect()
    }

    /// The edges whose boxes meet `r`, as segments.
    fn edges_near(&self, r: &Rect) -> impl Iterator<Item = (Pt, Pt)> + '_ {
        self.edges.touching(r).into_iter().map(|(k, _)| self.edge(k))
    }

    /// `p` lies inside the region or on one of its edges.
    pub fn contains(&self, p: Pt) -> bool {
        let at = Rect::new(p.0, p.1, p.0, p.1);
        if self.edges_near(&at).any(|(a, b)| Shape::seg(a, b, 0).contains(p)) {
            return true;
        }
        if !self.bbox.contains(&at) {
            return false;
        }
        // A ray from p towards +x: an edge counts when it spans p's y half-open (a < y <= b, either way round) and
        // crosses to the right of p, decided exactly.
        let mut inside = false;
        for ring in &self.rings {
            for i in 0..ring.len() {
                let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
                if (a.1 > p.1) == (b.1 > p.1) {
                    continue;
                }
                // The crossing's x exceeds p.x: (b.x − a.x)(p.y − a.y) / (b.y − a.y) > p.x − a.x.
                let lhs = i128::from(b.0 - a.0) * i128::from(p.1 - a.1);
                let rhs = i128::from(p.0 - a.0) * i128::from(b.1 - a.1);
                if (b.1 > a.1 && lhs > rhs) || (b.1 < a.1 && lhs < rhs) {
                    inside = !inside;
                }
            }
        }
        inside
    }

    /// The gap between the region and a shape against `c`: `Less` when the shape reaches within `c` of the region
    /// (a point of its core inside counts, at any `c`), `Equal` when its nearest edge is exactly `c` away.
    pub fn gap_cmp(&self, s: &Shape, c: Nm) -> Ordering {
        if s.core.points().first().is_some_and(|p| self.contains(*p)) {
            return Ordering::Less;
        }
        let mut best = Ordering::Greater;
        for (a, b) in self.edges_near(&s.bbox().grown(c)) {
            match Shape::seg(a, b, 0).gap_cmp(s, c) {
                Ordering::Less => return Ordering::Less,
                Ordering::Equal => best = Ordering::Equal,
                Ordering::Greater => {}
            }
        }
        best
    }

    /// The shape lies wholly inside the region: a point of its core inside, and no boundary edge reaching it (exact).
    /// An edge written twice, once each way, is no boundary: it is the cut KiCad fractures a hole into its ring by,
    /// copper on both sides.
    pub fn holds(&self, s: &Shape) -> bool {
        if !s.core.points().first().is_some_and(|p| self.contains(*p)) {
            return false;
        }
        let near: Vec<(Pt, Pt)> = self.edges_near(&s.bbox().grown(1)).collect();
        let written: std::collections::BTreeSet<(Pt, Pt)> = near.iter().copied().collect();
        near.iter().filter(|(a, b)| !written.contains(&(*b, *a))).all(|(a, b)| Shape::seg(*a, *b, 0).gap_cmp(s, 0) == Ordering::Greater)
    }

    /// The shape's copper and the region share a point: an edge touches it, or its core lies inside.
    pub fn touches(&self, s: &Shape) -> bool {
        self.gap_cmp(s, 0) != Ordering::Greater
    }

    /// The gap between the region and a shape, nm, as a report (0 when they share a point; infinite for a region of no
    /// edge). An edge at gap g has a point within g of the shape's box, so its own box meets that box grown by g: the
    /// search grows the shape's box from one bin until it meets an edge, then reads every edge within that edge's gap.
    pub fn gap(&self, s: &Shape) -> f64 {
        if self.refs.is_empty() {
            return f64::INFINITY;
        }
        if self.touches(s) {
            return 0.0;
        }
        let around = s.bbox();
        let least = |by: Nm| self.edges_near(&around.grown(by)).map(|(a, b)| Shape::seg(a, b, 0).gap(s)).fold(f64::INFINITY, f64::min);
        let mut by = EDGE_CELL;
        let mut bound = least(by);
        while bound.is_infinite() {
            by = by.saturating_mul(2);
            bound = least(by);
        }
        // One nanometre past the bound's ceiling holds the float's rounding of an exact distance.
        least(bound.ceil() as Nm + 1)
    }

    /// Two regions share a point: two edges meet, or a point of one lies in the other.
    pub fn touches_region(&self, o: &Polygon) -> bool {
        if self.bbox.intersection(&o.bbox).is_none() {
            return false;
        }
        let first = |p: &Polygon| p.rings.first().and_then(|r| r.first()).copied();
        if first(self).is_some_and(|p| o.contains(p)) || first(o).is_some_and(|p| self.contains(p)) {
            return true;
        }
        (0..self.refs.len()).map(|k| self.edge(k)).any(|(a, b)| o.touches(&Shape::seg(a, b, 0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 10 × 10 square with a 4 × 4 hole in its middle, written as KiCad fractures it: one ring, the hole reached by
    /// a zero-width cut from the outer edge.
    fn fractured() -> Polygon {
        Polygon::new(vec![vec![
            (0, 0),
            (10, 0),
            (10, 10),
            (5, 10),
            (5, 7),
            (7, 7),
            (7, 3),
            (3, 3),
            (3, 7),
            (5, 7),
            (5, 10),
            (0, 10),
        ]])
    }

    #[test]
    fn even_odd_reads_a_fractured_ring_with_its_hole() {
        let p = fractured();
        assert!(p.contains((1, 1)));
        assert!(!p.contains((5, 5)), "the hole is no copper");
        assert!(p.contains((5, 9)), "the cut lies in copper");
        assert!(p.contains((3, 5)), "an edge is the region's");
        assert!(!p.contains((11, 5)));
        assert!(!p.contains((-1, 0)));
    }

    /// A track under a pour is held by it only wholly inside: across the hole's edge, touching an edge, or in the hole
    /// it is not.
    #[test]
    fn a_region_holds_a_shape_only_wholly_inside() {
        let p = fractured();
        assert!(p.holds(&Shape::seg((1, 1), (1, 2), 0)));
        assert!(p.holds(&Shape::seg((1, 2), (2, 2), 0)));
        assert!(p.holds(&Shape::point((8, 8), 1)));
        assert!(!p.holds(&Shape::seg((1, 2), (2, 2), 1)), "its sweep reaches x = 0, the outer edge");
        assert!(!p.holds(&Shape::seg((1, 1), (2, 1), 1)), "its sweep reaches y = 0, the outer edge");
        assert!(!p.holds(&Shape::seg((1, 5), (6, 5), 0)), "it crosses into the hole");
        assert!(!p.holds(&Shape::point((5, 5), 1)), "in the hole");
        assert!(!p.holds(&Shape::seg((9, 1), (12, 1), 0)), "it leaves the region");
        assert!(p.holds(&Shape::seg((4, 9), (6, 9), 0)), "it lies across the cut, which is copper on both sides");
    }

    #[test]
    fn rings_read_even_odd_together() {
        let p = Polygon::new(vec![vec![(0, 0), (10, 0), (10, 10), (0, 10)], vec![(3, 3), (7, 3), (7, 7), (3, 7)]]);
        assert!(p.contains((1, 1)) && !p.contains((5, 5)));
    }

    #[test]
    fn a_shape_in_the_hole_has_its_exact_gap() {
        let p = fractured();
        // A point swept by 1 at the hole's centre: 2 from each hole edge less its radius, so its gap is 1.
        let s = Shape::point((5, 5), 1);
        assert_eq!(p.gap_cmp(&s, 1), Ordering::Equal);
        assert_eq!(p.gap_cmp(&s, 2), Ordering::Less);
        assert_eq!(p.gap_cmp(&s, 0), Ordering::Greater);
        assert!(!p.touches(&s));
        assert_eq!(p.gap(&s), 1.0);
        // Grown to 2 it touches the hole's edges.
        assert!(p.touches(&Shape::point((5, 5), 2)));
        // Wholly inside the copper, far from every edge: it touches (its core is inside).
        assert!(p.touches(&Shape::point((1, 1), 0)));
    }

    /// The gap reads only the edges near the shape and equals the least gap over every edge: a 4000-edge ring (a fill's
    /// size) probed by points and segments inside it, beside it and far from it.
    #[test]
    fn a_gap_is_the_least_over_every_edge() {
        let n = 4000;
        let ring: Vec<Pt> = (0..n)
            .map(|i| {
                let t = std::f64::consts::TAU * i as f64 / n as f64;
                let r = 20_000_000.0 + 3_000_000.0 * (5.0 * t).sin();
                ((r * t.cos()).round() as Nm, (r * t.sin()).round() as Nm)
            })
            .collect();
        let p = Polygon::new(vec![ring]);
        let every = |s: &Shape| (0..p.refs.len()).map(|k| p.edge(k)).map(|(a, b)| Shape::seg(a, b, 0).gap(s)).fold(f64::INFINITY, f64::min);
        let probes = [
            Shape::point((0, 0), 100_000),
            Shape::point((16_500_000, 0), 50_000),
            Shape::point((24_000_000, 1_000_000), 0),
            Shape::point((90_000_000, -70_000_000), 10_000),
            Shape::seg((-40_000_000, 30_000_000), (40_000_000, 30_000_000), 200_000),
            Shape::seg((-1_000_000, -1_000_000), (1_000_000, 2_000_000), 0),
        ];
        let mut apart = 0;
        for s in &probes {
            let want = if p.touches(s) { 0.0 } else { every(s) };
            apart += usize::from(want > 0.0);
            assert_eq!(p.gap(s), want, "{s:?}");
        }
        assert_eq!(apart, 3, "three probes stand apart from the region");
        assert_eq!(Polygon::new(vec![]).gap(&probes[0]), f64::INFINITY);
    }

    #[test]
    fn regions_touch_by_edge_or_by_containment() {
        let a = Polygon::new(vec![vec![(0, 0), (10, 0), (10, 10), (0, 10)]]);
        let inner = Polygon::new(vec![vec![(2, 2), (4, 2), (4, 4)]]);
        let beside = Polygon::new(vec![vec![(10, 0), (20, 0), (20, 10)]]);
        let apart = Polygon::new(vec![vec![(11, 0), (20, 0), (20, 10)]]);
        assert!(a.touches_region(&inner) && inner.touches_region(&a));
        assert!(a.touches_region(&beside));
        assert!(!a.touches_region(&apart));
    }
}
