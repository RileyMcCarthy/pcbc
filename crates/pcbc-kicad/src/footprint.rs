//! `.kicad_mod` → pads.

use crate::sexp::parse;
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

/// Every pad of a KiCad 6+ footprint, in file order. A KiCad 5 `(module` file is refused: it cannot be placed.
pub fn read_footprint_pads(text: &str) -> Result<Vec<Pad>, FootprintError> {
    let fp = parse(text).map_err(|e| FootprintError(format!("not an S-expression: {e}")))?;
    match fp.head() {
        Some("footprint") => {}
        Some("module") => {
            return Err(FootprintError("KiCad 5 '(module' format; kicad-cli fp upgrade converts it".into()))
        }
        _ => return Err(FootprintError("not a footprint".into())),
    }
    let pads = fp
        .children("pad")
        .map(|p| {
            let xy = |head: &str| {
                p.child(head)
                    .map(|a| {
                        (
                            a.items().get(1).and_then(|v| v.number()).unwrap_or(0.0),
                            a.items().get(2).and_then(|v| v.number()).unwrap_or(0.0),
                        )
                    })
                    .unwrap_or((0.0, 0.0))
            };
            // A pad turned a quarter turn lies with its size swapped; `size` is held as it lies on the footprint.
            let turn = p.child("at").and_then(|a| a.items().get(3)).and_then(|v| v.number()).unwrap_or(0.0);
            let (w, h) = xy("size");
            let size = if (turn.rem_euclid(180.0) - 90.0).abs() < 1e-9 { (h, w) } else { (w, h) };
            Pad {
                number: p.arg(0).unwrap_or_default().to_string(),
                kind: p.arg(1).unwrap_or_default().to_string(),
                at: xy("at"),
                size,
            }
        })
        .collect::<Vec<_>>();
    if pads.is_empty() {
        return Err(FootprintError("no pads".into()));
    }
    Ok(pads)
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
    fn refuses_kicad5() {
        assert!(read_footprint_pads("(module X (pad 1 smd rect))").is_err());
    }
}
