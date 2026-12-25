//! The canary (§34.4.2): one assertion rule that fires on every DRC run that read the rules, on the board's least
//! footprint reference, at warning, named for what KiCad does not check there:
//!
//! `pcbc canary: KiCad checks <k> of <n> physics requirements here (<g> are GAP[; Under not drawn: <REF>…]); <n-k>,
//! and part proving, ratings and circuit needs, are judged only by pcbc's Check [physics <sha12>]`
//!
//! - `<n>` counts the physics file's requirements, and `<k>` those KiCad's DRC holds whole under the written rules
//!   (`kicad_holds`): what it holds of the requirement (`pcbc_check::drc_holds`) has its number derived, and pcbc
//!   judges nothing else of it but an Under whose rule area KiCad has;
//! - `<g>` counts the GAP fields of the physics file;
//! - the bracketed list names each `Under` region whose rule area is missing or off the part's pose (`crate::under`);
//! - `<sha12>` is the first 12 hex digits of the physics closure (`pcbc_check::closure`), so a rules file written from
//!   other physics shows its age in every DRC report.
//!
//! A DRC report whose violations hold no rule named with `PREFIX` did not read the rules (`verify.rules_dropped`).

use crate::under::Area;
use crate::verify::Spec;
use pcbc_kicad::dru::Rule;
use pcbc_model::{Property, ReqBody, Requirement, Subject, Verdict};

/// What every canary's name starts with, and what verify's detection matches.
pub const PREFIX: &str = "pcbc canary:";

/// The canary's counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canary {
    pub requirements: usize,
    pub checked: usize,
    pub gaps: usize,
    /// The parts whose `Under` region KiCad cannot check: no rule area at the pose.
    pub not_drawn: Vec<String>,
    /// The physics closure's first 12 hex digits.
    pub closure: String,
}

/// Whether KiCad's DRC holds a requirement whole under the written rules: each property it holds of it
/// (`pcbc_check::drc_holds`) has its rule, and pcbc's verdicts on it are only an Under region whose rule area is at the
/// pose or the statement verdict of a requirement pcbc judges nothing of. A net's or rail's clearance has its rule when
/// compile derived it from the voltage the requirement states (a class pair's rule, or the fab's floor, which the block
/// states as rules of its own); a KeepAway's separation when the judge's numbers hold its two nets apart. A Pair's or
/// Bus's length and skew, and an Isolation's spacing, are not counted.
fn kicad_holds(spec: &Spec, r: &Requirement, mine: &[&Verdict], areas: &[Area]) -> bool {
    let under = |v: &Verdict| v.property == Property::Under && areas.iter().any(|a| a.req == r.id && a.off.is_none());
    let derived = |net: &str, field: &str| {
        r.body.number(field).is_some()
            && spec.compiled.as_ref().is_some_and(|c| pcbc_compile::clearance_limits(net, c).0.iter().any(|e| e.limit.is_some()))
    };
    let held = pcbc_check::drc_holds(&r.body);
    let has_rule = |p: &Property| match (p, &r.body, &r.subject) {
        (Property::Clearance, ReqBody::NetReq { .. }, Subject::Net { net }) => derived(net, "volts"),
        (Property::Clearance, ReqBody::Rail { .. }, Subject::Rail { net }) => derived(net, "nominal"),
        (Property::Separation, ReqBody::KeepAway { .. }, Subject::NetToNet { victim, aggressor }) => spec
            .numbers
            .keep_aways()
            .iter()
            .any(|(a, b, _, _)| (a == victim && b == aggressor) || (a == aggressor && b == victim)),
        _ => false,
    };
    (!held.is_empty() || mine.iter().any(|v| under(v)))
        && held.iter().all(has_rule)
        && mine.iter().all(|v| v.property == Property::Statement || under(v))
}

impl Canary {
    /// The canary of a compiled physics file, with its Under regions' areas on the board.
    pub fn of(spec: &Spec, areas: &[Area]) -> Canary {
        let reqs = &spec.design.spec;
        let checked = reqs
            .iter()
            .filter(|r| {
                let mine: Vec<&Verdict> = spec.verdicts.iter().filter(|v| v.req == r.id).collect();
                kicad_holds(spec, r, &mine, areas)
            })
            .count();
        let mut not_drawn: Vec<String> = areas.iter().filter(|a| a.off.is_some()).map(|a| a.reference.clone()).collect();
        not_drawn.sort();
        not_drawn.dedup();
        Canary {
            requirements: reqs.len(),
            checked,
            gaps: spec.loaded.gaps.len(),
            not_drawn,
            closure: pcbc_check::closure::closure(&spec.loaded, &spec.library).short().to_string(),
        }
    }

    /// The rule's name: what KiCad prints in every report.
    pub fn name(&self) -> String {
        let under = if self.not_drawn.is_empty() { String::new() } else { format!("; Under not drawn: {}", self.not_drawn.join(", ")) };
        format!(
            "{PREFIX} KiCad checks {} of {} physics requirements here ({} are GAP{under}); {}, and part proving, ratings and circuit needs, are judged only by pcbc's Check [physics {}]",
            self.checked,
            self.requirements,
            self.gaps,
            self.requirements - self.checked,
            self.closure
        )
    }

    /// The rule: an assertion that always fails on the footprint `reference`, at warning.
    pub fn rule(&self, reference: &str) -> Rule {
        let r = reference.replace('\'', "");
        Rule {
            name: self.name(),
            constraint: format!("assertion \"A.Reference != '{r}'\""),
            layer: None,
            condition: format!("A.Type == 'Footprint' && A.Reference == '{r}'"),
            source: "the canary: KiCad reports it on every run that read this file".into(),
            severity: Some("warning".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name as §34.4.2 writes it, with and without regions not drawn.
    #[test]
    fn the_canary_names_what_kicad_does_not_check() {
        let c = Canary { requirements: 16, checked: 8, gaps: 0, not_drawn: vec![], closure: "0123456789ab".into() };
        assert_eq!(
            c.name(),
            "pcbc canary: KiCad checks 8 of 16 physics requirements here (0 are GAP); 8, and part proving, ratings and circuit needs, are judged only by pcbc's Check [physics 0123456789ab]"
        );
        let c = Canary { checked: 7, gaps: 3, not_drawn: vec!["U1".into()], ..c };
        assert_eq!(
            c.name(),
            "pcbc canary: KiCad checks 7 of 16 physics requirements here (3 are GAP; Under not drawn: U1); 9, and part proving, ratings and circuit needs, are judged only by pcbc's Check [physics 0123456789ab]"
        );
        assert!(c.name().starts_with(PREFIX));
        assert_eq!(c.rule("C1").severity.as_deref(), Some("warning"));
    }
}
