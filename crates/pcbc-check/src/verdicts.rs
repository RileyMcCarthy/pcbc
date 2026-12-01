//! Every requirement property and the verdict `check` can give it: `not_checked`, naming the stage and the tool that
//! will judge it, or the fact (a missing input, a subject that does not resolve) that stops it from being judged. A
//! fact belongs to a requirement by its `req` id, never by where it was written.
//!
//! A verdict is pcbc's: a property one of pcbc's own tools can pass or fail on the routed board. What only KiCad's DRC
//! can pass there (spacing, and a Pair's or Bus's length and a Bus's skew) gets no verdict: pcbc writes its rules and
//! KiCad's DRC holds them, beside pcbc (`drc_holds`; the owner, 2026-11-30, docs/rust-architecture.md §37.18).

use pcbc_model::{Design, Fact, Property, ReqBody, Requirement, Severity, Stage, Status, Subject, Verdict};

/// (property, the field that carries it or None when it always applies, stage, checker, the fact codes that block it)
pub(crate) type Plan = (Property, Option<&'static str>, Stage, &'static str, &'static [&'static str]);

const IMPEDANCE: &str = "closed form in the loop; openEMS at commit";
/// A property whose limit compile must derive before any later stage can hold it, and does not yet: its verdict stops
/// at stage `compile` saying so, never naming a checker that would have nothing to check.
const CAPACITANCE_NOT_DERIVED: &str = "compile does not derive the length budget pf_max= sets yet: it needs the line's capacitance per mm, so a width (docs/rust-architecture.md open question 13); no later stage judges it until compile does";
const ISOLATION_NOT_DERIVED: &str = "compile does not derive an Isolation's spacing yet: it needs IEC 60664-1's tables at the declared environment (docs/rust-architecture.md open question 13); no later stage judges it until compile does";

pub(crate) fn plan(body: &ReqBody) -> &'static [Plan] {
    match body {
        ReqBody::NetReq { .. } => &[
            (Property::Edge, Some("rise_ps"), Stage::Route, "pcbc return-path and stitch rules", &[]),
            (Property::Capacitance, Some("pf_max"), Stage::Compile, CAPACITANCE_NOT_DERIVED, &[]),
            (Property::Span, Some("span_mm"), Stage::Place, "pcbc placement, then pcbc verify (the farthest two pad centres)", &[]),
            (Property::Noise, Some("noise_mv"), Stage::Verify, "ngspice", &[]),
        ],
        ReqBody::Rail { .. } => &[
            (Property::Tolerance, Some("tol_pct"), Stage::Verify, "ngspice (IR drop)", &[]),
            (Property::Ripple, Some("ripple_mv"), Stage::Verify, "ngspice (PDN AC sweep)", &[]),
            (Property::Transient, Some("transient_mv"), Stage::Verify, "ngspice (PDN transient)", &[]),
        ],
        ReqBody::Path { .. } => &[
            (Property::Topology, None, Stage::Verify, "pcbc judge (station order, junction rules)", &[]),
            (
                Property::Current,
                Some("amps"),
                Stage::Verify,
                "ngspice (solved current) and pcbc verify (the copper's narrowest cut against the width its current needs)",
                &["path.no_temp_rise"],
            ),
            (Property::Impedance, Some("z_se_ohm"), Stage::Verify, IMPEDANCE, &["path.no_tolerance"]),
            (Property::Length, Some("length_mm"), Stage::Verify, "pcbc judge (the Path's copper length)", &[]),
            (Property::Vias, Some("vias"), Stage::Verify, "pcbc judge (vias on the Path's copper)", &["path.vias_conflict"]),
        ],
        ReqBody::Pair { .. } => &[
            (
                Property::Impedance,
                None,
                Stage::Verify,
                IMPEDANCE,
                // A missing gap stops compile's sizing (pair.no_gap), not the judgement of the copper laid.
                &["pair.no_impedance", "pair.no_tolerance"],
            ),
            (Property::Skew, None, Stage::Verify, "pcbc verify (the members' flight times on the board's copper)", &["pair.no_skew", "timing.member_path"]),
            (Property::Uncoupled, None, Stage::Verify, "pcbc verify (the pair's sections on the board's copper)", &["pair.no_uncoupled"]),
        ],
        // A Bus's skew and length are KiCad DRC's (`drc_holds`).
        ReqBody::Bus { .. } => &[],
        ReqBody::Loop { .. } => &[(
            Property::Inductance,
            None,
            Stage::Verify,
            "pcbc fast loop inductance; openEMS at commit",
            &["loop.no_budget"],
        )],
        ReqBody::Thermal { .. } => &[(
            Property::Thermal,
            None,
            Stage::Verify,
            "a thermal solve of the land on the copper layout chose (its rise at its watts)",
            &["thermal.no_rise", "thermal.no_ambient", "thermal.two_limits", "thermal.tj_under_ambient"],
        )],
        ReqBody::KeepAway { .. } => &[],
        ReqBody::Under { .. } => &[(
            Property::Under,
            None,
            Stage::Verify,
            "pcbc verify: centre lines, vias and fills inside the region, exact on integer nm",
            &["under.no_body"],
        )],
        ReqBody::Isolation { .. } => &[],
    }
}

/// What KiCad's DRC holds of a requirement and pcbc gives no verdict for: what only DRC can pass on the routed board.
/// pcbc derives the number and writes the rule (Sync rules); DRC runs beside pcbc. A net's or rail's clearance (from
/// its voltage), a KeepAway's separation, a Pair's length, a Bus's skew and length, and an Isolation's clearance and
/// creepage (whose rules compile does not derive yet).
pub fn drc_holds(body: &ReqBody) -> &'static [Property] {
    match body {
        ReqBody::NetReq { .. } | ReqBody::Rail { .. } => &[Property::Clearance],
        ReqBody::KeepAway { .. } => &[Property::Separation],
        ReqBody::Pair { .. } => &[Property::Length],
        ReqBody::Bus { .. } => &[Property::Skew, Property::Length],
        ReqBody::Isolation { .. } => &[Property::Clearance, Property::Creepage],
        _ => &[],
    }
}

/// Why a requirement with no property pcbc judges has none, when no fact says: what KiCad's DRC holds of it instead.
fn none_judged(body: &ReqBody) -> String {
    let held: Vec<&str> = drc_holds(body).iter().map(|p| p.as_str()).collect();
    match held.as_slice() {
        [] => "it states no property a stage judges".to_string(),
        held => {
            let rest = if matches!(body, ReqBody::Isolation { .. }) { format!("; {ISOLATION_NOT_DERIVED}") } else { String::new() };
            format!("it states no property pcbc judges: its {} {} KiCad DRC's, beside pcbc{rest}", held.join(" and "), if held.len() == 1 { "is" } else { "are" })
        }
    }
}

/// Codes that mean the requirement's subject does not resolve, or the requirement says something it may not, so
/// none of its properties can be judged.
pub(crate) const UNRESOLVED: &[&str] = &[
    "spec.unknown_net",
    "spec.unknown_pad",
    "spec.ambiguous_pin",
    "spec.pad_net",
    "spec.layer",
    "spec.reference",
    "spec.conflict",
    "path.draw_station",
    "path.draw_first",
    "path.station_twice",
    "path.link_twice",
    "path.sense_on_plane",
    "path.sense_every_pad",
    "path.sense_backwards",
    "path.sense_amps",
    "path.rise_no_amps",
    "path.pair_station_pads",
    "path.pair_member_field",
    "path.bus_member_length",
    "path.return_path",
    "path.pour_field",
    "path.balance",
    "path.cycle",
    "pair.same_net",
    "thermal.pin_of_many_pads",
    "keepaway.same_net",
    "spec.unknown_part",
    "spec.auto_net",
    "spec.not_fitted",
    "under.two_regions",
    "under.route",
    "isolation.overlap",
    "rail.not_power",
    "net.ground_volts",
    "net.volts_on_rail",
    "rail.peak_low",
    "loop.station_many_pads",
    "loop.pad_twice",
    "loop.step",
    "loop.shape",
    "loop.twice",
    "thermal.twice",
    "timing.twice",
];

/// The fields whose `GAP` stops a property (§32.2.6): a rail's nominal stops everything that reads the rail, and its
/// tolerance its tolerance; a land's watts stops what is sized from it. A Net's kind stops only the derivation of its
/// voltage, which no verdict of a Net carries. (A keep-away's distance and a barrier's voltage or insulation size only
/// what KiCad's DRC holds, `drc_holds`, which has no verdict to stop.)
fn stopped_by(body: &ReqBody, property: Property) -> &'static [&'static str] {
    match (body, property) {
        (ReqBody::Rail { .. }, Property::Tolerance) => &["nominal", "tol_pct"],
        (ReqBody::Rail { .. }, _) => &["nominal"],
        (ReqBody::Thermal { .. }, _) => &["watts"],
        _ => &[],
    }
}

/// The references of the parts a requirement names: its stations, pads, part, draws and routes.
fn parts_named(req: &Requirement) -> Vec<&str> {
    let mut out: Vec<&str> = match &req.subject {
        Subject::Path { stations: pads, .. } | Subject::Loop { pads } => pads.iter().map(|p| p.part.as_str()).collect(),
        Subject::Pad { pad } => vec![pad.part.as_str()],
        Subject::Part { reference } => vec![reference.as_str()],
        _ => Vec::new(),
    };
    match &req.body {
        ReqBody::Path { draws, .. } => out.extend(draws.iter().map(|(p, _)| p.part.as_str())),
        ReqBody::Under { routes, .. } => out.extend(routes.iter().flatten().map(|p| p.part.as_str())),
        _ => {}
    }
    out
}

/// The fact that leaves a fitted part with no entry (`part.unbound`, `part.ambiguous`): everything that reads its entry
/// is not checked, never passed (§32.3.2).
fn unbound<'f>(design: &Design, reference: &str, facts: &[&'f Fact]) -> Option<&'f Fact> {
    design.instance(reference).filter(|i| i.part.is_empty())?;
    let part = Subject::Part { reference: reference.to_string() };
    facts
        .iter()
        .copied()
        .find(|f| matches!(f.code.as_str(), "part.unbound" | "part.ambiguous") && f.subject.as_ref() == Some(&part))
}

fn given(req: &Requirement, field: &str) -> bool {
    match (&req.body, field) {
        (ReqBody::Path { vias_max, vias, .. }, "vias") => vias_max.is_some() || vias.is_some(),
        // A transient is judged with its load step and the step's edge; without all three, rail.partial says which is
        // missing.
        (ReqBody::Rail { transient_mv, step_a, step_ns, .. }, "transient_mv") => {
            transient_mv.is_some() && step_a.is_some() && step_ns.is_some()
        }
        (body, f) => body.number(f).is_some(),
    }
}

/// Every requirement's verdicts, and the ids of the requirements whose subject does not resolve (or names a part with
/// no entry, or which say what they may not), which no later stage derives anything for.
pub(crate) fn of(design: &Design, merged: &[Requirement], facts: &[Fact]) -> (Vec<Verdict>, Vec<String>) {
    let mut out = Vec::new();
    let mut unresolved_ids = Vec::new();
    let uncalibrated = design.board.as_ref().and_then(|b| {
        (b.fab.z_bias_se.is_none() || b.fab.z_bias_diff.is_none())
            .then(|| format!("; fab profile {} gives no calibration, so the closed form runs uncalibrated", b.fab.name))
    });
    let mut by_req: std::collections::BTreeMap<&str, Vec<&Fact>> = std::collections::BTreeMap::new();
    let mut binding: Vec<&Fact> = Vec::new();
    for f in facts.iter().filter(|f| f.severity != Severity::Note) {
        if let Some(id) = &f.req {
            by_req.entry(id.as_str()).or_default().push(f);
        }
        if matches!(f.code.as_str(), "part.unbound" | "part.ambiguous") {
            binding.push(f);
        }
    }
    for req in merged {
        let own: Vec<&Fact> = req.ids().flat_map(|id| by_req.get(id).into_iter().flatten().copied()).collect();
        // A subject that does not resolve, or one on a part with no entry, whose pads only the entry maps.
        let unresolved = own
            .iter()
            .copied()
            .find(|f| UNRESOLVED.contains(&f.code.as_str()))
            .or_else(|| parts_named(req).into_iter().find_map(|r| unbound(design, r, &binding)));
        if unresolved.is_some() {
            unresolved_ids.push(req.id.clone());
        }
        let mut affects = vec![req.at.clone()];
        affects.extend(req.trace.iter().cloned());
        affects.extend(req.merges.iter().map(|(_, at)| at.clone()));
        let verdict = |property: Property, stage: Stage, reason: String| Verdict {
            req: req.id.clone(),
            property,
            status: Status::NotChecked,
            stage,
            checker: None,
            by: Vec::new(),
            evidence: Vec::new(),
            affects: affects.clone(),
            reason,
        };
        // The requirement's own spec.gap on a field: the field is owed, not absent.
        let owed =
            |field: &str| own.iter().copied().find(|f| f.code == "spec.gap" && f.items.iter().any(|i| i == field));
        let before = out.len();
        for (property, field, stage, checker, blockers) in plan(&req.body) {
            if field.is_some_and(|f| !given(req, f) && owed(f).is_none()) {
                continue;
            }
            let blocked = unresolved
                .or_else(|| stopped_by(&req.body, *property).iter().find_map(|f| owed(f)))
                .or_else(|| own.iter().copied().find(|f| blockers.contains(&f.code.as_str())));
            out.push(match blocked {
                Some(f) => verdict(*property, Stage::Spec, format!("not judged: [{}] {}", f.code, f.message)),
                None if *stage == Stage::Compile => verdict(*property, *stage, format!("not derived: {checker}")),
                None => {
                    let extra = if *property == Property::Impedance {
                        uncalibrated.clone().unwrap_or_default()
                    } else {
                        String::new()
                    };
                    verdict(
                        *property,
                        *stage,
                        format!("judged at {stage} by {checker}; check runs before placement{extra}"),
                    )
                }
            });
        }
        if out.len() == before {
            // Every requirement ends in a verdict (§5): one that states nothing a stage can judge says so.
            let why = own.first().map_or_else(|| none_judged(&req.body), |f| format!("[{}] {}", f.code, f.message));
            out.push(verdict(Property::Statement, Stage::Spec, format!("not judged: {why}")));
        }
    }
    (out, unresolved_ids)
}
