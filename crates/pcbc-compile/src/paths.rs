//! Path copper: each link's current, each layer's width for it, the vias a layer change needs, and the leads of a
//! multi-pad end station's tee (direction §5b, "the tee"; the Python tree's `paths.py`).
//!
//! - A link (two consecutive stations) carries the Path's `amps=`, or with `amps={station: A}` the sum of the draws of
//!   the stations past it.
//! - Each allowed layer (`layers=`, else every copper layer) gets the width its current needs (the fab profile's width
//!   standard) and, with `z_se_ohm=`, the width its impedance needs. An impedance width is exact, so a current that
//!   needs more is `path.current_over_impedance`; otherwise the width is the larger of the current's and the fab's
//!   narrowest track.
//! - A layer change of a link with a current needs `ceil(amps / one via's amps)` of the profile's via, one via's amps
//!   from IPC-2221B's internal curve on its plated barrel at the Path's temperature rise.
//! - A first or last station naming a pin of several pads is joined by a tee: one lead per pad at an even share of the
//!   station's throughput (the larger of the currents the Paths ending there bring and those starting there take),
//!   an assumption every lead states, since the board files do not say how the mate divides the current.
//! - A Path on a poured net: the pour is its copper, and no width is derived.

use crate::stack::Stack;
use crate::widths::{current_width, impedance_width, num_input};
use crate::Blocked;
use pcbc_model::compiled::{CompiledLine, CompiledLink, CompiledPath, Derived, Input, LayerWidth, Outcome};
use pcbc_model::{Design, Fact, PadRef, Property, ReqBody, Requirement, Subject, Unit};
use std::collections::BTreeMap;

/// The pads a station names and whether it is a pin of several pads named by its name.
fn station_pads(design: &Design, s: &PadRef) -> Vec<String> {
    let Some(inst) = design.instance(&s.part) else { return Vec::new() };
    let Some(part) = design.part(&inst.part) else { return Vec::new() };
    match part.pin(&s.pin) {
        Some(p) => p.pads.iter().map(|n| format!("{}.{n}", inst.reference)).collect(),
        None => vec![s.to_string()],
    }
}

/// Each link's current, first link first; None when the Path states none.
fn link_amps(stations: &[PadRef], amps: Option<f64>, draws: &[(PadRef, pcbc_model::Num)]) -> Vec<Option<f64>> {
    (0..stations.len().saturating_sub(1))
        .map(|i| {
            if draws.is_empty() {
                amps
            } else {
                let beyond: f64 =
                    draws.iter().filter(|(s, _)| stations[i + 1..].contains(s)).map(|(_, a)| a.value).sum();
                Some((beyond * 1e9).round() / 1e9)
            }
        })
        .collect()
}

fn r4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

pub(crate) struct PathsOut {
    pub paths: Vec<CompiledPath>,
    pub lines: Vec<CompiledLine>,
}

pub(crate) fn derive(
    design: &Design,
    stack: &Stack,
    merged: &[Requirement],
    blocked: &Blocked,
    facts: &mut Vec<Fact>,
) -> PathsOut {
    let fab = stack.fab;
    let track_min = &fab.limits.track_min;
    // Every Path's station currents, for the tees: (station key) → (in, out).
    let mut through: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for r in merged {
        let (Subject::Path { stations, .. }, ReqBody::Path { amps, draws, .. }) = (&r.subject, &r.body) else {
            continue;
        };
        if blocked.any(r) {
            continue;
        }
        let la = link_amps(stations, amps.as_ref().map(|a| a.value), draws);
        if let (Some(Some(first)), Some(Some(last))) = (la.first(), la.last()) {
            through.entry(stations[0].to_string()).or_default().1 += first;
            through.entry(stations[stations.len() - 1].to_string()).or_default().0 += last;
        }
    }
    let mut teed: Vec<String> = Vec::new();
    let mut out = PathsOut { paths: Vec::new(), lines: Vec::new() };
    for r in merged {
        let (
            Subject::Path { net, stations },
            ReqBody::Path { amps, draws, temp_rise_c, vias, vias_max, layers, reference, z_se_ohm, z_tol_pct, .. },
        ) = (&r.subject, &r.body)
        else {
            continue;
        };
        if blocked.any(r) {
            continue;
        }
        let allowed: Vec<String> =
            layers.clone().unwrap_or_else(|| stack.coppers().iter().map(|s| s.to_string()).collect());
        let pour = design.planes.iter().find(|p| &p.net == net).map(|p| p.layer.clone());
        let current_ok = !blocked.property(r, Property::Current) && pour.is_none();
        let rise = temp_rise_c.as_ref().map(|t| num_input("temp_rise_c", t, &format!("{} line {}", r.id, r.at.line)));
        // The impedance width, once per layer for the Path.
        let mut z_width: BTreeMap<String, Outcome> = BTreeMap::new();
        if let (Some(z), false) = (z_se_ohm, blocked.property(r, Property::Impedance)) {
            let zi = num_input("z_se_ohm", z, &format!("{} line {}", r.id, r.at.line));
            let mut any_buildable = false;
            for layer in &allowed {
                let got = impedance_width(stack, layer, &zi, z_tol_pct.as_ref().map(|t| t.value), reference.as_deref());
                let w = match got.width {
                    Outcome::Derived(d) if d.value < track_min.value => Outcome::Derived(
                        d.note(format!("under the fab's track_min {} mm: not buildable on {layer}", track_min.value)),
                    ),
                    Outcome::Derived(d) => {
                        any_buildable = true;
                        Outcome::Derived(d)
                    }
                    other => other,
                };
                out.lines.push(CompiledLine {
                    req: r.id.clone(),
                    layer: layer.clone(),
                    reference: got.reference,
                    structure: got.structure.into(),
                    z_target: z.value,
                    width: w.clone(),
                    gap_mm: None,
                    band: got.band,
                });
                z_width.insert(layer.clone(), w);
            }
            let derived = z_width.values().filter(|o| o.derived().is_some()).count();
            if derived > 0 && !any_buildable {
                facts.push(crate::on(
                    r,
                    Fact::error(
                        "path.impedance_unbuildable",
                        format!(
                            "{}: {} ohm needs a track under the fab's narrowest ({} mm) on every layer it may run on ({})",
                            r.id,
                            z.value,
                            track_min.value,
                            allowed.join(", ")
                        ),
                    ),
                ));
            }
        }
        let width_of = |amps: Option<&Input>| -> Vec<LayerWidth> {
            allowed
                .iter()
                .map(|layer| {
                    // A current always has an outcome: its width, or the input that would give it.
                    let current = amps.map(|a| match (&rise, current_ok) {
                        (Some(t), true) => current_width(stack, layer, a, t),
                        (None, _) => Outcome::missing(
                            &["Path(temp_rise_c=)"],
                            format!(
                                "{} A sets a width only with the temperature rise it may cause (path.no_temp_rise)",
                                a.value
                            ),
                        ),
                        (Some(_), false) => Outcome::missing(&[], "check stopped the Path's current at stage spec"),
                    });
                    let impedance = z_width.get(layer).cloned();
                    let width = match (&current, &impedance) {
                        (_, Some(z)) => Some(z.clone()),
                        (Some(Outcome::Derived(c)), None) => {
                            let governs = c.value.max(track_min.value);
                            let mut d = Derived::new(
                                governs,
                                Unit::Mm,
                                "the larger of the current's width and the fab's track_min",
                                vec![
                                    c.as_input("current_mm"),
                                    num_input("track_min_mm", track_min, &format!("fab {}", fab.name)),
                                ],
                            );
                            if track_min.value > c.value {
                                d = d.note("the fab's narrowest track governs: the current asks less");
                            }
                            Some(Outcome::Derived(d))
                        }
                        (Some(not), None) => Some(not.clone()),
                        (None, None) => None,
                    };
                    LayerWidth { layer: layer.clone(), current, impedance, width }
                })
                .collect()
        };
        let via_allowed = *vias != Some(false) && vias_max.as_ref().is_none_or(|m| m.value > 0.0);
        let vias_of = |a: Option<&Input>| -> (Option<Derived>, Option<Derived>) {
            let (Some(a), Some(t), true, true) = (a, &rise, via_allowed, current_ok) else { return (None, None) };
            let (drill, plating) = (&fab.via.drill, &fab.limits.via_plating);
            let one = crate::physics::ampacity::via_amps(drill.value, plating.value, t.value);
            let one = Derived::new(
                (one * 1e3).round() / 1e3,
                Unit::A,
                "IPC-2221B eq. 6-2, internal curve, on the plated barrel π·drill·plating (Brooks and Adam 2021, ch. 9)",
                vec![
                    num_input("via_drill_mm", drill, &format!("fab {}", fab.name)),
                    num_input("via_plating_mm", plating, &format!("fab {}", fab.name)),
                    t.clone(),
                ],
            );
            let count = (a.value / one.value - 1e-9).ceil().max(1.0);
            let n = Derived::new(count, Unit::Count, "ceil(amps / one via's amps), at least one", vec![a.clone(), one.as_input("via_amps")])
                .note("a group's barrels do not share evenly; the flow-through line's worst barrel (stackup.py via_group) needs the group's pitch and landing, which are layout");
            (Some(one), Some(n))
        };
        let mut links = Vec::new();
        let la = link_amps(stations, amps.as_ref().map(|a| a.value), draws);
        for (i, a) in la.iter().enumerate() {
            let amps_d = a.map(|v| {
                let at = format!("{} line {}", r.id, r.at.line);
                if draws.is_empty() {
                    Derived::new(v, Unit::A, "the Path's amps=", vec![Input::new("amps", v, Unit::A, at)])
                } else {
                    let beyond: Vec<Input> = draws
                        .iter()
                        .filter(|(s, _)| stations[i + 1..].contains(s))
                        .map(|(s, n)| Input::new(&format!("draw {s}"), n.value, Unit::A, at.clone()))
                        .collect();
                    Derived::new(v, Unit::A, "the sum of the draws of the stations past this link", beyond)
                }
            });
            let ai = amps_d.as_ref().map(|d| d.as_input("amps"));
            let (via_amps, vias_per_change) = vias_of(ai.as_ref());
            let layers = if pour.is_some() { Vec::new() } else { width_of(ai.as_ref()) };
            for lw in &layers {
                if let (Some(Outcome::Derived(c)), Some(Outcome::Derived(z))) = (&lw.current, &lw.impedance) {
                    if c.value > z.value {
                        facts.push(crate::on(
                            r,
                            Fact::error(
                                "path.current_over_impedance",
                                format!(
                                    "{}: link {} -> {} carries {} A, which needs {} mm on {}; its impedance allows {} mm there",
                                    r.id, stations[i], stations[i + 1], a.unwrap_or_default(), c.value, lw.layer, z.value
                                ),
                            )
                            .items([lw.layer.clone()]),
                        ));
                    }
                }
            }
            links.push(CompiledLink {
                from: stations[i].to_string(),
                to: stations[i + 1].to_string(),
                lead: false,
                amps: amps_d,
                layers,
                via_amps,
                vias_per_change,
            });
        }
        // The tees of multi-pad end stations, built once per station.
        for s in [stations.first(), stations.last()].into_iter().flatten() {
            let pads = station_pads(design, s);
            if pads.len() < 2 || teed.contains(&s.to_string()) || pour.is_some() {
                continue;
            }
            teed.push(s.to_string());
            let (a_in, a_out) = through.get(&s.to_string()).copied().unwrap_or_default();
            let total = a_in.max(a_out);
            let share = (total > 0.0).then(|| {
                Derived::new(
                    r4(total / pads.len() as f64),
                    Unit::A,
                    "the station's throughput split evenly over its pads",
                    vec![
                        Input::new("throughput", total, Unit::A, "the larger of the currents the Paths ending at the station bring and those starting there take"),
                        Input::new("pads", pads.len() as f64, Unit::Count, format!("{s}: {}", pads.join(", "))),
                    ],
                )
                .note("an assumption: the board files do not say how the mate divides the current between the pads")
            });
            let si = share.as_ref().map(|d| d.as_input("amps"));
            let (via_amps, vias_per_change) = vias_of(si.as_ref());
            for p in &pads {
                links.push(CompiledLink {
                    from: p.clone(),
                    to: format!("tee({s})"),
                    lead: true,
                    amps: share.clone(),
                    layers: width_of(si.as_ref()),
                    via_amps: via_amps.clone(),
                    vias_per_change: vias_per_change.clone(),
                });
            }
        }
        out.paths.push(CompiledPath { req: r.id.clone(), net: net.clone(), pour, links });
    }
    out
}
