//! A part's ratings against the circuit (direction §0.7): the voltage a pin reaches or a two-pin part sees across it,
//! the current a Path puts through a two-pin part, the power a resistor dissipates at the voltage across it. Only what
//! the part declares is checked.
//!
//! Each is judged on two numbers from compile's `voltage`: one the circuit surely reaches (`certain`) and an upper
//! bound. A rating **fails** only on the certain number; it **passes** when even the bound is within it; otherwise it
//! is `not_checked`, naming both. A pin's voltage is what the rest of the circuit applies to it: its own part's pins
//! are left out as sources (a part's own drive is its datasheet's business). The voltage across a two-pin part is
//! solved where its nets are a resistive divider with every tolerance declared, and is otherwise the largest
//! difference the two nets' ranges allow, which is only a bound (`not_checked` when it alone exceeds the rating).
//!
//! Every rating left `not_checked` is also one `part.rating_not_checked` warning, so a declared rating the circuit
//! could not be judged against is a fact, not only a row of the record.

use crate::voltage::{round, Between, Range, Voltages};
use pcbc_model::compiled::{CompiledPath, Derived, Input, Outcome, RatingCheck};
use pcbc_model::num::Quantity;
use pcbc_model::{Design, Fact, Num, PadRef, Status, Subject, Unit};

fn status(value: &Outcome, limit: f64) -> Status {
    match value {
        Outcome::Derived(d) if d.value > limit + 1e-12 => Status::Fail,
        Outcome::Derived(_) => Status::Pass,
        Outcome::NotDerived { .. } => Status::NotChecked,
    }
}

/// The number a rating is judged on (module doc): the certain one where it fails the rating; the bound where even it
/// is within the rating; not checked where only the bound exceeds it, naming both.
fn judged(sure: Outcome, bound: Outcome, limit: f64, missing: &str) -> Outcome {
    let over = |v: f64| v > limit + 1e-12;
    let unit = |o: &Outcome| o.derived().map_or("", |d| d.unit.symbol());
    match (sure, bound) {
        (Outcome::Derived(s), _) if over(s.value) => Outcome::Derived(s),
        (Outcome::Derived(s), Outcome::Derived(b)) if over(b.value) => {
            let u = b.unit.symbol();
            Outcome::NotDerived {
                missing: vec![missing.to_string()],
                reason: format!(
                    "the circuit surely reaches {} {u}, within the rating, and is bounded at {} {u}, over it ({})",
                    s.value, b.value, b.formula
                ),
            }
        }
        // What the circuit surely reaches is the bound itself: the certain number is the whole story.
        (Outcome::Derived(s), Outcome::Derived(b)) if b.value <= s.value + 1e-12 => Outcome::Derived(s),
        (_, Outcome::Derived(b)) if !over(b.value) => {
            Outcome::Derived(b.note("the bound: no number above it is reachable, and it is within the rating"))
        }
        // Within the rating at what is surely reached, with no bound: an owed tolerance (§32.9) leaves it unchecked.
        (Outcome::Derived(s), Outcome::NotDerived { missing, reason }) => {
            let u = s.unit.symbol();
            Outcome::NotDerived {
                missing,
                reason: format!("the circuit surely reaches {} {u}, within the rating, and has no bound: {reason}", s.value),
            }
        }
        (Outcome::NotDerived { reason, .. }, b @ Outcome::Derived(_)) => {
            let u = unit(&b);
            let b = b.derived().expect("derived");
            Outcome::NotDerived {
                missing: vec![missing.to_string()],
                reason: format!(
                    "no number it surely reaches is known ({reason}); its bound is {} {u}, over the rating ({})",
                    b.value, b.formula
                ),
            }
        }
        (s, _) => s,
    }
}

fn volts(value: f64, formula: &str, inputs: Vec<Input>) -> Outcome {
    Outcome::Derived(Derived::new(round(value), Unit::V, formula, inputs))
}

/// The voltage across a two-pin part between nets `a` and `b`: (surely reached, bound).
fn across(v: &Voltages, a: &str, b: &str) -> (Outcome, Outcome) {
    match v.between(a, b) {
        Between::NotKnown { missing, reason } => {
            let o = Outcome::NotDerived { missing, reason };
            (o.clone(), o)
        }
        Between::Surely { certain, missing, how } => (
            volts(certain, &format!("surely reached across it: {how}"), Vec::new()),
            Outcome::NotDerived { reason: format!("the largest voltage across it is not derived: {} is owed", missing.join(", ")), missing },
        ),
        Between::Known { bound, certain, how } => {
            let inputs = |x: &str| {
                let r = v.ranges.get(x).cloned().unwrap_or(Range { lo: 0.0, hi: 0.0 });
                vec![
                    Input::new(&format!("{x}.lo"), round(r.lo), Unit::V, "compile's voltage range"),
                    Input::new(&format!("{x}.hi"), round(r.hi), Unit::V, "compile's voltage range"),
                ]
            };
            let all: Vec<Input> = inputs(a).into_iter().chain(inputs(b)).collect();
            let sure = match certain {
                Some(c) => volts(c, &format!("surely reached across it: {how}"), all.clone()),
                None => Outcome::missing(
                    &[],
                    format!("nothing settles the voltage across it between {a} and {b} (not a solved divider)"),
                ),
            };
            (sure, volts(bound, &format!("the largest voltage across it: {how}"), all))
        }
    }
}

/// The voltage a pin's net reaches against its ground, as the circuit outside the part applies it.
fn at_pin(v: &Voltages, inst: usize, net: &str) -> (Outcome, Outcome) {
    match v.at_pin(inst, net) {
        Err(why) => {
            let o = Outcome::missing(&[], format!("{net}'s voltage at this pin is not known: {why}"));
            (o.clone(), o)
        }
        Ok((bound, certain)) => {
            let inputs = |r: &Range| {
                vec![
                    Input::new(&format!("{net}.lo"), round(r.lo), Unit::V, "compile's voltage range"),
                    Input::new(&format!("{net}.hi"), round(r.hi), Unit::V, "compile's voltage range"),
                ]
            };
            let sure = match certain {
                Some(c) => volts(
                    c.peak(),
                    "the largest voltage the rest of the circuit surely puts on the pin's net",
                    inputs(&c),
                ),
                None => Outcome::missing(&[], format!("nothing settles one voltage {net} surely reaches at this pin")),
            };
            let bound = match bound {
                Ok(b) => volts(
                    b.peak(),
                    "the largest voltage the rest of the circuit can put on the pin's net (the hull of its sources, its own part's pins left out)",
                    inputs(&b),
                ),
                Err(missing) => Outcome::NotDerived {
                    reason: format!("the largest voltage on {net} is not derived: {missing} is owed"),
                    missing: vec![missing],
                },
            };
            (sure, bound)
        }
    }
}

pub(crate) fn check(design: &Design, v: &Voltages, paths: &[CompiledPath], facts: &mut Vec<Fact>) -> Vec<RatingCheck> {
    let mut out = Vec::new();
    let mut unchecked: Vec<String> = Vec::new();
    for (idx, inst) in design.instances.iter().enumerate() {
        let Some(part) = design.part(&inst.part) else { continue };
        let ratings = &part.ratings;
        if ratings.is_empty() {
            continue;
        }
        let from = |what: &str| format!("{} ({}) {what}", inst.reference, part.name);
        // `fail` builds the fact a failed rating is, its code and severity written at each call.
        let mut push = |rating: String, limit: &Num, value: Outcome, fail: fn(String) -> Fact, what: &str| {
            let st = status(&value, limit.value);
            match (&st, &value) {
                (Status::Fail, _) => {
                    let v = value.derived().map(|d| d.value).unwrap_or_default();
                    facts.push(
                        fail(format!(
                            "{} ({}): {what} reaches {} {}, over its {rating} {} {}",
                            inst.reference,
                            part.name,
                            v,
                            limit.unit.symbol(),
                            limit.value,
                            limit.unit.symbol()
                        ))
                        .at(Some(inst.at.clone()))
                        .trace(inst.trace.clone())
                        .subject(Subject::Part { reference: inst.reference.clone() })
                        .number(&rating, Quantity::from(limit))
                        .number("circuit", Quantity { value: v, unit: limit.unit })
                        .related(part.defined_at.clone()),
                    );
                }
                (Status::NotChecked, Outcome::NotDerived { missing, reason }) => {
                    let m =
                        if missing.is_empty() { String::new() } else { format!(" (missing {})", missing.join(", ")) };
                    unchecked.push(format!(
                        "{} {rating} {} {}: {reason}{m}",
                        inst.reference,
                        limit.value,
                        limit.unit.symbol()
                    ));
                }
                _ => {}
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
                [a, b] => across(v, a, b),
                _ => (
                    Outcome::missing(&[], "a pin of the part is not bound"),
                    Outcome::missing(&[], "a pin of the part is not bound"),
                ),
            };
            let missing = format!("{}(volts=), or tol_pct= on a divider's resistors", design.net_statement());
            if let Some(lim) = &ratings.volts_max {
                push(
                    "volts_max".into(),
                    lim,
                    judged(sure.clone(), bound.clone(), lim.value, &missing),
                    |m| Fact::error("part.rating_volts", m),
                    "the voltage across it",
                );
            }
            if let Some(w) = &ratings.watts_max {
                let r = inst.quantity.as_ref().filter(|q| q.unit == Unit::Ohm);
                // With a tolerance, the bound takes the lowest resistance (the most power) and the certain number the
                // highest; without one, the value as printed.
                let tol = ratings.tol_pct.as_ref().map_or(0.0, |t| t.value / 100.0);
                let power = |o: &Outcome, sign: f64| match (r, o) {
                    (Some(r), Outcome::Derived(v)) if r.value > 0.0 => {
                        let ohms = r.value * (1.0 + sign * tol);
                        let mut inputs =
                            vec![v.as_input("volts"), Input::new("ohms", r.value, Unit::Ohm, from("value"))];
                        if tol > 0.0 {
                            inputs.push(Input::new("tol_pct", tol * 100.0, Unit::Pct, from("tol_pct")));
                        }
                        Outcome::Derived(Derived::new(
                            pcbc_model::num::round_to(v.value * v.value / ohms, 9),
                            Unit::W,
                            format!(
                                "V² / R{}, V {}",
                                if tol > 0.0 {
                                    if sign < 0.0 {
                                        " at R's low tolerance"
                                    } else {
                                        " at R's high tolerance"
                                    }
                                } else {
                                    ""
                                },
                                v.formula
                            ),
                            inputs,
                        ))
                    }
                    (Some(_), Outcome::NotDerived { .. }) => o.clone(),
                    _ => {
                        Outcome::missing(&[], "the power a part dissipates is derived for a resistor of non-zero value")
                    }
                };
                let value = judged(power(&sure, 1.0), power(&bound, -1.0), w.value, &missing);
                push("watts_max".into(), w, value, |m| Fact::error("part.rating_watts", m), "the power it dissipates");
            }
            if let Some(a) = &ratings.amps_max {
                let mine = |s: &str| PadRef::parse(s).is_some_and(|p| p.part == inst.reference);
                let carried: Vec<(&str, f64)> = paths
                    .iter()
                    .flat_map(|p| p.links.iter())
                    .filter(|l| mine(&l.from) || mine(&l.to))
                    .filter_map(|l| {
                        l.amps
                            .as_ref()
                            .and_then(|o| o.derived())
                            .map(|d| (if mine(&l.from) { l.from.as_str() } else { l.to.as_str() }, d.value))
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
                push("amps_max".into(), a, value, |m| Fact::error("part.rating_amps", m), "the current through it");
            }
        } else {
            for (pin, net) in &inst.pins {
                let limit =
                    ratings.pin_volts_max.iter().find(|(p, _)| p == pin).map(|(_, n)| n).or(ratings.volts_max.as_ref());
                let Some(limit) = limit else { continue };
                let (sure, bound) = at_pin(v, idx, net);
                let value = judged(sure, bound, limit.value, &format!("{}(\"{net}\", volts=)", design.net_statement()));
                let rating = if ratings.pin_volts_max.iter().any(|(p, _)| p == pin) {
                    format!("pin_volts_max[{pin}]")
                } else {
                    format!("volts_max ({pin})")
                };
                push(rating, limit, value, |m| Fact::error("part.rating_volts", m), &format!("pin {pin} on {net}"));
            }
        }
    }
    if !unchecked.is_empty() {
        facts.push(
            Fact::warning(
                "part.rating_not_checked",
                format!(
                    "{} declared rating(s) are not checked against the circuit: {}",
                    unchecked.len(),
                    unchecked.join("; ")
                ),
            )
            .items(unchecked),
        );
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

    /// A rating the bound also passes cites the bound (the number that passes it), never the smaller certain one.
    #[test]
    fn a_passing_rating_cites_the_bound() {
        let got = judged(v(5.125), v(13.2), 30.0, "m");
        assert_eq!(value(&got), Some(13.2));
        assert!(got.derived().unwrap().notes.iter().any(|n| n.contains("the bound")));
        let rail = judged(v(13.2), v(13.2), 30.0, "m");
        assert!(rail.derived().unwrap().notes.is_empty(), "a rail's certain number is not called a bound");
    }

    #[test]
    fn a_certain_number_over_the_rating_fails_it_and_a_bound_alone_is_not_checked() {
        assert_eq!(value(&judged(v(13.2), v(13.2), 7.0, "m")), Some(13.2));
        let Outcome::NotDerived { reason, missing } = judged(v(5.0), v(13.2), 7.0, "NetReq(volts=)") else {
            panic!("only the bound is over")
        };
        assert!(reason.contains("5 V") && reason.contains("13.2 V"), "{reason}");
        assert_eq!(missing, ["NetReq(volts=)"]);
        assert_eq!(value(&judged(Outcome::missing(&[], "x"), v(3.3), 7.0, "m")), Some(3.3));
        let Outcome::NotDerived { reason, .. } = judged(Outcome::missing(&[], "not a divider"), v(13.2), 7.0, "m")
        else {
            panic!("nothing certain, and the bound is over")
        };
        assert!(reason.contains("not a divider") && reason.contains("13.2"), "{reason}");
    }
}
