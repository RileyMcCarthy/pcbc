//! The compiled `.kicad_dru` (§25.9.3), in the order KiCad reads it (the last matching rule wins between rules of one
//! constraint): the canary first, then the fab's rules (placement's: edge, silk, courtyards, holes, pads of two
//! parts), then the net rules (clearance per class pair and side, keep-aways, angles, dangling vias, the via's holes),
//! then, in the arbiter's run only, the rules on pcbc's link groups (layers, vias, length). No width rule goes on a
//! model's link: V4 holds each piece of a link to the width its current needs with the plane under that piece and
//! passes its necks (§25.8 V4), which no group-wide minimum states.
//!
//! Two variants: `RulesFor::Project` needs no group and is what `pcbc compile --write-rules` writes into the model's
//! project; `RulesFor::Run` adds the group rules for the groups the run copy holds. Drift compares a project's file with
//! the Project variant, rule by rule as (constraint, layer, condition, severity), so names and comments do not matter.

use pcbc_kicad::dru::{dru_text, Rule};
use pcbc_kicad::{Dec, Sexp};
use pcbc_model::Fact;
use std::collections::BTreeSet;

/// Which rules file.
#[derive(Clone, Copy, Debug)]
pub enum RulesFor<'a> {
    /// The rules that need no group: what the model's project holds.
    Project,
    /// The Project rules and the rules on the run copy's groups (their names).
    Run(&'a BTreeSet<String>),
}

/// The banner of every compiled rules file.
pub const BANNER: &str = "BUILD OUTPUT: written by pcbc from board.star and the fab profile; an edit here changes only what KiCad's \
editor shows, never what judges the board (pcbc verify replaces this file whole in its own copy)";

/// The compiled rules. `canary` is a reference on the board (the canary's footprint); `kicad` gives the board's own
/// spelling of a net.
pub fn compiled(spec: &crate::full::Spec, canary: &str, kicad: &dyn Fn(&str) -> String, which: RulesFor<'_>) -> Vec<Rule> {
    let mut out = vec![Rule::canary(canary)];
    out.extend(pcbc_place::placement_rules(&spec.design));
    out.extend(pads_of_one_part(spec, kicad));
    out.extend(pcbc_judge::dru::net_rules(&spec.numbers, kicad));
    if let RulesFor::Run(groups) = which {
        out.extend(pcbc_judge::dru::group_rules(&spec.numbers, &|g| groups.contains(g)));
    }
    out
}

/// Pads of one part on two nets at IPC-2221C Table 6-1's component-lead spacing for the voltage between those nets
/// (compile's `part.pin_spacing` numbers, §25.8 V2), one rule per net pair. They follow placement's rule for a part's
/// own pads (no fab number, 0 mm), and KiCad's last matching rule wins, so a net pair with a derived spacing is held to
/// it and KiCad's DRC flags the pads compile does.
pub fn pads_of_one_part(spec: &crate::full::Spec, kicad: &dyn Fn(&str) -> String) -> Vec<Rule> {
    let Some(c) = &spec.compiled else { return Vec::new() };
    let mut pairs: std::collections::BTreeMap<(String, String), &pcbc_model::compiled::Derived> = std::collections::BTreeMap::new();
    for p in &c.pin_spacing {
        for (a, b, d) in &p.net_pairs {
            let key = if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
            let e = pairs.entry(key).or_insert(d);
            if d.value > e.value {
                *e = d;
            }
        }
    }
    pairs
        .into_iter()
        .filter(|(_, d)| d.value > 0.0)
        .map(|((a, b), d)| {
            let (ka, kb) = (kicad(&a), kicad(&b));
            Rule {
                name: format!("pads_of_one_part:{a}:{b}"),
                constraint: format!("clearance (min {}mm)", d.value),
                layer: None,
                condition: format!(
                    "A.Type == 'Pad' && B.Type == 'Pad' && A.Reference == B.Reference && ((A.NetName == '{ka}' && B.NetName == '{kb}') || (A.NetName == '{kb}' && B.NetName == '{ka}'))"
                ),
                source: d.formula.clone(),
                severity: None,
            }
        })
        .collect()
}

/// The file's text, with its banner.
pub fn text(rules: &[Rule]) -> String {
    dru_text(BANNER, rules)
}

/// One rule as drift compares it: (constraint, layer, condition, severity), each in a normal form.
pub type Tuple = (String, String, String, String);

/// A word of a rule, normalised: a length (`0.20mm`) as its exact decimal (`0.2mm`).
fn word(s: &str) -> String {
    for unit in ["mm", "mil", "um", "deg"] {
        if let Some(v) = s.strip_suffix(unit) {
            if let Ok(d) = Dec::parse(v) {
                return format!("{d}{unit}");
            }
        }
    }
    match Dec::parse(s) {
        Ok(d) => d.to_string(),
        Err(_) => s.to_string(),
    }
}

fn flat(e: &Sexp) -> String {
    match e {
        Sexp::List(items) => format!("({})", items.iter().map(flat).collect::<Vec<_>>().join(" ")),
        Sexp::Atom(a) => word(a),
        Sexp::Str(s) => format!("{s:?}"),
    }
}

/// Every rule of a `.kicad_dru`, as tuples; `Err` when the text is not a rules file.
pub fn tuples(text: &str) -> Result<BTreeSet<Tuple>, String> {
    let body: String = text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
    let tree = pcbc_kicad::parse(&format!("(rules\n{body}\n)")).map_err(|e| e.to_string())?;
    let mut out = BTreeSet::new();
    for r in tree.children("rule") {
        let one = |head: &str| -> String {
            r.children(head).map(|c| c.items()[1..].iter().map(flat).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" ")
        };
        let severity = match one("severity") {
            s if s.is_empty() => "error".to_string(),
            s => s,
        };
        out.insert((one("constraint"), one("layer"), r.child("condition").and_then(|c| c.arg(0)).unwrap_or_default().to_string(), severity));
    }
    Ok(out)
}

fn show(t: &Tuple) -> String {
    let mut s = format!("(constraint {})", t.0);
    if !t.1.is_empty() {
        s.push_str(&format!(" (layer {})", t.1));
    }
    if !t.2.is_empty() {
        s.push_str(&format!(" (condition {:?})", t.2));
    }
    format!("{s} (severity {})", t.3)
}

/// `arbiter.rules_differ` when the project's rules file (None: it has none) differs from the Project variant: the rules
/// only in the project, the rules only compiled, and those whose severity alone changed.
pub fn drift(project: Option<&str>, compiled: &str, file: &str) -> Option<Fact> {
    let ours = tuples(compiled).expect("pcbc's own rules parse");
    let Some(text) = project else {
        return Some(Fact::warning(
            "arbiter.rules_differ",
            format!("the project has no {file}; pcbc compiles {} rules for it (the arbiter's copy writes them)", ours.len()),
        ));
    };
    let theirs = match tuples(text) {
        Ok(t) => t,
        Err(e) => {
            return Some(Fact::warning(
                "arbiter.rules_differ",
                format!("{file} is not a rules file KiCad reads ({e}); KiCad's editor drops it whole, and the arbiter's copy replaces it"),
            ))
        }
    };
    if theirs == ours {
        return None;
    }
    let key = |t: &Tuple| (t.0.clone(), t.1.clone(), t.2.clone());
    let ours_keys: BTreeSet<_> = ours.iter().map(key).collect();
    let theirs_keys: BTreeSet<_> = theirs.iter().map(key).collect();
    let severity: Vec<String> = theirs
        .iter()
        .filter(|t| ours_keys.contains(&key(t)) && !ours.contains(*t))
        .map(|t| {
            let c = ours.iter().find(|o| key(o) == key(t)).expect("a matching rule");
            format!("{} at {} (compiled {})", show(t), t.3, c.3)
        })
        .collect();
    let only_project: Vec<String> = theirs.iter().filter(|t| !ours_keys.contains(&key(t))).map(show).collect();
    let only_compiled: Vec<String> = ours.iter().filter(|t| !theirs_keys.contains(&key(t))).map(show).collect();
    let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join("; ") };
    Some(
        Fact::warning(
            "arbiter.rules_differ",
            format!(
                "{file} differs from the rules pcbc compiles: {} only in the project: {}; {} only compiled: {}; {} with another severity: {}",
                only_project.len(),
                list(&only_project),
                only_compiled.len(),
                list(&only_compiled),
                severity.len(),
                list(&severity)
            ),
        )
        .items([file.to_string()]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rules_file_reads_as_tuples_whatever_its_names_and_comments() {
        let a = "(version 1)\n# one\n(rule \"x\"\n\t(constraint clearance (min 0.20mm))\n\t(condition \"A.NetName == 'SW'\"))\n";
        let b = "(version 1)\n(rule y (severity error) (constraint clearance (min 0.2mm)) (condition \"A.NetName == 'SW'\"))\n";
        assert_eq!(tuples(a).unwrap(), tuples(b).unwrap());
        let c = "(version 1)\n(rule y (severity warning) (constraint clearance (min 0.2mm)) (condition \"A.NetName == 'SW'\"))\n";
        assert_ne!(tuples(a).unwrap(), tuples(c).unwrap());
        assert!(drift(Some(a), b, "x.kicad_dru").is_none());
        let f = drift(Some(c), a, "x.kicad_dru").unwrap();
        assert!(f.message.contains("1 with another severity"), "{}", f.message);
        assert!(f.message.contains("at warning (compiled error)"), "{}", f.message);
    }
}
