//! The AI's copper (docs/rust-architecture.md §24.2): decisions in `layout.core.star`, one line each, every line a
//! lock. A `Track` is one polyline on one copper layer, a `Via` one through via, `Angles` the board's opt-in extra
//! exact directions (direction §0.7). Coordinates are integer nanometres in the frame (x right, y down). A decision
//! carries no physics: an omitted width or via size is the compiled one (or the profile's via), resolved by the judge.

use crate::layout::Nm;
use crate::Span;
use serde::{Deserialize, Serialize};
use std::fmt;

/// A compiled link's key as `CompiledLink` spells it: `from->to` (`J_IN.1->C_IN2.1`, `J1.A4B9->tee(J1.VBUS)`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LinkKey {
    pub from: String,
    pub to: String,
}

impl LinkKey {
    pub fn parse(text: &str) -> Option<LinkKey> {
        let (from, to) = text.split_once("->")?;
        let (from, to) = (from.trim(), to.trim());
        (!from.is_empty() && !to.is_empty()).then(|| LinkKey { from: from.to_string(), to: to.to_string() })
    }
}

impl fmt::Display for LinkKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}->{}", self.from, self.to)
    }
}

/// `Track(NET, id=, layer=, pts=[(x, y), …], width=, link=)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub net: String,
    pub id: String,
    pub layer: String,
    /// Two or more points, no two consecutive equal.
    pub pts: Vec<(Nm, Nm)>,
    /// Written; None: the link's compiled width on this layer, or the fab's narrowest track off any link.
    pub width: Option<Nm>,
    /// The compiled link this copper is, as written; None: the net's off-path copper.
    pub link: Option<LinkKey>,
    pub at: Span,
}

/// `Via(NET, id=, at=(x, y), drill=, diameter=, link=)`: a through via.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViaDecl {
    pub net: String,
    pub id: String,
    pub at_nm: (Nm, Nm),
    /// Written; None: the fab profile's via.
    pub drill: Option<Nm>,
    pub diameter: Option<Nm>,
    pub link: Option<LinkKey>,
    pub at: Span,
}

/// `Angles(extra=[(a, b), …], source=)`: directions a leg may take besides 0, 45 and 90 degrees, declared once
/// (direction §0.7's opt-in: a part placed at an angle). A direction (a, b) allows every leg parallel to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Angles {
    pub extra: Vec<(i64, i64)>,
    pub source: Option<String>,
    pub at: Span,
}

impl Angles {
    /// The directions written, each reduced to its lowest terms and pointing into x > 0 (or straight down).
    pub fn reduced(&self) -> Vec<(i64, i64)> {
        fn gcd(a: i64, b: i64) -> i64 {
            if b == 0 {
                a.abs()
            } else {
                gcd(b, a % b)
            }
        }
        let mut out: Vec<(i64, i64)> = self
            .extra
            .iter()
            .filter(|(a, b)| (*a, *b) != (0, 0))
            .map(|&(a, b)| {
                let g = gcd(a, b).max(1);
                let (a, b) = (a / g, b / g);
                if a < 0 || (a == 0 && b < 0) {
                    (-a, -b)
                } else {
                    (a, b)
                }
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_key_reads_back() {
        let k = LinkKey::parse("J1.A4B9->tee(J1.VBUS)").unwrap();
        assert_eq!((k.from.as_str(), k.to.as_str()), ("J1.A4B9", "tee(J1.VBUS)"));
        assert_eq!(k.to_string(), "J1.A4B9->tee(J1.VBUS)");
        assert!(LinkKey::parse("J1.1").is_none() && LinkKey::parse("->x").is_none());
    }

    #[test]
    fn a_direction_is_reduced() {
        let a = Angles { extra: vec![(4, 2), (-2, -1), (0, -3), (0, 0)], source: None, at: Span::new("f", 1, 1) };
        assert_eq!(a.reduced(), vec![(0, 1), (2, 1)]);
    }
}
