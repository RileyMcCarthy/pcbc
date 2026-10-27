//! The part library: what a part declares about itself and its land, asked of the part alone.
//!
//! `symmetric=` (owner, 2026-10-26, direction §4c G1: *"refuse symmetric on non-interchangeable parts"*): a declared
//! turn is accepted only where every pin it moves lands on an electrically interchangeable pin, both typed passive (or
//! unspecified) and named by a number alone (`1`, `P1`, `Pin_1`). A diode (prefix `D`/`LED`), a cathode or `+` pin,
//! a pin with a function of its own moved onto another, or a pin moved onto a pad no pin has, is a fact naming the
//! pins. Carried from the Python tree's `orient.refused_turns`; the land fit is its `fit` (pads turned about the centre
//! of their box land on pads of the same kind and size within 0.03 mm, `FIT_TOL`).

use crate::Index;
use pcbc_model::{Fact, Pad, PartDef, PartKind, Subject};

const FIT_TOL: f64 = 0.03;
const POLAR_PREFIX: &[&str] = &["D", "LED"];
const CATHODE: &[&str] = &["K", "KA", "CATHODE"];

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    for part in idx.design.library.iter().filter(|p| p.kind == PartKind::Fetched) {
        if let Some(why) = refused_turns(part) {
            facts.push(
                Fact::error("part.symmetric", format!("{}: {why}", part.name))
                    .at(Some(part.defined_at.clone()))
                    .subject(Subject::Library { part: part.key.clone() }),
            );
        }
    }
}

/// `(?i)(P|PIN_?)?0*\d+`: a pin named by a number alone.
fn plain_name(name: &str) -> bool {
    let upper = name.to_uppercase();
    let rest = upper.strip_prefix("PIN_").or_else(|| upper.strip_prefix("PIN")).or_else(|| upper.strip_prefix('P'));
    let digits = rest.unwrap_or(&upper);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

/// KiCad's rotation for a y-down frame (the Python tree's `silk._rot_pt`).
fn rot(x: f64, y: f64, deg: f64) -> (f64, f64) {
    let a = (-deg).to_radians();
    let (c, s) = (a.cos(), a.sin());
    (x * c - y * s, x * s + y * c)
}

/// The pad permutation when the land turns `deg` about the centre of its pads, or None when some pad lands on no pad
/// of the same kind and size.
fn fit(pads: &[Pad], deg: u32) -> Option<Vec<(usize, usize)>> {
    let xs = pads.iter().map(|p| p.at.0);
    let ys = pads.iter().map(|p| p.at.1);
    let (x0, x1) = (xs.clone().fold(f64::INFINITY, f64::min), xs.fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (ys.clone().fold(f64::INFINITY, f64::min), ys.fold(f64::NEG_INFINITY, f64::max));
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let quarter = deg % 180 == 90;
    let mut perm = Vec::new();
    for (i, p) in pads.iter().enumerate() {
        let (qx, qy) = rot(p.at.0 - cx, p.at.1 - cy, f64::from(deg));
        let (qx, qy) = (qx + cx, qy + cy);
        let size = if quarter { (p.size.1, p.size.0) } else { p.size };
        let hit = pads.iter().position(|o| {
            (o.at.0 - qx).abs() <= FIT_TOL
                && (o.at.1 - qy).abs() <= FIT_TOL
                && o.kind == p.kind
                && (o.size.0 - size.0).abs() < FIT_TOL
                && (o.size.1 - size.1).abs() < FIT_TOL
        })?;
        perm.push((i, hit));
    }
    Some(perm)
}

fn refused_turns(part: &PartDef) -> Option<String> {
    let declared = part.symmetric.as_ref().filter(|t| !t.is_empty())?;
    let mut out: Vec<String> = Vec::new();
    if POLAR_PREFIX.contains(&part.prefix.to_uppercase().as_str()) {
        out.push(format!("it is a diode (prefix {})", part.prefix));
    }
    for pin in &part.pins {
        if CATHODE.contains(&pin.name.to_uppercase().as_str()) {
            out.push(format!("its pin {} is a cathode", pin.name));
        } else if pin.name == "+" {
            out.push(format!("its pin {} is the +", pin.name));
        }
    }
    let owner = |num: &str| part.pins.iter().find(|p| p.pads.iter().any(|n| n == num));
    let words = |num: &str| match owner(num) {
        None => format!("pad {num} (no pin)"),
        Some(p) => format!("pin {} (pad {num}, {})", p.name, p.etype),
    };
    let plain = |num: &str| {
        owner(num).is_some_and(|p| matches!(p.etype.as_str(), "passive" | "unspecified") && plain_name(&p.name))
    };
    for &deg in declared {
        let Some(perm) = fit(&part.pads, deg) else { continue };
        let mut seen: Vec<(&str, &str)> = Vec::new();
        for (i, j) in perm {
            let (a, b) = (part.pads[i].number.as_str(), part.pads[j].number.as_str());
            let same = owner(a).is_some() && owner(a).map(|p| &p.name) == owner(b).map(|p| &p.name);
            if a.is_empty() || same || seen.contains(&(a, b)) || (plain(a) && plain(b)) {
                continue;
            }
            seen.push((a, b));
        }
        if !seen.is_empty() {
            out.push(format!(
                "turned {deg} degrees {}",
                seen.iter().map(|(a, b)| format!("{} lands on {}", words(a), words(b))).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    if out.is_empty() {
        return None;
    }
    let turns = match declared.as_slice() {
        [one] => format!("{one},"),
        many => many.iter().map(u32::to_string).collect::<Vec<_>>().join(", "),
    };
    Some(format!(
        "symmetric=({turns}) is refused: {} — a part is declared its own turned self only where every pin a turn moves lands on an interchangeable pin, each typed passive or unspecified and named by its number alone (direction §4c G1)",
        out.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn plain_names_are_numbers_alone() {
        for n in ["1", "P1", "PIN_2", "pin3", "01"] {
            assert!(super::plain_name(n), "{n}");
        }
        for n in ["GND", "P", "A1", "+", "PIN_"] {
            assert!(!super::plain_name(n), "{n}");
        }
    }
}
