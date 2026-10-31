//! `.kicad_mod` → pads.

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
    pub pads: Vec<Pad>,
    pub lcsc_part: Option<String>,
    pub models: Vec<String>,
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
            // A chamfered corner cuts copper away: the rounded rectangle is then a superset.
            let chamfered = ratio("chamfer_ratio") > 0.0 && p.child("chamfer").is_some_and(|c| c.items().len() > 1);
            (vec![Convex::rect(w - 2.0 * r, h - 2.0 * r, r)], !chamfered)
        }
        "trapezoid" => {
            // (rect_delta dx dy) widens one side and narrows the other: the box of the wider side holds it.
            let (dx, dy) = p.child("rect_delta").and_then(pair).unwrap_or((0.0, 0.0));
            (vec![Convex::rect(w + dx.abs(), h + dy.abs(), 0.0)], dx == 0.0 && dy == 0.0)
        }
        "custom" => {
            let anchor_circle = p
                .child("options")
                .and_then(|o| o.child("anchor"))
                .and_then(|a| a.arg(0))
                .is_some_and(|a| a == "circle");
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
                    // An arc and anything else: held by the hull of the points it names, a superset only when it does
                    // not bulge past them, so the gap is not exact.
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
    let mut pads = Vec::new();
    for p in fp.children("pad") {
        let number = p.arg(0).unwrap_or_default().to_string();
        let xy = |head: &str| -> Result<(f64, f64), FootprintError> {
            let a = p.child(head).ok_or_else(|| FootprintError(format!("pad {number:?} has no ({head} …)")))?;
            pair(a).ok_or_else(|| FootprintError(format!("pad {number:?}: ({head} …) is not two numbers")))
        };
        let at = xy("at")?;
        let size = xy("size")?;
        let turn = p.child("at").and_then(|a| a.items().get(3)).and_then(Sexp::number).unwrap_or(0.0);
        let (local, exact) = pad_copper(p, size);
        let copper: Vec<Convex> = local.iter().map(|c| c.placed(turn, at)).collect();
        // `size` is the box centred on the pad that holds its copper, as it lies on the footprint (a turned pad's
        // box, a custom pad's primitives).
        let round = |v: f64| (v * 1e9).round() / 1e9;
        let (mut hx, mut hy) = (0.0f64, 0.0f64);
        for c in &copper {
            let ((x0, y0), (x1, y1)) = c.extent();
            hx = hx.max((x0 - at.0).abs()).max((x1 - at.0).abs());
            hy = hy.max((y0 - at.1).abs()).max((y1 - at.1).abs());
        }
        pads.push(Pad {
            number,
            kind: p.arg(1).unwrap_or_default().to_string(),
            at,
            size: (round(2.0 * hx), round(2.0 * hy)),
            copper,
            exact,
        });
    }
    if pads.is_empty() {
        return Err(FootprintError("no pads".into()));
    }
    let lcsc_part = property(&fp, "LCSC Part").map(|v| v.to_uppercase());
    let models = fp.children("model").filter_map(|m| m.arg(0)).map(str::to_string).collect();
    Ok(Footprint { pads, lcsc_part, models })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
