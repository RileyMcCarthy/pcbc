//! Whether a part's orientation matters, and what its mark names (direction §4c G1 and "Which pin"), measured on the
//! part alone: its pads, its pin names, its body box and its `symmetric=` declaration. One function, read by check (a
//! part whose orientation matters must register against JLC's land, §4d) and by place (which part takes a mark, at
//! which pad, of which shape).
//!
//! A part needs a mark when a quarter turn about its pads' centre lands every pad on a pad of the same kind and size
//! and some pad then sits on a pad of another pin, unless the part is its own turned self at that turn: every pin
//! named only by its pad number, the body box landing on itself, not a diode; or declared so (`symmetric=`) where the
//! body box lands on itself and the part is no diode and names no cathode or `+`. An IC or transistor that is not its
//! own turned self at 180 degrees takes an optional pin-1 dot (JLC recommends one; no room is a note, never an error).

use crate::part::{Pad, PartDef};
use serde::{Deserialize, Serialize};

/// Two pad centres coincide, and two pad sizes match, within this (mm): a measuring tolerance for library coordinates
/// written to 0.01 mm, an owner preference (direction §4c "Measuring tolerances", 2026-11-07; the Python tree's
/// `orient.FIT_TOL`). Not an enforced number.
pub const FIT_TOL: f64 = 0.03;
/// A body box turned about the pads' centre lands on itself within this (mm): one step of the 0.05 mm placement grid
/// (direction §5d, an owner preference), below which a turned body cannot be told from itself on the board. A
/// measuring tolerance, not an enforced number, an owner preference (direction §4c "Measuring tolerances",
/// 2026-11-07; the Python tree's `orient.BODY_TOL`).
pub const BODY_TOL: f64 = 0.05;
/// Pin names that are a cathode (upper-cased).
pub const CATHODE: &[&str] = &["K", "KA", "CATHODE"];

/// What the part's mark must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// A turn that fits its pads changes the part: the mark is required, and a required mark with no legal spot fails
    /// the place stage.
    Required,
    /// An IC or transistor whose pads fit one way only: a pin-1 dot where there is room.
    Optional,
    /// The part is its own turned self (or its pads fit no turn and it is no IC).
    None,
}

/// The mark's shape, from the pin it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// A two-terminal part's cathode: a bar past the cathode pad's outer end.
    Bar,
    /// A two-terminal part's `+`.
    Plus,
    /// Any other part's pin 1: a dot by its pad.
    Dot,
}

/// A part's orientation, measured.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Orientation {
    pub need: Need,
    pub shape: Shape,
    /// The pad the mark names, and its pin.
    pub pad: Option<String>,
    pub pin: Option<String>,
    /// The quarter turns its pads fit that land a pin on another (the reason it is required), each with the first such
    /// landing: (degrees, pad, its pin, onto pad, that pad's pin).
    pub wrong: Vec<(u32, String, String, String, String)>,
}

impl Orientation {
    /// A turn that fits its pads changes the part, or it is an IC that takes a pin-1 dot.
    pub fn matters(&self) -> bool {
        self.need != Need::None
    }

    /// Why the part takes a mark, in words (§7b: facts).
    pub fn why(&self) -> String {
        match (self.need, self.wrong.first()) {
            (Need::Required, Some((deg, a, pa, b, pb))) => {
                format!("turned {deg} degrees its pads fit and pad {a} ({pa}) lands on pad {b} ({pb})")
            }
            (Need::Optional, _) => {
                "an IC or transistor whose pads fit one way only takes a pin-1 dot where there is room".into()
            }
            _ => "it is its own turned self".into(),
        }
    }
}

/// KiCad's rotation for a y-down frame (the Python tree's `silk._rot_pt`).
pub fn rot(x: f64, y: f64, deg: f64) -> (f64, f64) {
    let a = (-deg).to_radians();
    let (c, s) = (a.cos(), a.sin());
    (x * c - y * s, x * s + y * c)
}

fn centre(pads: &[Pad]) -> (f64, f64) {
    let xs = pads.iter().map(|p| p.at.0);
    let ys = pads.iter().map(|p| p.at.1);
    let (x0, x1) = (xs.clone().fold(f64::INFINITY, f64::min), xs.fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (ys.clone().fold(f64::INFINITY, f64::min), ys.fold(f64::NEG_INFINITY, f64::max));
    ((x0 + x1) / 2.0, (y0 + y1) / 2.0)
}

/// The pad permutation when the land turns `deg` about the centre of its pads, or None when some pad lands on no pad
/// of the same kind and size.
pub fn fit(pads: &[Pad], deg: u32) -> Option<Vec<(usize, usize)>> {
    let (cx, cy) = centre(pads);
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

/// The body box turned `deg` about `c` lands on itself (no body box: nothing says otherwise).
fn body_symmetric(body: Option<(f64, f64, f64, f64)>, deg: u32, c: (f64, f64)) -> bool {
    let Some(b) = body else { return true };
    let pts = [(b.0, b.1), (b.2, b.1), (b.2, b.3), (b.0, b.3)].map(|(x, y)| rot(x - c.0, y - c.1, f64::from(deg)));
    let xs = pts.iter().map(|p| p.0 + c.0);
    let ys = pts.iter().map(|p| p.1 + c.1);
    let t = (
        xs.clone().fold(f64::INFINITY, f64::min),
        ys.clone().fold(f64::INFINITY, f64::min),
        xs.fold(f64::NEG_INFINITY, f64::max),
        ys.fold(f64::NEG_INFINITY, f64::max),
    );
    [(t.0, b.0), (t.1, b.1), (t.2, b.2), (t.3, b.3)].iter().all(|(a, b)| (a - b).abs() < BODY_TOL)
}

/// The part's body box in its own frame: `F.Fab`'s, else the courtyard's (an EasyEDA courtyard is the body), mm.
pub fn body_box(part: &PartDef) -> Option<(f64, f64, f64, f64)> {
    part.footprint.as_ref().and_then(|g| g.body.or(g.courtyard))
}

/// The part's orientation, measured (module note).
pub fn orientation(part: &PartDef) -> Orientation {
    let numbered: Vec<Pad> =
        part.pads.iter().filter(|p| !p.number.is_empty() && p.kind != "np_thru_hole").cloned().collect();
    let mut nums: Vec<&str> = numbered.iter().map(|p| p.number.as_str()).collect();
    nums.sort();
    nums.dedup();
    let none = Orientation { need: Need::None, shape: Shape::Dot, pad: None, pin: None, wrong: Vec::new() };
    if nums.len() < 2 {
        return none;
    }
    let anon = !part.pins.is_empty() && part.pins.iter().all(|p| p.pads.len() == 1 && p.pads[0] == p.name);
    let cathode = part.pins.iter().find(|p| CATHODE.contains(&p.name.to_uppercase().as_str()));
    let plus = part.pins.iter().find(|p| p.name == "+");
    let polar = part.device.polar();
    let same_at: Vec<u32> = match &part.symmetric {
        None if anon && !polar => vec![90, 180, 270],
        None => Vec::new(),
        Some(_) if polar || cathode.is_some() || plus.is_some() => Vec::new(),
        Some(turns) => turns.clone(),
    };
    let body = body_box(part);
    let c = centre(&numbered);
    let owner = |num: &str| part.pins.iter().find(|p| p.pads.iter().any(|n| n == num)).map(|p| p.name.clone());
    let pin_of = |num: &str| owner(num).unwrap_or_else(|| format!("pad {num}"));
    let mut wrong = Vec::new();
    for deg in [90, 180, 270] {
        let Some(perm) = fit(&numbered, deg) else { continue };
        let moved = perm.iter().find(|&&(i, j)| pin_of(&numbered[i].number) != pin_of(&numbered[j].number));
        let Some(&(i, j)) = moved else { continue };
        if same_at.contains(&deg) && body_symmetric(body, deg, c) && (part.symmetric.is_none() || body.is_some()) {
            continue;
        }
        let (a, b) = (&numbered[i].number, &numbered[j].number);
        wrong.push((deg, a.clone(), pin_of(a), b.clone(), pin_of(b)));
    }
    let own_half =
        same_at.contains(&180) && body_symmetric(body, 180, c) && (part.symmetric.is_none() || body.is_some());
    let need = if !wrong.is_empty() {
        Need::Required
    } else if part.device.active() && !own_half {
        Need::Optional
    } else {
        return none;
    };
    let two = nums.len() == 2;
    let first = |p: Option<&crate::part::Pin>| p.and_then(|p| p.pads.first().cloned());
    let (shape, pad) = match (two, cathode, plus) {
        (true, Some(k), _) => (Shape::Bar, first(Some(k))),
        (true, None, Some(p)) => (Shape::Plus, first(Some(p))),
        _ => {
            let pad = if nums.contains(&"1") {
                "1".to_string()
            } else if nums.contains(&"A1") {
                "A1".to_string()
            } else {
                let mut digits: Vec<&str> =
                    nums.iter().copied().filter(|n| n.chars().all(|c| c.is_ascii_digit())).collect();
                digits.sort_by_key(|n| n.parse::<u64>().unwrap_or(u64::MAX));
                digits.first().copied().unwrap_or(nums[0]).to_string()
            };
            (Shape::Dot, Some(pad))
        }
    };
    let pin = pad.as_deref().and_then(owner);
    Orientation { need, shape, pad, pin, wrong }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::part::{Device, FootprintGeom, PartKind, Pin, Ratings};

    fn part(
        device: Device,
        pins: &[(&str, &str)],
        pads: &[(&str, f64, f64, f64, f64)],
        body: Option<(f64, f64, f64, f64)>,
    ) -> PartDef {
        PartDef {
            key: "k".into(),
            kind: PartKind::Fetched,
            name: "P".into(),
            prefix: "U".into(),
            device,
            mpn: String::new(),
            manufacturer: String::new(),
            lcsc: None,
            package: None,
            value: None,
            symbol_file: None,
            symbol: None,
            footprint_file: None,
            pins: pins
                .iter()
                .map(|(n, p)| Pin {
                    name: (*n).into(),
                    pads: vec![(*p).into()],
                    etype: "passive".into(),
                    unit: 1,
                    optional: false,
                    role: None,
                    power_undirected: false,
                })
                .collect(),
            pads: pads.iter().map(|(n, x, y, w, h)| Pad::rect(n, "smd", (*x, *y), (*w, *h))).collect(),
            footprint: Some(FootprintGeom {
                name: "F".into(),
                text: String::new(),
                courtyard: body,
                body,
                exclude_from_bom: false,
            }),
            body_mm: None,
            symmetric: None,
            spice_model: None,
            models_3d: Vec::new(),
            footprint_lcsc: None,
            jlc_land: None,
            ratings: Ratings::default(),
            roles_cite: None,
            defined_at: crate::Span::new("x", 1, 1),
        }
    }

    const TWO: &[(&str, f64, f64, f64, f64)] = &[("1", -0.75, 0.0, 0.8, 0.8), ("2", 0.75, 0.0, 0.8, 0.8)];

    /// G1 and "Which pin": an LED is marked at its cathode with a bar; a resistor is its own turned self; a two-pin
    /// housing deeper on one side (keyed) needs a dot at pad 1 though its pins are named by number; centred, it does
    /// not; an IC whose pads fit turned 180 degrees needs one at pad 1.
    #[test]
    fn who_needs_a_mark_and_which_pin() {
        let led = orientation(&part(Device::Led, &[("A", "1"), ("K", "2")], TWO, Some((-0.8, -0.4, 0.8, 0.4))));
        assert_eq!((led.need, led.shape, led.pad.as_deref()), (Need::Required, Shape::Bar, Some("2")));
        let r = orientation(&part(Device::Resistor, &[("1", "1"), ("2", "2")], TWO, Some((-0.9, -0.45, 0.9, 0.45))));
        assert_eq!(r.need, Need::None);
        let keyed = orientation(&part(Device::Connector, &[("1", "1"), ("2", "2")], TWO, Some((-2.0, -3.0, 2.0, 1.0))));
        assert_eq!((keyed.need, keyed.shape, keyed.pad.as_deref()), (Need::Required, Shape::Dot, Some("1")));
        let plain = orientation(&part(Device::Connector, &[("1", "1"), ("2", "2")], TWO, Some((-2.0, -1.0, 2.0, 1.0))));
        assert_eq!(plain.need, Need::None);
        let quad: &[(&str, f64, f64, f64, f64)] = &[
            ("1", -1.0, -0.5, 0.6, 0.4),
            ("2", -1.0, 0.5, 0.6, 0.4),
            ("3", 1.0, -0.5, 0.6, 0.4),
            ("4", 1.0, 0.5, 0.6, 0.4),
        ];
        let ic = orientation(&part(
            Device::Ic,
            &[("VDD", "1"), ("GND", "2"), ("IN", "3"), ("OUT", "4")],
            quad,
            Some((-1.5, -1.5, 1.5, 1.5)),
        ));
        assert_eq!((ic.need, ic.pad.as_deref(), ic.pin.as_deref()), (Need::Required, Some("1"), Some("VDD")));
        assert!(ic.wrong.iter().any(|w| w.0 == 180));
    }
}
