//! Clearance between nets, from the voltage between them (direction §0.7): IPC-2221C Table 6-1 at the largest
//! difference the two nets' ranges allow, never under the fab's own track-to-track minimum. Nets with one voltage range
//! and one ground form a class, and each pair of classes is one row of the record, so every net pair is covered once.
//!
//! The column (`column`, which a Pair's gap and a part's own pins are judged by too): inner copper is B1. Outer copper
//! is B5 when `Board(coated=True)` (conformal coating over the assembly), else B2 up to 3050 m and B3 above; B2 and B3
//! agree up to 30 V, so a board's altitude is needed only above that. IPC-2221C (owner, 2026-10-31).
//!
//! Nets measured from grounds nothing ties (voltage.rs) have no voltage between them, so no clearance.
//!
//! A clearance not derived for want of a board input (the altitude) or a tie between grounds is
//! `clearance.not_derived`, one error per missing input naming every class pair it leaves without a number: a
//! clearance compile cannot derive stops the build (owner, 2026-10-31). One not derived for want of a net's voltage is
//! `net.volts_not_derived`'s, an error too.

use crate::physics::clearance::{spacing_mm, Column, SOURCE};
use crate::stack::Stack;
use crate::voltage::{round, Between, Range, Voltages};
use pcbc_model::compiled::{Clearance, Derived, Input, Outcome};
use pcbc_model::{Design, Environment, Fact, Num, Source, Subject, Unit};
use std::collections::BTreeMap;

/// Altitude above which IPC-2221C's B3 and A8 columns apply, m.
const MAX_ALTITUDE_M: f64 = 3050.0;
/// Up to this voltage each uncoated pair (B2/B3, A7/A8) agrees.
const UNCOATED_AGREE_UP_TO_V: f64 = 30.0;

pub(crate) fn fab_cite(s: &Source) -> String {
    match s {
        Source::Fab { profile, cite } => format!("fab {profile}: {cite}"),
        Source::Written { cite: Some(c) } => c.clone(),
        Source::Written { cite: None } => "no source".into(),
        Source::Owner { cite } => format!("owner: {cite}"),
    }
}

/// What a spacing separates: conductors on inner or outer copper, or the leads and terminations of one component on
/// outer copper (Table 6-1's A columns).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Inner,
    Outer,
    Lead,
}

/// Table 6-1's column for `side` on this board at `volts`: inner copper is B1; outer conductors B5 when coated, else B2
/// (up to 3050 m) or B3; component leads A6 when coated, else A7 or A8 by altitude. The uncoated pairs agree up to
/// 30 V, so above it with no `Board(altitude_m=)` there is no column. With the column: a note and the inputs it read.
pub(crate) fn column(env: &Environment, volts: f64, side: Side) -> Result<(Column, String, Vec<Input>), Outcome> {
    let (coated, low, high) = match side {
        Side::Inner => return Ok((Column::B1, "inner copper".into(), Vec::new())),
        Side::Outer => (Column::B5, Column::B2, Column::B3),
        Side::Lead => (Column::A6, Column::A7, Column::A8),
    };
    if env.coated == Some(true) {
        return Ok((coated, "Board(coated=True): conformal coating over the assembly".into(), Vec::new()));
    }
    if volts <= UNCOATED_AGREE_UP_TO_V {
        return Ok((
            low,
            format!(
                "no coating declared; {} and {} agree up to 30 V, so the altitude does not matter",
                short(low),
                short(high)
            ),
            Vec::new(),
        ));
    }
    match &env.altitude_m {
        None => Err(Outcome::missing(
            &["Board(altitude_m=)"],
            format!(
                "{volts} V is above 30 V, where IPC-2221C's uncoated columns part: {} up to 3050 m, {} above",
                short(low),
                short(high)
            ),
        )),
        Some(alt) => Ok((
            if alt.value > MAX_ALTITUDE_M { high } else { low },
            "no coating declared".into(),
            vec![Input::new("altitude_m", alt.value, Unit::M, "Board(altitude_m=)")],
        )),
    }
}

fn short(c: Column) -> &'static str {
    c.name().split(' ').next().unwrap_or_default()
}

/// The clearance Table 6-1 asks at `v` volts between conductors on outer (`outer`) or inner copper, never under the
/// fab's minimum.
pub(crate) fn spacing(env: &Environment, fab_min: &Num, v: &Derived, outer: bool) -> Outcome {
    let (col, note, extra) = match column(env, v.value, if outer { Side::Outer } else { Side::Inner }) {
        Ok(c) => c,
        Err(o) => return o,
    };
    let (mm, row) = spacing_mm(v.value, col);
    let governs = mm.max(fab_min.value);
    let mut inputs = vec![
        v.as_input("volts"),
        Input::new("table_mm", mm, Unit::Mm, SOURCE),
        Input::new("clearance_min_mm", fab_min.value, Unit::Mm, fab_cite(&fab_min.source)),
    ];
    inputs.extend(extra);
    let mut d = Derived::new(
        governs,
        Unit::Mm,
        format!("max({SOURCE}, column {}, {row}; the fab's clearance_min)", col.name()),
        inputs,
    )
    .note(note);
    if fab_min.value > mm {
        d = d.note("the fab's minimum governs: the voltage asks less");
    }
    Outcome::Derived(d)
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
                                // A rail's GAP tolerance owes its bound, and every bound that reads it.
                                let m = v.owed.get(n).cloned().unwrap_or_else(|| format!("{}(\"{n}\", volts=)", v.net_statement()));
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
            format!("IPC-2221C's column for them needs {input}, which the board does not give")
        };
        // A clearance compile cannot derive stops the build (owner, 2026-10-31).
        facts.push(
            Fact::error(
                "clearance.not_derived",
                format!("{} clearance(s) are not derived ({input}): {why}: {}", pairs.len(), pairs.join("; ")),
            )
            .at(Some(board.at.clone()))
            .subject(Subject::Board)
            .items(pairs),
        );
    }
}
