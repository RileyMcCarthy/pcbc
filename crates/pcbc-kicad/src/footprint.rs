//! `.kicad_mod` → pads.

use crate::sexp::{parse, Sexp};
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
            match (a.items().get(1).and_then(Sexp::number), a.items().get(2).and_then(Sexp::number)) {
                (Some(x), Some(y)) => Ok((x, y)),
                _ => Err(FootprintError(format!("pad {number:?}: ({head} …) is not two numbers"))),
            }
        };
        let at = xy("at")?;
        let (w, h) = xy("size")?;
        // `size` is held as the pad lies on the footprint: a pad turned by an angle is its axis-aligned bounding box
        // (exact at a quarter turn, the sizes swapped; a superset otherwise, which is the safe side for an overlap).
        let turn = p.child("at").and_then(|a| a.items().get(3)).and_then(Sexp::number).unwrap_or(0.0);
        let (c, s) = (turn.to_radians().cos().abs(), turn.to_radians().sin().abs());
        let round = |v: f64| (v * 1e9).round() / 1e9;
        let size = (round(w * c + h * s), round(w * s + h * c));
        pads.push(Pad { number, kind: p.arg(1).unwrap_or_default().to_string(), at, size });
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
