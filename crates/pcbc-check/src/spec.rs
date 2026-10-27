//! The spec: every subject resolves to declared nets and real pads; each property has one home; and every input a
//! physics number needs is present (direction §0.3 — a missing input is a fact, never a default).
//!
//! Severity rule (docs/rust-architecture.md §4): an input that sizes geometry (a current's temperature rise, a pair's
//! impedance, a supply's voltage) is an **error**; a budget that only a later check reads is a **warning**, and its
//! verdict says `not_checked`.

use crate::resolve;
use pcbc_model::num::Quantity;
use pcbc_model::{Design, Fact, NetKind, Num, PadRef, ReqBody, Requirement, Subject, Unit};
use std::collections::BTreeMap;

/// IEC 62368-1 ES1: below this working voltage no creepage rule applies, and no safety environment is needed.
const ES1_VOLTS: f64 = 60.0;

pub(crate) fn check(design: &Design, facts: &mut Vec<Fact>) {
    for req in &design.spec {
        subjects(design, req, facts);
        complete(design, req, facts);
        if req.cite.is_none() && !req.body.numbers().is_empty() {
            let written: Vec<&str> =
                req.body.numbers().iter().filter(|(_, n)| !n.source.is_cited()).map(|(f, _)| *f).collect();
            if !written.is_empty() {
                facts.push(fact(
                    req,
                    Fact::warning(
                        "spec.no_source",
                        format!("{}: {} written with no source=", req.id, written.join(", ")),
                    ),
                ));
            }
        }
    }
    one_home(design, facts);
    nets(design, facts);
    safety(design, facts);
}

fn fact(req: &Requirement, f: Fact) -> Fact {
    f.at(Some(req.at.clone())).subject(req.subject.clone()).trace(req.trace.clone())
}

fn net_known(design: &Design, req: &Requirement, net: &str, role: &str, facts: &mut Vec<Fact>) -> bool {
    if design.net(net).is_some() {
        return true;
    }
    facts.push(fact(req, Fact::error("spec.unknown_net", format!("{}: {role} {net:?} is not a declared net", req.id))));
    false
}

fn pad_on(design: &Design, req: &Requirement, pad: &PadRef, net: Option<&str>, facts: &mut Vec<Fact>) {
    match resolve(design, pad) {
        Err(e) => facts.push(fact(req, Fact::error("spec.unknown_pad", format!("{}: {e}", req.id)))),
        Ok((inst, pin)) => {
            if let Some(net) = net {
                let bound = inst.pins.get(&pin.name).map(String::as_str);
                if bound != Some(net) {
                    let on = bound.map_or_else(|| "no net".to_string(), |b| format!("net {b}"));
                    facts.push(fact(
                        req,
                        Fact::error(
                            "spec.pad_net",
                            format!("{}: station {pad} is pin {} on {on}, not on {net}", req.id, pin.name),
                        ),
                    ));
                }
            }
        }
    }
}

fn subjects(design: &Design, req: &Requirement, facts: &mut Vec<Fact>) {
    let layers: Vec<String> = design
        .board
        .as_ref()
        .map(|b| b.fab.copper_layers().iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let check_layers = |given: &Option<Vec<String>>, facts: &mut Vec<Fact>| {
        for l in given.iter().flatten() {
            if !layers.is_empty() && !layers.contains(l) {
                facts.push(fact(
                    req,
                    Fact::error(
                        "spec.layer",
                        format!("{}: layers= names {l}; the fab profile has {}", req.id, layers.join(", ")),
                    ),
                ));
            }
        }
    };
    let reference = |r: &Option<String>, facts: &mut Vec<Fact>| {
        if let Some(r) = r {
            if net_known(design, req, r, "reference", facts) && !design.planes.iter().any(|p| &p.net == r) {
                facts.push(fact(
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
            if net_known(design, req, net, "net", facts)
                && volts.is_some()
                && design.net(net).is_some_and(|n| n.kind == NetKind::Ground)
            {
                facts.push(fact(
                    req,
                    Fact::error(
                        "net.ground_volts",
                        format!("NetReq(\"{net}\", volts=): {net} is a Ground(), the 0 V its domain is measured from"),
                    ),
                ));
            }
        }
        (Subject::Rail { net }, _) => {
            if net_known(design, req, net, "rail", facts) && design.net(net).is_some_and(|n| n.kind != NetKind::Power) {
                facts.push(fact(
                    req,
                    Fact::error("rail.not_power", format!("Rail(\"{net}\"): {net} is not a Power() net")),
                ));
            }
        }
        (Subject::Path { net, stations }, ReqBody::Path { draws, layers: given, reference: r, .. }) => {
            if net_known(design, req, net, "net", facts) {
                for s in stations {
                    pad_on(design, req, s, Some(net), facts);
                }
            }
            for (station, _) in draws {
                if !stations.contains(station) {
                    facts.push(fact(
                        req,
                        Fact::error(
                            "path.draw_station",
                            format!("Path(\"{net}\"): amps= names {station}, which is not one of its stations"),
                        ),
                    ));
                }
            }
            if let Some(dup) = stations.iter().enumerate().find(|(i, s)| stations[..*i].contains(s)).map(|(_, s)| s) {
                facts.push(fact(
                    req,
                    Fact::error("path.station_twice", format!("Path(\"{net}\"): station {dup} is named twice")),
                ));
            }
            check_layers(given, facts);
            reference(r, facts);
        }
        (Subject::Pair { p, n }, ReqBody::Pair { layers: given, reference: r, .. }) => {
            net_known(design, req, p, "p", facts);
            net_known(design, req, n, "n", facts);
            if p == n {
                facts.push(fact(
                    req,
                    Fact::error("pair.same_net", format!("Pair(\"{p}\", \"{n}\"): both members are one net")),
                ));
            }
            check_layers(given, facts);
            reference(r, facts);
        }
        (Subject::Bus { nets }, _) => {
            for net in nets {
                net_known(design, req, net, "member", facts);
            }
        }
        (Subject::Loop { pads }, _) => {
            for p in pads {
                pad_on(design, req, p, None, facts);
            }
        }
        (Subject::Pad { pad }, ReqBody::Thermal { .. }) => {
            if let Ok((_, pin)) = resolve(design, pad) {
                // A pin of several pads is several lands; a thermal requirement is about one.
                if pin.pads.len() > 1 && !pin.pads.contains(&pad.pin) {
                    facts.push(fact(
                        req,
                        Fact::error(
                            "thermal.pin_of_many_pads",
                            format!(
                                "Thermal(\"{pad}\"): pin {} is {} pads ({}); a thermal requirement names one land",
                                pin.name,
                                pin.pads.len(),
                                pin.pads.join(", ")
                            ),
                        ),
                    ));
                }
            } else {
                pad_on(design, req, pad, None, facts);
            }
        }
        (Subject::NetToNet { victim, aggressor }, _) => {
            net_known(design, req, victim, "victim", facts);
            net_known(design, req, aggressor, "aggressor", facts);
            if victim == aggressor {
                facts.push(fact(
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
                net_known(design, req, net, "domain member", facts);
            }
            if let Some(both) = a.iter().find(|n| b.contains(n)) {
                facts.push(fact(
                    req,
                    Fact::error("isolation.overlap", format!("Isolation(): {both} is on both sides of the barrier")),
                ));
            }
        }
        _ => {}
    }
}

/// The NetReq voltage of a net, if one is written.
pub(crate) fn volts(design: &Design, net: &str) -> Option<Num> {
    design.spec.iter().find_map(|r| match (&r.subject, &r.body) {
        (Subject::Net { net: n }, ReqBody::NetReq { volts: Some(v), .. }) if n == net => Some(v.clone()),
        _ => None,
    })
}

fn netreq_field<'a>(design: &'a Design, net: &str, field: &str) -> Option<&'a Num> {
    design.spec.iter().find_map(|r| match &r.subject {
        Subject::Net { net: n } if n == net => r.body.number(field),
        _ => None,
    })
}

/// The inputs each requirement needs before anything can be sized or judged.
fn complete(design: &Design, req: &Requirement, facts: &mut Vec<Fact>) {
    let st = req.id.as_str();
    match &req.body {
        ReqBody::Path { amps: Some(a), temp_rise_c: None, .. } => facts.push(fact(
            req,
            Fact::error(
                "path.no_temp_rise",
                format!("{st}: amps={} sizes copper, and no temp_rise_c= says how hot that copper may run", a.value),
            )
            .number("amps", Quantity::from(a)),
        )),
        ReqBody::Thermal { watts, rise_c: None } => {
            let mut f = Fact::error(
                "thermal.no_rise",
                format!("{st}: no rise_c=; the via array is sized from the rise its watts may cause"),
            );
            if let Some(w) = watts {
                f = f.number("watts", Quantity::from(w));
            }
            facts.push(fact(req, f));
        }
        ReqBody::Pair { z_diff_ohm, z_tol_pct, skew_ps, uncoupled_mm, .. } => {
            if z_diff_ohm.is_none() {
                facts.push(fact(req, Fact::error("pair.no_impedance", format!("{st}: no z_diff_ohm= and no standard= that gives one; the pair's width and gap are sized from it"))));
            } else if z_tol_pct.is_none() {
                facts.push(fact(
                    req,
                    Fact::warning(
                        "pair.no_tolerance",
                        format!("{st}: no z_tol_pct=; the impedance has no band to be judged against"),
                    ),
                ));
            }
            if skew_ps.is_none() {
                facts.push(fact(
                    req,
                    Fact::warning("pair.no_skew", format!("{st}: no skew_ps=; intra-pair skew is not checked")),
                ));
            }
            if uncoupled_mm.is_none() {
                facts.push(fact(
                    req,
                    Fact::warning(
                        "pair.no_uncoupled",
                        format!("{st}: no uncoupled_mm=; uncoupled length is not checked"),
                    ),
                ));
            }
        }
        ReqBody::Bus { skew_ps: None, .. } => facts.push(fact(
            req,
            Fact::warning("bus.no_skew", format!("{st}: no skew_ps=; the members' skew is not checked")),
        )),
        ReqBody::Loop { max_nh: None } => facts.push(fact(
            req,
            Fact::warning("loop.no_budget", format!("{st}: no max_nh=; the loop's inductance is not checked")),
        )),
        ReqBody::Isolation { .. } => {
            let env = design.board.as_ref().map(|b| &b.environment);
            if env.is_none_or(|e| e.pollution_degree.is_none() || e.overvoltage_category.is_none()) {
                facts.push(fact(
                    req,
                    Fact::error("isolation.no_environment", format!("{st}: creepage and clearance across a barrier need Board(pollution_degree=, overvoltage_category=)")),
                ));
            }
        }
        _ => {}
    }
}

/// Each property of a subject is written once. Two statements of one kind on one subject that both give a field are
/// a conflict (an error when the values differ, a note when they agree).
fn one_home(design: &Design, facts: &mut Vec<Fact>) {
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
                } else {
                    Fact::note(
                        "spec.repeated",
                        format!("{field}={} is written twice on {}({})", a.value, r.body.statement(), r.subject.key()),
                    )
                };
                facts.push(f.at(Some(r.at.clone())).subject(r.subject.clone()).related(first.at.clone()));
            }
        }
    }
}

/// Per-net inputs: a supply's voltage, a switch node's edge and voltage, a supply's rail budget.
fn nets(design: &Design, facts: &mut Vec<Fact>) {
    let mut no_volts: Vec<&str> = Vec::new();
    for net in &design.nets {
        let at = Some(net.at.clone());
        let subject = Subject::Net { net: net.name.clone() };
        let v = volts(design, &net.name);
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
                    if netreq_field(design, &net.name, field).is_none() {
                        facts.push(
                            Fact::warning("switch.no_input", format!("switch node {}: no NetReq({field}=); its hot-loop and coupling budgets need its {what} and are not checked", net.name))
                                .at(at.clone())
                                .subject(subject.clone()),
                        );
                    }
                }
            }
            NetKind::Signal | NetKind::Analog if v.is_none() => no_volts.push(&net.name),
            _ => {}
        }
        if net.kind == NetKind::Analog && netreq_field(design, &net.name, "noise_mv").is_none() {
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
        if net.kind == NetKind::Power
            && !design.spec.iter().any(|r| matches!(&r.subject, Subject::Rail { net: n } if n == &net.name))
        {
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
                    "{} net(s) declare no NetReq(volts=): {}; their clearance is the fab minimum, which IPC-2221B Table 6-1 (B2) holds to 15 V only, and is not checked above it",
                    no_volts.len(),
                    no_volts.join(", ")
                ),
            )
            .number("ipc2221_b2_row_max", Quantity { value: 15.0, unit: Unit::V }),
        );
    }
}

/// A working voltage at or above ES1 needs the safety environment creepage is judged in.
fn safety(design: &Design, facts: &mut Vec<Fact>) {
    let Some(board) = &design.board else { return };
    if board.environment.pollution_degree.is_some() && board.environment.overvoltage_category.is_some() {
        return;
    }
    for r in &design.spec {
        if let ReqBody::NetReq { volts, volts_rms, .. } = &r.body {
            let top = volts.iter().chain(volts_rms).map(|n| n.value).fold(0.0, f64::max);
            if top >= ES1_VOLTS {
                facts.push(
                    fact(r, Fact::error("board.no_safety_environment", format!("{}: {top} V is at or above IEC 62368-1 ES1 ({ES1_VOLTS} V), and Board() gives no pollution_degree= and overvoltage_category= to judge creepage in", r.id)))
                        .number("volts", Quantity { value: top, unit: Unit::V })
                        .related(board.at.clone()),
                );
            }
        }
    }
}
