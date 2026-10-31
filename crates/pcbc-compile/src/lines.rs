//! A Pair's coupled geometry and every skew budget as a length.
//!
//! - A Pair's width is solved for `z_diff_ohm` at its written `gap_mm=` on each allowed outer layer, over the plane
//!   it returns on: Kirschning-Jansen's coupled microstrip with Jansen's thickness widths, divided by the profile's
//!   `z_bias_diff` when it has one. A pair with no `gap_mm=` takes the profile's published differential row at its
//!   impedance, width and gap (owner, 2026-10-31; check refuses one with no row, `pair.no_gap`): the fab's own solver's
//!   width on outer copper, the closed form's at that gap beside it. A pair on inner copper is not derived: pcbc has no
//!   coupled-stripline form, so it may run there only when `em_layers=` opts the layer in (`line_layers`).
//! - A Pair's gap is judged against the clearance its two nets need on every layer it may run on (`clearances::spacing`,
//!   the same column as the class rows: B1 inner, B5 coated, B2/B3 by altitude) and the fab's minimum; where that
//!   clearance is not derived, `pair.gap_not_judged` says what is missing.
//! - A skew budget (`skew_ps=`) as a length: `skew × c / sqrt(Dk_max)`, Dk_max the highest Dk touching any layer the
//!   members may run on. It bounds the skew of members that share one velocity: then their delay difference is their
//!   length difference × sqrt(eeff) / c, and eeff ≤ Dk_max. A Pair's members are coupled on one layer at a time with
//!   one cross-section, so they share it. A Bus's members need not (another layer, another width): equal lengths then
//!   differ in delay by L × (sqrt(eeff_a) - sqrt(eeff_b)) / c, which no length budget bounds, so the record says the
//!   length holds only for members of one velocity and verify judges a Bus's skew as time.

use crate::clearances::spacing;
use crate::physics::impedance as z;
use crate::stack::Stack;
use crate::voltage::{Between, Voltages};
use crate::widths::num_input;
use crate::Blocked;
use pcbc_model::compiled::{CompiledLine, CompiledTiming, Derived, Input, Outcome};
use pcbc_model::{Environment, Fact, Num, Property, ReqBody, Requirement, Subject, Unit};

fn r4(v: f64) -> f64 {
    pcbc_model::num::round_to(v, 4)
}

/// The layers an impedance-controlled line may run on (owner, 2026-10-31): only those whose impedance pcbc can derive,
/// unless `em_layers=` opts a layer in, which then requires the openEMS check at validation. Absent `layers=`, a layer
/// with no closed form is left out (`impedance.layers_narrowed`, a note); named in `layers=` and not opted in, it is
/// refused (`impedance.no_form`); none left is `impedance.no_layer`. Each layer comes with whether it is opted in.
pub(crate) fn line_layers(
    stack: &Stack,
    r: &Requirement,
    (layers, em_layers): (Option<&Vec<String>>, Option<&Vec<String>>),
    reference: Option<&str>,
    coupled: bool,
    facts: &mut Vec<Fact>,
) -> Vec<(String, bool)> {
    let em: Vec<&String> = em_layers.map(|v| v.iter().collect()).unwrap_or_default();
    let candidates: Vec<String> =
        layers.cloned().unwrap_or_else(|| stack.coppers().iter().map(|s| s.to_string()).collect());
    let mut run = Vec::new();
    let (mut left, mut refused) = (Vec::new(), Vec::new());
    for layer in &candidates {
        match stack.closed_form(layer, reference, coupled) {
            Ok(()) => run.push((layer.clone(), em.contains(&layer))),
            Err(_) if em.contains(&layer) => run.push((layer.clone(), true)),
            Err(why) if layers.is_some() => refused.push(format!("{layer} ({why})")),
            Err(why) => left.push(format!("{layer} ({why})")),
        }
    }
    if !refused.is_empty() {
        facts.push(crate::on(
            r,
            Fact::error(
                "impedance.no_form",
                format!(
                    "{}: layers= names {}, where pcbc derives no impedance; a layer it cannot derive is allowed only with em_layers=, which requires the openEMS check at validation",
                    r.id,
                    refused.join(", ")
                ),
            )
            .items(refused.iter().map(|x| x.split(' ').next().unwrap_or_default().to_string())),
        ));
    }
    if !left.is_empty() && !run.is_empty() {
        facts.push(crate::on(
            r,
            Fact::note(
                "impedance.layers_narrowed",
                format!(
                    "{}: no layers=, so it runs only where pcbc derives its impedance ({}); left out: {}",
                    r.id,
                    run.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(", "),
                    left.join(", ")
                ),
            )
            .items(left.iter().map(|x| x.split(' ').next().unwrap_or_default().to_string())),
        ));
    }
    if run.is_empty() && refused.is_empty() {
        facts.push(crate::on(
            r,
            Fact::error(
                "impedance.no_layer",
                format!(
                    "{}: no layer it may run on has an impedance pcbc can derive: {}; a Plane() beside one, or em_layers= with the openEMS check at validation, gives it one",
                    r.id,
                    left.join(", ")
                ),
            ),
        ));
    }
    run
}

pub(crate) fn em_line(r: &Requirement, layer: &str, structure: &str, z: f64, gap_mm: Option<f64>) -> CompiledLine {
    CompiledLine {
        req: r.id.clone(),
        layer: layer.to_string(),
        reference: None,
        structure: structure.into(),
        z_target: z,
        width: Outcome::missing(
            &[],
            format!("{layer} is opted in with em_layers=: pcbc derives no width there; layout chooses it and openEMS judges it at validation"),
        ),
        gap_mm,
        band: None,
        em_check: true,
    }
}

pub(crate) fn pairs(
    stack: &Stack,
    env: &Environment,
    merged: &[Requirement],
    blocked: &Blocked,
    volts: &Voltages,
    facts: &mut Vec<Fact>,
) -> Vec<CompiledLine> {
    let fab = stack.fab;
    let lim = &fab.limits;
    let mut out = Vec::new();
    for r in merged {
        let (
            Subject::Pair { p, n },
            ReqBody::Pair { z_diff_ohm: Some(zd), z_tol_pct, gap_mm, layers, em_layers, reference, .. },
        ) = (&r.subject, &r.body)
        else {
            continue;
        };
        if blocked.any(r) || blocked.property(r, Property::Impedance) {
            continue;
        }
        let at = format!("{} line {}", r.id, r.at.line);
        let run = line_layers(stack, r, (layers.as_ref(), em_layers.as_ref()), reference.as_deref(), true, facts);
        let allowed: Vec<String> = run.iter().map(|(l, _)| l.clone()).collect();
        // The written gap, or the profile's published row at the impedance (owner, 2026-10-31).
        let row = if gap_mm.is_none() { fab.diff_row(zd.value) } else { None };
        let row_cite =
            |r: &pcbc_model::ImpedanceRow| format!("fab {}: {} ohm differential row: {}", fab.name, r.z_ohm, r.cite);
        let gap_mm: Option<Num> = gap_mm.clone().or_else(|| {
            row.map(|r| {
                Num::new(
                    r.gap_mm.unwrap_or_default(),
                    Unit::Mm,
                    pcbc_model::Source::Fab { profile: fab.name.clone(), cite: r.cite.clone() },
                )
            })
        });
        let gap_mm = &gap_mm;
        if let Some(g) = gap_mm {
            gap(r, g, (p, n), &allowed, stack, env, volts, facts);
        }
        // The row holds only where it was solved: outer copper whose reference is the row's height away. Elsewhere
        // a pair that writes no gap has none (the gap is required there).
        let row_off = |layer: &str, em: bool| -> Option<String> {
            let rw = row?;
            let h = if em || !stack.is_outer(layer) {
                None
            } else {
                stack.reference(layer, reference.as_deref()).ok().map(|rf| (rf.h, rf.layer))
            };
            match h {
                Some((h, _)) if rw.holds_over(h) => None,
                Some((h, l)) => Some(format!(
                    "{layer}'s reference {l} is {} mm away, and fab {}'s {} ohm row was solved over {} mm ({})",
                    r4(h),
                    fab.name,
                    rw.z_ohm,
                    rw.ref_h_mm,
                    rw.cite
                )),
                None => Some(format!(
                    "{layer} is not outer copper over a plane, and fab {}'s {} ohm row was solved for outer copper over {} mm ({})",
                    fab.name, rw.z_ohm, rw.ref_h_mm, rw.cite
                )),
            }
        };
        let mut off_row: Vec<String> = Vec::new();
        let mut derived_any = false;
        let mut buildable = false;
        for (layer, em) in &run {
            if let Some(why) = row_off(layer, *em) {
                let mut line = if *em {
                    em_line(r, layer, "coupled microstrip", zd.value, None)
                } else {
                    CompiledLine {
                        req: r.id.clone(),
                        layer: layer.clone(),
                        reference: None,
                        structure: "coupled microstrip".into(),
                        z_target: zd.value,
                        width: Outcome::missing(&[], ""),
                        gap_mm: None,
                        band: None,
                        em_check: false,
                    }
                };
                line.width = Outcome::missing(
                    &["gap_mm="],
                    format!("the pair writes no gap and its row does not hold here: {why}"),
                );
                out.push(line);
                off_row.push(why);
                continue;
            }
            if *em {
                out.push(em_line(r, layer, "coupled microstrip", zd.value, gap_mm.as_ref().map(|g| g.value)));
                continue;
            }
            let mut line = CompiledLine {
                req: r.id.clone(),
                layer: layer.clone(),
                reference: None,
                structure: "coupled microstrip".into(),
                z_target: zd.value,
                width: Outcome::missing(&["gap_mm="], "a pair's width and gap are two unknowns of one impedance"),
                gap_mm: gap_mm.as_ref().map(|g| g.value),
                band: None,
                em_check: false,
            };
            let rf = match stack.reference(layer, reference.as_deref()) {
                Ok(rf) => rf,
                Err(why) => {
                    line.width = Outcome::missing(&["Plane(net, layer)", "reference="], why);
                    out.push(line);
                    continue;
                }
            };
            line.reference = Some((rf.net.clone(), rf.layer.clone()));
            let Some(g) = gap_mm else {
                out.push(line);
                continue;
            };
            let t = stack.copper_t(layer).unwrap_or_default();
            let k = fab.z_bias_diff.as_ref().map_or(1.0, |b| b.value);
            let solve =
                |target: f64| z::solve_width(|w| z::zdiff(w, g.value, rf.h, t, rf.dk), target / k, 1e-4, rf.h.max(0.1));
            line.band = z_tol_pct.as_ref().and_then(|p| {
                Some((solve(zd.value * (1.0 + p.value / 100.0))?, solve(zd.value * (1.0 - p.value / 100.0))?))
            });
            let mut inputs = vec![
                num_input("z_diff_ohm", zd, &at),
                num_input("gap_mm", g, &at),
                Input::new(
                    "h_mm",
                    r4(rf.h),
                    Unit::Mm,
                    format!("fab {}: {layer} to {} ({})", fab.name, rf.layer, rf.net),
                ),
                Input::new("dk", r4(rf.dk), Unit::Dk, format!("fab {}: series Dk {layer} to {}", fab.name, rf.layer)),
                Input::new("copper_mm", t, Unit::Mm, format!("fab {}: {layer}", fab.name)),
            ];
            if let Some(b) = &fab.z_bias_diff {
                inputs.push(num_input("z_bias_diff", b, "the profile's calibration"));
            }
            line.width = match (solve(zd.value), row) {
                // The fab's own solver's row: its width, with the closed form's at that gap beside it.
                (closed, Some(rw)) => {
                    derived_any = true;
                    let mut ins = vec![
                        num_input("z_diff_ohm", zd, &at),
                        Input::new("row_width_mm", rw.width_mm, Unit::Mm, row_cite(rw)),
                        Input::new("row_gap_mm", g.value, Unit::Mm, row_cite(rw)),
                    ];
                    if let Some(c) = closed {
                        ins.push(Input::new(
                            "closed_form_mm",
                            r4(c),
                            Unit::Mm,
                            "Kirschning-Jansen 1984 coupled microstrip at the row's gap, solved for z / z_bias_diff",
                        ));
                    }
                    let mut d = Derived::new(
                        rw.width_mm,
                        Unit::Mm,
                        format!("the fab profile's published {} ohm differential row: width at its gap", rw.z_ohm),
                        ins,
                    )
                    .note("the pair writes no gap_mm=, so it takes the profile's row (owner, 2026-10-31)");
                    if rw.width_mm < lim.track_min.value {
                        d = d.note(format!(
                            "under the fab's track_min {} mm: not buildable on {layer}",
                            lim.track_min.value
                        ));
                    } else {
                        buildable = true;
                    }
                    Outcome::Derived(d)
                }
                (None, None) => {
                    Outcome::missing(&[], format!("no width reaches {} ohm at gap {} mm", zd.value, g.value))
                }
                (Some(w), None) => {
                    derived_any = true;
                    let mut d = Derived::new(
                        w,
                        Unit::Mm,
                        "Kirschning-Jansen 1984 coupled microstrip, Jansen 1978 thickness widths (docs/impedance.md), Zdiff = 2 Zo, solved for z / z_bias_diff",
                        inputs,
                    );
                    if fab.z_bias_diff.is_none() {
                        d = d.note(format!(
                            "fab profile {} gives no z_bias_diff: the closed form runs uncalibrated",
                            fab.name
                        ));
                    }
                    let (u, gg) = (w / rf.h, g.value / rf.h);
                    if !(0.1..=10.0).contains(&u) || !(0.1..=10.0).contains(&gg) {
                        d = d.note(format!(
                            "w/h {} and s/h {} are outside Kirschning-Jansen's 0.1 to 10: the form is extrapolated (docs/impedance.md: -4.7 % at 0.083)",
                            r4(u),
                            r4(gg)
                        ));
                    }
                    if w < lim.track_min.value {
                        d = d.note(format!(
                            "under the fab's track_min {} mm: not buildable on {layer}",
                            lim.track_min.value
                        ));
                    } else {
                        buildable = true;
                    }
                    Outcome::Derived(d)
                }
            };
            out.push(line);
        }
        if !off_row.is_empty() {
            facts.push(crate::on(
                r,
                Fact::error(
                    "pair.row_geometry",
                    format!(
                        "{}: no gap_mm=, and the profile's row it would take does not hold on every layer it may run on: {}; the gap is required there",
                        r.id,
                        off_row.join("; ")
                    ),
                ),
            ));
        }
        if derived_any && !buildable {
            facts.push(crate::on(
                r,
                Fact::error(
                    "pair.impedance_unbuildable",
                    format!(
                        "{}: {} ohm at gap {} mm needs members under the fab's narrowest track ({} mm) on every layer it may run on",
                        r.id,
                        zd.value,
                        gap_mm.as_ref().map(|g| g.value).unwrap_or_default(),
                        lim.track_min.value
                    ),
                ),
            ));
        }
    }
    out
}

/// A Pair's gap against the clearance between its two nets on every layer it may run on, and the fab's minimum.
#[allow(clippy::too_many_arguments)]
fn gap(
    r: &Requirement,
    g: &Num,
    (p, n): (&str, &str),
    allowed: &[String],
    stack: &Stack,
    env: &Environment,
    volts: &Voltages,
    facts: &mut Vec<Fact>,
) {
    let lim = &stack.fab.limits;
    let mut need = vec![(lim.clearance_min.value, format!("the fab's clearance_min {} mm", lim.clearance_min.value))];
    let mut open: Vec<String> = Vec::new();
    match volts.between(p, n) {
        Between::NotKnown { missing, reason } => open.push(format!("{reason} (missing {})", missing.join(", "))),
        Between::Known { bound, how, .. } => {
            let v = Derived::new(bound, Unit::V, how, Vec::new());
            let outer: Vec<bool> = {
                let mut o: Vec<bool> = allowed.iter().map(|l| stack.is_outer(l)).collect();
                o.sort();
                o.dedup();
                o
            };
            for side in outer {
                let which = if side { "outer" } else { "inner" };
                match spacing(env, &lim.clearance_min, &v, side) {
                    Outcome::Derived(d) => need.push((
                        d.value,
                        format!("{} mm on {which} copper at {} V between them ({})", d.value, r4(bound), d.formula),
                    )),
                    Outcome::NotDerived { missing, reason } => {
                        open.push(format!("{which} copper: {reason} (missing {})", missing.join(", ")))
                    }
                }
            }
        }
    }
    let short: Vec<&String> = need.iter().filter(|(mm, _)| g.value < mm - 1e-9).map(|(_, w)| w).collect();
    if !short.is_empty() {
        facts.push(crate::on(
            r,
            Fact::error(
                "pair.gap_under_clearance",
                format!(
                    "{}: gap_mm={} is under {}",
                    r.id,
                    g.value,
                    short.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" and ")
                ),
            )
            .number("gap_mm", g.into()),
        ));
    }
    if !open.is_empty() {
        facts.push(crate::on(
            r,
            Fact::warning(
                "pair.gap_not_judged",
                format!(
                    "{}: gap_mm={} is judged against the fab's minimum only; the clearance between {p} and {n} is not derived: {}",
                    r.id,
                    g.value,
                    open.join("; ")
                ),
            )
            .number("gap_mm", g.into()),
        ));
    }
}

/// Skew budgets as lengths. A Pair whose impedance compile planned runs on its lines' layers (`line_layers`); otherwise
/// on its `layers=` or every copper layer.
pub(crate) fn timing(
    stack: &Stack,
    merged: &[Requirement],
    blocked: &Blocked,
    lines: &[CompiledLine],
) -> Vec<CompiledTiming> {
    let fab = stack.fab;
    let mut out = Vec::new();
    for r in merged {
        let (skew, layers, coupled): (&Num, Option<&Vec<String>>, bool) = match &r.body {
            ReqBody::Pair { skew_ps: Some(s), layers, .. } => (s, layers.as_ref(), true),
            ReqBody::Bus { skew_ps: Some(s), .. } => (s, None, false),
            _ => continue,
        };
        if blocked.any(r) || blocked.property(r, Property::Skew) {
            continue;
        }
        let planned: Vec<String> = lines.iter().filter(|l| l.req == r.id).map(|l| l.layer.clone()).collect();
        let allowed: Vec<String> = if planned.is_empty() {
            layers.cloned().unwrap_or_else(|| stack.coppers().iter().map(|s| s.to_string()).collect())
        } else {
            planned
        };
        let worst = allowed
            .iter()
            .filter_map(|l| stack.adjacent_dk_max(l).map(|dk| (l.clone(), dk)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let length = match worst {
            None => Outcome::missing(&["layers="], "no allowed layer is a copper layer of the profile"),
            Some((layer, dk)) => {
                let d = Derived::new(
                    r4(skew.value * z::C_MM_PER_PS / dk.sqrt()),
                    Unit::Mm,
                    "skew × c / sqrt(Dk_max): the length mismatch of members that share one velocity, at the slowest a line on the allowed layers can be (eeff ≤ the Dk around the line)",
                    vec![
                        num_input("skew_ps", skew, &format!("{} line {}", r.id, r.at.line)),
                        Input::new("c_mm_per_ps", z::C_MM_PER_PS, Unit::MmPerPs, "the speed of light in vacuum"),
                        Input::new("dk_max", dk, Unit::Dk, format!("fab {}: the highest Dk touching {layer}", fab.name)),
                    ],
                );
                Outcome::Derived(if coupled {
                    d.note("a pair's members are coupled on one layer at a time with one cross-section, so they share one velocity")
                } else {
                    d.note("holds only for members of one velocity (one layer, one cross-section): on different layers or widths equal lengths differ in delay by L × (sqrt(eeff_a) - sqrt(eeff_b)) / c, which no length budget bounds, so verify judges this skew as time, the sum of length × sqrt(eeff) / c over each member's layers")
                })
            }
        };
        out.push(CompiledTiming { req: r.id.clone(), skew_ps: skew.value, length, one_velocity: coupled });
    }
    out
}
