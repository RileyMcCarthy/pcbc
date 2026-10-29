//! Clearance between nets, from the voltage between them (direction §0.7): IPC-2221 Table 6-1 at the largest
//! difference the two nets' ranges allow, never under the fab's own track-to-track minimum. Nets with one voltage range
//! and one ground form a class, and each pair of classes is one row of the record, so every net pair is covered once.
//!
//! The column (`spacing`, which a Pair's gap is judged by too): inner copper is B1. Outer copper is A5 when
//! `Board(coated=True)` (conformal coating over the assembly), else B2 up to 3050 m and B3 above; B2 and B3 agree up to
//! 30 V, so a board's altitude is needed only above that.
//!
//! Nets measured from grounds nothing ties (voltage.rs) have no voltage between them, so no clearance.
//!
//! A clearance not derived for want of a board input (the altitude) or a tie between grounds is
//! `clearance.not_derived`, one warning per missing input naming every class pair it leaves without a number. One not
//! derived for want of a net's voltage is already `net.volts_not_derived`.

use crate::physics::clearance::{spacing_mm, Column, SOURCE};
use crate::stack::Stack;
use crate::voltage::{round, Between, Range, Voltages};
use pcbc_model::compiled::{Clearance, Derived, Input, Outcome};
use pcbc_model::{Design, Environment, Fact, Num, Source, Subject, Unit};
use std::collections::BTreeMap;

/// Altitude above which IPC-2221's B3 column applies, m.
const B2_MAX_ALTITUDE_M: f64 = 3050.0;
/// Up to this voltage B2 and B3 agree.
const B2_IS_B3_UP_TO_V: f64 = 30.0;

pub(crate) fn fab_cite(s: &Source) -> String {
    match s {
        Source::Fab { profile, cite } => format!("fab {profile}: {cite}"),
        Source::Written { cite: Some(c) } => c.clone(),
        Source::Written { cite: None } => "no source".into(),
        Source::Owner { cite } => format!("owner: {cite}"),
    }
}

/// The clearance Table 6-1 asks at `v` volts on outer (`outer`) or inner copper, never under the fab's minimum.
pub(crate) fn spacing(env: &Environment, fab_min: &Num, v: &Derived, outer: bool) -> Outcome {
    let table = |column: Column| -> Derived {
        let (mm, row) = spacing_mm(v.value, column);
        let governs = mm.max(fab_min.value);
        let mut d = Derived::new(
            governs,
            Unit::Mm,
            format!("max({SOURCE}, column {}, {row}; the fab's clearance_min)", column.name()),
            vec![
                v.as_input("volts"),
                Input::new("table_mm", mm, Unit::Mm, SOURCE),
                Input::new("clearance_min_mm", fab_min.value, Unit::Mm, fab_cite(&fab_min.source)),
            ],
        );
        if fab_min.value > mm {
            d = d.note("the fab's minimum governs: the voltage asks less");
        }
        d
    };
    if !outer {
        return Outcome::Derived(table(Column::B1));
    }
    if env.coated == Some(true) {
        return Outcome::Derived(table(Column::A5).note("Board(coated=True): conformal coating over the assembly"));
    }
    if v.value <= B2_IS_B3_UP_TO_V {
        return Outcome::Derived(
            table(Column::B2).note("no coating declared; B2 and B3 agree up to 30 V, so the altitude does not matter"),
        );
    }
    match &env.altitude_m {
        None => Outcome::missing(
            &["Board(altitude_m=)"],
            format!("{} V is above 30 V, where IPC-2221's uncoated columns part: B2 up to 3050 m, B3 above", v.value),
        ),
        Some(alt) => {
            let col = if alt.value > B2_MAX_ALTITUDE_M { Column::B3 } else { Column::B2 };
            let mut d = table(col).note("no coating declared");
            d.inputs.push(Input::new("altitude_m", alt.value, Unit::M, "Board(altitude_m=)"));
            Outcome::Derived(d)
        }
    }
}

/// A voltage class: its range (None: unknown), its ground, and its nets.
struct Class {
    range: Option<(f64, f64)>,
    ground: Option<String>,
    nets: Vec<String>,
}

pub(crate) fn derive(design: &Design, stack: &Stack, v: &Voltages, facts: &mut Vec<Fact>) -> Vec<Clearance> {
    let board = design.board.as_ref().expect("compile runs on a board");
    let fab_min = &board.fab.limits.clearance_min;
    // Classes: one per distinct (range, ground), in the order their first net is declared; nets with none last.
    let mut classes: Vec<Class> = Vec::new();
    for net in &design.nets {
        let range = v.ranges.get(&net.name).map(|r| (round(r.lo), round(r.hi)));
        let ground = v.ground(&net.name).map(str::to_string);
        match classes.iter_mut().find(|c| c.range == range && c.ground == ground) {
            Some(c) => c.nets.push(net.name.clone()),
            None => classes.push(Class { range, ground, nets: vec![net.name.clone()] }),
        }
    }
    classes.sort_by_key(|c| c.range.is_none());
    let env = &board.environment;
    let inner = stack.coppers().len() > 2;
    let mut out = Vec::new();
    for i in 0..classes.len() {
        for j in i..classes.len() {
            let (ca, cb) = (&classes[i], &classes[j]);
            let (a, b) = (&ca.nets, &cb.nets);
            if i == j && a.len() < 2 {
                continue;
            }
            let volts = match (ca.range, cb.range) {
                (Some((alo, ahi)), Some((blo, bhi))) => match v.cross_domain(&a[0], &b[0]) {
                    Some(Between::NotKnown { missing, reason }) => Outcome::NotDerived { missing, reason },
                    _ => {
                        let (ra, rb) = (Range { lo: alo, hi: ahi }, Range { lo: blo, hi: bhi });
                        Outcome::Derived(Derived::new(
                            round(ra.across(&rb)),
                            Unit::V,
                            "the largest difference the two ranges allow: max(a.hi - b.lo, b.hi - a.lo)",
                            vec![
                                Input::new("a.lo", alo, Unit::V, format!("{}'s range", a[0])),
                                Input::new("a.hi", ahi, Unit::V, format!("{}'s range", a[0])),
                                Input::new("b.lo", blo, Unit::V, format!("{}'s range", b[0])),
                                Input::new("b.hi", bhi, Unit::V, format!("{}'s range", b[0])),
                            ],
                        ))
                    }
                },
                _ => {
                    let mut missing: Vec<String> = Vec::new();
                    for c in [ca, cb] {
                        if c.range.is_none() {
                            for n in &c.nets {
                                let m = format!("NetReq(\"{n}\", volts=)");
                                if !missing.contains(&m) {
                                    missing.push(m);
                                }
                            }
                        }
                    }
                    Outcome::NotDerived {
                        missing,
                        reason: "a net's voltage is not known, so the voltage between them is not".into(),
                    }
                }
            };
            let side = |outer: bool| match &volts {
                Outcome::Derived(d) => spacing(env, fab_min, d, outer),
                o => o.clone(),
            };
            let internal = inner.then(|| side(false));
            let external = side(true);
            out.push(Clearance { a: a.clone(), b: b.clone(), volts, internal, external });
        }
    }
    inputs_missing(board, &out, facts);
    out
}

/// One `clearance.not_derived` per board input or ground tie whose absence leaves a clearance with no number (a
/// missing net voltage is `net.volts_not_derived`'s, and is not repeated).
fn inputs_missing(board: &pcbc_model::Board, rows: &[Clearance], facts: &mut Vec<Fact>) {
    let mut by_input: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in rows {
        let volts = r.volts.derived().map(|d| d.value);
        for (side, o) in [("external", Some(&r.external)), ("internal", r.internal.as_ref())] {
            let Some(Outcome::NotDerived { missing, .. }) = o else { continue };
            for m in missing.iter().filter(|m| m.starts_with("Board(") || m.starts_with("Bridge(")) {
                let at = volts.map(|v| format!(" at {v} V")).unwrap_or_default();
                by_input.entry(m.as_str()).or_default().push(format!(
                    "{side} [{}] to [{}]{at}",
                    r.a.join(", "),
                    r.b.join(", ")
                ));
            }
        }
    }
    for (input, pairs) in by_input {
        let why = if input.starts_with("Bridge(") {
            "their nets are measured from grounds nothing ties, so no voltage between them is defined".to_string()
        } else {
            format!("IPC-2221's column for them needs {input}, which the board does not give")
        };
        facts.push(
            Fact::warning(
                "clearance.not_derived",
                format!("{} clearance(s) are not derived ({input}): {why}: {}", pairs.len(), pairs.join("; ")),
            )
            .at(Some(board.at.clone()))
            .subject(Subject::Board)
            .items(pairs),
        );
    }
}
