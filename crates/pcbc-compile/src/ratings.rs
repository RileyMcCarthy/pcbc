//! A part's ratings against the circuit (direction §0.7): the voltage a pin reaches or a two-pin part sees across it,
//! the current a Path puts through a two-pin part, the power a resistor dissipates at the voltage across it. Only what
//! the part declares is checked; a rating whose circuit number is not known is `not_checked`, naming why.
//!
//! A voltage is judged on the net's certain range (compile's `voltage`): it fails only when what is known to set the
//! net exceeds the rating. When only the bound (pins whose symbols do not say whether they drive) exceeds it, the
//! rating is `not_checked`, naming both numbers; when even the bound is within it, it passes.

use crate::voltage::{round, Range};
use pcbc_model::compiled::{CompiledPath, Derived, Input, Outcome, RatingCheck};
use pcbc_model::num::Quantity;
use pcbc_model::{Design, Fact, Num, PadRef, Status, Subject, Unit};
use std::collections::BTreeMap;

fn status(value: &Outcome, limit: f64) -> Status {
    match value {
        Outcome::Derived(d) if d.value > limit + 1e-12 => Status::Fail,
        Outcome::Derived(_) => Status::Pass,
        Outcome::NotDerived { .. } => Status::NotChecked,
    }
}

/// The certain number where it settles the rating, else the bound where even it is within the limit, else not checked.
fn judged(sure: Outcome, bound: Outcome, limit: f64) -> Outcome {
    match (sure, bound) {
        (Outcome::Derived(s), Outcome::Derived(b)) if s.value <= limit + 1e-12 && b.value > limit + 1e-12 => Outcome::NotDerived {
            missing: vec!["NetReq(volts=)".into()],
            reason: format!(
                "what is known to set it reaches {} V, within the rating; pins whose symbols do not say whether they drive could take it to {} V",
                s.value, b.value
            ),
        },
        (Outcome::Derived(s), _) => Outcome::Derived(s),
        (_, Outcome::Derived(b)) if b.value <= limit + 1e-12 => {
            Outcome::Derived(b.note("the bound: pins whose symbols do not say whether they drive, at their parts' supplies"))
        }
        (_, Outcome::Derived(b)) => Outcome::NotDerived {
            missing: vec!["NetReq(volts=)".into()],
            reason: format!(
                "nothing known sets it; pins whose symbols do not say whether they drive could take it to {} V",
                b.value
            ),
        },
        (s, _) => s,
    }
}

fn across(ranges: &BTreeMap<String, Range>, a: &str, b: &str) -> Outcome {
    match (ranges.get(a), ranges.get(b)) {
        (Some(ra), Some(rb)) => Outcome::Derived(Derived::new(
            round(ra.across(rb)),
            Unit::V,
            "the largest difference the two nets' ranges allow",
            vec![
                Input::new(&format!("{a}.lo"), ra.lo, Unit::V, "compile's voltage range"),
                Input::new(&format!("{a}.hi"), ra.hi, Unit::V, "compile's voltage range"),
                Input::new(&format!("{b}.lo"), rb.lo, Unit::V, "compile's voltage range"),
                Input::new(&format!("{b}.hi"), rb.hi, Unit::V, "compile's voltage range"),
            ],
        )),
        (None, _) => Outcome::missing(&[], format!("{a}'s voltage is not known")),
        (_, None) => Outcome::missing(&[], format!("{b}'s voltage is not known")),
    }
}

fn peak(ranges: &BTreeMap<String, Range>, net: &str) -> Outcome {
    match ranges.get(net) {
        None => Outcome::missing(&[], format!("{net}'s voltage is not known")),
        Some(r) => Outcome::Derived(Derived::new(
            round(r.peak()),
            Unit::V,
            "the largest voltage the pin's net reaches against ground",
            vec![
                Input::new(&format!("{net}.lo"), r.lo, Unit::V, "compile's voltage range"),
                Input::new(&format!("{net}.hi"), r.hi, Unit::V, "compile's voltage range"),
            ],
        )),
    }
}

pub(crate) fn check(
    design: &Design,
    certain: &BTreeMap<String, Range>,
    ranges: &BTreeMap<String, Range>,
    paths: &[CompiledPath],
    facts: &mut Vec<Fact>,
) -> Vec<RatingCheck> {
    let mut out = Vec::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        let ratings = &part.ratings;
        if ratings.is_empty() {
            continue;
        }
        let from = |what: &str| format!("{} ({}) {what}", inst.reference, part.name);
        let mut push = |rating: String, limit: &Num, value: Outcome, code: &str, what: &str| {
            let st = status(&value, limit.value);
            if st == Status::Fail {
                let v = value.derived().map(|d| d.value).unwrap_or_default();
                facts.push(
                    Fact::error(
                        code,
                        format!(
                            "{} ({}): {what} reaches {} {}, over its {rating} {} {}",
                            inst.reference,
                            part.name,
                            v,
                            limit.unit.symbol(),
                            limit.value,
                            limit.unit.symbol()
                        ),
                    )
                    .at(Some(inst.at.clone()))
                    .trace(inst.trace.clone())
                    .subject(Subject::Part { reference: inst.reference.clone() })
                    .number(&rating, Quantity::from(limit))
                    .number("circuit", Quantity { value: v, unit: limit.unit })
                    .related(part.defined_at.clone()),
                );
            }
            out.push(RatingCheck {
                reference: inst.reference.clone(),
                rating,
                limit: limit.value,
                unit: limit.unit,
                value,
                status: st,
            });
        };
        if part.pins.len() == 2 {
            let nets: Vec<&str> = part.pins.iter().filter_map(|p| inst.pins.get(&p.name).map(String::as_str)).collect();
            let (sure, bound) = match nets.as_slice() {
                [a, b] => (across(certain, a, b), across(ranges, a, b)),
                _ => (
                    Outcome::missing(&[], "a pin of the part is not bound"),
                    Outcome::missing(&[], "a pin of the part is not bound"),
                ),
            };
            if let Some(v) = &ratings.volts_max {
                push(
                    "volts_max".into(),
                    v,
                    judged(sure.clone(), bound.clone(), v.value),
                    "part.rating_volts",
                    "the voltage across it",
                );
            }
            if let Some(w) = &ratings.watts_max {
                let r = inst.quantity.as_ref().filter(|q| q.unit == Unit::Ohm);
                let power = |o: &Outcome| match (r, o) {
                    (Some(r), Outcome::Derived(v)) if r.value > 0.0 => Outcome::Derived(Derived::new(
                        round(v.value * v.value / r.value),
                        Unit::W,
                        "V² / R at the largest voltage across it",
                        vec![v.as_input("volts"), Input::new("ohms", r.value, Unit::Ohm, from("value"))],
                    )),
                    (Some(_), Outcome::NotDerived { .. }) => o.clone(),
                    _ => {
                        Outcome::missing(&[], "the power a part dissipates is derived for a resistor of non-zero value")
                    }
                };
                let value = judged(power(&sure), power(&bound), w.value);
                push("watts_max".into(), w, value, "part.rating_watts", "the power it dissipates");
            }
            if let Some(a) = &ratings.amps_max {
                let mine = |s: &str| PadRef::parse(s).is_some_and(|p| p.part == inst.reference);
                let carried: Vec<(&str, f64)> = paths
                    .iter()
                    .flat_map(|p| p.links.iter())
                    .filter(|l| mine(&l.from) || mine(&l.to))
                    .filter_map(|l| {
                        l.amps.as_ref().map(|d| (if mine(&l.from) { l.from.as_str() } else { l.to.as_str() }, d.value))
                    })
                    .collect();
                let value = match carried.iter().map(|(_, v)| *v).reduce(f64::max) {
                    None => Outcome::missing(&["Path(…, amps=)"], "no Path with a current names a pin of it"),
                    Some(i) => Outcome::Derived(Derived::new(
                        i,
                        Unit::A,
                        "the largest current a Path link carries into or out of its pins",
                        carried.iter().map(|(s, v)| Input::new(s, *v, Unit::A, "a compiled Path link")).collect(),
                    )),
                };
                push("amps_max".into(), a, value, "part.rating_amps", "the current through it");
            }
        } else {
            for (pin, net) in &inst.pins {
                let limit =
                    ratings.pin_volts_max.iter().find(|(p, _)| p == pin).map(|(_, n)| n).or(ratings.volts_max.as_ref());
                let Some(limit) = limit else { continue };
                let value = judged(peak(certain, net), peak(ranges, net), limit.value);
                let rating = if ratings.pin_volts_max.iter().any(|(p, _)| p == pin) {
                    format!("pin_volts_max[{pin}]")
                } else {
                    format!("volts_max ({pin})")
                };
                push(rating, limit, value, "part.rating_volts", &format!("pin {pin} on {net}"));
            }
        }
    }
    out
}
