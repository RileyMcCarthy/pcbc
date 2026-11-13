//! The commit gate (docs/rust-architecture.md §25.10 `--baseline`): the regression rules on hand-made verdicts and
//! facts, each answer by hand, and a baseline file on a corpus board.

use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Keep, Measure, Property, Stage, Status, Unit, Verdict};
use pcbc_verify::baseline::compare;
use pcbc_verify::{Baseline, Judged, Options};
use std::path::{Path, PathBuf};

fn verdict(req: &str, property: Property, status: Status, evidence: Vec<Measure>) -> Verdict {
    Verdict { req: req.into(), property, status, stage: Stage::Verify, checker: None, evidence, affects: Vec::new(), reason: String::new() }
}

fn measure(name: &str, value: f64, limit: f64, keep: Keep) -> Measure {
    Measure::new(name, Some(Quantity { value, unit: Unit::Mm }), Some(Quantity { value: limit, unit: Unit::Mm })).keeps(keep)
}

fn codes(facts: &[Fact]) -> Vec<(String, Vec<String>)> {
    facts.iter().map(|f| (f.code.clone(), f.items.clone())).collect()
}

fn one(code: &str, items: &[&str]) -> Vec<(String, Vec<String>)> {
    vec![(code.to_string(), items.iter().map(|s| s.to_string()).collect())]
}

const SPAN: &str = "NetReq(SW)";

/// `pass_to_fail_is_a_regression`: the span passed and fails now.
#[test]
fn pass_to_fail_is_a_regression() {
    let then = [verdict(SPAN, Property::Span, Status::Pass, vec![measure("span", 5.647, 6.0, Keep::AtMost)])];
    let now = [verdict(SPAN, Property::Span, Status::Fail, vec![measure("span", 6.5, 6.0, Keep::AtMost)])];
    let f = compare(&then, &[], &now, &[]);
    assert_eq!(codes(&f), one("baseline.regression", &[SPAN, "span"]));
    assert!(f[0].is_error() && f[0].req.as_deref() == Some(SPAN));
}

/// `checked_to_unchecked_is_a_regression`: a pass or a fail that is not checked now regresses; not checked to not
/// checked is nothing.
#[test]
fn checked_to_unchecked_is_a_regression() {
    for was in [Status::Pass, Status::Fail] {
        let then = [verdict(SPAN, Property::Span, was, vec![])];
        let now = [verdict(SPAN, Property::Span, Status::NotChecked, vec![])];
        assert_eq!(codes(&compare(&then, &[], &now, &[])), one("baseline.regression", &[SPAN, "span"]), "{was}");
    }
    let nc = [verdict(SPAN, Property::Span, Status::NotChecked, vec![])];
    assert!(compare(&nc, &[], &nc, &[]).is_empty());
}

/// `a_failing_number_that_grows_is_a_regression`: fail to fail is a regression when a measure moved further past its
/// limit on the side it keeps: a span 7.296 → 7.5 mm over 6 mm, a width 0.5 → 0.4 mm under 0.78 mm, an impedance
/// 95 → 80 ohm against 90 (5 off, now 10). Nearer is an improvement; an equal value is nothing; a passing measure of
/// a failing verdict that grows within its limit is nothing.
#[test]
fn a_failing_number_that_grows_is_a_regression() {
    let case = |keep: Keep, limit: f64, a: f64, b: f64| {
        let then = [verdict(SPAN, Property::Span, Status::Fail, vec![measure("m", a, limit, keep)])];
        let now = [verdict(SPAN, Property::Span, Status::Fail, vec![measure("m", b, limit, keep)])];
        compare(&then, &[], &now, &[]).into_iter().map(|f| f.code).collect::<Vec<_>>()
    };
    assert_eq!(case(Keep::AtMost, 6.0, 7.296, 7.5), ["baseline.regression"]);
    assert_eq!(case(Keep::AtMost, 6.0, 7.5, 7.296), ["baseline.improved"]);
    assert_eq!(case(Keep::AtMost, 6.0, 7.296, 7.296), Vec::<String>::new());
    assert_eq!(case(Keep::AtMost, 6.0, 5.0, 5.5), Vec::<String>::new(), "a measure within its limit moved, the verdict fails elsewhere");
    assert_eq!(case(Keep::AtMost, 6.0, 5.0, 6.5), ["baseline.regression"], "a measure crossed its limit");
    assert_eq!(case(Keep::AtLeast, 0.78, 0.5, 0.4), ["baseline.regression"]);
    assert_eq!(case(Keep::AtLeast, 0.78, 0.4, 0.5), ["baseline.improved"]);
    assert_eq!(case(Keep::Near, 90.0, 95.0, 80.0), ["baseline.regression"]);
    assert_eq!(case(Keep::Near, 90.0, 80.0, 95.0), ["baseline.improved"]);
    let then = [verdict(SPAN, Property::Span, Status::Fail, vec![measure("m", 7.296, 6.0, Keep::AtMost)])];
    let now = [verdict(SPAN, Property::Span, Status::Fail, vec![measure("m", 7.5, 6.0, Keep::AtMost)])];
    let f = &compare(&then, &[], &now, &[])[0];
    assert_eq!((f.numbers["then"].value, f.numbers["now"].value), (7.296, 7.5));
}

fn fact(code: &str, items: &[&str]) -> Fact {
    Fact::error(code, "m").items(items.iter().map(|s| s.to_string()))
}

/// `a_new_error_fact_is_a_regression`: an error fact the baseline does not have, keyed by code, subject and items,
/// counted (a second one of a key is new); warnings and notes never are; its places carry over.
#[test]
fn a_new_error_fact_is_a_regression() {
    let mut f = fact("judge.clearance", &["U1.1", "a1b2"]);
    f.places.push(pcbc_model::Place { file: "b.kicad_pcb".into(), item: "Footprint U1 pad 1".into(), uuid: None, layer: None, at_mm: None, line: Some(9) });
    let r = compare(&[], &[], &[], std::slice::from_ref(&f));
    assert_eq!(codes(&r), one("baseline.regression", &["U1.1", "a1b2"]));
    assert_eq!(r[0].places, f.places);
    assert!(compare(&[], &[f.clone()], &[], &[f.clone()]).is_empty());
    assert_eq!(compare(&[], &[f.clone()], &[], &[f.clone(), f.clone()]).len(), 1);
    // Counted: two at the baseline and three now is one new.
    assert_eq!(compare(&[], &[f.clone(), f.clone()], &[], &[f.clone(), f.clone(), f.clone()]).len(), 1);
    assert!(compare(&[], &[], &[], &[Fact::warning("judge.width", "m")]).is_empty());
    // A fact gone is an improvement.
    assert_eq!(codes(&compare(&[], &[f.clone()], &[], &[])), one("baseline.improved", &["U1.1", "a1b2"]));
}

/// `a_fact_that_only_moves_is_not_new`: the same finding at another position (its message and an item's coordinates
/// differ) is the same key.
#[test]
fn a_fact_that_only_moves_is_not_new() {
    let then = Fact::error("judge.edge", "0.25 mm from the edge at (100.0, 100.0)").items(["zone 1 at (100.0, 100.0)"]);
    let now = Fact::error("judge.edge", "0.25 mm from the edge at (101.5, 99.0)").items(["zone 1 at (101.5, 99.0)"]);
    assert!(compare(&[], std::slice::from_ref(&then), &[], &[now]).is_empty());
    let other = Fact::error("judge.edge", "m").items(["zone 2 at (101.5, 99.0)"]);
    assert_eq!(compare(&[], &[then], &[], &[other]).iter().filter(|f| f.code == "baseline.regression").count(), 1);
    // The judge names a leg by the chain the normalisation made, which another width elsewhere changes; the segment
    // it stands on (its place's uuid) is the identity.
    let on = |items: [&str; 2], uuid: &str| {
        let mut f = Fact::error("judge.entry", "m").items(items);
        f.places.push(pcbc_model::Place { file: "b.kicad_pcb".into(), item: "Segment".into(), uuid: Some(uuid.into()), layer: None, at_mm: None, line: Some(3) });
        f
    };
    assert!(compare(&[], &[on(["68084ba5 leg 3", "C_OUT2.1"], "s1")], &[], &[on(["bafb904f leg 1", "C_OUT2.1"], "s1")]).is_empty());
    assert_eq!(compare(&[], &[on(["68084ba5 leg 3", "C_OUT2.1"], "s1")], &[], &[on(["68084ba5 leg 3", "C_OUT2.1"], "s2")]).iter().filter(|f| f.code == "baseline.regression").count(), 1);
}

/// `a_removed_requirement_is_a_warning`, and a requirement new since the baseline that fails is a warning, not a
/// regression.
#[test]
fn a_removed_requirement_is_a_warning() {
    let then = [verdict(SPAN, Property::Span, Status::Pass, vec![])];
    let r = compare(&then, &[], &[], &[]);
    assert_eq!(codes(&r), one("baseline.requirement_removed", &[SPAN]));
    assert_eq!(r[0].severity, pcbc_model::Severity::Warning);
    let now = [verdict(SPAN, Property::Span, Status::Fail, vec![])];
    let r = compare(&[], &[], &now, &[]);
    assert_eq!(codes(&r), one("baseline.new_requirement_fails", &[SPAN, "span"]));
    assert_eq!(r[0].severity, pcbc_model::Severity::Warning);
    // A new requirement that passes, or is not checked, is nothing.
    for s in [Status::Pass, Status::NotChecked] {
        assert!(compare(&[], &[], &[verdict(SPAN, Property::Span, s, vec![])], &[]).is_empty(), "{s}");
    }
}

/// `an_improvement_is_reported`: fail or not checked to pass.
#[test]
fn an_improvement_is_reported() {
    for was in [Status::Fail, Status::NotChecked] {
        let then = [verdict(SPAN, Property::Span, was, vec![])];
        let now = [verdict(SPAN, Property::Span, Status::Pass, vec![])];
        let r = compare(&then, &[], &now, &[]);
        assert_eq!(codes(&r), one("baseline.improved", &[SPAN, "span"]));
        assert_eq!(r[0].severity, pcbc_model::Severity::Note);
    }
}

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

fn opts(baseline: Option<Baseline>, build: &str) -> Options {
    Options { keep_run: None, version: "0.1.0".into(), build: build.into(), baseline }
}

/// A baseline file: a corpus board against its own record has no regression and no improvement; against the record
/// of another build, `baseline.other_build`; a file that is no record is `baseline.unavailable`, an error.
#[test]
fn a_baseline_file_is_compared_and_another_build_is_named() {
    let ws = pcbc_ext::Workspace::new("baseline-file").unwrap();
    let spec = corpus().join("buck.gate.star");
    let project = corpus().join("buck/limits-r1");
    let first = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(None, "test"));
    ws.write("fast.json", pcbc_verify::record::json_text(&first.doc).as_bytes()).unwrap();
    let file = ws.path().join("fast.json");
    let same = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(file.clone())), "test"));
    assert!(same.facts.iter().all(|f| !f.code.starts_with("baseline.")), "{:#?}", same.facts.iter().filter(|f| f.code.starts_with("baseline.")).collect::<Vec<_>>());
    assert_eq!(same.doc["baseline"]["stamp"], first.doc["stamp"]["sha"]);
    assert_eq!(same.doc["stamp"]["options"]["baseline"], format!("file {}", file.display()));
    let other = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(file)), "another"));
    let named: Vec<&Fact> = other.facts.iter().filter(|f| f.code == "baseline.other_build").collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].items, ["build"]);
    ws.write("bad.json", b"{\"schema\": \"x\"}").unwrap();
    let bad = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(ws.path().join("bad.json"))), "test"));
    assert!(bad.facts.iter().any(|f| f.code == "baseline.unavailable" && f.is_error()));
    assert!(!bad.ok);
}

/// A revision outside any repository is `baseline.unavailable`.
#[test]
fn a_revision_with_no_repository_is_unavailable() {
    let ws = pcbc_ext::Workspace::new("baseline-norepo").unwrap();
    for name in ["buck.gate.star", "buck_spec.star", "h2h_2026_11.star"] {
        ws.write(name, &std::fs::read(corpus().join(name)).unwrap()).unwrap();
    }
    let v = pcbc_verify::verify(&ws.path().join("buck.gate.star"), &corpus().join("buck/limits-r1"), Judged::Fast, &opts(Some(Baseline::Rev("HEAD".into())), "test"));
    let u: Vec<&Fact> = v.facts.iter().filter(|f| f.code == "baseline.unavailable").collect();
    assert_eq!(u.len(), 1, "{:#?}", v.facts.iter().filter(|f| f.code.starts_with("baseline")).collect::<Vec<_>>());
    assert_eq!(v.doc["baseline"]["available"], false);
}
