//! `.kicad_mod` → pads.

use crate::dec::Angle;
use crate::sexp::{parse, Sexp};
use pcbc_model::geom::{area, hull, Convex};
use pcbc_model::Pad;
use std::fmt;

#[derive(Debug)]
pub struct FootprintError(pub String);

impl fmt::Display for FootprintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FootprintError {}

/// What pcbc reads of a footprint: its pads, the `LCSC Part` it records (easyeda2kicad writes it, and it says the
/// footprint is JLC's own for that number), and the 3D models it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    /// The footprint's own name (`(footprint "NAME" …)`).
    pub name: String,
    pub pads: Vec<Pad>,
    pub lcsc_part: Option<String>,
    pub models: Vec<String>,
    /// The box of its `F.CrtYd` drawings, and of its `F.Fab` drawings, in its own frame (mm: x0, y0, x1, y1).
    pub courtyard: Option<(f64, f64, f64, f64)>,
    pub body: Option<(f64, f64, f64, f64)>,
    /// `(attr … exclude_from_bom)`: the part is not bought (a net tie, a fiducial).
    pub exclude_from_bom: bool,
}

/// Every pad of a KiCad 6+ footprint, in file order. A KiCad 5 `(module` file is refused: it cannot be placed.
pub fn read_footprint_pads(text: &str) -> Result<Vec<Pad>, FootprintError> {
    read_footprint(text).map(|f| f.pads)
}

/// The value of a top-level `(property "NAME" "VALUE")` of a footprint or of a library's first symbol, trimmed;
/// None when it is absent or empty.
pub fn property(node: &Sexp, name: &str) -> Option<String> {
    node.children("property")
        .find(|p| p.arg(0) == Some(name))
        .and_then(|p| p.arg(1))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// The `LCSC Part` a `.kicad_mod` or `.kicad_sym` records, upper-cased; None when it records none or does not parse.
pub fn lcsc_part(text: &str) -> Option<String> {
    let root = parse(text).ok()?;
    let node = match root.head() {
        Some("kicad_symbol_lib") => root.child("symbol")?.clone(),
        _ => root,
    };
    property(&node, "LCSC Part").map(|v| v.to_uppercase())
}

fn pair(a: &Sexp) -> Option<(f64, f64)> {
    Some((a.items().get(1)?.number()?, a.items().get(2)?.number()?))
}

/// A pad's copper in its own frame (not turned, centred on its `at`) as convex pieces, and whether they are exact.
fn pad_copper(p: &Sexp, (w, h): (f64, f64)) -> (Vec<Convex>, bool) {
    let shape = p.arg(2).unwrap_or_default();
    let ratio = |head: &str| p.child(head).and_then(|c| c.items().get(1)).and_then(Sexp::number).unwrap_or(0.0);
    match shape {
        "circle" => (vec![Convex::new(vec![(0.0, 0.0)], w / 2.0)], true),
        "oval" => {
            let (l, r) = if w >= h { ((w - h) / 2.0, h / 2.0) } else { ((h - w) / 2.0, w / 2.0) };
            let pts = if w >= h { vec![(-l, 0.0), (l, 0.0)] } else { vec![(0.0, -l), (0.0, l)] };
            (vec![Convex::new(pts, r)], true)
        }
        "roundrect" => {
            let r = ratio("roundrect_rratio").clamp(0.0, 0.5) * w.min(h);
            let corners: Vec<&str> = p
                .child("chamfer")
                .map(|c| c.items().iter().skip(1).filter_map(Sexp::text).collect())
                .unwrap_or_default();
            let c = ratio("chamfer_ratio").clamp(0.0, 0.5) * w.min(h);
            if c <= 0.0 || corners.is_empty() {
                return (vec![Convex::rect(w - 2.0 * r, h - 2.0 * r, r)], true);
            }
            if r > 0.0 {
                // Rounded corners beside sharp chamfers are no polygon swept by one radius: the rounded rectangle
                // holds it (a superset).
                return (vec![Convex::rect(w - 2.0 * r, h - 2.0 * r, r)], false);
            }
            // Square corners and chamfers: the copper is the rectangle with those corners cut, a convex polygon.
            let (x, y) = (w / 2.0, h / 2.0);
            let mut pts = Vec::new();
            // KiCad's corner names in the pad's frame (y down), walked round the rectangle.
            for (name, (cx, cy), (ax, ay), (bx, by)) in [
                ("top_left", (-x, -y), (0.0, 1.0), (1.0, 0.0)),
                ("top_right", (x, -y), (-1.0, 0.0), (0.0, 1.0)),
                ("bottom_right", (x, y), (0.0, -1.0), (-1.0, 0.0)),
                ("bottom_left", (-x, y), (1.0, 0.0), (0.0, -1.0)),
            ] {
                if corners.contains(&name) {
                    pts.push((cx + ax * c, cy + ay * c));
                    pts.push((cx + bx * c, cy + by * c));
                } else {
                    pts.push((cx, cy));
                }
            }
            (vec![Convex::new(pts, 0.0)], true)
        }
        "trapezoid" => {
            // (rect_delta dx dy) widens one side and narrows the other: the box of the wider side holds it.
            let (dx, dy) = p.child("rect_delta").and_then(pair).unwrap_or((0.0, 0.0));
            (vec![Convex::rect(w + dx.abs(), h + dy.abs(), 0.0)], dx == 0.0 && dy == 0.0)
        }
        "custom" => {
            // KiCad's anchor is a circle unless `(options (anchor rect))` says otherwise (pcbnew 10.0.6 reads a custom
            // pad written without options as PAD_SHAPE_CIRCLE).
            let anchor_circle =
                p.child("options").and_then(|o| o.child("anchor")).and_then(|a| a.arg(0)).is_none_or(|a| a == "circle");
            let mut out =
                vec![if anchor_circle { Convex::new(vec![(0.0, 0.0)], w / 2.0) } else { Convex::rect(w, h, 0.0) }];
            let mut exact = true;
            for prim in p.child("primitives").map(Sexp::items).unwrap_or(&[]).iter().skip(1) {
                let width = prim
                    .child("width")
                    .or_else(|| prim.child("stroke").and_then(|s| s.child("width")))
                    .and_then(|x| x.items().get(1))
                    .and_then(Sexp::number)
                    .unwrap_or(0.0);
                let filled = prim.child("fill").and_then(|f| f.arg(0)).is_some_and(|f| f == "yes" || f == "solid");
                let r = width / 2.0;
                let pt = |head: &str| prim.child(head).and_then(pair);
                match prim.head() {
                    Some("gr_poly") => {
                        let pts: Vec<(f64, f64)> = prim
                            .child("pts")
                            .map(|ps| ps.children("xy").filter_map(pair).collect())
                            .unwrap_or_default();
                        let h = hull(&pts);
                        // A concave outline, or an unfilled one, is held by its hull: a superset.
                        if !filled || (area(&h) - area(&pts)).abs() > 1e-9 {
                            exact = false;
                        }
                        out.push(Convex::new(h, r));
                    }
                    Some("gr_rect") => match (pt("start"), pt("end")) {
                        (Some(a), Some(b)) => {
                            exact &= filled;
                            out.push(Convex::new(vec![(a.0, a.1), (b.0, a.1), (b.0, b.1), (a.0, b.1)], r));
                        }
                        _ => exact = false,
                    },
                    Some("gr_circle") => match (pt("center"), pt("end")) {
                        (Some(c), Some(e)) => {
                            exact &= filled;
                            out.push(Convex::new(vec![c], ((e.0 - c.0).powi(2) + (e.1 - c.1).powi(2)).sqrt() + r));
                        }
                        _ => exact = false,
                    },
                    Some("gr_line") => match (pt("start"), pt("end")) {
                        (Some(a), Some(b)) => out.push(Convex::new(vec![a, b], r)),
                        _ => exact = false,
                    },
                    // An arc: the circle through its three points, walked from start through mid to end by a polygon
                    // whose sides touch the arc from outside, then its hull swept by half the stroke: a superset (the
                    // hull fills the chord), never a subset.
                    Some("gr_arc") => match (pt("start"), pt("mid"), pt("end")) {
                        (Some(a), Some(m), Some(b)) => {
                            exact = false;
                            out.push(Convex::new(hull(&arc_outside(a, m, b)), r));
                        }
                        _ => exact = false,
                    },
                    // Anything else: held by the hull of the points it names, not exact.
                    _ => {
                        let pts: Vec<(f64, f64)> = prim.items().iter().skip(1).filter_map(pair).collect();
                        if !pts.is_empty() {
                            out.push(Convex::new(hull(&pts), r));
                        }
                        exact = false;
                    }
                }
            }
            (out, exact)
        }
        // rect, and a shape KiCad may add: its box.
        other => (vec![Convex::rect(w, h, 0.0)], other == "rect"),
    }
}

/// Points whose hull holds the arc from `a` through `m` to `b`: the arc's circle walked in steps of at most 15
/// degrees, each step's points pushed out by 1/cos(half the step) so the polygon's sides lie outside the arc. Three
/// points on a line are their segment.
fn arc_outside(a: (f64, f64), m: (f64, f64), b: (f64, f64)) -> Vec<(f64, f64)> {
    let d = 2.0 * (a.0 * (m.1 - b.1) + m.0 * (b.1 - a.1) + b.0 * (a.1 - m.1));
    if d.abs() < 1e-12 {
        return vec![a, m, b];
    }
    let sq = |p: (f64, f64)| p.0 * p.0 + p.1 * p.1;
    let cx = (sq(a) * (m.1 - b.1) + sq(m) * (b.1 - a.1) + sq(b) * (a.1 - m.1)) / d;
    let cy = (sq(a) * (b.0 - m.0) + sq(m) * (a.0 - b.0) + sq(b) * (m.0 - a.0)) / d;
    let rad = ((a.0 - cx).powi(2) + (a.1 - cy).powi(2)).sqrt();
    let ang = |p: (f64, f64)| (p.1 - cy).atan2(p.0 - cx);
    let tau = std::f64::consts::TAU;
    let (t0, tm, t1) = (ang(a), ang(m), ang(b));
    // The sweep from a to b that passes m.
    let ccw = |from: f64, to: f64| (to - from).rem_euclid(tau);
    let sweep = if ccw(t0, tm) <= ccw(t0, t1) { ccw(t0, t1) } else { ccw(t0, t1) - tau };
    let n = ((sweep.abs() / 15f64.to_radians()).ceil() as usize).max(1);
    let step = sweep / n as f64;
    let out_r = rad / (step.abs() / 2.0).cos();
    let mut pts = vec![a, b];
    for i in 0..=n {
        let t = t0 + step * i as f64;
        pts.push((cx + out_r * t.cos(), cy + out_r * t.sin()));
    }
    pts
}

/// A pad's `(drill d)`, `(drill oval w h)`, with an optional `(offset x y)`; None for a drill of no size.
fn drill(d: &Sexp) -> Option<pcbc_model::Drill> {
    let items = d.items();
    let nums: Vec<f64> = items.iter().skip(1).filter_map(Sexp::number).collect();
    let oval = items.get(1).and_then(Sexp::text) == Some("oval");
    let size = match (oval, nums.as_slice()) {
        (true, [w, h, ..]) => (*w, *h),
        (_, [w, ..]) => (*w, *w),
        _ => return None,
    };
    let offset = d.child("offset").and_then(pair).unwrap_or((0.0, 0.0));
    (size.0 > 0.0 && size.1 > 0.0).then_some(pcbc_model::Drill { size, offset })
}

/// One `(pad …)` of a footprint, its copper in the footprint's frame. `frame` is the angle the pad's frame is already
/// turned by: zero in a library footprint, the footprint's angle on a board, where KiCad writes each pad's angle
/// absolute and its position local.
pub fn read_pad(p: &Sexp, frame: Angle) -> Result<Pad, FootprintError> {
    let number = p.arg(0).unwrap_or_default().to_string();
    let xy = |head: &str| -> Result<(f64, f64), FootprintError> {
        let a = p.child(head).ok_or_else(|| FootprintError(format!("pad {number:?} has no ({head} …)")))?;
        pair(a).ok_or_else(|| FootprintError(format!("pad {number:?}: ({head} …) is not two numbers")))
    };
    let at = xy("at")?;
    let size = xy("size")?;
    let written = match p.child("at").and_then(|a| a.items().get(3)) {
        Some(a) => Angle::new(a.dec().map_err(|e| FootprintError(format!("pad {number:?}: its angle is {e}")))?),
        None => Angle::ZERO,
    };
    let turn = (written - frame).to_f64();
    let (local, exact) = pad_copper(p, size);
    let copper: Vec<Convex> = local.iter().map(|c| c.placed(turn, at)).collect();
    // `size` is the box centred on the pad that holds its copper, as it lies on the footprint (a turned pad's box, a
    // custom pad's primitives).
    let round = |v: f64| (v * 1e9).round() / 1e9;
    let (mut hx, mut hy) = (0.0f64, 0.0f64);
    for c in &copper {
        let ((x0, y0), (x1, y1)) = c.extent();
        hx = hx.max((x0 - at.0).abs()).max((x1 - at.0).abs());
        hy = hy.max((y0 - at.1).abs()).max((y1 - at.1).abs());
    }
    let layers: Vec<String> = p
        .child("layers")
        .map(|l| l.items().iter().skip(1).filter_map(Sexp::text).map(str::to_string).collect())
        .unwrap_or_default();
    Ok(Pad {
        number,
        kind: p.arg(1).unwrap_or_default().to_string(),
        at,
        size: (round(2.0 * hx), round(2.0 * hy)),
        copper,
        exact,
        angle: turn,
        layers,
        drill: p.child("drill").and_then(drill),
        mask_margin: p.child("solder_mask_margin").and_then(|m| m.arg(0)).and_then(|v| v.parse().ok()).unwrap_or(0.0),
    })
}

/// A footprint: its pads, its `LCSC Part`, its 3D models.
pub fn read_footprint(text: &str) -> Result<Footprint, FootprintError> {
    let fp = parse(text).map_err(|e| FootprintError(format!("not an S-expression: {e}")))?;
    match fp.head() {
        Some("footprint") => {}
        Some("module") => {
            return Err(FootprintError("KiCad 5 '(module' format; kicad-cli fp upgrade converts it".into()))
        }
        _ => return Err(FootprintError("not a footprint".into())),
    }
    let mut pads = fp.children("pad").map(|p| read_pad(p, Angle::ZERO)).collect::<Result<Vec<_>, _>>()?;
    // A footprint's own margin holds for every pad that writes none.
    if let Some(m) = fp.child("solder_mask_margin").and_then(|m| m.arg(0)).and_then(|v| v.parse::<f64>().ok()) {
        for (pad, node) in pads.iter_mut().zip(fp.children("pad")) {
            if node.child("solder_mask_margin").is_none() {
                pad.mask_margin = m;
            }
        }
    }
    if pads.is_empty() {
        return Err(FootprintError("no pads".into()));
    }
    let lcsc_part = property(&fp, "LCSC Part").map(|v| v.to_uppercase());
    let models = fp.children("model").filter_map(|m| m.arg(0)).map(str::to_string).collect();
    let name = fp.arg(0).unwrap_or_default().to_string();
    Ok(Footprint {
        name,
        pads,
        lcsc_part,
        models,
        courtyard: layer_box(&fp, "F.CrtYd"),
        body: layer_box(&fp, "F.Fab"),
        exclude_from_bom: fp.child("attr").is_some_and(|a| a.items().iter().any(|x| x.text() == Some("exclude_from_bom"))),
    })
}

/// The box of every drawing (`fp_line`, `fp_rect`, `fp_circle`, `fp_arc`, `fp_poly`) a footprint has on `layer`, in
/// its own frame, its strokes left out (a courtyard is its centre line, as KiCad's courtyard test reads it).
pub fn layer_box(fp: &Sexp, layer: &str) -> Option<(f64, f64, f64, f64)> {
    let mut b: Option<(f64, f64, f64, f64)> = None;
    let mut add = |(x, y): (f64, f64)| {
        b = Some(match b {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    };
    for g in fp.items() {
        let head = g.head().unwrap_or_default();
        if !matches!(head, "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly") {
            continue;
        }
        if g.child("layer").and_then(|l| l.arg(0)) != Some(layer) {
            continue;
        }
        let pt = |h: &str| g.child(h).and_then(pair);
        match head {
            "fp_circle" => {
                if let (Some(c), Some(e)) = (pt("center"), pt("end")) {
                    let r = (e.0 - c.0).hypot(e.1 - c.1);
                    add((c.0 - r, c.1 - r));
                    add((c.0 + r, c.1 + r));
                }
            }
            "fp_arc" => {
                if let (Some(a), Some(m), Some(e)) = (pt("start"), pt("mid"), pt("end")) {
                    for p in arc_outside(a, m, e) {
                        add(p);
                    }
                }
            }
            "fp_poly" => {
                for p in g.child("pts").map(|ps| ps.children("xy").filter_map(pair).collect::<Vec<_>>()).unwrap_or_default() {
                    add(p);
                }
            }
            _ => {
                for h in ["start", "end"] {
                    if let Some(p) = pt(h) {
                        add(p);
                    }
                }
            }
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pad_carries_its_angle_layers_and_hole() {
        let t = r#"(footprint "X" (pad "1" thru_hole oval (at 1 2 90) (size 1.2 2) (drill oval 0.6 1.1 (offset 0.1 0)) (layers "*.Cu" "*.Mask"))
            (pad "2" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask"))
            (pad "" np_thru_hole circle (at 3 0) (size 1 1) (drill 1) (layers "*.Cu" "*.Mask")))"#;
        let p = read_footprint_pads(t).unwrap();
        assert_eq!(p[0].angle, 90.0);
        assert_eq!(p[0].layers, vec!["*.Cu".to_string(), "*.Mask".to_string()]);
        assert_eq!(p[0].drill, Some(pcbc_model::Drill { size: (0.6, 1.1), offset: (0.1, 0.0) }));
        assert_eq!(p[1].drill, None);
        assert_eq!(p[1].layers[0], "F.Cu");
        assert_eq!(p[2].drill, Some(pcbc_model::Drill { size: (1.0, 1.0), offset: (0.0, 0.0) }));
    }

    #[test]
    fn reads_pads() {
        let pads = read_footprint_pads(r#"(footprint "X" (pad "1" smd rect (at -1 0) (size 0.6 0.5)) (pad "" np_thru_hole circle (at 0 1) (size 1 1)))"#).unwrap();
        assert_eq!(pads.len(), 2);
        assert_eq!(pads[0].number, "1");
        assert_eq!(pads[0].at, (-1.0, 0.0));
        assert_eq!(pads[1].kind, "np_thru_hole");
    }

    #[test]
    fn a_pad_with_no_position_is_an_error_and_a_turned_pad_is_its_box() {
        assert!(read_footprint_pads(r#"(footprint "X" (pad "1" smd rect (size 1 1)))"#).is_err());
        let p = read_footprint_pads(
            r#"(footprint "X" (pad "1" smd rect (at 0 0 90) (size 2 1)) (pad "2" smd rect (at 3 0 45) (size 2 0)))"#,
        )
        .unwrap();
        assert_eq!(p[0].size, (1.0, 2.0));
        assert!((p[1].size.0 - 2.0 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    }

    /// Each shape's copper: a gap measured on it is the gap KiCad draws.
    #[test]
    fn pad_shapes_are_their_copper() {
        let p = read_footprint_pads(
            r#"(footprint "X"
                (pad "1" smd roundrect (at 0 0) (size 1 0.6) (roundrect_rratio 0.25))
                (pad "2" smd circle (at 2 0) (size 0.6 0.6))
                (pad "3" thru_hole oval (at 0 2) (size 0.6 1.6))
                (pad "4" smd custom (at 4 0) (size 0.005 0.005) (options (clearance outline) (anchor circle))
                  (primitives (gr_poly (pts (xy 0.3 0.65) (xy 0.3 -0.65) (xy -0.3 -0.65) (xy -0.3 0.65)) (width 0.1) (fill yes)))))"#,
        )
        .unwrap();
        // The circle's edge is 1.7 from the origin; the roundrect's flat side is 0.5 out: 1.2.
        let (g, exact) = p[0].gap(&p[1]);
        assert!((g - 1.2).abs() < 1e-9 && exact, "{g}");
        // The oval's end is 2 - 0.8 = 1.2 below the origin; the roundrect's flat side 0.3: 0.9.
        assert!((p[0].gap(&p[2]).0 - 0.9).abs() < 1e-9);
        // The custom pad's copper is its polygon swept by half its stroke: 0.35 x 0.7 half extents, not the anchor.
        assert_eq!(p[3].size, (0.7, 1.4));
        assert!((p[1].gap(&p[3]).0 - (2.0 - 0.3 - 0.35)).abs() < 1e-9);
        // The roundrect's corner is round: diagonal from a point beyond it, the gap is to the arc.
        assert!(p.iter().all(|x| x.exact));
        // A chamfered corner is cut from the rounded rectangle pcbc draws: a superset, so not exact.
        let ch = read_footprint_pads(
            r#"(footprint "X" (pad "1" smd roundrect (at 0 0) (size 1 0.6) (roundrect_rratio 0.25) (chamfer_ratio 0.2) (chamfer top_left)))"#,
        )
        .unwrap();
        assert!(!ch[0].exact);
        let corner = Pad::rect("x", "smd", (1.0, 1.0), (0.0, 0.0));
        let got = p[0].gap(&corner).0;
        assert!((got - ((1.0f64 - 0.35).hypot(1.0 - 0.15) - 0.15)).abs() < 1e-9, "{got}");
    }

    #[test]
    fn reads_the_lcsc_part_and_the_models() {
        let f = read_footprint(
            r#"(footprint "X" (property "LCSC Part" " c191884 ") (pad "1" smd rect (at 0 0) (size 1 1)) (model "x.step" (offset (xyz 0 0 0))))"#,
        )
        .unwrap();
        assert_eq!(f.lcsc_part.as_deref(), Some("C191884"));
        assert_eq!(f.models, ["x.step"]);
        let sym = r#"(kicad_symbol_lib (symbol "D" (property "LCSC Part" "C2286") (symbol "D_1_1" (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;
        assert_eq!(lcsc_part(sym).as_deref(), Some("C2286"));
        assert_eq!(lcsc_part(r#"(footprint "Y" (property "LCSC Part" ""))"#), None);
    }

    #[test]
    fn refuses_kicad5() {
        assert!(read_footprint_pads("(module X (pad 1 smd rect))").is_err());
    }

    /// A square-cornered pad with chamfers is its polygon, exact: chamfers on the far corners leave the facing edges,
    /// so the gap is the facing edges' (refutation round 3: 0.1 mm, once only a bound).
    #[test]
    fn a_chamfered_square_pad_is_exact_and_its_far_chamfers_keep_the_facing_gap() {
        let p = read_footprint_pads(
            r#"(footprint "X"
                (pad "1" smd roundrect (at -0.45 0) (size 0.8 0.8) (roundrect_rratio 0) (chamfer_ratio 0.25) (chamfer top_left bottom_left))
                (pad "2" smd roundrect (at 0.45 0) (size 0.8 0.8) (roundrect_rratio 0) (chamfer_ratio 0.25) (chamfer top_right bottom_right)))"#,
        )
        .unwrap();
        let (g, exact) = p[0].gap(&p[1]);
        assert!(exact && (g - 0.1).abs() < 1e-9, "{g} {exact}");
        // A chamfer cuts its corner away: pad 2 lies below and to the right, so its nearest copper on pad 1 is the
        // bottom-right corner; cut 0.2 each way, the nearest point is (-0.25, 0.4), not (-0.05, 0.4).
        let q = read_footprint_pads(
            r#"(footprint "X"
                (pad "1" smd roundrect (at -0.45 0) (size 0.8 0.8) (roundrect_rratio 0) (chamfer_ratio 0.25) (chamfer bottom_right))
                (pad "2" smd rect (at 0.45 2) (size 0.8 0.8)))"#,
        )
        .unwrap();
        let (g2, exact2) = q[0].gap(&q[1]);
        assert!(exact2 && (g2 - (0.3f64.powi(2) + 1.2f64.powi(2)).sqrt()).abs() < 1e-9, "{g2}");
        // Rounded corners beside a chamfer: held by the rounded rectangle, not exact.
        let r = read_footprint_pads(
            r#"(footprint "X" (pad "1" smd roundrect (at 0 0) (size 0.8 0.8) (roundrect_rratio 0.25) (chamfer_ratio 0.25) (chamfer top_left)) (pad "2" smd rect (at 2 0) (size 0.8 0.8)))"#,
        )
        .unwrap();
        assert!(!r[0].gap(&r[1]).1);
    }

    /// An arc in a custom pad is held by a polygon outside it: an r = 0.6 arc through 180 degrees bulges to x = -0.6,
    /// past the hull of its three points (-0.5796 at the mid point); the gap to a pad whose edge is at x = -0.77 is at
    /// most the true 0.12 mm (refutation round 3: 0.1404 was reported "at least" and passed).
    #[test]
    fn an_arc_in_a_custom_pad_is_held_from_outside() {
        let p = read_footprint_pads(
            r#"(footprint "X"
                (pad "1" smd custom (at 0 0) (size 0.005 0.005) (options (clearance outline) (anchor circle))
                  (primitives (gr_arc (start -0.519615 0.3) (mid -0.579555 -0.155291) (end -0.3 -0.519615) (width 0.1))))
                (pad "2" smd rect (at -1.17 0) (size 0.8 0.8)))"#,
        )
        .unwrap();
        let (g, exact) = p[0].gap(&p[1]);
        assert!(!exact);
        assert!(g <= 0.12 + 1e-9, "{g}: the measured gap must not exceed the true one");
        assert!(g > 0.11, "{g}: the polygon is close to the arc");
    }
}
