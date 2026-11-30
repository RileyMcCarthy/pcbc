//! Where two pieces of copper touch, and how far that contact reaches outside a region (docs/rust-architecture.md
//! §25.6). The contact is measured on a superset: the intersection of the two shapes' circumscribed 64-gons, a convex
//! polygon in floating-point nm that holds every point the two share (each 64-gon overshoots its circle by under 0.13 %
//! of the radius: 1/cos(π/64) − 1). A depth read on it errs towards "outside", so it can never hide a contact deeper
//! than the depth it reports.

use crate::exact::{dist, Core, PtF, Shape};
use pcbc_model::layout::{Nm, Rect};

/// The sides of the polygon a round end is drawn as.
const SIDES: usize = 64;

/// A convex superset of the points two shapes share, counter-clockwise, in floating-point nm.
#[derive(Clone, Debug, PartialEq)]
pub struct Contact(Vec<PtF>);

/// A shape as a convex polygon that holds it: its core's points each swept by a circumscribed 64-gon, and their hull.
fn superset(s: &Shape) -> Vec<PtF> {
    let rr = s.r as f64 / (std::f64::consts::PI / SIDES as f64).cos();
    let mut pts = Vec::new();
    for c in s.core.points() {
        let c = (c.0 as f64, c.1 as f64);
        if s.r == 0 {
            pts.push(c);
            continue;
        }
        for i in 0..SIDES {
            let t = std::f64::consts::TAU * (i as f64 + 0.5) / SIDES as f64;
            pts.push((c.0 + rr * t.cos(), c.1 + rr * t.sin()));
        }
    }
    hull(pts)
}

/// The convex hull, counter-clockwise (a monotone chain).
fn hull(mut v: Vec<PtF>) -> Vec<PtF> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    v.dedup();
    if v.len() < 3 {
        return v;
    }
    let cr = |o: PtF, a: PtF, b: PtF| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut lo: Vec<PtF> = Vec::new();
    for &q in &v {
        while lo.len() >= 2 && cr(lo[lo.len() - 2], lo[lo.len() - 1], q) <= 0.0 {
            lo.pop();
        }
        lo.push(q);
    }
    let mut hi: Vec<PtF> = Vec::new();
    for &q in v.iter().rev() {
        while hi.len() >= 2 && cr(hi[hi.len() - 2], hi[hi.len() - 1], q) <= 0.0 {
            hi.pop();
        }
        hi.push(q);
    }
    lo.pop();
    hi.pop();
    lo.extend(hi);
    lo
}

/// Convex `a` clipped by convex `b`, both counter-clockwise (Sutherland–Hodgman).
fn clip(a: &[PtF], b: &[PtF]) -> Vec<PtF> {
    let mut out = a.to_vec();
    for i in 0..b.len() {
        let (p, q) = (b[i], b[(i + 1) % b.len()]);
        let side = |x: PtF| (q.0 - p.0) * (x.1 - p.1) - (q.1 - p.1) * (x.0 - p.0);
        let inp = std::mem::take(&mut out);
        for j in 0..inp.len() {
            let (s, e) = (inp[j], inp[(j + 1) % inp.len()]);
            let (ds, de) = (side(s), side(e));
            let cut = |s: PtF, e: PtF| {
                let t = ds / (ds - de);
                (s.0 + t * (e.0 - s.0), s.1 + t * (e.1 - s.1))
            };
            if de >= 0.0 {
                if ds < 0.0 {
                    out.push(cut(s, e));
                }
                out.push(e);
            } else if ds >= 0.0 {
                out.push(cut(s, e));
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

impl Contact {
    /// The contact of two shapes, or None when their supersets share no point (they do not touch).
    pub fn of(a: &Shape, b: &Shape) -> Option<Contact> {
        let c = clip(&superset(a), &superset(b));
        (!c.is_empty()).then_some(Contact(c))
    }

    pub fn points(&self) -> &[PtF] {
        &self.0
    }

    /// The box that holds it, on whole nm.
    pub fn bbox(&self) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in &self.0 {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        Rect::new(x0.floor() as Nm, y0.floor() as Nm, x1.ceil() as Nm, y1.ceil() as Nm)
    }

    /// How far it reaches outside a region made of convex pieces, nm to the nanometre its vertices are rounded to (0
    /// when it lies inside one piece): for each piece the largest distance of a vertex outside it (a convex set holds a
    /// convex polygon when it holds its vertices), and the least of those over the pieces.
    pub fn depth_outside(&self, pieces: &[Shape]) -> f64 {
        pieces
            .iter()
            .map(|p| {
                self.0
                    .iter()
                    .map(|v| {
                        let q = (v.0.round() as Nm, v.1.round() as Nm);
                        (dist(&p.core, &Core::Point(q)) - p.r as f64).max(0.0)
                    })
                    .fold(0.0, f64::max)
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Every point of it lies within `r` of `c`.
    pub fn within(&self, c: (Nm, Nm), r: Nm) -> bool {
        self.0.iter().all(|v| (v.0 - c.0 as f64).hypot(v.1 - c.1 as f64) <= r as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two 1 mm tracks meeting at a common end, at right angles: their contact is the end cap's disc, radius 0.5 mm
    /// about the corner (to the 64-gon's overshoot).
    #[test]
    fn two_legs_at_a_corner_share_the_end_cap() {
        let a = Shape::seg((0, 0), (5_000_000, 0), 500_000);
        let b = Shape::seg((0, 0), (0, 5_000_000), 500_000);
        let c = Contact::of(&a, &b).expect("they touch");
        let far = c.points().iter().map(|p| p.0.hypot(p.1)).fold(0.0, f64::max);
        // The farthest point of the overlap is the far corner of the two strips' square, (0.5, 0.5) mm: 0.7071 mm.
        assert!((far - 707_107.0).abs() < 1_000.0, "{far}");
        // Inside a 1.5 mm square pad centred on the corner: depth 0. Inside a 1 mm one: 0.5 mm square, so the
        // overlap's corner (0.5, 0.5) is at its corner, depth within the overshoot.
        let pad = |h: Nm| Shape::poly(vec![(-h, -h), (h, -h), (h, h), (-h, h)], 0);
        assert_eq!(c.depth_outside(&[pad(750_000)]), 0.0);
        assert!(c.depth_outside(&[pad(500_000)]) < 1_000.0);
        // A 0.6 mm pad: the overlap reaches 0.2 mm past its edge on each axis.
        let d = c.depth_outside(&[pad(300_000)]);
        assert!((d - 282_843.0).abs() < 1_500.0, "{d}");
    }

    #[test]
    fn apart_shapes_have_no_contact() {
        let a = Shape::point((0, 0), 100);
        let b = Shape::point((1_000, 0), 100);
        assert_eq!(Contact::of(&a, &b), None);
    }

    #[test]
    fn the_depth_is_the_least_over_a_pads_pieces() {
        let a = Shape::point((0, 0), 1_000);
        let b = Shape::point((500, 0), 1_000);
        let c = Contact::of(&a, &b).unwrap();
        let far = Shape::point((1_000_000, 0), 10);
        let holds = Shape::point((250, 0), 5_000);
        assert!(c.depth_outside(std::slice::from_ref(&far)) > 900_000.0);
        assert_eq!(c.depth_outside(&[far, holds]), 0.0);
        assert!(c.within((250, 0), 1_000) && !c.within((250, 0), 500));
    }
}
