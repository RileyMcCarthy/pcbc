//! Copper as convex pieces, and the gap between two of them (mm, in one frame). Every pad shape KiCad draws is a
//! union of convex cores swept by a radius: a rectangle (radius 0), a rounded rectangle (its inner rectangle swept by
//! the corner radius), a circle (a point swept), an oval (a segment swept), a custom pad's primitives (a filled
//! polygon swept by half its stroke, a line swept by half its width). The gap between two such shapes is the distance
//! between their cores less both radii, which is exact.

use serde::{Deserialize, Serialize};

/// One convex core (a point, a segment, or a convex polygon, its vertices in order) swept by `r`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Convex {
    pub pts: Vec<(f64, f64)>,
    pub r: f64,
}

impl Convex {
    pub fn new(pts: Vec<(f64, f64)>, r: f64) -> Self {
        Convex { pts, r }
    }

    /// An axis-aligned rectangle `w` by `h` centred on the origin, swept by `r`.
    pub fn rect(w: f64, h: f64, r: f64) -> Self {
        let (x, y) = (w / 2.0, h / 2.0);
        Convex { pts: vec![(-x, -y), (x, -y), (x, y), (-x, y)], r }
    }

    /// Turned by `deg` the way KiCad turns a pad by its `(at x y deg)` (y down), then moved by `at`.
    pub fn placed(&self, deg: f64, at: (f64, f64)) -> Self {
        let a = (-deg).to_radians();
        let (c, s) = (a.cos(), a.sin());
        Convex { pts: self.pts.iter().map(|(x, y)| (x * c - y * s + at.0, x * s + y * c + at.1)).collect(), r: self.r }
    }

    /// The smallest and largest x and y the swept shape reaches.
    pub fn extent(&self) -> ((f64, f64), (f64, f64)) {
        let xs = self.pts.iter().map(|p| p.0);
        let ys = self.pts.iter().map(|p| p.1);
        let lo = (xs.clone().fold(f64::INFINITY, f64::min) - self.r, ys.clone().fold(f64::INFINITY, f64::min) - self.r);
        let hi = (xs.fold(f64::NEG_INFINITY, f64::max) + self.r, ys.fold(f64::NEG_INFINITY, f64::max) + self.r);
        (lo, hi)
    }

    fn edges(&self) -> Vec<((f64, f64), (f64, f64))> {
        match self.pts.len() {
            0 => Vec::new(),
            1 => vec![(self.pts[0], self.pts[0])],
            2 => vec![(self.pts[0], self.pts[1])],
            n => (0..n).map(|i| (self.pts[i], self.pts[(i + 1) % n])).collect(),
        }
    }
}

fn sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 - b.0, a.1 - b.1)
}

fn cross(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn point_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let ab = sub(b, a);
    let len2 = ab.0 * ab.0 + ab.1 * ab.1;
    let t = if len2 == 0.0 { 0.0 } else { (((p.0 - a.0) * ab.0 + (p.1 - a.1) * ab.1) / len2).clamp(0.0, 1.0) };
    let q = (a.0 + t * ab.0, a.1 + t * ab.1);
    ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt()
}

fn segments_cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let d1 = cross(sub(b, a), sub(c, a));
    let d2 = cross(sub(b, a), sub(d, a));
    let d3 = cross(sub(d, c), sub(a, c));
    let d4 = cross(sub(d, c), sub(b, c));
    (d1 > 0.0) != (d2 > 0.0) && (d3 > 0.0) != (d4 > 0.0) && d1 != 0.0 && d2 != 0.0 && d3 != 0.0 && d4 != 0.0
}

/// A point inside (or on) a convex polygon of three or more vertices.
fn inside(p: (f64, f64), poly: &[(f64, f64)]) -> bool {
    // A polygon with no area (a rectangle of zero width) is its edges, which the distance measures.
    if poly.len() < 3 || area(poly) < 1e-15 {
        return false;
    }
    let n = poly.len();
    let mut sign = 0.0;
    for i in 0..n {
        let c = cross(sub(poly[(i + 1) % n], poly[i]), sub(p, poly[i]));
        if c.abs() < 1e-12 {
            continue;
        }
        if sign == 0.0 {
            sign = c.signum();
        } else if c.signum() != sign {
            return false;
        }
    }
    true
}

/// The distance between two convex cores (0 when they overlap).
fn core_distance(a: &Convex, b: &Convex) -> f64 {
    let (ea, eb) = (a.edges(), b.edges());
    for (p, q) in &ea {
        for (r, s) in &eb {
            if segments_cross(*p, *q, *r, *s) {
                return 0.0;
            }
        }
    }
    if a.pts.iter().any(|p| inside(*p, &b.pts)) || b.pts.iter().any(|p| inside(*p, &a.pts)) {
        return 0.0;
    }
    let mut d = f64::INFINITY;
    for p in &a.pts {
        for (r, s) in &eb {
            d = d.min(point_segment(*p, *r, *s));
        }
    }
    for p in &b.pts {
        for (r, s) in &ea {
            d = d.min(point_segment(*p, *r, *s));
        }
    }
    d
}

/// The gap between two swept convex shapes (0 when they touch or overlap).
pub fn gap(a: &Convex, b: &Convex) -> f64 {
    (core_distance(a, b) - a.r - b.r).max(0.0)
}

/// The gap between two unions of convex pieces: the least over every pair.
pub fn gap_between(a: &[Convex], b: &[Convex]) -> f64 {
    a.iter().flat_map(|x| b.iter().map(move |y| gap(x, y))).fold(f64::INFINITY, f64::min)
}

/// The convex hull of points (Andrew's monotone chain), counter-clockwise, collinear points dropped.
pub fn hull(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut p: Vec<(f64, f64)> = points.to_vec();
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let mut lower: Vec<(f64, f64)> = Vec::new();
    for q in &p {
        while lower.len() >= 2
            && cross(sub(lower[lower.len() - 1], lower[lower.len() - 2]), sub(*q, lower[lower.len() - 2])) <= 1e-15
        {
            lower.pop();
        }
        lower.push(*q);
    }
    let mut upper: Vec<(f64, f64)> = Vec::new();
    for q in p.iter().rev() {
        while upper.len() >= 2
            && cross(sub(upper[upper.len() - 1], upper[upper.len() - 2]), sub(*q, upper[upper.len() - 2])) <= 1e-15
        {
            upper.pop();
        }
        upper.push(*q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// The area a polygon encloses (its vertices in order).
pub fn area(poly: &[(f64, f64)]) -> f64 {
    let n = poly.len();
    (0..n).map(|i| cross(poly[i], poly[(i + 1) % n])).sum::<f64>().abs() / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn rectangles_circles_and_ovals() {
        let a = Convex::rect(1.0, 1.0, 0.0);
        let b = Convex::rect(1.0, 1.0, 0.0).placed(0.0, (1.5, 0.0));
        assert!(close(gap(&a, &b), 0.5));
        // Corner to corner, diagonal.
        let c = Convex::rect(1.0, 1.0, 0.0).placed(0.0, (2.0, 2.0));
        assert!(close(gap(&a, &c), (2.0f64).sqrt()));
        // A circle of radius 0.5 three away: 2.5 minus the square's half side.
        let o = Convex::new(vec![(3.0, 0.0)], 0.5);
        assert!(close(gap(&a, &o), 2.0));
        // An oval (segment swept) along y beside the square.
        let ov = Convex::new(vec![(2.0, -1.0), (2.0, 1.0)], 0.25);
        assert!(close(gap(&a, &ov), 1.25));
        // Overlap is 0, and a shape inside another is 0.
        assert_eq!(gap(&a, &Convex::rect(0.2, 0.2, 0.0)), 0.0);
        assert_eq!(gap(&a, &Convex::rect(1.0, 1.0, 0.0).placed(0.0, (0.9, 0.0))), 0.0);
        // A rectangle of no size is a point, not a region that holds every point.
        assert!(close(gap(&Convex::rect(0.0, 0.0, 0.0).placed(0.0, (3.0, 0.0)), &a), 2.5));
    }

    #[test]
    fn a_turned_rectangle_turns_the_way_kicad_turns_a_pad() {
        // (1, 0) turned 90: KiCad's y is down and a positive angle turns counter-clockwise on screen, so it lands at
        // (0, -1).
        let p = Convex::new(vec![(1.0, 0.0)], 0.0).placed(90.0, (0.0, 0.0));
        assert!(close(p.pts[0].0, 0.0) && close(p.pts[0].1, -1.0), "{p:?}");
        // A 2 x 0.5 rectangle turned 90 is 0.5 x 2.
        let r = Convex::rect(2.0, 0.5, 0.0).placed(90.0, (0.0, 0.0));
        let ((x0, y0), (x1, y1)) = r.extent();
        assert!(close(x1 - x0, 0.5) && close(y1 - y0, 2.0));
    }

    #[test]
    fn hull_and_area() {
        let h = hull(&[(0.0, 0.0), (1.0, 0.0), (0.5, 0.0), (1.0, 1.0), (0.0, 1.0), (0.5, 0.5)]);
        assert_eq!(h.len(), 4);
        assert!(close(area(&h), 1.0));
    }
}
