//! A Pair's coupled geometry and every skew budget as a length.
//!
//! - A Pair's width is solved for `z_diff_ohm` at its written `gap_mm=` on each allowed outer layer, over the plane
//!   it returns on: Kirschning-Jansen's coupled microstrip with Jansen's thickness widths, divided by the profile's
//!   `z_bias_diff` when it has one. A pair on inner copper is not derived: pcbc has no coupled-stripline form.
//! - A skew budget (`skew_ps=`) is a length: `skew × c / sqrt(Dk_max)`, Dk_max the highest Dk touching any layer the
//!   members may run on. No line there is slower, so the length never overstates the budget.

use crate::physics::clearance::{spacing_mm, Column};
use crate::physics::impedance as z;
use crate::stack::Stack;
use crate::voltage::Range;
use crate::widths::num_input;
use crate::Blocked;
use pcbc_model::compiled::{CompiledLine, CompiledTiming, Derived, Input, Outcome};
use pcbc_model::{Fact, Num, Property, ReqBody, Requirement, Subject, Unit};
use std::collections::BTreeMap;

fn r4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

pub(crate) fn pairs(
    stack: &Stack,
    merged: &[Requirement],
    blocked: &Blocked,
    ranges: &BTreeMap<String, Range>,
    facts: &mut Vec<Fact>,
) -> Vec<CompiledLine> {
    let fab = stack.fab;
    let lim = &fab.limits;
    let mut out = Vec::new();
    for r in merged {
        let (Subject::Pair { p, n }, ReqBody::Pair { z_diff_ohm: Some(zd), z_tol_pct, gap_mm, layers, reference, .. }) =
            (&r.subject, &r.body)
        else {
            continue;
        };
        if blocked.any(r) || blocked.property(r, Property::Impedance) {
            continue;
        }
        let at = format!("{} line {}", r.id, r.at.line);
        if let Some(g) = gap_mm {
            let mut need =
                vec![(lim.clearance_min.value, format!("the fab's clearance_min {} mm", lim.clearance_min.value))];
            if let (Some(a), Some(b)) = (ranges.get(p), ranges.get(n)) {
                let v = a.across(b);
                if v <= 30.0 {
                    let (mm, row) = spacing_mm(v, Column::B2);
                    need.push((mm, format!("IPC-2221B Table 6-1 B2 {row} at {} V between them: {mm} mm", r4(v))));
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
        }
        let allowed: Vec<String> =
            layers.clone().unwrap_or_else(|| stack.coppers().iter().map(|s| s.to_string()).collect());
        let mut derived_any = false;
        let mut buildable = false;
        for layer in &allowed {
            let mut line = CompiledLine {
                req: r.id.clone(),
                layer: layer.clone(),
                reference: None,
                structure: "coupled microstrip".into(),
                z_target: zd.value,
                width: Outcome::missing(&["gap_mm="], "a pair's width and gap are two unknowns of one impedance"),
                gap_mm: gap_mm.as_ref().map(|g| g.value),
                band: None,
            };
            if !stack.is_outer(layer) {
                line.width =
                    Outcome::missing(&[], format!("{layer} is inner: pcbc has no coupled-stripline closed form"));
                out.push(line);
                continue;
            }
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
            line.width = match solve(zd.value) {
                None => Outcome::missing(&[], format!("no width reaches {} ohm at gap {} mm", zd.value, g.value)),
                Some(w) => {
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

pub(crate) fn timing(stack: &Stack, merged: &[Requirement], blocked: &Blocked) -> Vec<CompiledTiming> {
    let fab = stack.fab;
    let mut out = Vec::new();
    for r in merged {
        let (skew, layers): (&Num, Option<&Vec<String>>) = match &r.body {
            ReqBody::Pair { skew_ps: Some(s), layers, .. } => (s, layers.as_ref()),
            ReqBody::Bus { skew_ps: Some(s), .. } => (s, None),
            _ => continue,
        };
        if blocked.any(r) || blocked.property(r, Property::Skew) {
            continue;
        }
        let allowed: Vec<String> =
            layers.cloned().unwrap_or_else(|| stack.coppers().iter().map(|s| s.to_string()).collect());
        let worst = allowed
            .iter()
            .filter_map(|l| stack.adjacent_dk_max(l).map(|dk| (l.clone(), dk)))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let length = match worst {
            None => Outcome::missing(&["layers="], "no allowed layer is a copper layer of the profile"),
            Some((layer, dk)) => Outcome::Derived(
                Derived::new(
                    r4(skew.value * z::C_MM_PER_PS / dk.sqrt()),
                    Unit::Mm,
                    "skew × c / sqrt(Dk_max): the slowest a line on the allowed layers can be",
                    vec![
                        num_input("skew_ps", skew, &format!("{} line {}", r.id, r.at.line)),
                        Input::new("c_mm_per_ps", z::C_MM_PER_PS, Unit::Ratio, "the speed of light"),
                        Input::new("dk_max", dk, Unit::Dk, format!("fab {}: the highest Dk touching {layer}", fab.name)),
                    ],
                )
                .note("eeff is at most the Dk around the line; with the line's own eeff the budget is longer, never shorter"),
            ),
        };
        out.push(CompiledTiming { req: r.id.clone(), skew_ps: skew.value, length });
    }
    out
}
