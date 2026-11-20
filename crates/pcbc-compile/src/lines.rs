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
use crate::physics::impedance::{self as z, Form};
use crate::stack::Stack;
use crate::voltage::{Between, Voltages};
use crate::widths::num_input;
use crate::Blocked;
use pcbc_model::compiled::{CompiledLine, CompiledTiming, Derived, Input, Outcome, PairCandidate};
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
        candidates: Vec::new(),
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
        let (mut none_buildable, mut candidates_open): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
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
                        candidates: Vec::new(),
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
                candidates: Vec::new(),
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
            let t = stack.copper_t(layer).unwrap_or_default();
            let k = fab.z_bias_diff.as_ref().map_or(1.0, |b| b.value);
            if let (Some(tol), true) = (z_tol_pct.as_ref(), stack.is_outer(layer)) {
                let least = |a: &str, b: &str| least_gap((a, b), std::slice::from_ref(layer), stack, env, volts);
                match (least(p, n), [least(p, &rf.net), least(n, &rf.net)]) {
                    (Ok(gap), [Ok(a), Ok(b)]) => {
                        let at = Least { gap, side: a.max(b) };
                        let (found, refused) =
                            candidates(&Section { h: rf.h, er: rf.dk, t }, zd.value, tol.value, k, lim.track_min.value, at);
                        if found.is_empty() {
                            none_buildable.push(format!("{layer}: {}", refused.join("; ")));
                        }
                        line.candidates = found;
                    }
                    (gap, side) => {
                        let open: Vec<String> = std::iter::once(gap).chain(side).filter_map(Result::err).collect();
                        candidates_open.push(format!("{layer}: {}", open.join("; ")));
                    }
                }
            }
            let Some(g) = gap_mm else {
                out.push(line);
                continue;
            };
            let solve =
                |target: f64| z::solve_width(|w| z::zdiff(w, g.value, rf.h, t, rf.dk), target / k, 1e-4, rf.h.max(0.1));
            // A width Kirschning-Jansen does not vouch for is no width (`Form::check`).
            let kj = |w: f64| Form::CoupledMicrostrip { w, s: g.value, h: rf.h, er: rf.dk }.check();
            let vouched = |w: Option<f64>| w.filter(|w| kj(*w).is_ok());
            line.band = z_tol_pct.as_ref().and_then(|p| {
                Some((vouched(solve(zd.value * (1.0 + p.value / 100.0)))?, vouched(solve(zd.value * (1.0 - p.value / 100.0)))?))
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
                    if let Some(c) = vouched(closed) {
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
                (Some(w), None) if kj(w).is_err() => Outcome::missing(
                    &[],
                    format!("{} ohm at gap {} mm: {}", zd.value, g.value, kj(w).err().map(|e| e.to_string()).unwrap_or_default()),
                ),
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
        // No gap written and every structure refused on every layer it may run on: nothing is written at the fab floor.
        if gap_mm.is_none() && !none_buildable.is_empty() && none_buildable.len() == run.len() {
            facts.push(crate::on(
                r,
                Fact::error(
                    "pair.impedance_unbuildable",
                    format!(
                        "{}: no structure reaches {} ohm inside its validity, at or above the fab's narrowest track ({} mm), at the least gaps its nets allow, with its interval inside the band: {}",
                        r.id,
                        zd.value,
                        lim.track_min.value,
                        none_buildable.join("; ")
                    ),
                ),
            ));
        }
        if !candidates_open.is_empty() {
            facts.push(crate::on(
                r,
                Fact::warning(
                    "pair.candidates_not_derived",
                    format!(
                        "{}: no candidate geometry, for the least gap its nets allow is not derived: {}",
                        r.id,
                        candidates_open.join("; ")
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

/// What the clearance between two nets needs on the layers given: each requirement (mm, in words), the fab's minimum
/// among them, and what is not derived.
fn needs(
    (a, b): (&str, &str),
    allowed: &[String],
    stack: &Stack,
    env: &Environment,
    volts: &Voltages,
) -> (Vec<(f64, String)>, Vec<String>) {
    let lim = &stack.fab.limits;
    let mut need = vec![(lim.clearance_min.value, format!("the fab's clearance_min {} mm", lim.clearance_min.value))];
    let mut open: Vec<String> = Vec::new();
    match volts.between(a, b) {
        Between::NotKnown { missing, reason } => open.push(format!("{reason} (missing {})", missing.join(", "))),
        // A gap is sized from the bound, never from what is surely reached.
        Between::Surely { missing, .. } => {
            open.push(format!("the largest voltage between {a} and {b} is not derived (missing {})", missing.join(", ")))
        }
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
    (need, open)
}

/// The least gap two nets allow on the layers given: the largest their clearance needs; what is not derived otherwise.
fn least_gap((a, b): (&str, &str), allowed: &[String], stack: &Stack, env: &Environment, volts: &Voltages) -> Result<f64, String> {
    let (need, open) = needs((a, b), allowed, stack, env, volts);
    if !open.is_empty() {
        return Err(format!("{a} to {b}: {}", open.join("; ")));
    }
    Ok(need.iter().map(|x| x.0).fold(0.0, f64::max))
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
    let (need, open) = needs((p, n), allowed, stack, env, volts);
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

/// The dielectric under an outer layer: height to its plane, Dk, and the layer's copper, mm.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Section {
    pub h: f64,
    pub er: f64,
    pub t: f64,
}

/// The least gaps a pair's nets allow, mm: between the members, and between a member and the ground beside it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Least {
    pub gap: f64,
    pub side: f64,
}

/// A Pair's candidates on one outer layer (docs/rust-architecture.md §25.8.2), one per structure: coupled microstrip
/// (Kirschning-Jansen with Jansen's thickness, ±`KJ_INTERVAL`, solved for z / `k`, the profile's calibration), and
/// coupled CPWG with side ground on both sides and with none (its openEMS rows' boxes and intervals). Each takes the
/// least gaps its structure and the nets allow, solves its width for `zd`, and stands only inside its validity, at or
/// above `track_min`, with its interval inside the band ±`tol_pct`. The refusals say why a structure has none.
pub(crate) fn candidates(at: &Section, zd: f64, tol_pct: f64, k: f64, track_min: f64, least: Least) -> (Vec<PairCandidate>, Vec<String>) {
    let Section { h, er, t } = *at;
    let band = (zd * (1.0 - tol_pct / 100.0), zd * (1.0 + tol_pct / 100.0));
    let (mut found, mut refused) = (Vec::new(), Vec::new());
    let solve = |f: &dyn Fn(f64) -> f64, target: f64| z::solve_width(f, target, 1e-4, h.max(0.1));
    // Coupled microstrip: KJ's least s/h is 0.1.
    {
        let name = "coupled microstrip (Kirschning-Jansen 1984, Jansen 1978 thickness)";
        let s = least.gap.max(0.1 * h);
        let f = |w: f64| z::zdiff(w, s, h, t, er);
        let check = |w: f64| Form::CoupledMicrostrip { w, s, h, er }.check();
        let ends = (solve(&f, band.1 / k).filter(|w| check(*w).is_ok()), solve(&f, band.0 / k).filter(|w| check(*w).is_ok()));
        let interval = (zd * (1.0 - z::KJ_INTERVAL), zd * (1.0 + z::KJ_INTERVAL));
        match solve(&f, zd / k) {
            None => refused.push(format!("{name}: no width reaches {zd} ohm at gap {} mm", r4(s))),
            Some(w) => match check(w) {
                Err(e) => refused.push(format!("{name} at gap {} mm: {e}", r4(s))),
                Ok(()) if w < track_min => refused.push(format!("{name} at gap {} mm needs {w} mm, under the fab's track_min {track_min} mm", r4(s))),
                Ok(()) if interval.0 < band.0 || interval.1 > band.1 => refused.push(format!("{name}: its ±5 % is wider than the band")),
                Ok(()) => found.push(PairCandidate {
                    structure: name.into(),
                    w_mm: w,
                    gap_mm: r4(s),
                    side_mm: None,
                    z_ohm: zd,
                    interval: (r4(interval.0), r4(interval.1)),
                    band: ends.0.zip(ends.1),
                    validity: "0.1 <= w/h, s/h <= 10, er <= 18, no copper within 20 h beside the strips; ±5 % against its openEMS rows".into(),
                }),
            },
        }
    }
    // Coupled CPWG, each family of its rows.
    for side in [true, false] {
        let name = if side { "coupled CPWG, side ground on both sides (conformal map)" } else { "coupled CPWG, no side ground (conformal map)" };
        let b = z::coupled_cpwg_box(side);
        let s = least.gap.max(b.s_h.0 * h);
        let g = side.then(|| least.side.max(b.g_h.0 * h));
        if g.is_some_and(|g| g > b.g_h.1 * h + 1e-12) {
            refused.push(format!("{name}: the side gap its nets need, {} mm, is past the rows' widest, {} mm", r4(least.side), r4(b.g_h.1 * h)));
            continue;
        }
        let f = |w: f64| z::coupled_cpwg(w, s, [g, g], h, er, t).0;
        let bounds = |w: f64| z::coupled_cpwg_bounds(w, s, [g, g], [g, g], h, er, t);
        let ends = (solve(&f, band.1).filter(|w| bounds(*w).is_ok()), solve(&f, band.0).filter(|w| bounds(*w).is_ok()));
        match solve(&f, zd) {
            None => refused.push(format!("{name}: no width reaches {zd} ohm at gap {} mm", r4(s))),
            Some(w) => match bounds(w) {
                Err(e) => refused.push(format!("{name} at gap {} mm: {e}", r4(s))),
                Ok(_) if w < track_min => refused.push(format!("{name} at gap {} mm needs {w} mm, under the fab's track_min {track_min} mm", r4(s))),
                Ok((lo, hi)) if lo < band.0 || hi > band.1 => refused.push(format!("{name}: its interval {}-{} ohm leaves the band", r4(lo), r4(hi))),
                Ok((lo, hi)) => found.push(PairCandidate {
                    structure: name.into(),
                    w_mm: w,
                    gap_mm: r4(s),
                    side_mm: g.map(r4),
                    z_ohm: zd,
                    interval: (r4(lo), r4(hi)),
                    band: ends.0.zip(ends.1),
                    validity: format!(
                        "its openEMS rows' box: w/h {}-{}, s/h {}-{}{}; the interval its rows' worst openEMS / formula ratios",
                        r4(b.w_h.0),
                        r4(b.w_h.1),
                        r4(b.s_h.0),
                        r4(b.s_h.1),
                        if side { format!(", side gap/h {}-{}", r4(b.g_h.0), r4(b.g_h.1)) } else { ", no copper within 20 h beside the strips".into() },
                    ),
                }),
            },
        }
    }
    (found, refused)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// §25.8.2's candidates on 1.53 mm of Dk 4.6, 90 ohm ±15 %, against verify-design's `guide.py` (its own
    /// Kirschning-Jansen with Jansen's thickness and its own zero-thickness coupled CPWG, sharing no code with pcbc):
    /// coupled microstrip at s 0.16 mm and 35 µm copper needs w 0.741 mm (band 0.406-1.362); coupled CPWG at t = 0, s
    /// 0.15 and side 0.15 mm needs w 0.506 mm, its band's ends (0.323, 0.872) outside the rows' box, so no band.
    /// Each candidate is inside its validity with its interval in the band. The family with no side ground needs w
    /// past its rows' widest (0.6 mm), and is refused saying so.
    #[test]
    fn pair_candidates_against_the_prototypes_guide() {
        let (found, _) = candidates(&Section { h: 1.53, er: 4.6, t: 0.035 }, 90.0, 15.0, 1.0, 0.127, Least { gap: 0.16, side: 0.15 });
        let kj = found.iter().find(|c| c.structure.starts_with("coupled microstrip")).unwrap();
        assert!((kj.w_mm - 0.741).abs() <= 0.0005 && kj.gap_mm == 0.16, "{kj:?}");
        let (a, b) = kj.band.unwrap();
        assert!((a - 0.406).abs() <= 0.0005 && (b - 1.362).abs() <= 0.0005, "{kj:?}");
        assert_eq!(kj.interval, (85.5, 94.5));
        let (found, refused) = candidates(&Section { h: 1.53, er: 4.6, t: 0.0 }, 90.0, 15.0, 1.0, 0.127, Least { gap: 0.15, side: 0.15 });
        let cpwg = found.iter().find(|c| c.structure.contains("side ground on both")).unwrap();
        assert!((cpwg.w_mm - 0.506).abs() <= 0.0005 && cpwg.side_mm == Some(0.15) && cpwg.band.is_none(), "{cpwg:?}");
        assert!(76.5 <= cpwg.interval.0 && cpwg.interval.1 <= 103.5, "{cpwg:?}");
        assert!(refused.iter().any(|r| r.contains("no side ground") && r.contains("w/h")), "{refused:?}");
    }

    /// No candidate: with the fab's narrowest track at 2 mm every structure's width is under it, and with the
    /// tolerance at 3 % KJ's ±5 % leaves the band; each refusal says which.
    #[test]
    fn a_pair_with_no_candidate_says_why_each_structure_is_refused() {
        let at = Section { h: 1.53, er: 4.6, t: 0.035 };
        let (found, refused) = candidates(&at, 90.0, 15.0, 1.0, 2.0, Least { gap: 0.16, side: 0.15 });
        assert!(found.is_empty() && refused.len() == 3, "{refused:?}");
        assert!(refused[0].contains("under the fab's track_min 2 mm"), "{refused:?}");
        let (found, refused) = candidates(&at, 90.0, 3.0, 1.0, 0.127, Least { gap: 0.16, side: 0.15 });
        assert!(!found.iter().any(|c| c.structure.starts_with("coupled microstrip")), "{found:?}");
        assert!(refused[0].contains("wider than the band"), "{refused:?}");
    }
}
