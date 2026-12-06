//! `limits.md` (docs/rust-architecture.md §25.12, §32.9): what the physics file compiles to, written into the model's project by
//! `pcbc compile --write-rules` beside the Project-variant `.kicad_dru`. It states numbers and their sources, never what
//! to do: the fab profile's limits, every requirement with its numbers, the clearance each pair of net classes needs,
//! each link's width per layer, each pair line's width and gap, and the pair's candidate geometries. A number compile does not derive is stated with
//! what it lacks. The file is build output: its banner says so, and verify never reads it.

use crate::verify::Spec;
use pcbc_model::compiled::Outcome;
use std::fmt::Write;

/// The banner every file pcbc writes into a model's project carries.
pub const BANNER: &str = "BUILD OUTPUT: written by `pcbc compile --write-rules` from the physics file; edit the physics file, never this file.";

fn outcome(o: &Outcome) -> String {
    match o {
        Outcome::Derived(d) => format!("{} {} ({})", (d.value * 1e6).round() / 1e6, d.unit.symbol(), d.formula),
        Outcome::NotDerived { missing, reason } => {
            if missing.is_empty() {
                format!("not derived: {reason}")
            } else {
                format!("not derived ({}): {reason}", missing.join(", "))
            }
        }
    }
}

fn source(s: &pcbc_model::Source) -> String {
    match s {
        pcbc_model::Source::Written { cite } => cite.clone().unwrap_or_else(|| "written, no source".into()),
        pcbc_model::Source::Fab { profile, cite } => format!("fab {profile}: {cite}"),
        pcbc_model::Source::Owner { cite } => format!("owner: {cite}"),
    }
}

/// The text of `limits.md` for a loaded, compiled physics file.
pub fn markdown(spec: &Spec) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "<!-- {BANNER} -->\n");
    let Some(b) = &spec.design.board else {
        let _ = writeln!(s, "# Limits\n\nThe physics file has no Board(): nothing is compiled.");
        return s;
    };
    let fab = &b.fab;
    let _ = writeln!(s, "# Limits: {}\n", fab.name);
    let _ = writeln!(s, "## Fab profile {} ({})\n", fab.name, fab.manufacturer);
    let _ = writeln!(s, "| Limit | mm | Source |\n|---|---|---|");
    let limits: Vec<(String, pcbc_model::Num)> = serde_json::to_value(&fab.limits)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?)))
        .collect();
    for (name, n) in limits {
        let _ = writeln!(s, "| {name} | {} | {} |", n.value, source(&n.source).replace('|', "/"));
    }
    let _ = writeln!(s, "\n## Requirements\n");
    let _ = writeln!(s, "| Requirement | Numbers | Source |\n|---|---|---|");
    for r in pcbc_model::merged(&spec.design.spec) {
        let nums: Vec<String> = r.body.numbers().iter().map(|(f, n)| format!("{f} = {} {}", n.value, n.unit.symbol())).collect();
        let _ = writeln!(s, "| {} | {} | {} |", r.id, nums.join(", "), r.cite.clone().unwrap_or_default().replace('|', "/"));
    }
    let Some(c) = &spec.compiled else {
        let _ = writeln!(s, "\nThe physics file did not compile: no derived limit.");
        return s;
    };
    let _ = writeln!(s, "\n## Clearance between net classes\n");
    let _ = writeln!(s, "| Nets | Nets | Outer copper | Inner copper |\n|---|---|---|---|");
    for cl in &c.clearances {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} |",
            cl.a.join(", "),
            cl.b.join(", "),
            outcome(&cl.external),
            cl.internal.as_ref().map_or("no inner copper".to_string(), outcome)
        );
    }
    let _ = writeln!(s, "\n## Widths of each link\n");
    let _ = writeln!(s, "| Path | Link | Layer | Width |\n|---|---|---|---|");
    for p in &c.paths {
        for l in &p.links {
            for w in &l.layers {
                let width = w.width.as_ref().or(w.current.as_ref()).or(w.impedance.as_ref()).map_or("no width asked".to_string(), outcome);
                let _ = writeln!(s, "| {} | {} → {} | {} | {width} |", p.req, l.from, l.to, w.layer);
            }
        }
    }
    let _ = writeln!(s, "\n## Lines of a set impedance\n");
    let _ = writeln!(s, "| Requirement | Layer | Structure | Z ohm | Width | Gap mm | Band mm |\n|---|---|---|---|---|---|---|");
    for l in &c.lines {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} | {} |",
            l.req,
            l.layer,
            l.structure,
            l.z_target,
            outcome(&l.width),
            l.gap_mm.map_or("not written".to_string(), |g| g.to_string()),
            l.band.map_or("none".to_string(), |(a, b)| format!("{a:.4}-{b:.4}"))
        );
    }
    let candidates: Vec<_> = c.lines.iter().flat_map(|l| l.candidates.iter().map(move |x| (l, x))).collect();
    if !candidates.is_empty() {
        let _ = writeln!(s, "\n## Pair candidates\n");
        let _ = writeln!(s, "Each draws the pair's impedance inside its structure's validity, with its interval in the band.\n");
        let _ = writeln!(s, "| Requirement | Layer | Structure | Width mm | Gap mm | Side gap mm | Z ohm | Interval ohm | Band mm | Validity |\n|---|---|---|---|---|---|---|---|---|---|");
        for (l, x) in candidates {
            let _ = writeln!(
                s,
                "| {} | {} | {} | {} | {} | {} | {} | {}-{} | {} | {} |",
                l.req,
                l.layer,
                x.structure,
                x.w_mm,
                x.gap_mm,
                x.side_mm.map_or("none".to_string(), |g| g.to_string()),
                x.z_ohm,
                x.interval.0,
                x.interval.1,
                x.band.map_or("outside the validity".to_string(), |(a, b)| format!("{a:.4}-{b:.4}")),
                x.validity
            );
        }
    }
    s
}
