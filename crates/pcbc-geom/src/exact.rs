//! Copper as convex cores swept by a radius, on integer nanometres, and the exact predicates the copper judge decides
//! by (docs/rust-architecture.md §24.3). A track leg is its centre-line segment swept by half its width, a via a point
//! swept by its land's radius, a hole a point (an oval's segment) swept by half its drill, a pad the union of its
//! convex pieces. Every predicate compares squared distances in `i128`: coordinates of a board up to 1 m are under
//! 10⁹ nm, so every product stays under 10³⁷, inside `i128`'s 1.7·10³⁸. No tolerance constant exists here.

use pcbc_model::layout::{Nm, Rect};
use std::cmp::Ordering;

pub type Pt = (Nm, Nm);

/// A point in floating-point nm (a probe or a report, never a verdict).
pub type PtF = (f64, f64);

/// A convex core: a point, a segment, or a convex polygon (its vertices in order, either way round).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Core {
    Point(Pt),
    Seg(Pt, Pt),
    Poly(Vec<Pt>),
}

/// A core swept by `r` nm (the set of points within `r` of the core).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Shape {
    pub core: Core,
    pub r: Nm,
}

fn sub(a: Pt, b: Pt) -> (i128, i128) {
    (i128::from(a.0) - i128::from(b.0), i128::from(a.1) - i128::from(b.1))
}

fn cross(u: (i128, i128), v: (i128, i128)) -> i128 {
    u.0 * v.1 - u.1 * v.0
}

fn dot(u: (i128, i128), v: (i128, i128)) -> i128 {
    u.0 * v.0 + u.1 * v.1
}

/// Twice the signed area of (a, b, c): positive when c is to the left of a→b in a right-handed frame.
fn orient(a: Pt, b: Pt, c: Pt) -> i128 {
    cross(sub(b, a), sub(c, a))
}

fn within(v: Nm, a: Nm, b: Nm) -> bool {
    a.min(b) <= v && v <= a.max(b)
}

/// `p` lies on the closed segment a-b.
fn on_seg(p: Pt, a: Pt, b: Pt) -> bool {
    orient(a, b, p) == 0 && within(p.0, a.0, b.0) && within(p.1, a.1, b.1)
}

/// Two segments cross properly: each one's ends strictly on either side of the other. A touch (an end on the other
/// segment, a collinear overlap) is not a crossing: `cores_meet` finds it by an end lying on the other core.
fn segs_cross(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let (d1, d2) = (orient(c, d, a).signum(), orient(c, d, b).signum());
    let (d3, d4) = (orient(a, b, c).signum(), orient(a, b, d).signum());
    d1 * d2 < 0 && d3 * d4 < 0
}

/// Twice a polygon's signed area.
fn area2(poly: &[Pt]) -> i128 {
    let n = poly.len();
    (0..n).map(|i| cross((i128::from(poly[i].0), i128::from(poly[i].1)), (i128::from(poly[(i + 1) % n].0), i128::from(poly[(i + 1) % n].1)))).sum()
}

/// `p` inside or on a convex polygon. A polygon of no area is its edges.
fn in_poly(p: Pt, poly: &[Pt]) -> bool {
    let n = poly.len();
    if n < 3 || area2(poly) == 0 {
        return (0..n.max(1)).any(|i| on_seg(p, poly[i], poly[(i + 1) % n]));
    }
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let o = orient(poly[i], poly[(i + 1) % n], p);
        pos |= o > 0;
        neg |= o < 0;
    }
    !(pos && neg)
}

/// The exact squared distance from `p` to the closed segment a-b, as a fraction (numerator, denominator > 0).
fn point_seg_d2(p: Pt, a: Pt, b: Pt) -> (i128, i128) {
    let ab = sub(b, a);
    let ap = sub(p, a);
    let len2 = dot(ab, ab);
    if len2 == 0 {
        return (dot(ap, ap), 1);
    }
    let t = dot(ap, ab);
    if t <= 0 {
        return (dot(ap, ap), 1);
    }
    if t >= len2 {
        let bp = sub(p, b);
        return (dot(bp, bp), 1);
    }
    let c = cross(ab, ap);
    (c * c, len2)
}

/// A fraction n/d (d > 0) against r²: the distance against `r`.
fn cmp_d2(d2: (i128, i128), r: Nm) -> Ordering {
    let r2 = i128::from(r) * i128::from(r);
    d2.0.cmp(&(r2 * d2.1))
}

impl Core {
    /// Its edges as closed segments (a point is one edge of no length).
    fn edges(&self) -> Vec<(Pt, Pt)> {
        match self {
            Core::Point(p) => vec![(*p, *p)],
            Core::Seg(a, b) => vec![(*a, *b)],
            Core::Poly(v) => (0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()])).collect(),
        }
    }

    pub fn bbox(&self) -> Rect {
        let pts = self.points();
        let (mut x0, mut y0, mut x1, mut y1) = (Nm::MAX, Nm::MAX, Nm::MIN, Nm::MIN);
        for p in &pts {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        Rect::new(x0, y0, x1, y1)
    }

    /// Its points, owned.
    pub fn points(&self) -> Vec<Pt> {
        match self {
            Core::Point(p) => vec![*p],
            Core::Seg(a, b) => vec![*a, *b],
            Core::Poly(v) => v.clone(),
        }
    }

    fn contains(&self, p: Pt) -> bool {
        match self {
            Core::Point(q) => *q == p,
            Core::Seg(a, b) => on_seg(p, *a, *b),
            Core::Poly(v) => in_poly(p, v),
        }
    }
}

/// The two cores share a point: two edges cross, or a point of one lies on the other (a touch, a collinear overlap,
/// one inside the other).
pub fn cores_meet(a: &Core, b: &Core) -> bool {
    for (p, q) in a.edges() {
        for (r, s) in b.edges() {
            if segs_cross(p, q, r, s) {
                return true;
            }
        }
    }
    a.points().iter().any(|p| b.contains(*p)) || b.points().iter().any(|p| a.contains(*p))
}

/// The squared distance between two cores that do not meet: the least over each one's points to the other's edges
/// (the least distance between two disjoint convex sets is attained at a point of one of them).
fn candidates(a: &Core, b: &Core) -> Vec<(i128, i128)> {
    let mut out = Vec::new();
    for p in a.points() {
        for (r, s) in b.edges() {
            out.push(point_seg_d2(p, r, s));
        }
    }
    for p in b.points() {
        for (r, s) in a.edges() {
            out.push(point_seg_d2(p, r, s));
        }
    }
    out
}

/// The distance between two cores against `r` (>= 0), exactly.
pub fn dist_cmp(a: &Core, b: &Core, r: Nm) -> Ordering {
    if cores_meet(a, b) {
        return 0.cmp(&r);
    }
    let mut best = Ordering::Greater;
    for d2 in candidates(a, b) {
        match cmp_d2(d2, r) {
            Ordering::Less => return Ordering::Less,
            Ordering::Equal => best = Ordering::Equal,
            Ordering::Greater => {}
        }
    }
    best
}

/// The nearest point of the closed segment a-b to p, in floating point.
fn nearest_on(p: Pt, a: Pt, b: Pt) -> PtF {
    let (ax, ay, bx, by, px, py) = (a.0 as f64, a.1 as f64, b.0 as f64, b.1 as f64, p.0 as f64, p.1 as f64);
    let (dx, dy) = (bx - ax, by - ay);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0) };
    (ax + t * dx, ay + t * dy)
}

/// The nearest point pairs of two cores that do not meet, one point on each: every vertex-to-edge pair within a
/// nanometre of the least distance (two parallel edges have a run of equally near points; each end of it is one), in
/// floating point: a probe, never a verdict.
pub fn closest(a: &Core, b: &Core) -> Vec<(PtF, PtF)> {
    let mut all: Vec<(f64, PtF, PtF)> = Vec::new();
    for p in a.points() {
        for (r, s) in b.edges() {
            let q = nearest_on(p, r, s);
            all.push(((p.0 as f64 - q.0).hypot(p.1 as f64 - q.1), (p.0 as f64, p.1 as f64), q));
        }
    }
    for p in b.points() {
        for (r, s) in a.edges() {
            let q = nearest_on(p, r, s);
            all.push(((p.0 as f64 - q.0).hypot(p.1 as f64 - q.1), q, (p.0 as f64, p.1 as f64)));
        }
    }
    let least = all.iter().map(|x| x.0).fold(f64::INFINITY, f64::min);
    all.into_iter().filter(|x| x.0 <= least + 1.0).map(|x| (x.1, x.2)).collect()
}

impl Shape {
    /// The middles of the gap between two shapes that do not touch: halfway between each pair of their nearest points,
    /// each moved out to its shape's edge (floating point, rounded to the nanometre: probes for what lies in the gap).
    pub fn gap_middles(&self, o: &Shape) -> Vec<Pt> {
        closest(&self.core, &o.core)
            .into_iter()
            .map(|(p, q)| {
                let d = (q.0 - p.0).hypot(q.1 - p.1).max(1e-9);
                let (ux, uy) = ((q.0 - p.0) / d, (q.1 - p.1) / d);
                let (a, b) = ((p.0 + ux * self.r as f64, p.1 + uy * self.r as f64), (q.0 - ux * o.r as f64, q.1 - uy * o.r as f64));
                (((a.0 + b.0) / 2.0).round() as Nm, ((a.1 + b.1) / 2.0).round() as Nm)
            })
            .collect::<std::collections::BTreeSet<Pt>>()
            .into_iter()
            .collect()
    }
}

/// The distance between two cores, nm, as a report (never a verdict).
pub fn dist(a: &Core, b: &Core) -> f64 {
    if cores_meet(a, b) {
        return 0.0;
    }
    candidates(a, b).into_iter().map(|(n, d)| (n as f64 / d as f64).sqrt()).fold(f64::INFINITY, f64::min)
}

impl Shape {
    pub fn point(p: Pt, r: Nm) -> Shape {
        Shape { core: Core::Point(p), r }
    }

    pub fn seg(a: Pt, b: Pt, r: Nm) -> Shape {
        Shape { core: Core::Seg(a, b), r }
    }

    pub fn poly(pts: Vec<Pt>, r: Nm) -> Shape {
        Shape { core: Core::Poly(pts), r }
    }

    /// The box of everything the shape covers.
    pub fn bbox(&self) -> Rect {
        self.core.bbox().grown(self.r)
    }

    /// The gap between the two shapes against `c`: their cores' distance against both radii plus `c`.
    pub fn gap_cmp(&self, o: &Shape, c: Nm) -> Ordering {
        dist_cmp(&self.core, &o.core, self.r + o.r + c)
    }

    /// The gap is at least `c`.
    pub fn clears(&self, o: &Shape, c: Nm) -> bool {
        self.gap_cmp(o, c) != Ordering::Less
    }

    /// The copper of the two touches or overlaps (gap <= 0).
    pub fn touches(&self, o: &Shape) -> bool {
        self.gap_cmp(o, 0) != Ordering::Greater
    }

    /// One reaches into the other (gap < 0): a swept shape nearer the other's core than the two radii. Two bare polygons
    /// sharing area are at distance 0 and only touch.
    pub fn overlaps(&self, o: &Shape) -> bool {
        self.gap_cmp(o, 0) == Ordering::Less
    }

    /// The gap, nm, as a report: negative when they overlap is reported as 0.
    pub fn gap(&self, o: &Shape) -> f64 {
        (dist(&self.core, &o.core) - (self.r + o.r) as f64).max(0.0)
    }

    /// `p` lies inside or on the shape.
    pub fn contains(&self, p: Pt) -> bool {
        dist_cmp(&self.core, &Core::Point(p), self.r) != Ordering::Greater
    }

    /// `p` lies in the shape's interior, not on its boundary: nearer the core than the radius, or, with no radius,
    /// strictly inside every edge of a polygon of some area. A leg leaving a point on the boundary outward does not run
    /// inside (`runs_inside`), so `pcbc draw` ends a pad's axis stub at the first point this is false.
    pub fn holds_strictly(&self, p: Pt) -> bool {
        if self.r > 0 {
            return dist_cmp(&self.core, &Core::Point(p), self.r) == Ordering::Less;
        }
        let Core::Poly(v) = &self.core else { return false };
        let sign = area2(v).signum();
        sign != 0 && v.len() >= 3 && (0..v.len()).all(|i| sign * orient(v[i], v[(i + 1) % v.len()], p) > 0)
    }
}

/// A fraction n/d with d > 0.
#[derive(Clone, Copy, Debug)]
struct Frac(i128, i128);

impl Frac {
    fn lt(self, o: Frac) -> bool {
        self.0 * o.1 < o.0 * self.1
    }
}

/// The centre line a→b runs through the shape's interior for a positive length (a leg inside a pad, §5d's entry rule).
/// A shape with a radius: some point of the segment is nearer the core than the radius. A polygon with none: the
/// segment's open part strictly inside every edge is not empty (Cyrus–Beck with strict inequalities, exact fractions).
pub fn runs_inside(a: Pt, b: Pt, s: &Shape) -> bool {
    if a == b {
        return false;
    }
    if s.r > 0 {
        return dist_cmp(&Core::Seg(a, b), &s.core, s.r) == Ordering::Less;
    }
    let Core::Poly(v) = &s.core else { return false };
    let n = v.len();
    let sign = area2(v).signum();
    if n < 3 || sign == 0 {
        return false;
    }
    let ab = sub(b, a);
    let (mut lo, mut hi) = (Frac(0, 1), Frac(1, 1));
    // t in (lo, hi) with the bounds strict where they come from an edge.
    let (mut lo_strict, mut hi_strict) = (false, false);
    for i in 0..n {
        let e = sub(v[(i + 1) % n], v[i]);
        let alpha = sign * cross(e, sub(a, v[i]));
        let beta = sign * cross(e, ab);
        if beta == 0 {
            if alpha <= 0 {
                return false;
            }
        } else if beta > 0 {
            // alpha + t beta > 0  ⇔  t > -alpha / beta
            let f = Frac(-alpha, beta);
            if lo.lt(f) || (!lo_strict && !f.lt(lo) && !lo.lt(f)) {
                lo = f;
                lo_strict = true;
            }
        } else {
            // t < alpha / -beta
            let f = Frac(alpha, -beta);
            if f.lt(hi) || (!hi_strict && !f.lt(hi) && !hi.lt(f)) {
                hi = f;
                hi_strict = true;
            }
        }
    }
    lo.lt(hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MM: Nm = 1_000_000;

    fn rect(x0: Nm, y0: Nm, x1: Nm, y1: Nm) -> Shape {
        Shape::poly(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)], 0)
    }

    #[test]
    fn rectangles_circles_and_tracks_by_their_exact_gaps() {
        let a = rect(0, 0, MM, MM);
        let b = rect(MM + MM / 2, 0, 2 * MM + MM / 2, MM);
        assert!(a.clears(&b, MM / 2) && !a.clears(&b, MM / 2 + 1));
        assert_eq!(a.gap_cmp(&b, MM / 2), Ordering::Equal);
        // Corner to corner: 3-4-5 nm.
        let c = rect(MM + 3, MM + 4, 2 * MM, 2 * MM);
        assert_eq!(a.gap_cmp(&c, 5), Ordering::Equal);
        assert_eq!(a.gap_cmp(&c, 4), Ordering::Greater);
        // A track (segment swept by half its width) beside the square.
        let t = Shape::seg((2 * MM, -MM), (2 * MM, 2 * MM), 100_000);
        assert_eq!(a.gap_cmp(&t, 900_000), Ordering::Equal);
        // A diagonal track 45° from the square's corner: dist from (1,1) mm to the line x - y = 1 mm through (2, 1).
        let d = Shape::seg((2 * MM, MM), (3 * MM, 2 * MM), 0);
        // Distance from (1,1) to the segment is 1 mm (to its end (2,1)): exact.
        assert_eq!(a.gap_cmp(&d, MM), Ordering::Equal);
        // Overlap is a penetration: a swept shape nearer the core than its radius (two bare polygons that share area
        // are at distance 0 from each other, which touches; no rule asks two bare polygons for overlap).
        assert!(a.overlaps(&Shape::point((MM / 2, MM / 2), 1)));
        assert!(a.touches(&rect(MM / 4, MM / 4, MM / 2, MM / 2)));
        assert!(a.touches(&rect(MM, 0, 2 * MM, MM)) && !a.overlaps(&rect(MM, 0, 2 * MM, MM)));
        // Two crossing tracks meet; so do a T (an end on the other's middle) and a collinear overlap.
        assert!(Shape::seg((0, 0), (MM, MM), 0).touches(&Shape::seg((0, MM), (MM, 0), 0)));
        assert!(Shape::seg((0, 0), (2 * MM, 0), 0).touches(&Shape::seg((MM, 0), (MM, MM), 0)));
        assert!(Shape::seg((0, 0), (2 * MM, 0), 0).touches(&Shape::seg((MM, 0), (3 * MM, 0), 0)));
        assert!(!Shape::seg((0, 0), (2 * MM, 0), 0).touches(&Shape::seg((MM, 1), (MM, MM), 0)));
        // A point on a segment's line past its end is not on it.
        assert!(!Shape::seg((0, 0), (MM, 0), 0).touches(&Shape::point((2 * MM, 0), 0)));
    }

    #[test]
    fn a_tangent_is_equal_not_less() {
        // A circle of radius 0.5 mm centred 1 mm from a track of half-width 0.5 mm: exactly touching.
        let o = Shape::point((0, MM), MM / 2);
        let t = Shape::seg((-MM, 0), (MM, 0), MM / 2);
        assert_eq!(o.gap_cmp(&t, 0), Ordering::Equal);
        assert!(o.touches(&t) && !o.overlaps(&t));
        // One nanometre nearer overlaps.
        let o2 = Shape::point((0, MM - 1), MM / 2);
        assert!(o2.overlaps(&t));
    }

    /// The exact answer agrees with a floating-point distance wherever the two are more than a nanometre apart.
    #[test]
    fn exact_agrees_with_floating_point_away_from_the_boundary() {
        let mut seed = 99u64;
        let mut next = |m: i64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as i64) % m
        };
        for _ in 0..2000 {
            let p = |n: &mut dyn FnMut(i64) -> i64| (n(10 * MM) - 5 * MM, n(10 * MM) - 5 * MM);
            let a = Shape::seg(p(&mut next), p(&mut next), next(MM));
            let b = match next(3) {
                0 => Shape::point(p(&mut next), next(MM)),
                1 => Shape::seg(p(&mut next), p(&mut next), next(MM)),
                _ => {
                    let (x, y) = p(&mut next);
                    let (w, h) = (next(2 * MM) + 1, next(2 * MM) + 1);
                    rect(x, y, x + w, y + h)
                }
            };
            let c = next(MM);
            let f = dist(&a.core, &b.core) - (a.r + b.r + c) as f64;
            if f.abs() > 1.0 {
                assert_eq!(a.gap_cmp(&b, c) == Ordering::Less, f < 0.0, "{a:?} {b:?} {c} {f}");
            }
        }
    }

    #[test]
    fn a_leg_runs_inside_a_pad_only_through_its_interior() {
        let pad = rect(-MM, -MM / 2, MM, MM / 2);
        // Through the centre along x.
        assert!(runs_inside((-2 * MM, 0), (2 * MM, 0), &pad));
        // Along the pad's top edge: on its boundary, not inside.
        assert!(!runs_inside((-2 * MM, -MM / 2), (2 * MM, -MM / 2), &pad));
        // Ending on the pad's edge from outside: no length inside.
        assert!(!runs_inside((-3 * MM, 0), (-MM, 0), &pad));
        // Ending one nanometre inside: inside.
        assert!(runs_inside((-3 * MM, 0), (-MM + 1, 0), &pad));
        // Touching a corner diagonally: no length.
        assert!(!runs_inside((-2 * MM, -3 * MM / 2), (-MM, -MM / 2), &pad));
        // A round pad: inside when nearer the centre than the radius.
        let o = Shape::point((0, 0), MM);
        assert!(runs_inside((-2 * MM, MM - 1), (2 * MM, MM - 1), &o));
        assert!(!runs_inside((-2 * MM, MM), (2 * MM, MM), &o));
    }

    #[test]
    fn contains_is_closed() {
        let pad = rect(0, 0, MM, MM);
        assert!(pad.contains((0, 0)) && pad.contains((MM, MM / 2)) && !pad.contains((MM + 1, 0)));
        let o = Shape::point((0, 0), 5);
        assert!(o.contains((3, 4)) && !o.contains((3, 5)));
    }

    /// The middles of the gap between two shapes: between their edges, on the lines of their nearest points.
    #[test]
    fn the_gap_middle_is_between_the_edges() {
        let a = Shape::seg((0, 0), (10 * MM, 0), MM / 10);
        let b = Shape::seg((0, MM), (10 * MM, MM), MM / 10);
        // Parallel: each end of the run of nearest points.
        let m = a.gap_middles(&b);
        assert!(m.contains(&(0, MM / 2)) && m.contains(&(10 * MM, MM / 2)), "{m:?}");
        let c = Shape::point((20 * MM, 0), MM);
        assert_eq!(a.gap_middles(&c), vec![(14_550_000, 0)]);
    }

    /// The interior excludes the boundary, for a bare polygon (either way round) and a swept core.
    #[test]
    fn holds_strictly_is_open() {
        let pad = rect(0, 0, MM, MM);
        let back = Shape::poly(vec![(0, MM), (MM, MM), (MM, 0), (0, 0)], 0);
        for p in [&pad, &back] {
            assert!(p.holds_strictly((1, 1)) && !p.holds_strictly((0, MM / 2)) && !p.holds_strictly((MM, MM)) && !p.holds_strictly((MM + 1, 0)));
        }
        let o = Shape::point((0, 0), 5);
        assert!(o.holds_strictly((3, 3)) && !o.holds_strictly((3, 4)));
        let rr = Shape::poly(vec![(0, 0), (MM, 0), (MM, MM), (0, MM)], 10);
        assert!(rr.holds_strictly((MM + 9, 0)) && !rr.holds_strictly((MM + 10, MM / 2)));
    }
}
