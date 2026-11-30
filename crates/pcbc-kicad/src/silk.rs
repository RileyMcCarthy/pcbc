//! A footprint's silkscreen as the place stage reads it (direction §4c): every `F.SilkS` drawing as ink (convex pieces
//! swept by half its stroke, in the footprint's frame, mm), whether it reads as a dot, each pad's solder-mask opening
//! (its copper grown by the footprint's or the pad's `solder_mask_margin`), and the Reference field as the library
//! draws it.
//!
//! A drawing's index is its place among the footprint's `F.SilkS` drawings (`fp_line`, `fp_rect`, `fp_circle`,
//! `fp_arc`, `fp_poly`) in file order: the board writer leaves a library drawing out by that index.

use crate::footprint::FootprintError;
use crate::sexp::{parse, Sexp};
use pcbc_model::geom::{hull, Convex};

/// The drawing heads that are silk drawings, in the order the writer counts them.
pub const DRAWINGS: &[&str] = &["fp_line", "fp_rect", "fp_circle", "fp_arc", "fp_poly"];

/// A polygon reads as round when every corner lies within this share of the mean radius of one circle and it has at
/// least `ROUND_CORNERS` corners (direction §4c: "a polygon of eight or more corners on one circle"; the share is a
/// measuring tolerance, not an enforced number, an owner preference: direction §4c "Measuring tolerances", 2026-11-07,
/// the Python tree's `orient.ROUND_TOL`).
pub const ROUND_TOL: f64 = 0.10;
pub const ROUND_CORNERS: usize = 8;

/// One `F.SilkS` drawing of a footprint.
#[derive(Clone, Debug, PartialEq)]
pub struct SilkDrawing {
    pub index: u32,
    /// Its head (`fp_line`, …).
    pub kind: String,
    /// Its ink: convex pieces swept by half the stroke, footprint frame, mm. A superset where a piece is a hull.
    pub ink: Vec<Convex>,
    pub stroke: f64,
    pub filled: bool,
    /// (centre x, centre y, outer diameter) when it reads as a dot (direction §4c: a circle, an arc its stroke closes,
    /// a polygon of eight or more corners on one circle, filled or not).
    pub round: Option<(f64, f64, f64)>,
}

/// The library's Reference field.
#[derive(Clone, Debug, PartialEq)]
pub struct RefField {
    /// Footprint frame, mm, and its own angle.
    pub at: (f64, f64, f64),
    pub layer: String,
    pub size: (f64, f64),
    pub thickness: f64,
    pub hide: bool,
}

/// What the place stage reads of a footprint's silk.
#[derive(Clone, Debug, PartialEq)]
pub struct FootSilk {
    pub drawings: Vec<SilkDrawing>,
    /// Each pad's mask opening margin over its copper, mm, in pad order (the footprint's own `solder_mask_margin`, else
    /// 0: the board's `pad_to_mask_clearance` is 0).
    pub mask_margin: Vec<f64>,
    pub reference: Option<RefField>,
}

fn pair(a: &Sexp) -> Option<(f64, f64)> {
    Some((a.items().get(1)?.number()?, a.items().get(2)?.number()?))
}

fn num_child(n: &Sexp, head: &str) -> Option<f64> {
    n.child(head).and_then(|c| c.items().get(1)).and_then(Sexp::number)
}

/// The circle through three points: centre and radius; None when they are on a line.
fn circle3(a: (f64, f64), m: (f64, f64), b: (f64, f64)) -> Option<((f64, f64), f64)> {
    let d = 2.0 * (a.0 * (m.1 - b.1) + m.0 * (b.1 - a.1) + b.0 * (a.1 - m.1));
    if d.abs() < 1e-12 {
        return None;
    }
    let sq = |p: (f64, f64)| p.0 * p.0 + p.1 * p.1;
    let cx = (sq(a) * (m.1 - b.1) + sq(m) * (b.1 - a.1) + sq(b) * (a.1 - m.1)) / d;
    let cy = (sq(a) * (b.0 - m.0) + sq(m) * (a.0 - b.0) + sq(b) * (m.0 - a.0)) / d;
    Some(((cx, cy), ((a.0 - cx).powi(2) + (a.1 - cy).powi(2)).sqrt()))
}

/// Points along the arc from `a` through `m` to `b`, pushed out so the chords lie outside the arc (a superset).
fn arc_points(a: (f64, f64), m: (f64, f64), b: (f64, f64)) -> Vec<(f64, f64)> {
    let Some(((cx, cy), rad)) = circle3(a, m, b) else { return vec![a, m, b] };
    let ang = |p: (f64, f64)| (p.1 - cy).atan2(p.0 - cx);
    let tau = std::f64::consts::TAU;
    let (t0, tm, t1) = (ang(a), ang(m), ang(b));
    let ccw = |from: f64, to: f64| (to - from).rem_euclid(tau);
    let sweep = if ccw(t0, tm) <= ccw(t0, t1) { ccw(t0, t1) } else { ccw(t0, t1) - tau };
    let n = ((sweep.abs() / 10f64.to_radians()).ceil() as usize).max(1);
    let step = sweep / n as f64;
    let out_r = rad / (step.abs() / 2.0).cos();
    (0..=n)
        .map(|i| {
            let t = t0 + step * i as f64;
            let r = if i == 0 || i == n { rad } else { out_r };
            (cx + r * t.cos(), cy + r * t.sin())
        })
        .collect()
}

fn ring(c: (f64, f64), rad: f64) -> Vec<(f64, f64)> {
    let n = 36;
    let out_r = rad / (std::f64::consts::PI / n as f64).cos();
    (0..n)
        .map(|i| {
            let t = std::f64::consts::TAU * i as f64 / n as f64;
            (c.0 + out_r * t.cos(), c.1 + out_r * t.sin())
        })
        .collect()
}

fn segments(pts: &[(f64, f64)], closed: bool, r: f64) -> Vec<Convex> {
    let mut out: Vec<Convex> = pts.windows(2).map(|w| Convex::new(vec![w[0], w[1]], r)).collect();
    if closed && pts.len() > 2 {
        out.push(Convex::new(vec![pts[pts.len() - 1], pts[0]], r));
    }
    out
}

/// A polygon's corners all on one circle: its centre and radius.
fn round_poly(pts: &[(f64, f64)]) -> Option<((f64, f64), f64)> {
    if pts.len() < ROUND_CORNERS {
        return None;
    }
    let n = pts.len() as f64;
    let c = (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n);
    let rs: Vec<f64> = pts.iter().map(|p| (p.0 - c.0).hypot(p.1 - c.1)).collect();
    let mean = rs.iter().sum::<f64>() / n;
    (mean > 0.0 && rs.iter().all(|r| (r - mean).abs() <= ROUND_TOL * mean)).then_some((c, mean))
}

/// One drawing's ink and roundness.
pub fn drawing(g: &Sexp, index: u32) -> Option<SilkDrawing> {
    let head = g.head()?.to_string();
    let stroke = g.child("stroke").and_then(|s| num_child(s, "width")).or_else(|| num_child(g, "width")).unwrap_or(0.0);
    let filled = g.child("fill").and_then(|f| f.arg(0)).is_some_and(|f| f == "yes" || f == "solid");
    let r = stroke / 2.0;
    let pt = |h: &str| g.child(h).and_then(pair);
    let (ink, round) = match head.as_str() {
        "fp_line" => (vec![Convex::new(vec![pt("start")?, pt("end")?], r)], None),
        "fp_rect" => {
            let (a, b) = (pt("start")?, pt("end")?);
            let corners = vec![(a.0, a.1), (b.0, a.1), (b.0, b.1), (a.0, b.1)];
            (if filled { vec![Convex::new(corners, r)] } else { segments(&corners, true, r) }, None)
        }
        "fp_circle" => {
            let (c, e) = (pt("center")?, pt("end")?);
            let rad = (e.0 - c.0).hypot(e.1 - c.1);
            let ink = if filled { vec![Convex::new(vec![c], rad + r)] } else { segments(&ring(c, rad), true, r) };
            (ink, Some((c.0, c.1, 2.0 * rad + stroke)))
        }
        "fp_arc" => {
            let (a, m, b) = (pt("start")?, pt("mid")?, pt("end")?);
            let pts = arc_points(a, m, b);
            // An arc its stroke closes (the gap between its ends no wider than its line) is a whole circle.
            let closed = (a.0 - b.0).hypot(a.1 - b.1) <= stroke.max(1e-9);
            let round = if closed {
                circle3(a, m, b).map(|(c, rad)| (c.0, c.1, 2.0 * rad + stroke)).or_else(|| {
                    // KiCad's arc whose end is its start: the circle with that point and mid as a diameter.
                    let c = ((a.0 + m.0) / 2.0, (a.1 + m.1) / 2.0);
                    Some((c.0, c.1, (a.0 - m.0).hypot(a.1 - m.1) + stroke))
                })
            } else {
                None
            };
            let ink = match (closed, round) {
                (true, Some((cx, cy, d))) => segments(&ring((cx, cy), (d - stroke) / 2.0), true, r),
                _ => segments(&pts, false, r),
            };
            (ink, round)
        }
        "fp_poly" => {
            let pts: Vec<(f64, f64)> =
                g.child("pts").map(|ps| ps.children("xy").filter_map(pair).collect()).unwrap_or_default();
            if pts.is_empty() {
                return None;
            }
            let ink = if filled { vec![Convex::new(hull(&pts), r)] } else { segments(&pts, true, r) };
            let round = round_poly(&pts).map(|(c, rad)| (c.0, c.1, 2.0 * rad + stroke));
            (ink, round)
        }
        _ => return None,
    };
    Some(SilkDrawing { index, kind: head, ink, stroke, filled, round })
}

/// A footprint's silk (module note).
pub fn read_silk(text: &str) -> Result<FootSilk, FootprintError> {
    let fp = parse(text).map_err(|e| FootprintError(format!("not an S-expression: {e}")))?;
    if fp.head() != Some("footprint") {
        return Err(FootprintError("not a footprint".into()));
    }
    let mut drawings = Vec::new();
    let mut index = 0u32;
    for g in fp.items() {
        if !g.head().is_some_and(|h| DRAWINGS.contains(&h))
            || g.child("layer").and_then(|l| l.arg(0)) != Some("F.SilkS")
        {
            continue;
        }
        if let Some(d) = drawing(g, index) {
            drawings.push(d);
        }
        index += 1;
    }
    let fp_margin = num_child(&fp, "solder_mask_margin").unwrap_or(0.0);
    let mask_margin = fp.children("pad").map(|p| num_child(p, "solder_mask_margin").unwrap_or(fp_margin)).collect();
    let reference = fp.children("property").find(|p| p.arg(0) == Some("Reference")).map(|p| {
        let at = p.child("at");
        let n = |i: usize| at.and_then(|a| a.items().get(i)).and_then(Sexp::number).unwrap_or(0.0);
        let font = p.child("effects").and_then(|e| e.child("font"));
        RefField {
            at: (n(1), n(2), n(3)),
            layer: p.child("layer").and_then(|l| l.arg(0)).unwrap_or_default().to_string(),
            size: font.and_then(|f| f.child("size")).and_then(pair).unwrap_or((1.0, 1.0)),
            thickness: font.and_then(|f| num_child(f, "thickness")).unwrap_or(0.15),
            hide: p.child("hide").and_then(|h| h.arg(0)) == Some("yes"),
        }
    });
    Ok(FootSilk { drawings, mask_margin, reference })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pcbc_model::geom::gap_between;

    #[test]
    fn silk_drawings_are_their_ink_and_dots_are_read_by_shape() {
        let s = read_silk(
            r#"(footprint "X" (solder_mask_margin 0.05)
                (property "Reference" "REF**" (at 0 -1.5 90) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
                (fp_line (start -1 -1) (end 1 -1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
                (fp_line (start -1 1) (end 1 1) (stroke (width 0.1) (type solid)) (layer "F.Fab"))
                (fp_circle (center -1.5 0) (end -1.4 0) (stroke (width 0.2) (type solid)) (fill yes) (layer "F.SilkS"))
                (fp_arc (start 2 0) (mid 2.2 0.2) (end 2.0 0.05) (stroke (width 0.1) (type solid)) (layer "F.SilkS"))
                (fp_poly (pts (xy 0 0) (xy 0.4 0) (xy 0.2 0.3)) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS"))
                (pad "1" smd rect (at 0 0) (size 1 1) (solder_mask_margin 0.1))
                (pad "2" smd rect (at 1 0) (size 1 1)))"#,
        )
        .unwrap();
        // The F.Fab line is not silk; indices count silk drawings only.
        assert_eq!(s.drawings.iter().map(|d| d.index).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
        // A filled circle of radius 0.1 with a 0.2 stroke: 0.4 across.
        let dot = s.drawings[1].round.unwrap();
        assert!((dot.2 - 0.4).abs() < 1e-9, "{dot:?}");
        // An arc whose ends are 0.05 apart under a 0.1 stroke closes: a dot. A triangle is not round.
        assert!(s.drawings[2].round.is_some());
        assert!(s.drawings[3].round.is_none());
        // The line's ink is its stroke: 0.06 either side of y = -1.
        let probe = [Convex::new(vec![(0.0, -0.9)], 0.0)];
        assert!((gap_between(&s.drawings[0].ink, &probe) - 0.04).abs() < 1e-9);
        assert_eq!(s.mask_margin, vec![0.1, 0.05]);
        let r = s.reference.unwrap();
        assert_eq!((r.at, r.layer.as_str(), r.size, r.hide), ((0.0, -1.5, 90.0), "F.SilkS", (1.0, 1.0), false));
    }
}
