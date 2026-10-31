//! The part library: what a part declares about itself and its land, asked of the part alone.
//!
//! `symmetric=` (owner, 2026-10-26, direction §4c G1: *"refuse symmetric on non-interchangeable parts"*): a declared
//! turn is accepted only where every pin it moves lands on an electrically interchangeable pin, both typed passive (or
//! unspecified) and named by a number alone (`1`, `P1`, `Pin_1`). A diode or LED (`device=`), a cathode or `+` pin,
//! a pin with a function of its own moved onto another, or a pin moved onto a pad no pin has, is a fact naming the
//! pins. Carried from the Python tree's `orient.refused_turns`; the land fit is its `fit` (pads turned about the centre
//! of their box land on pads of the same kind and size within 0.03 mm, `FIT_TOL`).

use crate::Index;
use pcbc_model::{Fact, Pad, PartDef, PartKind, Registration, RegistrationStatus, Subject};

const FIT_TOL: f64 = 0.03;
const CATHODE: &[&str] = &["K", "KA", "CATHODE"];
/// A turned pad centre lands on a pad when inside its copper by this much slack, mm (the Python tree's
/// `cpl.LAND_TOL`, a measuring tolerance for library coordinates written to 0.01 mm).
const LAND_TOL: f64 = 0.01;

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    for part in idx.design.library.iter() {
        let fact = |f: Fact| f.at(Some(part.defined_at.clone())).subject(Subject::Library { part: part.key.clone() });
        if part.kind == PartKind::Fetched {
            if let Some(why) = refused_turns(part) {
                facts.push(fact(Fact::error("part.symmetric", format!("{}: {why}", part.name))));
            }
            let missing: Vec<&str> =
                part.models_3d.iter().filter(|m| m.found.is_none()).map(|m| m.path.as_str()).collect();
            if part.models_3d.is_empty() {
                facts.push(fact(Fact::warning(
                    "part.no_3d",
                    format!("{}: its footprint names no 3D model; the board's render and assembly review have no body for it", part.name),
                )));
            } else if !missing.is_empty() {
                facts.push(fact(
                    Fact::warning(
                        "part.no_3d",
                        format!(
                            "{}: its footprint names 3D model(s) not in the part directory: {}; the board's render and assembly review have no body for it",
                            part.name,
                            missing.join(", ")
                        ),
                    )
                    .items(missing.iter().map(|s| s.to_string())),
                ));
            }
        }
        // Roles (owner, 2026-10-31): a part whose pins drive at its supplies is derived through them; a pin with no
        // declared role and no electrical type that states one is bounded by its part's supplies, never certain.
        if part.device.active() {
            let untyped: Vec<&str> = part
                .pins
                .iter()
                .filter(|p| p.effective_role().is_none() && p.etype != "no_connect")
                .map(|p| p.name.as_str())
                .collect();
            if !untyped.is_empty() {
                facts.push(fact(
                    Fact::note(
                        "part.pin_roles",
                        format!(
                            "{}: pin(s) {} have no role in part.star (pin_roles=) and a symbol type that states none: a net one of them may drive is bounded by {}'s supplies, never a number it surely reaches",
                            part.name,
                            untyped.join(", "),
                            part.name
                        ),
                    )
                    .items(untyped.iter().map(|s| s.to_string())),
                ));
            }
            if part.pins.iter().any(|p| p.role.is_some()) && part.roles_cite.is_none() {
                facts.push(fact(
                    Fact::warning(
                        "part.no_source",
                        format!("{}: pin_roles written with no pin_roles_source=", part.name),
                    )
                    .items(["pin_roles".to_string()]),
                ));
            }
        }
        let r = &part.ratings;
        let unknown: Vec<&str> =
            r.pin_volts_max.iter().map(|(p, _)| p.as_str()).filter(|p| part.pin(p).is_none()).collect();
        if !unknown.is_empty() {
            facts.push(fact(
                Fact::error(
                    "part.rating_pin",
                    format!("{}: pin_volts_max= names {}, not a pin of its symbol", part.name, unknown.join(", ")),
                )
                .items(unknown.iter().map(|s| s.to_string())),
            ));
        }
        let two_pin_only: Vec<&str> = [("amps_max", r.amps_max.is_some()), ("watts_max", r.watts_max.is_some())]
            .iter()
            .filter(|(_, given)| *given && part.pins.len() != 2)
            .map(|(k, _)| *k)
            .collect();
        if !two_pin_only.is_empty() {
            facts.push(fact(Fact::error(
                "part.rating_pins",
                format!(
                    "{}: {} is a two-pin part's rating (the current through it, the power in it), and it has {} pins",
                    part.name,
                    two_pin_only.join(", "),
                    part.pins.len()
                ),
            )));
        }
        if !r.is_empty() && r.cite.is_none() {
            let names: Vec<String> = r.numbers().iter().map(|(k, _)| k.clone()).collect();
            facts.push(fact(
                Fact::warning(
                    "part.no_source",
                    format!("{}: {} written with no ratings_source=", part.name, names.join(", ")),
                )
                .items(names),
            ));
        }
    }
}

/// Whether a part's orientation matters, measured on its pads (the Python tree's `orient.need`, G1, without the body
/// box): some quarter turn fits its pads and moves a pin onto a pin it is not interchangeable with, or it is an IC
/// that is not its own turned self at 180 degrees.
pub(crate) fn orientation_matters(part: &PartDef) -> bool {
    let numbered: Vec<&Pad> = part.pads.iter().filter(|p| !p.number.is_empty() && p.kind != "np_thru_hole").collect();
    let mut nums: Vec<&str> = numbered.iter().map(|p| p.number.as_str()).collect();
    nums.sort();
    nums.dedup();
    if nums.len() < 2 {
        return false;
    }
    let pads: Vec<Pad> = numbered.iter().map(|p| (*p).clone()).collect();
    let anon = !part.pins.is_empty() && part.pins.iter().all(|p| p.pads.len() == 1 && p.pads[0] == p.name);
    let named = part.pins.iter().any(|p| CATHODE.contains(&p.name.to_uppercase().as_str()) || p.name == "+");
    let polar = part.device.polar();
    let same_at: Vec<u32> = match &part.symmetric {
        None if anon && !polar => vec![90, 180, 270],
        None => Vec::new(),
        Some(_) if polar || named => Vec::new(),
        Some(turns) => turns.clone(),
    };
    let owner = |num: &str| part.pins.iter().find(|p| p.pads.iter().any(|n| n == num)).map(|p| p.name.clone());
    let pin_of = |num: &str| owner(num).unwrap_or_else(|| format!("pad {num}"));
    for deg in [90, 180, 270] {
        let Some(perm) = fit(&pads, deg) else { continue };
        let moved = perm.iter().any(|&(i, j)| pin_of(&pads[i].number) != pin_of(&pads[j].number));
        if moved && !same_at.contains(&deg) {
            return true;
        }
    }
    // An IC or transistor gets a pin-1 mark where its pads fit one way only (the Python tree's `orient.IC_PREFIX`,
    // U/IC/Q, read here off `device=`).
    part.device.active() && !same_at.contains(&180)
}

/// Every part's registration against JLC's footprint for its LCSC number (direction §4c, §4d; the Python tree's
/// `cpl.registration`), and a fact for each that is not registered: an error when its orientation matters, or when
/// JLC's footprint is on disk and lands on the board footprint at no quarter turn (a wrong land); a note otherwise
/// (a part that is its own turned self keeps KiCad's rotation).
pub(crate) fn registrations(idx: &Index, facts: &mut Vec<Fact>) -> Vec<Registration> {
    let mut out = Vec::new();
    for part in &idx.design.library {
        if !idx.design.instances.iter().any(|i| i.part == part.key) {
            continue;
        }
        let matters = orientation_matters(part);
        let lcsc = part.lcsc.as_deref().map(|l| l.trim().to_uppercase()).filter(|l| !l.is_empty());
        let mut reg = Registration {
            part: part.key.clone(),
            lcsc: lcsc.clone(),
            status: RegistrationStatus::NotRegistered,
            theta: None,
            shift: (0.0, 0.0),
            jlc_footprint: None,
            orientation_matters: matters,
            evidence: String::new(),
        };
        let mut wrong_land = false;
        match &lcsc {
            None => {
                reg.status = RegistrationStatus::NoLcsc;
                reg.evidence = "no LCSC number: JLC does not place it".into();
            }
            Some(l) if part.footprint_lcsc.as_deref() == Some(l.as_str()) => {
                reg.status = RegistrationStatus::Identity;
                reg.theta = Some(0);
                reg.evidence = format!("the board footprint is JLC's own for {l} (its LCSC Part)");
            }
            Some(l) => match &part.jlc_land {
                None => {
                    let whose = match &part.footprint_lcsc {
                        Some(o) => format!("the board footprint records LCSC Part {o}, another part"),
                        None => "the board footprint is not JLC's (it records no LCSC Part)".into(),
                    };
                    reg.evidence = format!(
                        "no JLC footprint for {l} in the part's directory or under the board's components/ (a .kicad_mod whose LCSC Part is {l}); {whose}"
                    );
                }
                Some(land) => {
                    reg.jlc_footprint = Some(land.file.clone());
                    match pairing(part, land) {
                        Err(why) => reg.evidence = why,
                        Ok(pairs) => {
                            let r = register(&part.pads, &land.pads, &pairs);
                            match (r.theta, r.landed.as_slice()) {
                                (Some(th), _) => {
                                    reg.status = RegistrationStatus::Registered;
                                    reg.theta = Some(th);
                                    reg.shift = r.shift;
                                    reg.evidence = format!(
                                        "JLC's footprint {} for {l} lands pad for pad turned {th} degrees and moved ({}, {}) mm",
                                        land.file, r.shift.0, r.shift.1
                                    );
                                }
                                (None, []) => {
                                    wrong_land = true;
                                    reg.evidence = format!("JLC's footprint {} for {l}: {}", land.file, r.why);
                                }
                                (None, landed) if !matters => {
                                    let th = if landed.contains(&0) { 0 } else { landed[0] };
                                    reg.status = RegistrationStatus::Registered;
                                    reg.theta = Some(th);
                                    reg.shift = r.shift_at(th);
                                    reg.evidence = format!(
                                        "JLC's footprint {} for {l} lands pad for pad at {} degrees alike (the part is its own turned self); turned {th} degrees",
                                        land.file,
                                        landed.iter().map(u32::to_string).collect::<Vec<_>>().join(" and ")
                                    );
                                }
                                (None, _) => reg.evidence = format!("JLC's footprint {} for {l}: {}", land.file, r.why),
                            }
                        }
                    }
                }
            },
        }
        if reg.status == RegistrationStatus::NotRegistered {
            let fails = matters || wrong_land;
            let msg = format!(
                "{} ({}): CPL rotation not registered: {}{}",
                part.name,
                lcsc.as_deref().unwrap_or(""),
                reg.evidence,
                if fails {
                    if wrong_land {
                        "; a wrong land"
                    } else {
                        "; its orientation matters (a turn that fits its pads changes the part)"
                    }
                } else {
                    "; KiCad's rotation is written: the part is its own turned self"
                }
            );
            let f = if fails { Fact::error("part.registration", msg) } else { Fact::note("part.registration", msg) };
            facts.push(f.at(Some(part.defined_at.clone())).subject(Subject::Library { part: part.key.clone() }));
        }
        out.push(reg);
    }
    out
}

/// The board pad → JLC pad renaming: by number, except a two-terminal part marked at its cathode or `+`, whose
/// cathode pad pairs with the pad JLC's own symbol names the cathode (numbering is a library's choice there).
fn pairing(part: &PartDef, land: &pcbc_model::JlcLand) -> Result<Vec<(String, String)>, String> {
    let two = part
        .pads
        .iter()
        .filter(|p| !p.number.is_empty())
        .map(|p| p.number.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let cath = part
        .pins
        .iter()
        .find(|p| (CATHODE.contains(&p.name.to_uppercase().as_str()) || p.name == "+") && p.pads.len() == 1);
    let (Some(c), 2) = (cath, two.len()) else { return Ok(Vec::new()) };
    let plus = c.name == "+";
    let jlc = if plus { &land.plus_pad } else { &land.cathode_pad };
    let what = if plus { "+" } else { "cathode" };
    let Some(jk) = jlc else {
        return Err(match &land.symbol {
            None => format!("its {} is pad {}, and which of the pads of JLC's footprint {} is the {what} is not known: no JLC symbol for it on disk", c.name, c.pads[0], land.file),
            Some(sym) => format!("its {} is pad {}, and JLC's symbol {sym} names no {what} pin", c.name, c.pads[0]),
        });
    };
    let other_b = two.iter().find(|n| **n != c.pads[0]).map(|s| s.to_string()).unwrap_or_default();
    let other_j = land.pads.iter().map(|p| p.number.clone()).find(|n| !n.is_empty() && n != jk).unwrap_or_default();
    Ok(vec![(c.pads[0].clone(), jk.clone()), (other_b, other_j)])
}

/// What registering one land on another found.
pub(crate) struct Landing {
    /// The one quarter turn that lands, when exactly one does.
    pub theta: Option<u32>,
    pub shift: (f64, f64),
    pub landed: Vec<u32>,
    pub why: String,
    shifts: Vec<(u32, (f64, f64))>,
}

impl Landing {
    fn shift_at(&self, theta: u32) -> (f64, f64) {
        self.shifts.iter().find(|(t, _)| *t == theta).map(|(_, s)| *s).unwrap_or((0.0, 0.0))
    }
}

/// Registers JLC's land on the board footprint (the Python tree's `cpl.register`): for each quarter turn of JLC's land,
/// every numbered pad's centre turned and moved by the least-squares shift over the pads must land inside the board
/// pad of the same pin, and every board pad must be landed on. `pairs` renames board pad numbers to JLC's.
pub(crate) fn register(board: &[Pad], jlc: &[Pad], pairs: &[(String, String)]) -> Landing {
    struct P {
        num: String,
        x: f64,
        y: f64,
        hx: f64,
        hy: f64,
    }
    let copper = |pads: &[Pad]| -> Vec<P> {
        pads.iter()
            .filter(|p| !p.number.is_empty() && p.kind != "np_thru_hole")
            .map(|p| P { num: p.number.clone(), x: p.at.0, y: p.at.1, hx: p.size.0 / 2.0, hy: p.size.1 / 2.0 })
            .collect()
    };
    let b = copper(board);
    let back = |n: &str| pairs.iter().find(|(_, j)| j == n).map(|(b, _)| b.clone()).unwrap_or_else(|| n.to_string());
    let j: Vec<P> = copper(jlc)
        .into_iter()
        .map(|p| P { num: if pairs.is_empty() { p.num.clone() } else { back(&p.num) }, ..p })
        .collect();
    let mut out =
        Landing { theta: None, shift: (0.0, 0.0), landed: Vec::new(), why: String::new(), shifts: Vec::new() };
    let sorted = |v: &[P]| {
        let mut n: Vec<String> = v.iter().map(|p| p.num.clone()).collect();
        n.sort();
        n.dedup();
        n
    };
    let (bn, jn) = (sorted(&b), sorted(&j));
    if bn != jn {
        let only_b: Vec<&str> = bn.iter().filter(|n| !jn.contains(n)).take(6).map(String::as_str).collect();
        let only_j: Vec<&str> = jn.iter().filter(|n| !bn.contains(n)).take(6).map(String::as_str).collect();
        let mut parts = Vec::new();
        if !only_b.is_empty() {
            parts.push(format!("pad {} only on the board footprint", only_b.join(", ")));
        }
        if !only_j.is_empty() {
            parts.push(format!("pad {} only on JLC's", only_j.join(", ")));
        }
        out.why = format!("its pads are not JLC's: {}", parts.join("; "));
        return out;
    }
    let single: Vec<&String> = bn
        .iter()
        .filter(|n| b.iter().filter(|p| &p.num == *n).count() == 1 && j.iter().filter(|p| &p.num == *n).count() == 1)
        .collect();
    let mut worst_at: Vec<(u32, String, f64)> = Vec::new();
    for th in [0u32, 90, 180, 270] {
        let tj: Vec<(f64, f64)> = j.iter().map(|p| rot(p.x, p.y, f64::from(th))).collect();
        let (dx, dy) = if !single.is_empty() {
            let mut sx = 0.0;
            let mut sy = 0.0;
            for n in &single {
                let bp = b.iter().find(|p| &&p.num == n).expect("single");
                let k = j.iter().position(|p| &&p.num == n).expect("single");
                sx += bp.x - tj[k].0;
                sy += bp.y - tj[k].1;
            }
            (sx / single.len() as f64, sy / single.len() as f64)
        } else {
            let mean = |v: &mut dyn Iterator<Item = f64>, n: usize| v.sum::<f64>() / n as f64;
            (
                mean(&mut b.iter().map(|p| p.x), b.len()) - mean(&mut tj.iter().map(|p| p.0), tj.len()),
                mean(&mut b.iter().map(|p| p.y), b.len()) - mean(&mut tj.iter().map(|p| p.1), tj.len()),
            )
        };
        let outside = |px: f64, py: f64, q: &P| ((px - q.x).abs() - q.hx).max((py - q.y).abs() - q.hy);
        let mut worst = (String::new(), f64::NEG_INFINITY);
        for (k, p) in j.iter().enumerate() {
            let d = b
                .iter()
                .filter(|q| q.num == p.num)
                .map(|q| outside(tj[k].0 + dx, tj[k].1 + dy, q))
                .fold(f64::INFINITY, f64::min);
            if d > worst.1 {
                worst = (p.num.clone(), d);
            }
        }
        for q in &b {
            let d = j
                .iter()
                .enumerate()
                .filter(|(_, p)| p.num == q.num)
                .map(|(k, _)| outside(tj[k].0 + dx, tj[k].1 + dy, q))
                .fold(f64::INFINITY, f64::min);
            if d > worst.1 {
                worst = (q.num.clone(), d);
            }
        }
        let shift = (round4(dx), round4(dy));
        out.shifts.push((th, shift));
        worst_at.push((th, worst.0.clone(), worst.1.max(0.0)));
        if worst.1 <= LAND_TOL {
            out.landed.push(th);
        }
    }
    if out.landed.len() == 1 {
        out.theta = Some(out.landed[0]);
        out.shift = out.shift_at(out.landed[0]);
    } else if out.landed.is_empty() {
        let (th, num, d) = worst_at.iter().min_by(|a, b| a.2.total_cmp(&b.2)).cloned().unwrap_or_default();
        out.why = format!(
            "JLC's pads land on the board footprint's at no quarter turn (the nearest, {th} degrees, puts pad {num} {:.2} mm off its pad)",
            d
        );
    } else {
        out.why = format!(
            "JLC's pads land on the board footprint's at {} degrees alike, so its zero is not told apart",
            out.landed.iter().map(u32::to_string).collect::<Vec<_>>().join(" and ")
        );
    }
    out
}

fn round4(v: f64) -> f64 {
    pcbc_model::num::round_to(v, 4)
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
    if part.device.polar() {
        out.push(format!(
            "it is a {} (device={})",
            if part.device == pcbc_model::Device::Led { "LED" } else { "diode" },
            part.device
        ));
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
    use pcbc_model::Pad;

    fn pad(n: &str, x: f64, y: f64, w: f64, h: f64) -> Pad {
        Pad::rect(n, "smd", (x, y), (w, h))
    }

    /// The Python tree's cpl tests: KiCad's SOT-23-5 has pad 1 top-left, JLC's bottom-right (180 degrees apart); a
    /// land turned a quarter registers at 90; a chip resistor lands at 0 and 180 alike.
    #[test]
    fn registers_a_land_turned_half_and_quarter() {
        let kicad = [
            pad("1", -1.1, -0.95, 1.06, 0.65),
            pad("2", -1.1, 0.0, 1.06, 0.65),
            pad("3", -1.1, 0.95, 1.06, 0.65),
            pad("4", 1.1, 0.95, 1.06, 0.65),
            pad("5", 1.1, -0.95, 1.06, 0.65),
        ];
        let half: Vec<Pad> = kicad.iter().map(|p| pad(&p.number, -p.at.0, -p.at.1, p.size.0, p.size.1)).collect();
        let r = super::register(&kicad, &half, &[]);
        assert_eq!((r.theta, r.landed.clone()), (Some(180), vec![180]), "{}", r.why);
        // JLC's land drawn a quarter turn the other way: KiCad's (x, y) turned -90 in a y-down frame is (y, -x).
        let quarter: Vec<Pad> = kicad.iter().map(|p| pad(&p.number, p.at.1, -p.at.0, p.size.1, p.size.0)).collect();
        let r = super::register(&kicad, &quarter, &[]);
        assert_eq!(r.landed.len(), 1, "{}", r.why);
        let shifted: Vec<Pad> =
            kicad.iter().map(|p| pad(&p.number, p.at.0 + 0.5, p.at.1 - 0.25, p.size.0, p.size.1)).collect();
        let r = super::register(&kicad, &shifted, &[]);
        assert_eq!((r.theta, r.shift), (Some(0), (-0.5, 0.25)));
        let chip = [pad("1", -0.5, 0.0, 0.6, 0.5), pad("2", 0.5, 0.0, 0.6, 0.5)];
        let r = super::register(&chip, &chip, &[]);
        assert_eq!((r.theta, r.landed), (Some(0), vec![0]), "pads pair by number: turned 180, pad 1 sits on pad 2");
        // A four-pad switch whose numbers are each on two pads lands at 0 and 180 alike: its zero is not told apart.
        let sw = [
            pad("1", -1.0, -1.0, 0.5, 0.5),
            pad("1", 1.0, 1.0, 0.5, 0.5),
            pad("2", 1.0, -1.0, 0.5, 0.5),
            pad("2", -1.0, 1.0, 0.5, 0.5),
        ];
        let r = super::register(&sw, &sw, &[]);
        assert_eq!(r.landed, vec![0, 180], "{}", r.why);
        assert_eq!(r.theta, None);
        let other = [pad("1", -0.5, 0.0, 0.6, 0.5), pad("3", 0.5, 0.0, 0.6, 0.5)];
        assert!(super::register(&chip, &other, &[]).why.contains("not JLC's"));
    }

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
