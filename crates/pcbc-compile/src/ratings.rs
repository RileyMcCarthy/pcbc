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

/// The number a rating is judged on (module doc): the certain one where it fails the rating; the bound where even it
/// is within the rating (the bound is the number that passes it, and the one the evidence cites); not checked where
/// only the bound exceeds it, naming both.
fn judged(sure: Outcome, bound: Outcome, limit: f64) -> Outcome {
    let over = |v: f64| v > limit + 1e-12;
    match (sure, bound) {
        (Outcome::Derived(s), _) if over(s.value) => Outcome::Derived(s),
        (Outcome::Derived(s), Outcome::Derived(b)) if over(b.value) => Outcome::NotDerived {
            missing: vec!["NetReq(volts=)".into()],
            reason: format!(
                "what is known to set it reaches {} V, within the rating; pins whose symbols do not say whether they drive could take it to {} V",
                s.value, b.value
            ),
        },
        // What is known to set it reaches the bound itself: the certain number is the whole story.
        (Outcome::Derived(s), Outcome::Derived(b)) if b.value <= s.value + 1e-12 => Outcome::Derived(s),
        (_, Outcome::Derived(b)) if !over(b.value) => {
            Outcome::Derived(b.note("the bound: pins whose symbols do not say whether they drive, at their parts' supplies"))
        }
        (Outcome::Derived(s), Outcome::NotDerived { .. }) => Outcome::Derived(s),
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
                Input::new(&format!("{a}.lo"), round(ra.lo), Unit::V, "compile's voltage range"),
                Input::new(&format!("{a}.hi"), round(ra.hi), Unit::V, "compile's voltage range"),
                Input::new(&format!("{b}.lo"), round(rb.lo), Unit::V, "compile's voltage range"),
                Input::new(&format!("{b}.hi"), round(rb.hi), Unit::V, "compile's voltage range"),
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
                Input::new(&format!("{net}.lo"), round(r.lo), Unit::V, "compile's voltage range"),
                Input::new(&format!("{net}.hi"), round(r.hi), Unit::V, "compile's voltage range"),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64) -> Outcome {
        Outcome::Derived(Derived::new(x, Unit::V, "test", Vec::new()))
    }

    fn value(o: &Outcome) -> Option<f64> {
        o.derived().map(|d| d.value)
    }

    /// A rating the bound also passes cites the bound (the number that passes it), never the smaller certain one: a
    /// switch node known to reach 5.125 V and bounded at 13.2 V passes 30 V at 13.2 V.
    #[test]
    fn a_passing_rating_cites_the_bound() {
        let got = judged(v(5.125), v(13.2), 30.0);
        assert_eq!(value(&got), Some(13.2));
        assert!(got.derived().unwrap().notes.iter().any(|n| n.contains("the bound")));
        let rail = judged(v(13.2), v(13.2), 30.0);
        assert!(rail.derived().unwrap().notes.is_empty(), "a rail's certain number is not called a bound");
    }

    #[test]
    fn a_certain_number_over_the_rating_fails_it_and_a_bound_alone_is_not_checked() {
        assert_eq!(value(&judged(v(13.2), v(13.2), 7.0)), Some(13.2));
        let Outcome::NotDerived { reason, .. } = judged(v(5.0), v(13.2), 7.0) else { panic!("only the bound is over") };
        assert!(reason.contains("5 V") && reason.contains("13.2 V"), "{reason}");
        assert_eq!(value(&judged(Outcome::missing(&[], "x"), v(3.3), 7.0)), Some(3.3));
        assert!(judged(Outcome::missing(&[], "x"), v(13.2), 7.0).derived().is_none());
    }

    /// The inputs a rating cites are rounded as its value is: no 13.200000000000001 beside 13.2.
    #[test]
    fn a_ratings_inputs_are_rounded() {
        let ranges = BTreeMap::from([
            ("EN".to_string(), Range { lo: 0.0, hi: 12.0 * 1.1 }),
            ("GND".to_string(), Range { lo: 0.0, hi: 0.0 }),
        ]);
        assert_ne!(12.0 * 1.1, 13.2, "the float noise this test is about");
        for o in [peak(&ranges, "EN"), across(&ranges, "EN", "GND")] {
            let d = o.derived().unwrap();
            assert_eq!(d.value, 13.2);
            assert!(d.inputs.iter().any(|i| i.value == 13.2), "{:?}", d.inputs);
            assert!(d.inputs.iter().all(|i| i.value != 12.0 * 1.1), "{:?}", d.inputs);
        }
    }
}
