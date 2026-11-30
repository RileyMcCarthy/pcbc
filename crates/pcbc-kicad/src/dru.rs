//! A `.kicad_dru` (KiCad's custom design rules) written from rules a stage chose: each rule's constraint, its minimum
//! and the condition it holds under, with the citation it comes from as a comment above it. KiCad's own rule (the last
//! matching rule wins) decides between overlapping ones, so the writer keeps the order it is given.

/// One rule.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub name: String,
    /// KiCad's constraint as written inside `(constraint …)`: the keyword and its arguments (`clearance (min 0.2mm)`,
    /// `track_width (min 0.4mm) (max 0.5mm)`, `assertion "A.Layer == 'F.Cu'"`, `via_count (max 2)`, `via_dangling`).
    pub constraint: String,
    /// `outer`, `inner`, or a layer's name: the rule's `(layer …)`; None for every layer.
    pub layer: Option<String>,
    /// A KiCad rule condition, or empty for every item.
    pub condition: String,
    /// Where the number comes from.
    pub source: String,
    /// `(severity …)`; None: KiCad's default for a rule, an error (docs/kicad-kat.md 10).
    pub severity: Option<String>,
}

impl Rule {
    /// A rule with a minimum, mm (`(constraint KEYWORD (min Xmm))`).
    pub fn min(name: &str, keyword: &str, mm: f64, condition: &str, source: impl Into<String>) -> Rule {
        Rule {
            name: name.into(),
            constraint: format!("{keyword} (min {}mm)", crate::sheet::num(mm)),
            layer: None,
            condition: condition.into(),
            source: source.into(),
            severity: None,
        }
    }

    /// The canary: one assertion that always fails on one footprint, at warning, so a run whose report lacks it knows
    /// KiCad dropped the file (KiCad 10.0.6 drops a whole `.kicad_dru` it cannot parse, silently: measured 2026-11-07
    /// with an unknown constraint, `track_angle`; audit R5).
    pub fn canary(reference: &str) -> Rule {
        let r = reference.replace('\'', "");
        Rule {
            name: CANARY.into(),
            constraint: format!("assertion \"A.Reference != '{r}'\""),
            layer: None,
            condition: format!("A.Type == 'Footprint' && A.Reference == '{r}'"),
            source: "the canary: KiCad reports it on every run that read this file".into(),
            severity: Some("warning".into()),
        }
    }
}

/// The canary rule's name.
pub const CANARY: &str = "pcbc_canary";

/// A length as a rule writes it: mm, at most six decimals.
pub fn mm(v: f64) -> String {
    format!("{}mm", crate::sheet::num(v))
}

/// The file's text.
pub fn dru_text(header: &str, rules: &[Rule]) -> String {
    let mut out = String::from("(version 1)\n");
    for l in header.lines() {
        out.push_str(&format!("# {l}\n"));
    }
    for r in rules {
        out.push('\n');
        for l in r.source.lines() {
            out.push_str(&format!("# {l}\n"));
        }
        out.push_str(&rule_text(r));
    }
    out
}

/// A string as the rules file quotes it: a double quote escaped (a backslash stays as written, so a condition's `\'`
/// reaches KiCad's expression parser).
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

/// One rule's text, ending in a newline: its name, severity, constraint, layer and condition.
pub fn rule_text(r: &Rule) -> String {
    let mut out = format!("(rule {}", quoted(&r.name));
    if let Some(sev) = &r.severity {
        out.push_str(&format!("\n\t(severity {sev})"));
    }
    out.push_str(&format!("\n\t(constraint {})", r.constraint));
    if let Some(l) = &r.layer {
        let l = if l == "outer" || l == "inner" { l.clone() } else { format!("\"{l}\"") };
        out.push_str(&format!("\n\t(layer {l})"));
    }
    if !r.condition.is_empty() {
        out.push_str(&format!("\n\t(condition {})", quoted(&r.condition)));
    }
    out.push_str(")\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_written_with_its_source_above_it() {
        let t = dru_text(
            "pcbc place",
            &[Rule::min("edge", "edge_clearance", 0.2, "", "JLC")],
        );
        assert_eq!(t, "(version 1)\n# pcbc place\n\n# JLC\n(rule \"edge\"\n\t(constraint edge_clearance (min 0.2mm)))\n");
    }
}
