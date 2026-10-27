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

/// IEC 62368-1:2018 Table 4 (steady-state ES1 limits, at or below 1 kHz). ES1 *includes* each limit: a net is above
/// ES1 only when it exceeds one.
const ES1_DC_V: f64 = 60.0;
const ES1_AC_RMS_V: f64 = 30.0;
const ES1_AC_PEAK_V: f64 = 42.4;
const ES1_SOURCE: &str = "IEC 62368-1:2018 Table 4 ES1: 60 V DC; 30 V rms and 42.4 V peak AC";

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    for req in &design.spec {
        subjects(idx, req, facts);
        complete(idx, req, facts);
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
        let unsourced: Vec<&str> =
            board.environment.numbers().iter().filter(|(_, n)| !n.source.is_cited()).map(|(f, _)| *f).collect();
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
    safety(idx, facts);
}

fn net_known(idx: &Index, req: &Requirement, net: &str, role: &str, facts: &mut Vec<Fact>) -> bool {
    if idx.net(net).is_some() {
        return true;
    }
    facts.push(on(req, Fact::error("spec.unknown_net", format!("{}: {role} {net:?} is not a declared net", req.id))));
    false
}

fn pad_on(idx: &Index, req: &Requirement, pad: &PadRef, net: Option<&str>, facts: &mut Vec<Fact>) {
    match idx.resolve(pad) {
        Err((code, e)) => facts.push(on(req, Fact::error(code, format!("{}: {e}", req.id)))),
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
            if net_known(idx, req, net, "net", facts)
                && volts.is_some()
                && idx.net(net).is_some_and(|n| n.kind == NetKind::Ground)
            {
                facts.push(on(
                    req,
                    Fact::error(
                        "net.ground_volts",
                        format!("NetReq(\"{net}\", volts=): {net} is a Ground(), the 0 V its domain is measured from"),
                    ),
                ));
            }
        }
        (Subject::Rail { net }, _) => {
            if net_known(idx, req, net, "rail", facts) && idx.net(net).is_some_and(|n| n.kind != NetKind::Power) {
                facts.push(on(
                    req,
                    Fact::error("rail.not_power", format!("Rail(\"{net}\"): {net} is not a Power() net")),
                ));
            }
        }
        (Subject::Path { net, stations }, ReqBody::Path { draws, layers: given, reference: r, vias, vias_max, .. }) => {
            if net_known(idx, req, net, "net", facts) {
                for s in stations {
                    pad_on(idx, req, s, Some(net), facts);
                }
            }
            for (station, _) in draws {
                if !stations.contains(station) {
                    facts.push(on(
                        req,
                        Fact::error(
                            "path.draw_station",
                            format!("Path(\"{net}\"): amps= names {station}, which is not one of its stations"),
                        ),
                    ));
                } else if Some(station) == stations.first() {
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
        (Subject::Pair { p, n }, ReqBody::Pair { layers: given, reference: r, .. }) => {
            net_known(idx, req, p, "p", facts);
            net_known(idx, req, n, "n", facts);
            if p == n {
                facts.push(on(
                    req,
                    Fact::error("pair.same_net", format!("Pair(\"{p}\", \"{n}\"): both members are one net")),
                ));
            }
            check_layers(given, facts);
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
    let warn = |code: &str, msg: String| on(req, Fact::warning(code, msg));
    match &req.body {
        ReqBody::NetReq { .. } if req.body.numbers().is_empty() => facts
            .push(warn("spec.empty", format!("{st}: states no number; nothing about {} is judged", req.subject.key()))),
        ReqBody::Rail { tol_pct, ripple_mv, step_a, step_ns } => {
            let mut missing = Vec::new();
            if tol_pct.is_none() {
                missing.push("tol_pct");
            }
            if ripple_mv.is_none() {
                missing.push("ripple_mv");
            }
            match (step_a, step_ns) {
                (None, None) => missing.extend(["step_a", "step_ns"]),
                (Some(_), None) => missing.push("step_ns"),
                (None, Some(_)) => missing.push("step_a"),
                _ => {}
            }
            if !missing.is_empty() {
                facts.push(
                    warn(
                        "rail.partial",
                        format!(
                            "{st}: no {}; the rail's {} not checked and the decoupling and loop budgets that derive from them are not derived",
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
                facts.push(warn(
                    "path.no_tolerance",
                    format!("{st}: no z_tol_pct=; the impedance has no band to be judged against"),
                ));
            }
        }
        ReqBody::Thermal { watts, rise_c: None } => {
            let mut f = Fact::error(
                "thermal.no_rise",
                format!("{st}: no rise_c=; the heat path is sized from the rise its watts may cause"),
            );
            if let Some(w) = watts {
                f = f.number("watts", Quantity::from(w));
            }
            facts.push(on(req, f));
        }
        ReqBody::Pair { z_diff_ohm, z_tol_pct, skew_ps, uncoupled_mm, .. } => {
            if z_diff_ohm.is_none() {
                facts.push(on(req, Fact::error("pair.no_impedance", format!("{st}: no z_diff_ohm= and no standard= that gives one; the pair's width and gap are sized from it"))));
            } else if z_tol_pct.is_none() {
                facts.push(warn(
                    "pair.no_tolerance",
                    format!("{st}: no z_tol_pct=; the impedance has no band to be judged against"),
                ));
            }
            if skew_ps.is_none() {
                facts.push(warn("pair.no_skew", format!("{st}: no skew_ps=; intra-pair skew is not checked")));
            }
            if uncoupled_mm.is_none() {
                facts.push(warn(
                    "pair.no_uncoupled",
                    format!("{st}: no uncoupled_mm=; uncoupled length is not checked"),
                ));
            }
        }
        ReqBody::Bus { skew_ps: None, .. } => {
            facts.push(warn("bus.no_skew", format!("{st}: no skew_ps=; the members' skew is not checked")))
        }
        ReqBody::Loop { max_nh: None } => {
            facts.push(warn("loop.no_budget", format!("{st}: no max_nh=; the loop's inductance is not checked")))
        }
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
                            r.body.statement(),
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
                        format!("{field}={} is written twice on {}({})", a.value, r.body.statement(), r.subject.key()),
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
    let mut no_volts: Vec<&str> = Vec::new();
    for net in &design.nets {
        let at = Some(net.at.clone());
        let subject = Subject::Net { net: net.name.clone() };
        let v = netreq_field(idx, &net.name, "volts");
        match net.kind {
            NetKind::Power if v.is_none() => facts.push(
                Fact::error(
                    "net.no_volts",
                    format!(
                        "supply {} has no NetReq(volts=); its clearance and every rating against it are sized from it",
                        net.name
                    ),
                )
                .at(at.clone())
                .subject(subject.clone()),
            ),
            NetKind::Switch => {
                for (field, what) in [("volts", "voltage"), ("rise_ps", "edge")] {
                    if netreq_field(idx, &net.name, field).is_none() {
                        facts.push(
                            Fact::warning("switch.no_input", format!("switch node {}: no NetReq({field}=); its hot-loop and coupling budgets need its {what} and are not checked", net.name))
                                .at(at.clone())
                                .subject(subject.clone())
                                .items([field.to_string()]),
                        );
                    }
                }
            }
            NetKind::Signal | NetKind::Analog if v.is_none() => no_volts.push(&net.name),
            _ => {}
        }
        if net.kind == NetKind::Analog && netreq_field(idx, &net.name, "noise_mv").is_none() {
            facts.push(
                Fact::warning(
                    "analog.no_noise",
                    format!(
                        "analog net {}: no NetReq(noise_mv=); its pickup and keep-away budgets are not checked",
                        net.name
                    ),
                )
                .at(at.clone())
                .subject(subject.clone()),
            );
        }
        if net.kind == NetKind::Power && !idx.has_rail(&net.name) {
            facts.push(
                Fact::warning("rail.missing", format!("supply {} has no Rail(); its decoupling, PDN impedance and loop budgets have nothing to derive from and are not checked", net.name))
                    .at(at.clone())
                    .subject(Subject::Rail { net: net.name.clone() }),
            );
        }
    }
    if !no_volts.is_empty() {
        facts.push(
            Fact::warning(
                "net.no_volts_signal",
                format!(
                    "{} net(s) declare no NetReq(volts=): {}; no clearance is derived for them, and none is checked against a voltage",
                    no_volts.len(),
                    no_volts.join(", ")
                ),
            )
            .items(no_volts.iter().map(|s| s.to_string())),
        );
    }
}

/// A working voltage above ES1 needs the safety environment creepage is judged in.
fn safety(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    let Some(board) = &design.board else { return };
    if board.environment.pollution_degree.is_some() && board.environment.overvoltage_category.is_some() {
        return;
    }
    let v = |q: f64| Quantity { value: q, unit: Unit::V };
    for r in &design.spec {
        let ReqBody::NetReq { volts, volts_rms, .. } = &r.body else { continue };
        let peak = volts.as_ref().map(|n| n.value.abs());
        let rms = volts_rms.as_ref().map(|n| n.value);
        let why = match (peak, rms) {
            (_, Some(rms)) if rms > ES1_AC_RMS_V => Some(format!("{rms} V rms is above ES1's {ES1_AC_RMS_V} V rms AC")),
            (Some(p), Some(_)) if p > ES1_AC_PEAK_V => Some(format!("{p} V peak is above ES1's {ES1_AC_PEAK_V} V peak AC")),
            (Some(p), None) if p > ES1_DC_V => Some(format!("{p} V is above ES1's {ES1_DC_V} V DC and its {ES1_AC_PEAK_V} V AC peak")),
            (Some(p), None) if p > ES1_AC_PEAK_V => Some(format!(
                "{p} V is within ES1 only as DC ({ES1_DC_V} V); as an AC peak it is above {ES1_AC_PEAK_V} V, and with no volts_rms= the net does not say which"
            )),
            _ => None,
        };
        let Some(why) = why else { continue };
        let mut f = on(
            r,
            Fact::error(
                "board.no_safety_environment",
                format!("{}: {why} ({ES1_SOURCE}), and Board() gives no pollution_degree= and overvoltage_category= to judge creepage in", r.id),
            ),
        )
        .number("es1_dc_v", v(ES1_DC_V))
        .number("es1_ac_rms_v", v(ES1_AC_RMS_V))
        .number("es1_ac_peak_v", v(ES1_AC_PEAK_V))
        .related(board.at.clone());
        if let Some(p) = peak {
            f = f.number("volts", v(p));
        }
        if let Some(q) = rms {
            f = f.number("volts_rms", v(q));
        }
        facts.push(f);
    }
}
