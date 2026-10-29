//! Clearance between nets, from the voltage between them (direction §0.7): IPC-2221B Table 6-1 at the largest
//! difference the two nets' ranges allow, never under the fab's own track-to-track minimum. Nets with one voltage range
//! form a class, and each pair of classes is one row of the record, so every net pair is covered once.
//!
//! The column: inner copper is B1. Outer copper is A5 when `Board(coated=True)` (conformal coating over the assembly),
//! else B2 up to 3050 m and B3 above; B2 and B3 agree up to 30 V, so a board's altitude is needed only above that.
//!
//! A clearance not derived for want of a board input (the altitude) is `clearance.not_derived`, one warning per
//! missing input naming every class pair it leaves without a number. One not derived for want of a net's voltage is
//! already `net.volts_not_derived`.

use crate::physics::clearance::{spacing_mm, Column, SOURCE};
use crate::stack::Stack;
use crate::voltage::{round, Range};
use pcbc_model::compiled::{Clearance, Derived, Input, Outcome};
use pcbc_model::{Design, Fact, Source, Subject, Unit};
use std::collections::BTreeMap;

/// Altitude above which IPC-2221B's B3 column applies, m.
const B2_MAX_ALTITUDE_M: f64 = 3050.0;
/// Up to this voltage B2 and B3 agree.
const B2_IS_B3_UP_TO_V: f64 = 30.0;

fn fab_cite(s: &Source) -> String {
    match s {
        Source::Fab { profile, cite } => format!("fab {profile}: {cite}"),
        Source::Written { cite: Some(c) } => c.clone(),
        Source::Written { cite: None } => "no source".into(),
        Source::Owner { cite } => format!("owner: {cite}"),
    }
}

/// A voltage class: its range (None: unknown) and its nets.
type Class = (Option<(f64, f64)>, Vec<String>);

pub(crate) fn derive(
    design: &Design,
    stack: &Stack,
    ranges: &BTreeMap<String, Range>,
    facts: &mut Vec<Fact>,
) -> Vec<Clearance> {
    let board = design.board.as_ref().expect("compile runs on a board");
    let fab_min = &board.fab.limits.clearance_min;
    // Classes: one per distinct range, in the order their first net is declared; nets with none last.
    let mut classes: Vec<Class> = Vec::new();
    for net in &design.nets {
        let key = ranges.get(&net.name).map(|r| (round(r.lo), round(r.hi)));
        match classes.iter_mut().find(|(k, _)| *k == key) {
            Some((_, nets)) => nets.push(net.name.clone()),
            None => classes.push((key, vec![net.name.clone()])),
        }
    }
    classes.sort_by_key(|(k, _)| k.is_none());
    let env = &board.environment;
    let inner = stack.coppers().len() > 2;
    let mut out = Vec::new();
    for i in 0..classes.len() {
        for j in i..classes.len() {
            let (ka, a) = &classes[i];
            let (kb, b) = &classes[j];
            if i == j && a.len() < 2 {
                continue;
            }
            let volts = match (ka, kb) {
                (Some((alo, ahi)), Some((blo, bhi))) => {
                    let (ra, rb) = (Range { lo: *alo, hi: *ahi }, Range { lo: *blo, hi: *bhi });
                    Outcome::Derived(Derived::new(
                        round(ra.across(&rb)),
                        Unit::V,
                        "the largest difference the two ranges allow: max(a.hi - b.lo, b.hi - a.lo)",
                        vec![
                            Input::new("a.lo", *alo, Unit::V, format!("{}'s range", a[0])),
                            Input::new("a.hi", *ahi, Unit::V, format!("{}'s range", a[0])),
                            Input::new("b.lo", *blo, Unit::V, format!("{}'s range", b[0])),
                            Input::new("b.hi", *bhi, Unit::V, format!("{}'s range", b[0])),
                        ],
                    ))
                }
                _ => {
                    let missing: Vec<String> = [(ka, a), (kb, b)]
                        .iter()
                        .filter(|(k, _)| k.is_none())
                        .flat_map(|(_, nets)| nets.iter().map(|n| format!("NetReq(\"{n}\", volts=)")))
                        .collect();
                    Outcome::NotDerived {
                        missing,
                        reason: "a net's voltage is not known, so the voltage between them is not".into(),
                    }
                }
            };
            let table = |column: Column, v: &Derived| -> Derived {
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
            let internal = inner.then(|| match &volts {
                Outcome::Derived(v) => Outcome::Derived(table(Column::B1, v)),
                Outcome::NotDerived { missing, reason } => {
                    Outcome::NotDerived { missing: missing.clone(), reason: reason.clone() }
                }
            });
            let external = match &volts {
                Outcome::NotDerived { missing, reason } => {
                    Outcome::NotDerived { missing: missing.clone(), reason: reason.clone() }
                }
                Outcome::Derived(v) => {
                    if env.coated == Some(true) {
                        Outcome::Derived(
                            table(Column::A5, v).note("Board(coated=True): conformal coating over the assembly"),
                        )
                    } else if v.value <= B2_IS_B3_UP_TO_V {
                        Outcome::Derived(
                            table(Column::B2, v).note(
                                "no coating declared; B2 and B3 agree up to 30 V, so the altitude does not matter",
                            ),
                        )
                    } else {
                        match &env.altitude_m {
                            None => Outcome::missing(
                                &["Board(altitude_m=)"],
                                format!(
                                    "{} V is above 30 V, where IPC-2221B's uncoated columns part: B2 up to 3050 m, B3 above",
                                    v.value
                                ),
                            ),
                            Some(alt) => {
                                let col = if alt.value > B2_MAX_ALTITUDE_M { Column::B3 } else { Column::B2 };
                                let mut d = table(col, v).note("no coating declared");
                                d.inputs.push(Input::new("altitude_m", alt.value, Unit::M, "Board(altitude_m=)"));
                                Outcome::Derived(d)
                            }
                        }
                    }
                }
            };
            out.push(Clearance { a: a.clone(), b: b.clone(), volts, internal, external });
        }
    }
    board_inputs_missing(board, &out, facts);
    out
}

/// One `clearance.not_derived` per board input whose absence leaves a clearance with no number (a missing net voltage
/// is `net.volts_not_derived`'s, and is not repeated).
fn board_inputs_missing(board: &pcbc_model::Board, rows: &[Clearance], facts: &mut Vec<Fact>) {
    let mut by_input: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in rows {
        let volts = r.volts.derived().map(|d| d.value);
        for (side, o) in [("external", Some(&r.external)), ("internal", r.internal.as_ref())] {
            let Some(Outcome::NotDerived { missing, .. }) = o else { continue };
            for m in missing.iter().filter(|m| m.starts_with("Board(")) {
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
        facts.push(
            Fact::warning(
                "clearance.not_derived",
                format!(
                    "{} clearance(s) are not derived: IPC-2221B's column for them needs {input}, which the board does not give: {}",
                    pairs.len(),
                    pairs.join("; ")
                ),
            )
            .at(Some(board.at.clone()))
            .subject(Subject::Board)
            .items(pairs),
        );
    }
}
