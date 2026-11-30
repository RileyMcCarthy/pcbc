//! A KiCad arc (start, middle, end) as a polyline of chords on whole nanometres (docs/rust-architecture.md §25.3,
//! §25.5): enough chords that each lies within `SAG` of the circle, up to `MAX_CHORDS`. A chord cuts inside its arc
//! by its sagitta, and rounding its ends to the nanometre moves them by under a nanometre, so the chords swept by
//! `Chords::grow` more than the arc's own half width hold the arc's stroke, and swept by it less are held by it.

use crate::exact::Pt;

/// The sagitta a chord is cut to, nm.
pub const SAG: f64 = 1.0;

/// The most chords one arc is cut into (a 1 m arc at 1 nm would need more; its chords then sag further, and `grow`
/// says by how much).
const MAX_CHORDS: usize = 4096;

/// An arc as chords: the points, and how far a sweep of them differs from the arc's own, nm (the largest sagitta
/// and a nanometre of rounding, rounded up).
#[derive(Clone, Debug, PartialEq)]
pub struct Chords {
    pub pts: Vec<Pt>,
    pub grow: i64,
}

/// The arc's centre and radius in floating-point nm, or None when its three points are on one line.
pub fn circle(start: Pt, mid: Pt, end: Pt) -> Option<((f64, f64), f64)> {
    let (ax, ay, bx, by, cx, cy) = (start.0 as f64, start.1 as f64, mid.0 as f64, mid.1 as f64, end.0 as f64, end.1 as f64);
    let d = 2.0 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
    if d == 0.0 {
        return None;
    }
    let (a2, b2, c2) = (ax * ax + ay * ay, bx * bx + by * by, cx * cx + cy * cy);
    let ux = (a2 * (by - cy) + b2 * (cy - ay) + c2 * (ay - by)) / d;
    let uy = (a2 * (cx - bx) + b2 * (ax - cx) + c2 * (bx - ax)) / d;
    Some(((ux, uy), (ax - ux).hypot(ay - uy)))
}

/// The arc from `start` through `mid` to `end` as chords, both ends exact. Three points on one line are the two
/// straight legs through the middle.
pub fn chords(start: Pt, mid: Pt, end: Pt) -> Chords {
    let Some(((ux, uy), r)) = circle(start, mid, end) else {
        let mut pts = vec![start, mid, end];
        pts.dedup();
        return Chords { pts, grow: 0 };
    };
    let ang = |p: Pt| (p.1 as f64 - uy).atan2(p.0 as f64 - ux);
    let (a0, am, a1) = (ang(start), ang(mid), ang(end));
    let tau = std::f64::consts::TAU;
    // The sweep from start to end that passes the middle.
    let ccw = |from: f64, to: f64| (to - from).rem_euclid(tau);
    let sweep = if ccw(a0, am) <= ccw(a0, a1) { ccw(a0, a1) } else { ccw(a0, a1) - tau };
    // A chord spanning angle θ has sagitta r (1 − cos(θ/2)).
    let step = 2.0 * (1.0 - SAG / r).clamp(-1.0, 1.0).acos();
    let need = (sweep.abs() / step.max(f64::MIN_POSITIVE)).ceil().max(1.0);
    let n = (need as usize).min(MAX_CHORDS);
    let mut pts = vec![start];
    for k in 1..n {
        let t = a0 + sweep * k as f64 / n as f64;
        pts.push(((ux + r * t.cos()).round() as i64, (uy + r * t.sin()).round() as i64));
    }
    pts.push(end);
    pts.dedup();
    let sag = r * (1.0 - (sweep.abs() / (2.0 * n as f64)).cos());
    Chords { pts, grow: (sag + 1.0).ceil() as i64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter circle of radius 3 mm: every chord point is on the circle to the nanometre, and every chord's
    /// middle is within the sagitta of it.
    #[test]
    fn chords_follow_the_circle_within_their_sagitta() {
        let r = 3_000_000i64;
        let mid = ((r as f64 * std::f64::consts::FRAC_1_SQRT_2).round() as i64, (r as f64 * std::f64::consts::FRAC_1_SQRT_2).round() as i64);
        let c = chords((r, 0), mid, (0, r));
        assert_eq!(c.grow, 2);
        let pts = c.pts;
        let ((ux, uy), rr) = circle((r, 0), mid, (0, r)).unwrap();
        assert_eq!((pts[0], *pts.last().unwrap()), ((r, 0), (0, r)));
        // 2·acos(1 − 1/3e6) is 1.633e-3 rad, so a quarter turn takes 962 chords.
        assert_eq!(pts.len(), 963);
        for w in pts.windows(2) {
            for p in w {
                assert!(((p.0 as f64 - ux).hypot(p.1 as f64 - uy) - rr).abs() <= std::f64::consts::FRAC_1_SQRT_2);
            }
            let m = ((w[0].0 + w[1].0) as f64 / 2.0 - ux, (w[0].1 + w[1].1) as f64 / 2.0 - uy);
            assert!(rr - m.0.hypot(m.1) <= SAG + std::f64::consts::FRAC_1_SQRT_2, "{m:?}");
        }
    }

    #[test]
    fn an_arc_runs_the_way_its_middle_says() {
        // From (1, 0) mm through (0, -1) to (-1, 0): the half below the x axis (y negative).
        assert!(chords((1_000_000, 0), (0, -1_000_000), (-1_000_000, 0)).pts.iter().all(|p| p.1 <= 0));
        assert!(chords((1_000_000, 0), (0, 1_000_000), (-1_000_000, 0)).pts.iter().all(|p| p.1 >= 0));
    }
}
