//! A placed part's own pins (owner, 2026-10-31): the gap between every two of its pads on different nets against the
//! spacing IPC-2221C Table 6-1's component-lead columns ask at the voltage between those nets (A6 under conformal
//! coating; uncoated, A7 up to 3050 m and A8 above, which agree up to 30 V). The voltage is the largest the two nets
//! allow (`Voltages::between`'s bound), the gap is measured on the pads' copper (`pcbc_model::geom`), and a part whose
//! pins are too close is `part.pin_spacing`, an error naming them. The fab's own spacing minimum is a limit on the
//! board's copper, not on a part's land, so it is not applied here.
//!
//! A pair whose voltage is not known, or whose column needs a `Board(altitude_m=)` the board does not give, is not
//! judged and is listed; the facts that stop the build for it are `net.volts_not_derived` and `clearance.not_derived`.

use crate::clearances::{column, Side};
use crate::voltage::{round, Between, Voltages};
use pcbc_model::compiled::{Derived, Input, Outcome, PinGap, PinSpacing};
use pcbc_model::num::{round_to, Quantity};
use pcbc_model::{Design, Fact, Subject, Unit};

pub(crate) fn check(design: &Design, volts: &Voltages, facts: &mut Vec<Fact>) -> Vec<PinSpacing> {
    let Some(board) = design.board.as_ref() else { return Vec::new() };
    let env = &board.environment;
    let mut out = Vec::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        // Every copper pad that lands a bound pin, with its pin and net.
        let pads: Vec<(&pcbc_model::Pad, &str, &str)> = part
            .pads
            .iter()
            .filter(|p| p.kind != "np_thru_hole")
            .filter_map(|pad| {
                let pin = part.pins.iter().find(|pin| pin.pads.iter().any(|n| n == &pad.number))?;
                let net = inst.pins.get(&pin.name)?;
                Some((pad, pin.name.as_str(), net.as_str()))
            })
            .collect();
        let mut rec = PinSpacing {
            reference: inst.reference.clone(),
            judged: 0,
            tightest: None,
            short: Vec::new(),
            not_judged: Vec::new(),
            net_pairs: Vec::new(),
        };
        let mut margin = f64::INFINITY;
        let lim = &board.fab.limits;
        let (mut dams, mut fab_gaps) = (Vec::new(), Vec::new());
        for (i, (pa, pin_a, net_a)) in pads.iter().enumerate() {
            for (pb, pin_b, net_b) in &pads[i + 1..] {
                if net_a == net_b {
                    continue;
                }
                let who = format!(
                    "{}.{pin_a} (pad {}) / {}.{pin_b} (pad {})",
                    inst.reference, pa.number, inst.reference, pb.number
                );
                // The fab's two limits on a land: the mask dam between the two openings, and its SMD pad-to-pad gap.
                let (fab_gap, fab_exact) = pa.gap(pb);
                let fab_gap = round_to(fab_gap, 6);
                let side = |p: &pcbc_model::Pad| p.layers.iter().filter(|l| l.ends_with(".Cu")).map(|l| if l.starts_with('B') { 'B' } else if l.starts_with('*') { '*' } else { 'F' }).collect::<Vec<char>>();
                let shared = side(pa).iter().any(|a| side(pb).iter().any(|b| a == b || *a == '*' || *b == '*'));
                if shared {
                    let dam = round_to(fab_gap - pa.mask_margin - pb.mask_margin, 6);
                    let bound = if fab_exact { "" } else { " (at least: pcbc holds this copper by a superset, so the gap is not derived)" };
                    if dam < lim.mask_bridge_min.value - 1e-9 {
                        dams.push(format!("{who} ({net_a}, {net_b}): gap {fab_gap} mm{bound}, mask margins {} + {} mm, dam {dam} mm", pa.mask_margin, pb.mask_margin));
                    }
                    if pa.kind == "smd" && pb.kind == "smd" && fab_gap < lim.smd_pad_clearance.value - 1e-9 {
                        fab_gaps.push(format!("{who} ({net_a}, {net_b}): {fab_gap} mm{bound}"));
                    }
                }
                let (v, how) = match volts.between(net_a, net_b) {
                    Between::Known { bound, how, .. } => (bound, how),
                    Between::NotKnown { reason, .. } => {
                        rec.not_judged.push(format!("{who}: {reason}"));
                        continue;
                    }
                    // A spacing is sized from the bound, never from what is surely reached.
                    Between::Surely { missing, .. } => {
                        rec.not_judged.push(format!("{who}: the largest voltage between {net_a} and {net_b} is not derived: {} is owed", missing.join(", ")));
                        continue;
                    }
                };
                let (col, note, extra) = match column(env, v, Side::Lead) {
                    Ok(c) => c,
                    Err(Outcome::NotDerived { reason, .. }) => {
                        rec.not_judged.push(format!("{who}: {reason}"));
                        continue;
                    }
                    Err(Outcome::Derived(_)) => unreachable!("a column is never a number"),
                };
                let (mm, row) = crate::physics::clearance::spacing_mm(v, col);
                let mut inputs = vec![Input::new("volts", round(v), Unit::V, format!("{net_a} to {net_b}: {how}"))];
                inputs.extend(extra);
                let required = Derived::new(
                    mm,
                    Unit::Mm,
                    format!("{}, column {}, {row}", crate::physics::clearance::SOURCE, col.name()),
                    inputs,
                )
                .note(note);
                let (gap, exact) = pa.gap(pb);
                let gap = round_to(gap, 6);
                let g = PinGap {
                    pins: (pin_a.to_string(), pin_b.to_string()),
                    pads: (pa.number.clone(), pb.number.clone()),
                    nets: (net_a.to_string(), net_b.to_string()),
                    gap_mm: gap,
                    exact,
                    required,
                };
                rec.judged += 1;
                match rec.net_pairs.iter_mut().find(|(a, b, _)| (a == net_a && b == net_b) || (a == net_b && b == net_a)) {
                    Some(e) if e.2.value >= mm => {}
                    Some(e) => e.2 = g.required.clone(),
                    None => rec.net_pairs.push((net_a.to_string(), net_b.to_string(), g.required.clone())),
                }
                if gap - mm < margin {
                    margin = gap - mm;
                    rec.tightest = Some(g.clone());
                }
                if gap < mm - 1e-9 {
                    rec.short.push(g);
                }
            }
        }
        let on_part = |f: Fact| f.at(Some(inst.at.clone())).subject(Subject::Part { reference: inst.reference.clone() }).trace(inst.trace.clone());
        if !dams.is_empty() {
            facts.push(on_part(Fact::error(
                "part.mask_bridge",
                format!(
                    "{} ({}): the solder-mask dam between pads of different nets is under the fab's {} mm ({}): {}",
                    inst.reference,
                    part.name,
                    lim.mask_bridge_min.value,
                    board.fab.name,
                    dams.join("; ")
                ),
            )));
        }
        if !fab_gaps.is_empty() {
            facts.push(on_part(Fact::warning(
                "part.pad_gap_fab",
                format!(
                    "{} ({}): SMD pads of different nets closer than the fab's {} mm ({}): {}",
                    inst.reference,
                    part.name,
                    lim.smd_pad_clearance.value,
                    board.fab.name,
                    fab_gaps.join("; ")
                ),
            )));
        }
        let (sure, bound): (Vec<&PinGap>, Vec<&PinGap>) = rec.short.iter().partition(|g| g.exact);
        let line = |g: &PinGap| {
            format!(
                "{} (pad {}, {}) and {} (pad {}, {}) are {} mm apart; {} V between them asks {} mm",
                g.pins.0,
                g.pads.0,
                g.nets.0,
                g.pins.1,
                g.pads.1,
                g.nets.1,
                g.gap_mm,
                g.required.inputs[0].value,
                g.required.value
            )
        };
        let mut push = |f: Fact, gs: &[&PinGap]| {
            let worst = gs.iter().map(|g| g.gap_mm - g.required.value).fold(f64::INFINITY, f64::min);
            facts.push(
                f.at(Some(inst.at.clone()))
                    .subject(Subject::Part { reference: inst.reference.clone() })
                    .trace(inst.trace.clone())
                    .number("worst_margin", Quantity { value: round_to(worst, 6), unit: Unit::Mm })
                    .items(gs.iter().flat_map(|g| [g.pins.0.clone(), g.pins.1.clone()])),
            );
        };
        if !sure.is_empty() {
            let msg = format!(
                "{} ({}): its own pins are too close for the voltage between them (IPC-2221C Table 6-1, component leads): {}",
                inst.reference,
                part.name,
                sure.iter().map(|g| line(g)).collect::<Vec<_>>().join("; ")
            );
            push(Fact::error("part.pin_spacing", msg), &sure);
        }
        if !bound.is_empty() {
            let msg = format!(
                "{} ({}): measured on pad copper pcbc can only hold by a superset, these pins' gap is at least what is shown, which is under the voltage's spacing: the true gap is not derived, so the build stops until the land is drawn in copper pcbc measures exactly: {}",
                inst.reference,
                part.name,
                bound.iter().map(|g| line(g)).collect::<Vec<_>>().join("; ")
            );
            push(Fact::error("part.pin_spacing_bound", msg), &bound);
        }
        if rec.judged > 0 || !rec.not_judged.is_empty() {
            out.push(rec);
        }
    }
    out
}
