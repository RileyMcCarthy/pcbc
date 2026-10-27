//! Every requirement property and the verdict `check` can give it: `not_checked`, naming the stage and the tool that
//! will judge it, or the fact (a missing input, a subject that does not resolve) that stops it from being judged.

use pcbc_model::{Design, Fact, ReqBody, Requirement, Severity, Status, Verdict};

/// (property, the field that carries it or None when it always applies, stage, checker, the fact codes that block it)
type Plan = (&'static str, Option<&'static str>, &'static str, &'static str, &'static [&'static str]);

const DRC: &str = "KiCad DRC (rules generated from the requirement)";

fn plan(body: &ReqBody) -> &'static [Plan] {
    match body {
        ReqBody::NetReq { .. } => &[
            ("clearance", Some("volts"), "verify", DRC, &[]),
            ("creepage", Some("volts_rms"), "verify", DRC, &["board.no_safety_environment"]),
            ("edge", Some("rise_ps"), "route", "pcbc return-path and stitch rules", &[]),
            ("capacitance", Some("pf_max"), "verify", DRC, &[]),
            ("span", Some("span_mm"), "place", "pcbc placement, then KiCad DRC", &[]),
            ("noise", Some("noise_mv"), "verify", "ngspice", &[]),
        ],
        ReqBody::Rail { .. } => &[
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
            ("impedance", Some("z_se_ohm"), "verify", "closed form in the loop; openEMS at commit", &[]),
            ("length", Some("length_mm"), "verify", DRC, &[]),
            ("vias", Some("vias"), "verify", DRC, &[]),
        ],
        ReqBody::Pair { .. } => &[
            (
                "impedance",
                None,
                "verify",
                "closed form in the loop; openEMS at commit",
                &["pair.no_impedance", "pair.no_tolerance"],
            ),
            ("skew", None, "verify", DRC, &["pair.no_skew", "timing.member_path"]),
            ("uncoupled", None, "verify", DRC, &["pair.no_uncoupled"]),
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
        ReqBody::Isolation { .. } => &[("creepage", None, "verify", DRC, &["isolation.no_environment"])],
    }
}

/// Codes that mean the requirement's subject does not resolve, so none of its properties can be judged.
const UNRESOLVED: &[&str] = &[
    "spec.unknown_net",
    "spec.unknown_pad",
    "spec.pad_net",
    "spec.layer",
    "spec.reference",
    "path.draw_station",
    "path.station_twice",
    "pair.same_net",
    "thermal.pin_of_many_pads",
    "keepaway.same_net",
    "isolation.overlap",
    "rail.not_power",
    "net.ground_volts",
    "path.link_twice",
    "path.sense_on_plane",
    "path.sense_every_pad",
    "loop.station_many_pads",
    "loop.pad_twice",
    "loop.step",
    "loop.shape",
    "loop.twice",
    "thermal.twice",
    "timing.twice",
    "pair.kicad_names",
];

fn given(req: &Requirement, field: &str) -> bool {
    match (&req.body, field) {
        (ReqBody::Path { vias_max, vias, .. }, "vias") => vias_max.is_some() || vias.is_some(),
        (body, f) => body.number(f).is_some(),
    }
}

pub(crate) fn of(design: &Design, facts: &[Fact]) -> Vec<Verdict> {
    let mut out = Vec::new();
    for req in &design.spec {
        let mine = |f: &&Fact| {
            f.at.as_ref() == Some(&req.at) && f.subject.as_ref() == Some(&req.subject) && f.severity != Severity::Note
        };
        let unresolved: Vec<&Fact> =
            facts.iter().filter(mine).filter(|f| UNRESOLVED.contains(&f.code.as_str())).collect();
        let mut affects = vec![req.at.clone()];
        affects.extend(req.trace.iter().cloned());
        for (property, field, stage, checker, blockers) in plan(&req.body) {
            if field.is_some_and(|f| !given(req, f)) {
                continue;
            }
            let blocked = unresolved
                .first()
                .copied()
                .or_else(|| facts.iter().filter(mine).find(|f| blockers.contains(&f.code.as_str())));
            let (stage, reason) = match blocked {
                Some(f) => ("spec".to_string(), format!("not judged: {}", f.message)),
                None => (stage.to_string(), format!("judged at {stage} by {checker}; check runs before placement")),
            };
            out.push(Verdict {
                req: req.id.clone(),
                property: property.to_string(),
                status: Status::NotChecked,
                stage,
                checker: None,
                evidence: Vec::new(),
                affects: affects.clone(),
                reason,
            });
        }
    }
    out
}
