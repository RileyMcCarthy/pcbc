//! The commit gate (docs/rust-architecture.md §25.10 `--baseline`): the regression rules on hand-made verdicts and
//! facts, each answer by hand, and a baseline file on a corpus board.

use pcbc_model::num::Quantity;
use pcbc_model::{Fact, Keep, Measure, Property, Stage, Status, Subject, Unit, Verdict};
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
/// 95 → 110 ohm against 90 ±15 % (in the band 76.5–103.5, then 6.5 ohm out). Nearer is an improvement; an equal value is
/// nothing, whatever the side; a passing measure of a failing verdict that moves within its limit is nothing (the
/// impedance 95 → 80 ohm, both in the band). A target with no band (`near`) is worse farther from it.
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
    let band = Keep::Within { lo: 76.5, hi: 103.5 };
    assert_eq!(case(band, 90.0, 95.0, 80.0), Vec::<String>::new(), "both in the band");
    assert_eq!(case(band, 90.0, 95.0, 110.0), ["baseline.regression"]);
    assert_eq!(case(band, 90.0, 110.0, 72.0), ["baseline.improved"], "6.5 ohm out, then 4.5");
    assert_eq!(case(Keep::Near, 90.0, 95.0, 80.0), ["baseline.regression"]);
    assert_eq!(case(Keep::Near, 90.0, 80.0, 95.0), ["baseline.improved"]);
    for keep in [Keep::AtMost, Keep::AtLeast, band, Keep::Near] {
        for x in [5.0, 95.0, 110.0] {
            assert_eq!(case(keep, 90.0, x, x), Vec::<String>::new(), "{keep:?} {x}: an equal value is no change");
        }
    }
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

/// A fact's subject is part of its identity: the same code on the same items about another net is new.
#[test]
fn a_facts_subject_is_part_of_its_key() {
    let about = |net: &str| {
        let mut f = fact("judge.clearance", &["U1.1"]);
        f.subject = Some(Subject::Net { net: net.into() });
        f
    };
    assert!(compare(&[], &[about("5V")], &[], &[about("5V")]).is_empty());
    let r = compare(&[], &[about("5V")], &[], &[about("VIN")]);
    assert_eq!(r.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["baseline.regression", "baseline.improved"]);
    assert_eq!(r[0].subject, Some(Subject::Net { net: "VIN".into() }));
}

/// A fact on one zone's fill is keyed with its layer: the same zone's fill on B.Cu is not its fill on F.Cu.
#[test]
fn a_fill_on_another_layer_is_another_fact() {
    let on = |layer: &str| {
        let mut f = Fact::error("judge.sliver", "m").items([format!("fill of zone z1 on {layer}")]);
        f.places.push(pcbc_model::Place { file: "b.kicad_pcb".into(), item: "Zone GND z1".into(), uuid: Some("z1".into()), layer: Some(layer.into()), at_mm: None, line: Some(3) });
        f
    };
    assert!(compare(&[], &[on("F.Cu")], &[], &[on("F.Cu")]).is_empty());
    let r = compare(&[], &[on("F.Cu")], &[], &[on("B.Cu")]);
    assert_eq!(r.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["baseline.regression", "baseline.improved"]);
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

/// Not checked at the baseline and failing now is a warning, as a new requirement that fails is: the baseline never
/// judged it, so it is no regression; the failing verdict is in `open` either way.
#[test]
fn a_verdict_judged_for_the_first_time_that_fails_is_a_warning() {
    let then = [verdict(SPAN, Property::Span, Status::NotChecked, vec![])];
    let now = [verdict(SPAN, Property::Span, Status::Fail, vec![measure("span", 6.5, 6.0, Keep::AtMost)])];
    let r = compare(&then, &[], &now, &[]);
    assert_eq!(codes(&r), one("baseline.newly_judged_fails", &[SPAN, "span"]));
    assert_eq!(r[0].severity, pcbc_model::Severity::Warning);
    assert_eq!(r[0].req.as_deref(), Some(SPAN));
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

/// A baseline file: a corpus board against its own record has no regression and no improvement, and the gate passes;
/// against the record of another build, version or KiCad, `baseline.other_build`, one per field; a file that is no
/// record is `baseline.unavailable`, an error, and the gate fails closed. `--baseline X` is that file when it exists,
/// else the revision X.
#[test]
fn a_baseline_file_is_compared_and_another_build_is_named() {
    let ws = pcbc_ext::Workspace::new("baseline-file").unwrap();
    let spec = corpus().join("buck.gate-h2h.star");
    let project = corpus().join("buck/limits-r1");
    let first = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(None, "test"));
    ws.write("fast.json", pcbc_verify::record::json_text(&first.doc).as_bytes()).unwrap();
    let file = ws.path().join("fast.json");
    assert_eq!(Baseline::named(file.to_str().unwrap()), Baseline::File(file.clone()));
    assert_eq!(Baseline::named("HEAD~1"), Baseline::Rev("HEAD~1".into()));
    let same = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(file.clone())), "test"));
    assert!(same.facts.iter().all(|f| !f.code.starts_with("baseline.")), "{:#?}", same.facts.iter().filter(|f| f.code.starts_with("baseline.")).collect::<Vec<_>>());
    assert!(!same.ok && !same.fails(), "the board fails its spec, and nothing got worse");
    assert_eq!(same.doc["baseline"]["stamp"], first.doc["stamp"]["sha"]);
    assert_eq!(same.doc["baseline"]["mode"], "fast");
    assert_eq!(same.doc["stamp"]["options"]["baseline"], format!("file {}", file.display()));
    let other = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(file)), "another"));
    let named: Vec<&Fact> = other.facts.iter().filter(|f| f.code == "baseline.other_build").collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].items, ["build"]);
    let mut doc = first.doc.clone();
    doc["stamp"]["tools"] = serde_json::json!({ "kicad-cli": "9.0.7" });
    doc["stamp"]["pcbc_version"] = serde_json::json!("0.0.9");
    ws.write("tools.json", pcbc_verify::record::json_text(&doc).as_bytes()).unwrap();
    let tools = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(ws.path().join("tools.json"))), "test"));
    let named: Vec<&Vec<String>> = tools.facts.iter().filter(|f| f.code == "baseline.other_build").map(|f| &f.items).collect();
    assert_eq!(named, [&vec!["pcbc_version".to_string()], &vec!["tools".to_string()]]);
    ws.write("bad.json", b"{\"schema\": \"x\"}").unwrap();
    let bad = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::File(ws.path().join("bad.json"))), "test"));
    assert!(bad.facts.iter().any(|f| f.code == "baseline.unavailable" && f.is_error()));
    assert!(!bad.ok && bad.fails());
    assert_eq!(bad.doc["baseline"], serde_json::json!({ "against": format!("file {}", ws.path().join("bad.json").display()), "available": false, "commit": null, "mode": null, "stamp": null, "ok": null, "summary": null }));
}

/// A revision outside any repository is `baseline.unavailable`.
#[test]
fn a_revision_with_no_repository_is_unavailable() {
    let ws = pcbc_ext::Workspace::new("baseline-norepo").unwrap();
    for name in ["buck.gate-h2h.star", "buck_gate.star", "buck_spec.star", "h2h_2026_11.star"] {
        ws.write(name, &std::fs::read(corpus().join(name)).unwrap()).unwrap();
    }
    let v = pcbc_verify::verify(&ws.path().join("buck.gate-h2h.star"), &corpus().join("buck/limits-r1"), Judged::Fast, &opts(Some(Baseline::Rev("HEAD".into())), "test"));
    let u: Vec<&Fact> = v.facts.iter().filter(|f| f.code == "baseline.unavailable").collect();
    assert_eq!(u.len(), 1, "{:#?}", v.facts.iter().filter(|f| f.code.starts_with("baseline")).collect::<Vec<_>>());
    assert_eq!(v.doc["baseline"]["available"], false);
    assert!(v.fails(), "a gate that cannot compare fails closed");
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            copy(&p, &to.join(p.file_name().unwrap()));
        } else {
            std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap();
        }
    }
}

/// A repository of one commit: the corpus specs, its parts and one project.
fn repository(label: &str, project: &str) -> pcbc_ext::Workspace {
    let ws = pcbc_ext::Workspace::new(label).unwrap();
    for e in std::fs::read_dir(corpus()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "star") {
            std::fs::copy(&p, ws.path().join(p.file_name().unwrap())).unwrap();
        }
    }
    copy(&corpus().join("components"), &ws.path().join("components"));
    copy(&corpus().join(project), &ws.path().join(project));
    git(ws.path(), &["init", "-q"]);
    git(ws.path(), &["add", "-A"]);
    git(ws.path(), &["commit", "-qm", "baseline"]);
    ws
}

/// A revision is verified in the run's own mode (`baseline.mode`): fast against fast, and full without KiCad against
/// full without KiCad; the unchanged tree has no regression and the gate passes. A project outside the repository
/// holding the spec is `baseline.unavailable`, and the gate fails closed.
#[test]
fn a_revision_is_verified_in_the_same_mode_and_inside_its_repository() {
    let repo = repository("baseline-mode", "buck/limits-r1");
    let spec = repo.path().join("buck.gate-h2h.star");
    let project = repo.path().join("buck/limits-r1");
    let no_kicad = || Judged::NoKicad(Box::new(Fact::error("arbiter.no_kicad", "no kicad-cli in this test")));
    for (judged, mode) in [(Judged::Fast, "fast"), (no_kicad(), "full")] {
        let v = pcbc_verify::verify(&spec, &project, judged, &opts(Some(Baseline::Rev("HEAD".into())), "test"));
        assert_eq!((v.doc["mode"].as_str(), v.doc["baseline"]["mode"].as_str()), (Some(mode), Some(mode)));
        assert_eq!(v.doc["baseline"]["available"], true);
        assert_eq!(v.doc["baseline"]["commit"], git(repo.path(), &["rev-parse", "HEAD"]));
        assert!(v.facts.iter().all(|f| !f.code.starts_with("baseline.")), "{mode}: {:#?}", v.facts.iter().filter(|f| f.code.starts_with("baseline.")).collect::<Vec<_>>());
        assert!(!v.fails(), "{mode}");
    }
    let outside = pcbc_verify::verify(&spec, &corpus().join("buck/limits-r1"), Judged::Fast, &opts(Some(Baseline::Rev("HEAD".into())), "test"));
    let u: Vec<&Fact> = outside.facts.iter().filter(|f| f.code == "baseline.unavailable").collect();
    assert_eq!(u.len(), 1, "{:#?}", outside.facts.iter().filter(|f| f.code.starts_with("baseline")).collect::<Vec<_>>());
    assert!(u[0].message.contains("is outside the repository"), "{}", u[0].message);
    assert_eq!(outside.doc["baseline"]["available"], false);
    assert!(outside.fails());
    let bad = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(Some(Baseline::Rev("no-such-rev".into())), "test"));
    assert!(bad.facts.iter().any(|f| f.code == "baseline.unavailable") && bad.fails());
}

/// A fiducial added to a board short of them is no regression: the count fact stands on the board, not on the
/// fiducials it counted. c3_usb pcbc-r2 under the gate (at least 3 fiducials) against itself with FID1 removed: the
/// count fact is the same fact ("has 0" then, "has 1 (FID1)" now), and the only new error facts are FID1's own (its
/// mask opening 3.000 mm from the edge against 3.35 mm, and a board-only part with no board_only attribute).
#[test]
fn a_fiducial_added_is_no_regression() {
    let ws = pcbc_ext::Workspace::new("baseline-fid").unwrap();
    let project = ws.path().join("p");
    copy(&corpus().join("c3_usb/pcbc-r2"), &project);
    let pcb = project.join("c3_usb.kicad_pcb");
    let text = std::fs::read_to_string(&pcb).unwrap();
    let k = pcbc_kicad::pcb::read(&text, "c3_usb.kicad_pcb").unwrap();
    let fid = k.footprints.iter().find(|f| f.reference == "FID1").unwrap();
    std::fs::write(&pcb, format!("{}{}", &text[..fid.loc.bytes.start], &text[fid.loc.bytes.end..])).unwrap();
    let spec = corpus().join("c3_usb.gate.star");
    let then = pcbc_verify::verify(&spec, &project, Judged::Fast, &opts(None, "test"));
    let count = |v: &pcbc_verify::Verified| -> Vec<String> { v.facts.iter().filter(|f| f.code == "hygiene.fiducial" && f.items == ["c3_usb.kicad_pcb"]).map(|f| f.message.clone()).collect() };
    assert_eq!(count(&then).len(), 1);
    assert!(count(&then)[0].starts_with("c3_usb.kicad_pcb has 0 fiducial(s); "), "{:?}", count(&then));
    ws.write("fast.json", pcbc_verify::record::json_text(&then.doc).as_bytes()).unwrap();
    let now = pcbc_verify::verify(&spec, &corpus().join("c3_usb/pcbc-r2"), Judged::Fast, &opts(Some(Baseline::File(ws.path().join("fast.json"))), "test"));
    assert!(count(&now)[0].starts_with("c3_usb.kicad_pcb has 1 fiducial(s) (FID1); "), "{:?}", count(&now));
    let regressions: Vec<&Fact> = now.facts.iter().filter(|f| f.code == "baseline.regression").collect();
    assert_eq!(regressions.len(), 2, "{regressions:#?}");
    for r in &regressions {
        assert!(!r.places.is_empty() && r.places.iter().all(|p| p.item == "Footprint FID1" || p.item.starts_with("Footprint FID1 pad")), "{r:#?}");
    }
    assert!(!now.facts.iter().any(|f| f.code == "baseline.improved" && f.message.contains("fiducial(s)")), "the count is the same fact");
}
