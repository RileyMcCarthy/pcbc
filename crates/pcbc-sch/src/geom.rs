//! Sheet geometry: points, boxes, axis-aligned segments, and a symbol's turn (KiCad's rotation and mirror).
//!
//! The sheet's y grows down; a library's grows up. KiCad turns a library offset in the library frame (counter-
//! clockwise), flips y onto the sheet, then mirrors in sheet axes: `x` flips top and bottom, `y` left and right (the
//! Python tree checked this against kicad-cli for every combination, and `score`'s pin-end test checks it against
//! KiCad's own netlist on every build).

use pcbc_model::sch::{Mirror, Side};
use pcbc_model::Bounds;

pub type Pt = (f64, f64);
pub type Rect = Bounds;

/// Distances under this are one point (KiCad's file holds 100 nm; the layout's own arithmetic is far coarser).
pub const EPS: f64 = 1e-3;

pub fn near(a: Pt, b: Pt) -> bool {
    (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS
}

pub fn snap(v: f64, grid: f64) -> f64 {
    (v / grid).round() * grid
}

/// Rounded to the file's 4 decimals, so a computed position equals the one read back.
pub fn q(p: Pt) -> Pt {
    (pcbc_kicad::sheet::q4(p.0), pcbc_kicad::sheet::q4(p.1))
}

pub fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    Bounds::new(x0, y0, x1, y1)
}

pub fn overlap_area(a: &Rect, b: &Rect) -> f64 {
    let w = a.x1.min(b.x1) - a.x0.max(b.x0);
    let h = a.y1.min(b.y1) - a.y0.max(b.y0);
    if w > 0.0 && h > 0.0 {
        w * h
    } else {
        0.0
    }
}

/// The interiors meet (touching edges do not).
pub fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x0 < b.x1 - EPS && b.x0 < a.x1 - EPS && a.y0 < b.y1 - EPS && b.y0 < a.y1 - EPS
}

pub fn translate(r: &Rect, d: Pt) -> Rect {
    Bounds { x0: r.x0 + d.0, y0: r.y0 + d.1, x1: r.x1 + d.0, y1: r.y1 + d.1 }
}

pub fn gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (b.x0 - a.x1).max(a.x0 - b.x1).max(0.0);
    let dy = (b.y0 - a.y1).max(a.y0 - b.y1).max(0.0);
    dx.hypot(dy)
}

pub fn contains(r: &Rect, p: Pt) -> bool {
    p.0 > r.x0 + EPS && p.0 < r.x1 - EPS && p.1 > r.y0 + EPS && p.1 < r.y1 - EPS
}

/// An axis-aligned segment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seg {
    pub a: Pt,
    pub b: Pt,
}

impl Seg {
    pub fn new(a: Pt, b: Pt) -> Seg {
        Seg { a, b }
    }

    pub fn horizontal(&self) -> bool {
        (self.a.1 - self.b.1).abs() < EPS
    }

    pub fn vertical(&self) -> bool {
        (self.a.0 - self.b.0).abs() < EPS
    }

    pub fn len(&self) -> f64 {
        (self.b.0 - self.a.0).hypot(self.b.1 - self.a.1)
    }

    pub fn is_point(&self) -> bool {
        self.len() < EPS
    }

    pub fn bounds(&self) -> Rect {
        rect(self.a.0, self.a.1, self.b.0, self.b.1)
    }

    /// The point lies on the segment, its ends included.
    pub fn touches(&self, p: Pt) -> bool {
        let r = self.bounds();
        if p.0 < r.x0 - EPS || p.0 > r.x1 + EPS || p.1 < r.y0 - EPS || p.1 > r.y1 + EPS {
            return false;
        }
        if self.horizontal() {
            (p.1 - self.a.1).abs() < EPS
        } else if self.vertical() {
            (p.0 - self.a.0).abs() < EPS
        } else {
            false
        }
    }

    /// The point lies on the segment and is neither end.
    pub fn interior(&self, p: Pt) -> bool {
        self.touches(p) && !near(p, self.a) && !near(p, self.b)
    }

    /// Two segments cross at a point inside both (a perpendicular crossing).
    pub fn crosses(&self, o: &Seg) -> bool {
        let (h, v) = if self.horizontal() && o.vertical() {
            (self, o)
        } else if self.vertical() && o.horizontal() {
            (o, self)
        } else {
            return false;
        };
        let (hx0, hx1) = (h.a.0.min(h.b.0), h.a.0.max(h.b.0));
        let (vy0, vy1) = (v.a.1.min(v.b.1), v.a.1.max(v.b.1));
        hx0 + EPS < v.a.0 && v.a.0 < hx1 - EPS && vy0 + EPS < h.a.1 && h.a.1 < vy1 - EPS
    }

    /// Two segments on one line share more than a point.
    pub fn collinear_overlap(&self, o: &Seg) -> bool {
        if self.horizontal() && o.horizontal() && (self.a.1 - o.a.1).abs() < EPS {
            let lo = self.a.0.min(self.b.0).max(o.a.0.min(o.b.0));
            let hi = self.a.0.max(self.b.0).min(o.a.0.max(o.b.0));
            return hi - lo > EPS;
        }
        if self.vertical() && o.vertical() && (self.a.0 - o.a.0).abs() < EPS {
            let lo = self.a.1.min(self.b.1).max(o.a.1.min(o.b.1));
            let hi = self.a.1.max(self.b.1).min(o.a.1.max(o.b.1));
            return hi - lo > EPS;
        }
        false
    }

    /// The segment's interior passes through the box's interior (exact, Liang-Barsky).
    pub fn through(&self, r: &Rect) -> bool {
        let (bx0, by0, bx1, by1) = (r.x0 + EPS, r.y0 + EPS, r.x1 - EPS, r.y1 - EPS);
        if bx0 >= bx1 || by0 >= by1 {
            return false;
        }
        let (x0, y0) = self.a;
        let (dx, dy) = (self.b.0 - x0, self.b.1 - y0);
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for (p, q) in [(-dx, x0 - bx0), (dx, bx1 - x0), (-dy, y0 - by0), (dy, by1 - y0)] {
            if p.abs() < 1e-12 {
                if q < 0.0 {
                    return false;
                }
                continue;
            }
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return false;
            }
        }
        t1 - t0 > 1e-9
    }

    /// A box around the segment, `pad` wide on each side.
    pub fn padded(&self, pad: f64) -> Rect {
        self.bounds().grow(pad)
    }
}

/// A symbol's turn on the sheet: KiCad's rotation (degrees counter-clockwise, a quarter turn) and mirror.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Orient {
    pub rot: u32,
    pub mirror: Option<Mirror>,
}

impl Orient {
    pub const PLAIN: Orient = Orient { rot: 0, mirror: None };

    pub fn new(rot: u32, mirror: Option<Mirror>) -> Orient {
        Orient { rot: rot % 360, mirror }
    }

    /// A library offset (y up) as a sheet offset (y down).
    pub fn apply(&self, l: Pt) -> Pt {
        let (lx, ly) = l;
        let (rx, ry) = match self.rot {
            90 => (-ly, lx),
            180 => (-lx, -ly),
            270 => (ly, -lx),
            _ => (lx, ly),
        };
        let (mut dx, mut dy) = (rx, -ry);
        match self.mirror {
            Some(Mirror::X) => dy = -dy,
            Some(Mirror::Y) => dx = -dx,
            None => {}
        }
        (dx, dy)
    }

    /// A library box as a sheet box.
    pub fn apply_rect(&self, r: &Rect) -> Rect {
        let a = self.apply((r.x0, r.y0));
        let b = self.apply((r.x1, r.y1));
        rect(a.0, a.1, b.0, b.1)
    }

    /// The sheet direction a library direction (degrees, y up) points to.
    pub fn apply_angle(&self, angle: u32) -> Side {
        let (lx, ly) = match angle % 360 {
            0 => (1.0, 0.0),
            90 => (0.0, 1.0),
            180 => (-1.0, 0.0),
            _ => (0.0, -1.0),
        };
        Side::of_vector(self.apply((lx, ly))).unwrap_or(Side::Right)
    }
}

pub fn add(a: Pt, b: Pt) -> Pt {
    (a.0 + b.0, a.1 + b.1)
}

pub fn step(p: Pt, side: Side, d: f64) -> Pt {
    let (vx, vy) = side.vector();
    (p.0 + vx * d, p.1 + vy * d)
}

/// The side a segment from `a` toward `b` runs to.
pub fn side_from(a: Pt, b: Pt) -> Option<Side> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let n = dx.hypot(dy);
    if n < EPS {
        return None;
    }
    Side::of_vector((dx / n, dy / n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_rotates_in_the_library_frame_then_mirrors_on_the_sheet() {
        // R's pin 1 is at library (0, 3.81): up the sheet unturned, left at 90°, right at 270°.
        assert_eq!(Orient::new(0, None).apply((0.0, 3.81)), (0.0, -3.81));
        assert_eq!(Orient::new(90, None).apply((0.0, 3.81)), (-3.81, -0.0));
        assert_eq!(Orient::new(270, None).apply((0.0, 3.81)), (3.81, 0.0));
        assert_eq!(Orient::new(0, Some(Mirror::X)).apply((0.0, 3.81)), (0.0, 3.81));
        assert_eq!(Orient::new(0, Some(Mirror::Y)).apply((5.0, 1.0)), (-5.0, -1.0));
        // A pin at angle 270 points down toward the body (library); on the sheet that is +y.
        assert_eq!(Orient::PLAIN.apply_angle(270), Side::Bottom);
        assert_eq!(Orient::new(0, Some(Mirror::Y)).apply_angle(0), Side::Left);
    }

    #[test]
    fn segments_cross_touch_and_pass_through() {
        let h = Seg::new((0.0, 0.0), (10.0, 0.0));
        let v = Seg::new((5.0, -5.0), (5.0, 5.0));
        assert!(h.crosses(&v));
        assert!(!h.crosses(&Seg::new((5.0, 0.0), (5.0, 5.0))), "a T is no crossing");
        assert!(h.collinear_overlap(&Seg::new((9.0, 0.0), (12.0, 0.0))));
        assert!(!h.collinear_overlap(&Seg::new((10.0, 0.0), (12.0, 0.0))), "end to end is one point");
        assert!(h.interior((3.0, 0.0)) && !h.interior((10.0, 0.0)));
        assert!(h.through(&rect(4.0, -1.0, 6.0, 1.0)));
        assert!(!h.through(&rect(4.0, 0.0, 6.0, 1.0)), "along an edge is not through");
    }
}
