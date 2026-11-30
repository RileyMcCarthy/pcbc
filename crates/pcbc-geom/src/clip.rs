//! How much of a centre line runs inside a region (docs/rust-architecture.md §25.8 V9): the length of a segment whose
//! points lie inside a region read even-odd and in none of a set of shapes cut out of it (a part's body less its own
//! pads). The segment is cut at every point where it may cross a boundary (the region's edges; each shape's swept
//! edges and corner circles); each piece between two cuts lies wholly in or wholly out, decided exactly at its middle
//! on the nanometre grid.

use crate::exact::{Core, Pt, Shape};
use crate::polygon::Polygon;

/// Where the segment a→b meets the segment p→q, as its parameter in [0, 1]; both ends of the shared part when they
/// overlap along one line.
fn crossings(a: Pt, b: Pt, p: Pt, q: Pt, out: &mut Vec<f64>) {
    let d = (i128::from(b.0 - a.0), i128::from(b.1 - a.1));
    let e = (i128::from(q.0 - p.0), i128::from(q.1 - p.1));
    let f = (i128::from(p.0 - a.0), i128::from(p.1 - a.1));
    let den = d.0 * e.1 - d.1 * e.0;
    if den == 0 {
        let dd = d.0 * d.0 + d.1 * d.1;
        if dd == 0 || f.0 * d.1 - f.1 * d.0 != 0 {
            return;
        }
        for s in [f, (f.0 + e.0, f.1 + e.1)] {
            out.push((s.0 * d.0 + s.1 * d.1) as f64 / dd as f64);
        }
        return;
    }
    let t = f.0 * e.1 - f.1 * e.0;
    let u = f.0 * d.1 - f.1 * d.0;
    let within = |n: i128| if den > 0 { (0..=den).contains(&n) } else { (den..=0).contains(&n) };
    if within(t) && within(u) {
        out.push(t as f64 / den as f64);
    }
}

/// Where the segment a→b is `r` from the point c (two roots of a quadratic, when it comes that near).
fn circle(a: Pt, b: Pt, c: Pt, r: f64, out: &mut Vec<f64>) {
    let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let (fx, fy) = ((a.0 - c.0) as f64, (a.1 - c.1) as f64);
    let qa = dx * dx + dy * dy;
    let qb = 2.0 * (fx * dx + fy * dy);
    let qc = fx * fx + fy * fy - r * r;
    let disc = qb * qb - 4.0 * qa * qc;
    if qa == 0.0 || disc < 0.0 {
        return;
    }
    let s = disc.sqrt();
    out.extend([(-qb - s) / (2.0 * qa), (-qb + s) / (2.0 * qa)]);
}

/// Where the segment a→b crosses the lines `r` either side of the line through p and q.
fn offsets(a: Pt, b: Pt, p: Pt, q: Pt, r: f64, out: &mut Vec<f64>) {
    let (ex, ey) = ((q.0 - p.0) as f64, (q.1 - p.1) as f64);
    let len = (ex * ex + ey * ey).sqrt();
    if len == 0.0 {
        return;
    }
    let (nx, ny) = (-ey / len, ex / len);
    let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let den = dx * nx + dy * ny;
    if den == 0.0 {
        return;
    }
    let base = ((p.0 - a.0) as f64) * nx + ((p.1 - a.1) as f64) * ny;
    for side in [-r, r] {
        out.push((base + side) / den);
    }
}

/// Every parameter where the segment may cross the shape's boundary.
fn shape_cuts(a: Pt, b: Pt, s: &Shape, out: &mut Vec<f64>) {
    let r = s.r as f64;
    let pts = s.core.points();
    for &c in &pts {
        circle(a, b, c, r, out);
    }
    let edges: Vec<(Pt, Pt)> = match &s.core {
        Core::Point(_) => Vec::new(),
        Core::Seg(p, q) => vec![(*p, *q)],
        Core::Poly(v) => (0..v.len()).map(|i| (v[i], v[(i + 1) % v.len()])).collect(),
    };
    for (p, q) in edges {
        if s.r == 0 {
            crossings(a, b, p, q, out);
        } else {
            offsets(a, b, p, q, r, out);
        }
    }
}

/// The length, nm, of the segment a→b that lies inside `region` and in none of `holes`. A piece shorter than a
/// nanometre between two cuts is judged at its middle rounded to the grid, so the length is good to the nanometre.
pub fn length_inside(a: Pt, b: Pt, region: &Polygon, holes: &[Shape]) -> f64 {
    inside_len(a, b, region, holes, false)
}

/// The region's boundary holds p.
fn on_boundary(region: &Polygon, p: Pt) -> bool {
    region.rings().iter().any(|ring| (0..ring.len()).any(|i| Shape::seg(ring[i], ring[(i + 1) % ring.len()], 0).contains(p)))
}

/// `length_inside`, with the region's own boundary counted out when `strict`.
fn inside_len(a: Pt, b: Pt, region: &Polygon, holes: &[Shape], strict: bool) -> f64 {
    if a == b {
        return 0.0;
    }
    let mut ts = vec![0.0, 1.0];
    for ring in region.rings() {
        for i in 0..ring.len() {
            crossings(a, b, ring[i], ring[(i + 1) % ring.len()], &mut ts);
        }
    }
    for h in holes {
        shape_cuts(a, b, h, &mut ts);
    }
    ts.retain(|t| (0.0..=1.0).contains(t));
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let len = (dx * dx + dy * dy).sqrt();
    let mut inside = 0.0;
    for w in ts.windows(2) {
        let m = 0.5 * (w[0] + w[1]);
        let p = ((a.0 as f64 + m * dx).round() as i64, (a.1 as f64 + m * dy).round() as i64);
        if region.contains(p) && !(strict && on_boundary(region, p)) && !holes.iter().any(|h| h.holds_strictly(p)) {
            inside += (w[1] - w[0]) * len;
        }
    }
    inside
}

/// How far along the segment a→b (its parameter in [0, 1]) it first enters any of `regions` or `shapes`; None when it
/// never does. A start already inside is 0.
pub fn first_hit(a: Pt, b: Pt, regions: &[&Polygon], shapes: &[Shape]) -> Option<f64> {
    let near: Vec<&Shape> = {
        let ray = pcbc_model::layout::Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
        shapes.iter().filter(|s| s.bbox().overlaps(&ray)).collect()
    };
    let hit = |p: Pt| regions.iter().any(|r| r.contains(p)) || near.iter().any(|s| s.contains(p));
    if hit(a) {
        return Some(0.0);
    }
    if a == b {
        return None;
    }
    let mut ts = vec![0.0, 1.0];
    let ray = pcbc_model::layout::Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
    for r in regions {
        for (p, q) in r.edges_in(&ray) {
            crossings(a, b, p, q, &mut ts);
        }
    }
    let shapes: Vec<&Shape> = shapes.iter().filter(|s| s.bbox().overlaps(&ray)).collect();
    for s in &shapes {
        shape_cuts(a, b, s, &mut ts);
    }
    ts.retain(|t| (0.0..=1.0).contains(t));
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    let at = |t: f64| ((a.0 as f64 + t * (b.0 - a.0) as f64).round() as i64, (a.1 as f64 + t * (b.1 - a.1) as f64).round() as i64);
    for w in ts.windows(2) {
        if hit(at(w[0])) {
            return Some(w[0]);
        }
        if hit(at(0.5 * (w[0] + w[1]))) {
            return Some(w[0]);
        }
    }
    hit(b).then_some(1.0)
}

/// Two regions share some area outside `holes`: an edge of one runs through the other's interior, or one lies wholly
/// inside the other (a corner of it inside, and its corners' mean inside both). Regions that only share a boundary do
/// not meet.
pub fn regions_meet(a: &Polygon, b: &Polygon, holes: &[Shape]) -> bool {
    let free = |p: Pt| !holes.iter().any(|h| h.contains(p));
    for (x, y) in [(a, b), (b, a)] {
        for ring in x.rings() {
            for i in 0..ring.len() {
                if inside_len(ring[i], ring[(i + 1) % ring.len()], y, holes, true) > 0.0 {
                    return true;
                }
            }
            if ring.iter().any(|p| y.contains(*p) && free(*p)) && !ring.is_empty() {
                let c = ring.iter().fold((0i128, 0i128), |s, p| (s.0 + i128::from(p.0), s.1 + i128::from(p.1)));
                let n = ring.len() as i128;
                let centre = ((c.0 / n) as i64, (c.1 / n) as i64);
                if y.contains(centre) && x.contains(centre) && free(centre) {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const MM: i64 = 1_000_000;

    fn square(x0: i64, y0: i64, x1: i64, y1: i64) -> Polygon {
        Polygon::new(vec![vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]])
    }

    /// Known answers by hand on a 4 mm × 2 mm body: a line across it is 4 mm inside; less a 1 mm square pad on its
    /// middle, 3 mm; less a 1 mm disc there, 3 mm; a line along its edge is inside its whole length (the edge is the
    /// region's); a line that stops at the edge from outside is 0; a diagonal from corner to corner is √20 mm; a line
    /// from outside that ends halfway in is the part inside. Mutations: a cut left out (a piece straddles a boundary);
    /// the hole test inverted; the edge counted as outside.
    #[test]
    fn a_centre_line_inside_a_body_less_its_pads() {
        let body = square(0, 0, 4 * MM, 2 * MM);
        let across = ((-MM, MM), (5 * MM, MM));
        assert!((length_inside(across.0, across.1, &body, &[]) - 4e6).abs() < 1.0);
        let pad = Shape::poly(vec![(MM + MM / 2, MM / 2), (2 * MM + MM / 2, MM / 2), (2 * MM + MM / 2, MM + MM / 2), (MM + MM / 2, MM + MM / 2)], 0);
        assert!((length_inside(across.0, across.1, &body, &[pad]) - 3e6).abs() < 1.0);
        let disc = Shape::point((2 * MM, MM), MM / 2);
        assert!((length_inside(across.0, across.1, &body, &[disc]) - 3e6).abs() < 1.0);
        assert!((length_inside((0, 0), (4 * MM, 0), &body, &[]) - 4e6).abs() < 1.0);
        assert_eq!(length_inside((-MM, MM), (0, MM), &body, &[]), 0.0);
        assert!((length_inside((0, 0), (4 * MM, 2 * MM), &body, &[]) - 20f64.sqrt() * 1e6).abs() < 1.0);
        assert!((length_inside((-3 * MM, MM), (MM, MM), &body, &[]) - 1e6).abs() < 1.0);
        let swept = Shape::seg((2 * MM, 0), (2 * MM, 2 * MM), MM / 4);
        assert!((length_inside(across.0, across.1, &body, &[swept]) - 3.5e6).abs() < 1.0);
    }

    /// A ray from (−1, 1) mm along +x first enters the 4 × 2 mm body at x = 0 (a quarter of the way), a disc at its middle
    /// first at x = 1.5 mm when the body is not listed, and nothing on a ray that passes both by.
    #[test]
    fn a_ray_first_meets_the_nearest_copper() {
        let body = square(0, 0, 4 * MM, 2 * MM);
        let disc = Shape::point((2 * MM, MM), MM / 2);
        assert_eq!(first_hit((-MM, MM), (3 * MM, MM), &[&body], &[]), Some(0.25));
        let t = first_hit((-MM, MM), (3 * MM, MM), &[], std::slice::from_ref(&disc)).unwrap();
        assert!((t * 4.0 - 2.5).abs() < 1e-9, "{t}");
        assert_eq!(first_hit((-MM, 5 * MM), (3 * MM, 5 * MM), &[&body], &[disc]), None);
        assert_eq!(first_hit((MM, MM), (3 * MM, MM), &[&body], &[]), Some(0.0));
    }

    /// Two regions meet when they share area outside the holes: overlapping squares; one inside the other; squares
    /// that only touch along an edge do not; an overlap wholly inside a hole does not.
    #[test]
    fn regions_meet_where_they_share_area() {
        let a = square(0, 0, 4 * MM, 4 * MM);
        assert!(regions_meet(&a, &square(3 * MM, 3 * MM, 6 * MM, 6 * MM), &[]));
        assert!(regions_meet(&a, &square(MM, MM, 2 * MM, 2 * MM), &[]));
        assert!(regions_meet(&square(MM, MM, 2 * MM, 2 * MM), &a, &[]));
        assert!(!regions_meet(&a, &square(4 * MM, 0, 6 * MM, 4 * MM), &[]));
        let hole = Shape::poly(vec![(2 * MM, 2 * MM), (5 * MM, 2 * MM), (5 * MM, 5 * MM), (2 * MM, 5 * MM)], 0);
        assert!(!regions_meet(&a, &square(3 * MM, 3 * MM, 6 * MM, 6 * MM), &[hole]));
    }
}
