//! A `.kicad_dru` (KiCad's custom design rules) written from rules a stage chose: each rule's constraint, its minimum
//! and the condition it holds under, with the citation it comes from as a comment above it. KiCad's own rule (the last
//! matching rule wins) decides between overlapping ones, so the writer keeps the order it is given.

/// One rule.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub name: String,
    /// KiCad's constraint keyword (`edge_clearance`, `silk_clearance`, `courtyard_clearance`, `hole_clearance`,
    /// `hole_to_hole`, `clearance`).
    pub constraint: String,
    pub min_mm: f64,
    /// A KiCad rule condition, or empty for every item.
    pub condition: String,
    /// Where the number comes from.
    pub source: String,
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
        out.push_str(&format!("(rule \"{}\"\n\t(constraint {} (min {}mm))", r.name, r.constraint, crate::sheet::num(r.min_mm)));
        if !r.condition.is_empty() {
            out.push_str(&format!("\n\t(condition \"{}\")", r.condition.replace('"', "\\\"")));
        }
        out.push_str(")\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_written_with_its_source_above_it() {
        let t = dru_text(
            "pcbc place",
            &[Rule {
                name: "edge".into(),
                constraint: "edge_clearance".into(),
                min_mm: 0.2,
                condition: String::new(),
                source: "JLC".into(),
            }],
        );
        assert_eq!(t, "(version 1)\n# pcbc place\n\n# JLC\n(rule \"edge\"\n\t(constraint edge_clearance (min 0.2mm)))\n");
    }
}
