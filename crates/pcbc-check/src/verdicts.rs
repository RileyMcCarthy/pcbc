//! Every requirement property and the verdict `check` can give it: `not_checked`, naming the stage and the tool that
//! will judge it, or the fact (a missing input, a subject that does not resolve) that stops it from being judged. A
//! fact belongs to a requirement by its `req` id, never by where it was written.

use pcbc_model::{Design, Fact, ReqBody, Requirement, Severity, Status, Verdict};

/// (property, the field that carries it or None when it always applies, stage, checker, the fact codes that block it)
pub(crate) type Plan = (&'static str, Option<&'static str>, &'static str, &'static str, &'static [&'static str]);

const DRC: &str = "KiCad DRC (rules generated from the requirement)";
const IMPEDANCE: &str = "closed form in the loop; openEMS at commit";

pub(crate) fn plan(body: &ReqBody) -> &'static [Plan] {
    match body {
        ReqBody::NetReq { .. } => &[
            ("clearance", Some("volts"), "verify", DRC, &[]),
            ("edge", Some("rise_ps"), "route", "pcbc return-path and stitch rules", &[]),
            ("capacitance", Some("pf_max"), "verify", DRC, &[]),
            ("span", Some("span_mm"), "place", "pcbc placement, then KiCad DRC", &[]),
            ("noise", Some("noise_mv"), "verify", "ngspice", &[]),
        ],
        ReqBody::Rail { .. } => &[
            ("clearance", Some("nominal"), "verify", DRC, &[]),
            ("tolerance", Some("tol_pct"), "verify", "ngspice (IR drop)", &[]),
            ("ripple", Some("ripple_mv"), "verify", "ngspice (PDN AC sweep)", &[]),
            ("transient", Some("step_a"), "verify", "ngspice (PDN AC sweep)", &[]),
        ],
        ReqBody::Path { .. } => &[
            ("topology", None, "verify", "pcbc judge (station order, junction rules)", &[]),
            (
                "current",
                Some("amps"),
                "verify",
                "ngspice (solved current) and KiCad DRC (width)",
                &["path.no_temp_rise"],
            ),
            ("impedance", Some("z_se_ohm"), "verify", IMPEDANCE, &["path.no_tolerance"]),
            ("length", Some("length_mm"), "verify", DRC, &[]),
            ("vias", Some("vias"), "verify", DRC, &["path.vias_conflict"]),
        ],
        ReqBody::Pair { .. } => &[
            ("impedance", None, "verify", IMPEDANCE, &["pair.no_impedance", "pair.no_tolerance", "pair.no_gap"]),
            ("skew", None, "verify", DRC, &["pair.no_skew", "timing.member_path", "pair.kicad_names"]),
            ("uncoupled", None, "verify", DRC, &["pair.no_uncoupled", "pair.kicad_names"]),
        ],
        ReqBody::Bus { .. } => &[("skew", None, "verify", DRC, &["bus.no_skew", "timing.member_path"])],
        ReqBody::Loop { .. } => {
            &[("inductance", None, "verify", "pcbc fast loop inductance; openEMS at commit", &["loop.no_budget"])]
        }
        ReqBody::Thermal { .. } => &[(
            "thermal",
            None,
            "route",
            "pcbc thermal via array (barrel conduction)",
            &["thermal.no_rise", "thermal.no_plane", "thermal.via_fill", "thermal.passive"],
        )],
        ReqBody::KeepAway { .. } => &[("separation", None, "verify", DRC, &[])],
        ReqBody::Isolation { .. } => &[
            ("clearance", Some("volts"), "verify", DRC, &["isolation.no_environment"]),
            ("creepage", Some("volts_rms"), "verify", DRC, &["isolation.no_environment"]),
        ],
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
    "path.mid_station_pads",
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

fn given(req: &Requirement, field: &str) -> bool {
    match (&req.body, field) {
        (ReqBody::Path { vias_max, vias, .. }, "vias") => vias_max.is_some() || vias.is_some(),
        // A load step is judged with its edge; without both, rail.partial says which is missing.
        (ReqBody::Rail { step_a, step_ns, .. }, "step_a") => step_a.is_some() && step_ns.is_some(),
        (body, f) => body.number(f).is_some(),
    }
}

/// Every requirement's verdicts, and the ids of the requirements whose subject does not resolve (or which say what they
/// may not), which no later stage derives anything for.
pub(crate) fn of(design: &Design, merged: &[Requirement], facts: &[Fact]) -> (Vec<Verdict>, Vec<String>) {
    let mut out = Vec::new();
    let mut unresolved_ids = Vec::new();
    let uncalibrated = design.board.as_ref().and_then(|b| {
        (b.fab.z_bias_se.is_none() || b.fab.z_bias_diff.is_none())
            .then(|| format!("; fab profile {} gives no calibration, so the closed form runs uncalibrated", b.fab.name))
    });
    let mut by_req: std::collections::BTreeMap<&str, Vec<&Fact>> = std::collections::BTreeMap::new();
    for f in facts.iter().filter(|f| f.severity != Severity::Note) {
        if let Some(id) = &f.req {
            by_req.entry(id.as_str()).or_default().push(f);
        }
    }
    for req in merged {
        let own: Vec<&Fact> = req.ids().flat_map(|id| by_req.get(id).into_iter().flatten().copied()).collect();
        let unresolved = own.iter().copied().find(|f| UNRESOLVED.contains(&f.code.as_str()));
        if unresolved.is_some() {
            unresolved_ids.push(req.id.clone());
        }
        let mut affects = vec![req.at.clone()];
        affects.extend(req.trace.iter().cloned());
        affects.extend(req.merges.iter().map(|(_, at)| at.clone()));
        let verdict = |property: &str, stage: &str, reason: String| Verdict {
            req: req.id.clone(),
            property: property.to_string(),
            status: Status::NotChecked,
            stage: stage.to_string(),
            checker: None,
            evidence: Vec::new(),
            affects: affects.clone(),
            reason,
        };
        let before = out.len();
        for (property, field, stage, checker, blockers) in plan(&req.body) {
            if field.is_some_and(|f| !given(req, f)) {
                continue;
            }
            let blocked = unresolved.or_else(|| own.iter().copied().find(|f| blockers.contains(&f.code.as_str())));
            out.push(match blocked {
                Some(f) => verdict(property, "spec", format!("not judged: [{}] {}", f.code, f.message)),
                None => {
                    let extra =
                        if *property == "impedance" { uncalibrated.clone().unwrap_or_default() } else { String::new() };
                    verdict(
                        property,
                        stage,
                        format!("judged at {stage} by {checker}; check runs before placement{extra}"),
                    )
                }
            });
        }
        if out.len() == before {
            // Every requirement ends in a verdict (§5): one that states nothing a stage can judge says so.
            let why = own.first().map_or_else(
                || "it states no property a stage judges".to_string(),
                |f| format!("[{}] {}", f.code, f.message),
            );
            out.push(verdict("statement", "spec", format!("not judged: {why}")));
        }
    }
    (out, unresolved_ids)
}
