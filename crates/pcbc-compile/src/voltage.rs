//! Every net's voltage range against the board's ground (direction §0.7): a rail's from its `Rail(nominal=, tol_pct=,
//! peak=)`, a signal's from `NetReq(volts=)` when written, else from the supplies of the parts that drive it.
//!
//! The derivation, a fixed point over the netlist (each step only widens a range, so it ends):
//!
//! - A part of more than two pins drives a net through a pin, at the range of the rails bound to its other pins: a
//!   pin cannot swing past its part's supplies. A pin its symbol types as a driver (`output`, `bidirectional`,
//!   `tri_state`, `power_out`, `open_collector`, `open_emitter`) sets the net's **certain** range; a pin typed
//!   `unspecified`, `passive` or `free` may or may not drive, so it widens only the **bound**; an `input`,
//!   `power_in` or `no_connect` pin drives nothing.
//! - A two-pin part that conducts DC (`DC_TWO_PIN`: a resistor, inductor, bead, fuse, switch, jumper or diode) carries
//!   the range of the net on its other pin, certain where that net's is.
//! - A capacitor carries no DC; a connector's pins are driven from off the board. Neither derives a voltage: such a
//!   net needs `NetReq(volts=)`.
//!
//! Spacing is sized from the bound (it can only be wider than the truth); ratings are judged on the certain range,
//! and a bound that alone exceeds a rating is `not_checked`, naming the pins that set it.
//!
//! Every range holds 0 V (a board is also off), so the voltage between two nets is the largest difference their
//! ranges allow, and a +12 V and a -12 V net are 24 V (+ tolerance) apart.

use pcbc_model::compiled::{Input, NetVoltage, VoltageBasis};
use pcbc_model::{Design, Fact, NetKind, PartDef, ReqBody, Requirement, Subject, Unit};
use std::collections::BTreeMap;

/// Two-pin parts that conduct DC between their pins, by reference prefix.
pub(crate) const DC_TWO_PIN: &[&str] = &["R", "L", "FB", "F", "SW", "S", "JP", "D", "LED"];
/// Parts whose pins are driven from off the board.
pub(crate) const CONNECTOR: &[&str] = &["J", "P", "CN", "CON", "X"];
/// Symbol pin types that take a level and never set one.
const NOT_DRIVING: &[&str] = &["input", "power_in", "no_connect"];
/// Symbol pin types that set a level.
const DRIVING: &[&str] = &["output", "bidirectional", "tri_state", "power_out", "open_collector", "open_emitter"];

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Range {
    pub lo: f64,
    pub hi: f64,
}

impl Range {
    fn union(&self, o: &Range) -> Range {
        Range { lo: self.lo.min(o.lo), hi: self.hi.max(o.hi) }
    }

    /// The largest voltage between a net of this range and one of `o`'s.
    pub fn across(&self, o: &Range) -> f64 {
        (self.hi - o.lo).max(o.hi - self.lo)
    }

    /// The largest magnitude the range reaches.
    pub fn peak(&self) -> f64 {
        self.hi.abs().max(self.lo.abs())
    }
}

fn cite(r: &Requirement) -> String {
    match &r.cite {
        Some(c) => format!("{} line {} (source: {c})", r.id, r.at.line),
        None => format!("{} line {} (no source=)", r.id, r.at.line),
    }
}

/// One net's voltage as found so far.
#[derive(Clone, Debug)]
struct Known {
    bound: Range,
    certain: Option<Range>,
    basis: VoltageBasis,
    how: String,
    inputs: Vec<Input>,
}

pub(crate) struct Voltages {
    pub nets: Vec<NetVoltage>,
    /// The bound of each net with a voltage: what spacing is sized from.
    pub ranges: BTreeMap<String, Range>,
    /// The certain range of each net that has one: what ratings are judged on.
    pub certain: BTreeMap<String, Range>,
}

fn union_opt(a: Option<Range>, b: Option<Range>) -> Option<Range> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(&b)),
        (a, b) => a.or(b),
    }
}

pub(crate) fn derive(design: &Design, merged: &[Requirement], facts: &mut Vec<Fact>) -> Voltages {
    let mut known: BTreeMap<String, Known> = BTreeMap::new();
    let fixed_known = |range: Range, basis: VoltageBasis, how: String, inputs: Vec<Input>| Known {
        bound: range.clone(),
        certain: Some(range),
        basis,
        how,
        inputs,
    };
    for net in design.nets.iter().filter(|n| n.kind == NetKind::Ground) {
        known.insert(
            net.name.clone(),
            fixed_known(
                Range { lo: 0.0, hi: 0.0 },
                VoltageBasis::Ground,
                "a Ground(): the 0 V its domain is measured from".into(),
                Vec::new(),
            ),
        );
    }
    for r in merged {
        match (&r.subject, &r.body) {
            (Subject::Rail { net }, ReqBody::Rail { nominal: Some(n), tol_pct: Some(t), peak, .. }) => {
                let top = n.value.abs() * (1.0 + t.value / 100.0);
                let reach = peak.as_ref().map_or(top, |p| p.value.max(top));
                let range = if n.value >= 0.0 { Range { lo: 0.0, hi: reach } } else { Range { lo: -reach, hi: 0.0 } };
                let mut inputs = vec![
                    Input::new("nominal", n.value, Unit::V, cite(r)),
                    Input::new("tol_pct", t.value, Unit::Pct, cite(r)),
                ];
                let mut how = format!(
                    "nominal {} V, tolerance {} %, reaches {} V",
                    n.value,
                    t.value,
                    round(top.copysign(n.value))
                );
                if let Some(p) = peak {
                    inputs.push(Input::new("peak", p.value, Unit::V, cite(r)));
                    how.push_str(&format!(", peak {} V", p.value));
                }
                known.insert(net.clone(), fixed_known(range, VoltageBasis::Rail, how, inputs));
            }
            (Subject::Net { net }, ReqBody::NetReq { volts: Some(v), .. }) => {
                let is_signal = design.net(net).is_some_and(|n| !matches!(n.kind, NetKind::Power | NetKind::Ground));
                if is_signal {
                    known.insert(
                        net.clone(),
                        fixed_known(
                            Range { lo: v.value.min(0.0), hi: v.value.max(0.0) },
                            VoltageBasis::Declared,
                            format!("NetReq(volts={}) written on the net", v.value),
                            vec![Input::new("volts", v.value, Unit::V, cite(r))],
                        ),
                    );
                }
            }
            _ => {}
        }
    }
    let parts: BTreeMap<&str, &PartDef> = design.library.iter().map(|p| (p.key.as_str(), p)).collect();
    let mut on: BTreeMap<&str, Vec<(usize, &str)>> = BTreeMap::new();
    for (i, inst) in design.instances.iter().enumerate() {
        for (pin, net) in &inst.pins {
            on.entry(net.as_str()).or_default().push((i, pin.as_str()));
        }
    }
    let fixed: Vec<String> = known.keys().cloned().collect();
    for _ in 0..=design.nets.len() {
        let mut changed = false;
        for net in &design.nets {
            if fixed.contains(&net.name) || net.kind == NetKind::Power {
                continue;
            }
            let mut bound: Option<Range> = None;
            let mut certain: Option<Range> = None;
            let mut because: Vec<String> = Vec::new();
            for &(i, pin) in on.get(net.name.as_str()).map(Vec::as_slice).unwrap_or(&[]) {
                let inst = &design.instances[i];
                let Some(part) = parts.get(inst.part.as_str()) else { continue };
                let prefix = part.prefix.to_uppercase();
                if CONNECTOR.contains(&prefix.as_str()) {
                    continue;
                }
                if part.pins.len() == 2 {
                    if !DC_TWO_PIN.contains(&prefix.as_str()) {
                        continue;
                    }
                    let other = inst.pins.iter().find(|(p, _)| p.as_str() != pin).map(|(_, n)| n.as_str());
                    let Some(k) = other.and_then(|o| known.get(o)) else { continue };
                    bound = union_opt(bound, Some(k.bound.clone()));
                    certain = union_opt(certain, k.certain.clone());
                    because.push(format!("{} ({}) from {}", inst.reference, part.name, other.unwrap_or_default()));
                } else {
                    let etype = part.pin(pin).map(|p| p.etype.as_str()).unwrap_or("");
                    if NOT_DRIVING.contains(&etype) {
                        continue;
                    }
                    let mut supply: Option<Range> = None;
                    let mut rails: Vec<&str> = Vec::new();
                    for (p, n) in &inst.pins {
                        if p.as_str() == pin {
                            continue;
                        }
                        if let Some(k) = known.get(n).filter(|k| k.basis == VoltageBasis::Rail) {
                            supply = union_opt(supply, Some(k.bound.clone()));
                            if !rails.contains(&n.as_str()) {
                                rails.push(n);
                            }
                        }
                    }
                    let Some(s) = supply else { continue };
                    let sure = DRIVING.contains(&etype);
                    bound = union_opt(bound, Some(s.clone()));
                    if sure {
                        certain = union_opt(certain, Some(s));
                    }
                    because.push(format!(
                        "{}.{pin} ({}, {}{}) on its rail(s) {}",
                        inst.reference,
                        part.name,
                        if etype.is_empty() { "untyped" } else { etype },
                        if sure { "" } else { ": may drive" },
                        rails.join(", ")
                    ));
                }
            }
            let Some(b) = bound else { continue };
            let zero = Range { lo: 0.0, hi: 0.0 };
            let b = b.union(&zero);
            let c = certain.map(|c| c.union(&zero));
            let prev = known.get(&net.name).map(|k| (k.bound.clone(), k.certain.clone()));
            if prev != Some((b.clone(), c.clone())) {
                changed = true;
                because.sort();
                because.dedup();
                let how = format!("derived from the parts that drive it: {}", because.join("; "));
                known.insert(
                    net.name.clone(),
                    Known { bound: b, certain: c, basis: VoltageBasis::Derived, how, inputs: Vec::new() },
                );
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = Voltages { nets: Vec::new(), ranges: BTreeMap::new(), certain: BTreeMap::new() };
    let mut unknown: Vec<&str> = Vec::new();
    for net in &design.nets {
        match known.get(&net.name) {
            Some(k) => {
                out.ranges.insert(net.name.clone(), k.bound.clone());
                if let Some(c) = &k.certain {
                    out.certain.insert(net.name.clone(), c.clone());
                }
                out.nets.push(NetVoltage {
                    net: net.name.clone(),
                    basis: k.basis,
                    lo: Some(round(k.bound.lo)),
                    hi: Some(round(k.bound.hi)),
                    certain: k.certain.as_ref().map(|c| (round(c.lo), round(c.hi))),
                    how: k.how.clone(),
                    inputs: k.inputs.clone(),
                });
            }
            None => {
                if net.kind != NetKind::Power {
                    unknown.push(&net.name);
                }
                out.nets.push(NetVoltage {
                    net: net.name.clone(),
                    basis: VoltageBasis::Unknown,
                    lo: None,
                    hi: None,
                    certain: None,
                    how: if net.kind == NetKind::Power {
                        "a Power() with no Rail(nominal=, tol_pct=)".into()
                    } else {
                        "no Rail, no NetReq(volts=), and no part with a rail drives it".into()
                    },
                    inputs: Vec::new(),
                });
            }
        }
    }
    if !unknown.is_empty() {
        facts.push(
            Fact::warning(
                "net.volts_not_derived",
                format!(
                    "{} net(s) have no voltage: {}; nothing gives one (no NetReq(volts=), and no part with a rail drives them: a capacitor carries no DC, a connector is driven from off the board), so no spacing to them is derived",
                    unknown.len(),
                    unknown.join(", ")
                ),
            )
            .items(unknown.iter().map(|s| s.to_string())),
        );
    }
    out
}

pub(crate) fn round(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}
