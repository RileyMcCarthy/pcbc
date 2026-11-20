//! The spec: every subject resolves to declared nets and real pads; each property has one home; and every input a
//! physics number needs is present (direction §0.3 — a missing input is a fact, never a default).
//!
//! Severity rule (docs/rust-architecture.md §4): an input that sizes geometry (a current's temperature rise, a pair's
//! impedance, a supply's voltage) is an **error**; a budget that only a later check reads is a **warning**, and its
//! verdict says `not_checked`.

use crate::{on, Index};
use pcbc_model::num::Quantity;
use pcbc_model::{Fact, NetKind, Num, PadRef, ReqBody, Requirement, Subject, Unit};
use std::collections::BTreeMap;

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    for req in &idx.merged {
        complete(idx, req, facts);
    }
    for req in &design.spec {
        subjects(idx, req, facts);
        let unsourced: Vec<&str> =
            req.body.numbers().iter().filter(|(_, n)| !n.source.is_cited()).map(|(f, _)| *f).collect();
        if !unsourced.is_empty() {
            facts.push(on(
                req,
                Fact::warning(
                    "spec.no_source",
                    format!("{}: {} written with no source=", req.id, unsourced.join(", ")),
                )
                .items(unsourced.iter().map(|s| s.to_string())),
            ));
        }
    }
    if let Some(board) = &design.board {
        let mut unsourced: Vec<&str> =
            board.environment.numbers().iter().filter(|(_, n)| !n.source.is_cited()).map(|(f, _)| *f).collect();
        if board.fab.width_standard_source == (pcbc_model::Source::Written { cite: None }) {
            unsourced.push("width_standard");
        }
        if !unsourced.is_empty() {
            facts.push(
                Fact::warning("board.no_source", format!("Board(): {} written with no source=", unsourced.join(", ")))
                    .at(Some(board.at.clone()))
                    .subject(Subject::Board)
                    .items(unsourced.iter().map(|s| s.to_string())),
            );
        }
    }
    one_home(design, facts);
    nets(idx, facts);
}

/// Whether a net a requirement names is the design's; on a board.star design, `spec.unknown_net` when not (a sheet's
/// design resolved its statements in `assemble`).
fn net_known(idx: &Index, req: &Requirement, net: &str, role: &str, facts: &mut Vec<Fact>) -> bool {
    let known = idx.net(net).is_some();
    if !known && !idx.sheet {
        facts.push(on(req, Fact::error("spec.unknown_net", format!("{}: {role} {net:?} is not a declared net", req.id))));
    }
    known
}

fn pad_on(idx: &Index, req: &Requirement, pad: &PadRef, net: Option<&str>, facts: &mut Vec<Fact>) {
    if idx.sheet {
        return;
    }
    match idx.resolve(pad) {
        Err(f) => {
            let mut f = *f;
            f.message = format!("{}: {}", req.id, f.message);
            facts.push(on(req, f));
        }
        Ok(r) => {
            if let Some(net) = net {
                let bound = r.inst.pins.get(&r.pin.name).map(String::as_str);
                if bound != Some(net) {
                    let on_net = bound.map_or_else(|| "no net".to_string(), |b| format!("net {b}"));
                    facts.push(on(
                        req,
                        Fact::error(
                            "spec.pad_net",
                            format!("{}: station {pad} is pin {} on {on_net}, not on {net}", req.id, r.pin.name),
                        ),
                    ));
                }
            }
        }
    }
}

fn subjects(idx: &Index, req: &Requirement, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let layers: Vec<String> = design
        .board
        .as_ref()
        .map(|b| b.fab.copper_layers().iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let check_layers = |given: &Option<Vec<String>>, facts: &mut Vec<Fact>| {
        for l in given.iter().flatten() {
            if !layers.is_empty() && !layers.contains(l) {
                facts.push(on(
                    req,
                    Fact::error(
                        "spec.layer",
                        format!("{}: layers= names {l}; the fab profile has {}", req.id, layers.join(", ")),
                    )
                    .items(layers.clone()),
                ));
            }
        }
    };
    // A layer opted into the openEMS check is one the line may run on: within layers= when that is given.
    let em_within = |given: &Option<Vec<String>>, em: &Option<Vec<String>>, facts: &mut Vec<Fact>| {
        let (Some(given), Some(em)) = (given, em) else { return };
        let outside: Vec<&String> = em.iter().filter(|l| !given.contains(l)).collect();
        if !outside.is_empty() {
            facts.push(on(
                req,
                Fact::error(
                    "impedance.em_outside_layers",
                    format!(
                        "{}: em_layers= names {}, which layers= does not allow",
                        req.id,
                        outside.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                    ),
                ),
            ));
        }
    };
    let reference = |r: &Option<String>, facts: &mut Vec<Fact>| {
        if let Some(r) = r {
            if net_known(idx, req, r, "reference", facts) && idx.plane(r).is_none() {
                facts.push(on(
                    req,
                    Fact::error(
                        "spec.reference",
                        format!("{}: reference={r:?} is not poured on any layer (no Plane(\"{r}\", …))", req.id),
                    ),
                ));
            }
        }
    };
    match (&req.subject, &req.body) {
        (Subject::Net { net }, ReqBody::NetReq { volts, .. }) => {
            let kind = if net_known(idx, req, net, "net", facts) { idx.net(net).map(|n| n.kind) } else { None };
            match (kind, volts) {
                (Some(NetKind::Ground), Some(_)) => facts.push(on(
                    req,
                    Fact::error(
                        "net.ground_volts",
                        format!("NetReq(\"{net}\", volts=): {net} is a Ground(), the 0 V its domain is measured from"),
                    ),
                )),
                (Some(NetKind::Power), Some(_)) => facts.push(on(
                    req,
                    Fact::error(
                        "net.volts_on_rail",
                        format!("NetReq(\"{net}\", volts=): {net} is a Power(), whose voltage is its Rail(nominal=, tol_pct=), and peak= where it reaches higher (direction §0.7)"),
                    ),
                )),
                _ => {}
            }
        }
        (Subject::Rail { net }, _) => {
            let not_power = idx.net(net).is_some_and(|n| n.kind != NetKind::Power);
            if net_known(idx, req, net, "rail", facts) && !idx.sheet && not_power {
                facts.push(on(
                    req,
                    Fact::error("rail.not_power", format!("Rail(\"{net}\"): {net} is not a Power() net")),
                ));
            }
        }
        (
            Subject::Path { net, stations },
            ReqBody::Path { draws, layers: given, em_layers, reference: r, vias, vias_max, z_se_ohm, .. },
        ) => {
            if net_known(idx, req, net, "net", facts) {
                for s in stations {
                    pad_on(idx, req, s, Some(net), facts);
                }
            }
            for (station, _) in draws {
                let at = idx.design.draw_station(stations, station);
                if at.is_none() {
                    let pads = idx.station_pads(station);
                    let names =
                        if pads.is_empty() { "no pad".to_string() } else { format!("pad(s) {}", pads.join(", ")) };
                    let listed: Vec<String> =
                        stations.iter().map(|s| format!("{s} ({})", idx.station_pads(s).join(", "))).collect();
                    facts.push(on(
                        req,
                        Fact::error(
                            "path.draw_station",
                            format!(
                                "Path(\"{net}\"): amps= names {station}, which names {names}, none of them a station's: a draw is matched to a station by the pads both name (stations: {})",
                                listed.join(", ")
                            ),
                        ),
                    ));
                } else if at == Some(0) {
                    facts.push(on(
                        req,
                        Fact::error(
                            "path.draw_first",
                            format!("Path(\"{net}\"): amps= names {station}, its first station, where the current enters; a station in amps= is one the current leaves by"),
                        ),
                    ));
                }
            }
            let pads: Vec<Vec<String>> = stations.iter().map(|s| idx.station_pads(s)).collect();
            let twice = (0..pads.len())
                .find(|&i| (0..i).any(|j| stations[i] == stations[j] || (!pads[i].is_empty() && pads[i] == pads[j])));
            if let Some(i) = twice {
                facts.push(on(
                    req,
                    Fact::error(
                        "path.station_twice",
                        format!("Path(\"{net}\"): station {} is named twice", stations[i]),
                    ),
                ));
            }
            check_layers(given, facts);
            check_layers(em_layers, facts);
            em_within(given, em_layers, facts);
            if em_layers.is_some() && z_se_ohm.is_none() {
                facts.push(on(
                    req,
                    Fact::error(
                        "impedance.em_without_impedance",
                        format!(
                            "{}: em_layers= opts layers into an impedance check, and the Path states no z_se_ohm=",
                            req.id
                        ),
                    ),
                ));
            }
            reference(r, facts);
            let budget = vias_max.as_ref().map(|n| n.value);
            if let (Some(v), Some(m)) = (vias, budget) {
                if (*v && m == 0.0) || (!*v && m > 0.0) {
                    facts.push(on(
                        req,
                        Fact::error(
                            "path.vias_conflict",
                            format!(
                                "{}: vias={} and vias_max={m} say two things about one via count",
                                req.id,
                                if *v { "True" } else { "False" }
                            ),
                        ),
                    ));
                }
            }
        }
        (Subject::Pair { p, n }, ReqBody::Pair { layers: given, em_layers, reference: r, .. }) => {
            net_known(idx, req, p, "p", facts);
            net_known(idx, req, n, "n", facts);
            if p == n {
                facts.push(on(
                    req,
                    Fact::error("pair.same_net", format!("Pair(\"{p}\", \"{n}\"): both members are one net")),
                ));
            }
            check_layers(given, facts);
            check_layers(em_layers, facts);
            em_within(given, em_layers, facts);
            reference(r, facts);
        }
        (Subject::Bus { nets }, _) => {
            for net in nets {
                net_known(idx, req, net, "member", facts);
            }
        }
        (Subject::Loop { pads }, _) => {
            for p in pads {
                pad_on(idx, req, p, None, facts);
            }
        }
        (Subject::Pad { pad }, ReqBody::Thermal { .. }) => match idx.resolve(pad) {
            Ok(r) => {
                // A pin of several pads is several lands; a thermal requirement is about one.
                if r.pin.pads.len() > 1 && !r.by_pad {
                    facts.push(on(
                        req,
                        Fact::error(
                            "thermal.pin_of_many_pads",
                            format!(
                                "Thermal(\"{pad}\"): pin {} is {} pads ({}); a thermal requirement names one land",
                                r.pin.name,
                                r.pin.pads.len(),
                                r.pin.pads.join(", ")
                            ),
                        )
                        .items(r.pin.pads.clone()),
                    ));
                }
            }
            Err(_) => pad_on(idx, req, pad, None, facts),
        },
        (Subject::NetToNet { victim, aggressor }, _) => {
            net_known(idx, req, victim, "victim", facts);
            net_known(idx, req, aggressor, "aggressor", facts);
            if victim == aggressor {
                facts.push(on(
                    req,
                    Fact::error(
                        "keepaway.same_net",
                        format!("KeepAway(\"{victim}\", \"{aggressor}\"): a net keeps no distance from itself"),
                    ),
                ));
            }
        }
        (Subject::Part { reference }, ReqBody::Under { nets, routes, layers: given, body, region }) => {
            if idx.instance(reference).is_none() && !idx.sheet {
                facts.push(on(req, Fact::error("spec.unknown_part", format!("{}: no part is placed as {reference}", req.id))));
            }
            for net in nets.iter().flatten() {
                net_known(idx, req, net, "net", facts);
            }
            check_layers(given, facts);
            if body.is_some() && region.is_some() {
                facts.push(on(
                    req,
                    Fact::error("under.two_regions", format!("{}: body= and region= are two regions; one Under() states one", req.id)),
                ));
            }
            for route in routes {
                let key = route.iter().map(ToString::to_string).collect::<Vec<_>>().join(">");
                let declared = idx.design.spec.iter().any(|r| matches!(&r.subject, Subject::Loop { pads } if pads == route));
                if !declared {
                    facts.push(on(req, Fact::error("under.route", format!("{}: routes= names {key}, and no Loop() closes through those pads in that order", req.id))));
                }
            }
        }
        (Subject::Domains { a, b }, _) => {
            for net in a.iter().chain(b) {
                net_known(idx, req, net, "domain member", facts);
            }
            if let Some(both) = a.iter().find(|n| b.contains(n)) {
                facts.push(on(
                    req,
                    Fact::error("isolation.overlap", format!("Isolation(): {both} is on both sides of the barrier")),
                ));
            }
        }
        _ => {}
    }
}

/// A NetReq number of a net, if one is written (the first NetReq that gives it).
fn netreq_field<'a>(idx: &Index<'a>, net: &str, field: &str) -> Option<&'a Num> {
    idx.netreqs(net).iter().find_map(|r| r.body.number(field))
}

/// The inputs each requirement needs before anything can be sized or judged.
fn complete(idx: &Index, req: &Requirement, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let st = req.id.as_str();
    // A warning on this requirement: each call names its severity (warning("code", …)), which `pcbc explain` reads.
    let warning = |code: &str, msg: String| on(req, Fact::warning(code, msg));
    match &req.body {
        ReqBody::NetReq { .. } if req.body.numbers().is_empty() => facts.push(warning(
            "spec.empty",
            format!("{st}: states no number; nothing about {} is judged", req.subject.key()),
        )),
        ReqBody::Rail { nominal, tol_pct, peak, ripple_mv, transient_mv, step_a, step_ns } => {
            let mut missing = Vec::new();
            if let (Some(n), Some(t), Some(p)) = (nominal, tol_pct, peak) {
                let top = n.value.abs() * (1.0 + t.value / 100.0);
                if p.value <= top {
                    facts.push(on(
                        req,
                        Fact::error(
                            "rail.peak_low",
                            format!(
                                "{st}: peak={} is not above nominal plus tolerance ({}); peak= is a voltage the rail reaches above that",
                                p.value,
                                pcbc_model::num::round_to(top, 6)
                            ),
                        )
                        .number("peak", Quantity::from(p))
                        .number("top", Quantity { value: top, unit: Unit::V }),
                    ));
                }
            }
            if ripple_mv.is_none() {
                missing.push("ripple_mv");
            }
            if transient_mv.is_none() {
                missing.push("transient_mv");
            }
            match (step_a, step_ns) {
                (None, None) => missing.extend(["step_a", "step_ns"]),
                (Some(_), None) => missing.push("step_ns"),
                (None, Some(_)) => missing.push("step_a"),
                _ => {}
            }
            if !missing.is_empty() {
                facts.push(
                    warning(
                        "rail.partial",
                        format!(
                            "{st}: no {}; the rail's {} not checked and the decoupling and loop budgets that derive from them are not derived (its voltage, which spacing derives from, is given)",
                            missing.iter().map(|m| format!("{m}=")).collect::<Vec<_>>().join(", "),
                            if missing.len() == 1 { "budget it sets is" } else { "budgets they set are" }
                        ),
                    )
                    .items(missing.iter().map(|s| s.to_string())),
                );
            }
        }
        ReqBody::Path { amps, temp_rise_c, z_se_ohm, z_tol_pct, .. } => {
            if let (Some(a), None) = (amps, temp_rise_c) {
                facts.push(on(
                    req,
                    Fact::error(
                        "path.no_temp_rise",
                        format!(
                            "{st}: amps={} sizes copper, and no temp_rise_c= says how hot that copper may run",
                            a.value
                        ),
                    )
                    .number("amps", Quantity::from(a)),
                ));
            }
            if z_se_ohm.is_some() && z_tol_pct.is_none() {
                facts.push(warning(
                    "path.no_tolerance",
                    format!("{st}: no z_tol_pct=; the impedance has no band to be judged against"),
                ));
            }
        }
        // A requirement only (owner, 2026-10-31): the watts and one limit; the heat path is layout's.
        ReqBody::Thermal { watts, rise_c, tj_max_c } => match (rise_c, tj_max_c) {
            (None, None) => {
                let mut f = Fact::warning(
                    "thermal.no_rise",
                    format!("{st}: neither rise_c= nor tj_max_c=; the land's heat has no limit to be judged against"),
                );
                if let Some(w) = watts {
                    f = f.number("watts", Quantity::from(w));
                }
                facts.push(on(req, f));
            }
            (Some(_), Some(_)) => facts.push(on(
                req,
                Fact::error(
                    "thermal.two_limits",
                    format!("{st}: rise_c= and tj_max_c= are two limits on one land; a Thermal states one"),
                ),
            )),
            (None, Some(tj)) => {
                let ambient = design.board.as_ref().and_then(|b| b.environment.ambient_c.as_ref());
                match ambient {
                    None => facts.push(on(
                        req,
                        Fact::warning(
                            "thermal.no_ambient",
                            format!("{st}: tj_max_c={} is a rise only over Board(ambient_c=), which the board does not give", tj.value),
                        ),
                    )),
                    Some(a) if tj.value <= a.value => facts.push(on(
                        req,
                        Fact::error(
                            "thermal.tj_under_ambient",
                            format!("{st}: tj_max_c={} is not above Board(ambient_c={}): no heat can leave", tj.value, a.value),
                        )
                        .number("tj_max_c", Quantity::from(tj))
                        .number("ambient_c", Quantity::from(a)),
                    )),
                    Some(_) => {}
                }
            }
            (Some(_), None) => {}
        },
        ReqBody::Pair { z_diff_ohm, z_tol_pct, skew_ps, uncoupled_mm, gap_mm, .. } => {
            if z_diff_ohm.is_none() {
                facts.push(on(
                    req,
                    Fact::error(
                        "pair.no_impedance",
                        format!("{st}: no z_diff_ohm=; the pair's width and gap are sized from it"),
                    ),
                ));
            } else if gap_mm.is_none() {
                // A pair with no gap takes the fab profile's published row at its impedance (owner, 2026-10-31);
                // where the profile publishes none, the gap is required: width and gap are two unknowns of one
                // impedance.
                let fab = design.board.as_ref().map(|b| &b.fab);
                let z = z_diff_ohm.as_ref().map_or(0.0, |z| z.value);
                match fab.and_then(|f| f.diff_row(z).map(|r| (f, r))) {
                    Some((f, row)) => facts.push(on(
                        req,
                        Fact::note(
                            "pair.gap_from_row",
                            format!(
                                "{st}: no gap_mm=; fab profile {} publishes a {z} ohm differential row, width {} mm at gap {} mm ({}), which the pair takes",
                                f.name,
                                row.width_mm,
                                row.gap_mm.unwrap_or_default(),
                                row.cite
                            ),
                        ),
                    )),
                    None => facts.push(on(
                        req,
                        Fact::error(
                            "pair.no_gap",
                            format!(
                                "{st}: no gap_mm=, and {} publishes no {z} ohm differential row: a pair's width and gap are two unknowns of one impedance",
                                fab.map_or_else(|| "the board's fab profile".to_string(), |f| format!("fab profile {}", f.name))
                            ),
                        ),
                    )),
                }
            }
            if z_diff_ohm.is_some() && z_tol_pct.is_none() {
                facts.push(warning(
                    "pair.no_tolerance",
                    format!("{st}: no z_tol_pct=; the impedance has no band to be judged against"),
                ));
            }
            if skew_ps.is_none() {
                facts.push(warning("pair.no_skew", format!("{st}: no skew_ps=; intra-pair skew is not checked")));
            }
            if uncoupled_mm.is_none() {
                facts.push(warning(
                    "pair.no_uncoupled",
                    format!("{st}: no uncoupled_mm=; uncoupled length is not checked"),
                ));
            }
        }
        ReqBody::Bus { skew_ps: None, .. } => {
            facts.push(warning("bus.no_skew", format!("{st}: no skew_ps=; the members' skew is not checked")))
        }
        ReqBody::Loop { max_nh: None } => {
            facts.push(warning("loop.no_budget", format!("{st}: no max_nh=; the loop's inductance is not checked")))
        }
        ReqBody::Under { body: None, region: None, .. } => facts.push(warning(
            "under.no_body",
            format!("{st}: neither body= (the part's package outline) nor region=; what runs under the part is not checked"),
        )),
        ReqBody::Isolation { .. } => {
            let env = design.board.as_ref().map(|b| &b.environment);
            if env.is_none_or(|e| e.pollution_degree.is_none() || e.overvoltage_category.is_none()) {
                facts.push(on(
                    req,
                    Fact::error("isolation.no_environment", format!("{st}: creepage and clearance across a barrier need Board(pollution_degree=, overvoltage_category=)")),
                ));
            }
        }
        _ => {}
    }
}

/// Each property of a subject is written once. Two statements of one kind on one subject that both give a field are
/// a conflict (an error when the values differ, a note when they agree). Across kinds (a Path on a Pair's or a
/// Bus's member) the paths rules say which statement owns the field (`paths.rs`).
fn one_home(design: &pcbc_model::Design, facts: &mut Vec<Fact>) {
    let mut by_subject: BTreeMap<(String, &str), Vec<&Requirement>> = BTreeMap::new();
    for r in &design.spec {
        by_subject.entry((r.subject.key(), r.body.statement())).or_default().push(r);
    }
    for reqs in by_subject.values().filter(|v| v.len() > 1) {
        for field in reqs[0].body.number_fields() {
            let given: Vec<(&Requirement, &Num)> =
                reqs.iter().filter_map(|r| r.body.number(field).map(|n| (*r, n))).collect();
            if given.len() < 2 {
                continue;
            }
            let (first, a) = given[0];
            for (r, b) in &given[1..] {
                let differ = (a.value - b.value).abs() > f64::EPSILON * a.value.abs().max(1.0);
                let q = |n: &Num| Quantity::from(n);
                let f = if differ {
                    Fact::error(
                        "spec.conflict",
                        format!(
                            "{field}= is written twice on {}({}): {} and {}",
                            r.statement(),
                            r.subject.key(),
                            a.value,
                            b.value
                        ),
                    )
                    .number(&format!("{field}.first"), q(a))
                    .number(field, q(b))
                } else {
                    Fact::note(
                        "spec.repeated",
                        format!("{field}={} is written twice on {}({})", a.value, r.statement(), r.subject.key()),
                    )
                    .number(field, q(b))
                };
                facts.push(on(r, f.items([field.to_string()])).related(first.at.clone()));
            }
        }
    }
}

/// Per-net inputs: a supply's voltage, a switch node's edge and voltage, a supply's rail budget.
fn nets(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    // The statement that writes a net's fields: a physics file's Net, a board's NetReq.
    let written = if idx.sheet { "Net" } else { "NetReq" };
    for net in &design.nets {
        let at = Some(net.at.clone());
        let subject = Subject::Net { net: net.name.clone() };
        if net.kind == NetKind::Switch && netreq_field(idx, &net.name, "rise_ps").is_none() {
            facts.push(
                Fact::warning("switch.no_input", format!("switch node {}: no {written}(rise_ps=); its hot-loop and coupling budgets need its edge and are not checked", net.name))
                    .at(at.clone())
                    .subject(subject.clone())
                    .items(["rise_ps".to_string()]),
            );
        }
        if net.kind == NetKind::Analog && netreq_field(idx, &net.name, "noise_mv").is_none() {
            facts.push(
                Fact::warning(
                    "analog.no_noise",
                    format!(
                        "analog net {}: no {written}(noise_mv=); its pickup and keep-away budgets are not checked",
                        net.name
                    ),
                )
                .at(at.clone())
                .subject(subject.clone()),
            );
        }
        if net.kind == NetKind::Power && !idx.has_rail(&net.name) {
            facts.push(
                Fact::error("rail.missing", format!("supply {} has no Rail(nominal=, tol_pct=); every rail declares its voltage (direction §0.7), and its spacing, the voltage of every net its parts drive and every rating against it derive from it", net.name))
                    .at(at.clone())
                    .subject(Subject::Rail { net: net.name.clone() }),
            );
        }
    }
}
