//! The arbiter on the fast tier (docs/rust-architecture.md §25.15.1): the run copy, the owned keys, drift, and KiCad's
//! answers read back, on the twelve corpus boards, with KiCad's recorded answers (`tests/recorded/`, made by the slow
//! tier under `PCBC_RECORD=1`). A recording replays only for the run copy it was made from, so a tamper that leaves
//! the copy unchanged is proved to by the replay itself.

mod common;

use common::*;
use pcbc_kicad::project::Project;
use pcbc_verify::copy;
use pcbc_verify::rules::{self, RulesFor};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The copy is the project's board byte for byte but its groups, on all twelve boards: the two texts with their
/// top-level groups taken out are equal, the project's own groups are gone, and the copy's groups are pcbc's inferred
/// link and neck groups, each member carrying its one link, with a link group on every board whose Paths resolve.
#[test]
fn copy_is_the_project_byte_for_byte_but_its_groups() {
    for board in BOARDS {
        for arm in ARMS {
            let spec = spec(board, arm);
            let text = std::fs::read_to_string(corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap();
            let k = read_board(&text);
            let (j, r) = pcbc_verify::verify::judged(&spec.numbers, &k);
            let groups = copy::groups(&j, &r, &k, board);
            let copied = copy::board(&text, &k, &groups).unwrap();
            let kc = read_board(&copied);
            assert_eq!(copy::without_groups(&copied, &kc).unwrap(), copy::without_groups(&text, &k).unwrap(), "{board}/{arm}");
            let names: Vec<&str> = kc.groups.iter().map(|g| g.name.as_str()).collect();
            assert_eq!(names, groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), "{board}/{arm}");
            assert!(names.iter().all(|n| n.starts_with("pcbc:link:") || n.starts_with("pcbc:neck:")), "{board}/{arm}: {names:?}");
            // A link group on every board whose Paths resolve on its sheet; a pcbc arm's sheet names SW `/SW`, so none
            // resolves there and nothing is linked.
            assert_eq!(names.iter().any(|n| n.starts_with("pcbc:link:")), !arm.starts_with("pcbc"), "{board}/{arm}: {names:?}");
            let members: BTreeSet<&String> = kc.groups.iter().flat_map(|g| g.members.iter()).collect();
            assert_eq!(members.len(), kc.groups.iter().map(|g| g.members.len()).sum::<usize>(), "{board}/{arm}: an item in two groups");
            // No group differs from its inferred link: the hints read the copy's groups as agreeing.
            let (j2, r2) = pcbc_verify::verify::judged(&spec.numbers, &kc);
            let hints = pcbc_judge::links::hints(&j2, &r2.groups, &r2.legs, "b");
            assert!(hints.iter().all(|f| f.code != "link.hint_form"), "{board}/{arm}: {hints:#?}");
        }
    }
}

/// The merge replaces every owned key with its compiled value and leaves every other leaf of the project as it was.
#[test]
fn owned_keys_are_replaced_and_nothing_else() {
    fn leaves(v: &Value, p: String, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Object(m) if !m.is_empty() => m.iter().for_each(|(k, x)| leaves(x, format!("{p}/{k}"), out)),
            Value::Array(a) if !a.is_empty() => a.iter().enumerate().for_each(|(i, x)| leaves(x, format!("{p}/{i}"), out)),
            other => {
                out.insert(p, other.clone());
            }
        }
    }
    for board in BOARDS {
        for arm in ARMS {
            let spec = spec(board, arm);
            let dir = corpus(board, arm);
            let text = std::fs::read_to_string(dir.join(format!("{board}.kicad_pro"))).unwrap();
            let owned = pcbc_verify::project::compiled(&spec.design, &spec.numbers);
            let (merged, _) = pcbc_verify::project::merge(&text, &owned).unwrap();
            let m = Project::parse(&merged).unwrap();
            for o in &owned {
                assert_eq!(m.get(o.pointer), o.value.as_ref(), "{board}/{arm} {}", o.pointer);
            }
            let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
            leaves(Project::parse(&text).unwrap().json(), String::new(), &mut before);
            leaves(m.json(), String::new(), &mut after);
            // An owned key, a leaf under one, or an empty object above one (`"erc": {}`, which the merge fills).
            let mine = |p: &String| {
                owned.iter().any(|o| p == o.pointer || p.starts_with(&format!("{}/", o.pointer)) || o.pointer.starts_with(&format!("{p}/")))
            };
            for (p, v) in before.iter().filter(|(p, _)| !mine(p)) {
                assert_eq!(after.get(p), Some(v), "{board}/{arm}: {p} changed");
            }
            for p in after.keys().filter(|p| !mine(p)) {
                assert!(before.contains_key(p), "{board}/{arm}: {p} added");
            }
        }
    }
}

/// Every compiled rules file, both variants, on every board, starts with the canary, on a footprint the board has, and
/// names every rule `pcbc <what>: <constraint> [<source>]`, its source the rule's own; the run copy's file is the block
/// alone.
#[test]
fn the_canary_heads_every_compiled_rules_file() {
    for board in BOARDS {
        for arm in ARMS {
            let spec = spec(board, arm);
            let k = read_board(&std::fs::read_to_string(corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap());
            let canary = pcbc_verify::verify::canary_reference(&k);
            assert!(k.footprints.iter().any(|f| f.reference == canary));
            let groups = BTreeSet::from(["pcbc:link:x".to_string()]);
            for which in [RulesFor::Project(&rules::Owner::default()), RulesFor::Run(&groups)] {
                let r = rules::compiled(&spec, &k, which);
                assert!(r[0].name.starts_with(pcbc_verify::canary::PREFIX), "{board}/{arm}: {}", r[0].name);
                for rule in &r[1..] {
                    assert!(rule.name.starts_with("pcbc ") && rule.name.ends_with(&format!(" [{}]", rule.source.lines().map(str::trim).collect::<Vec<_>>().join("; "))), "{board}/{arm}: {}", rule.name);
                }
                let text = rules::run_file(&r);
                assert!(text.starts_with(&format!("(version 1)\n{}", rules::BEGIN)), "{board}/{arm}");
                let first = text.find("(rule ").unwrap();
                assert!(text[first..].starts_with(&format!("(rule \"{}", pcbc_verify::canary::PREFIX)), "{board}/{arm}");
                assert!(text.contains(&format!("A.Reference == '{canary}'")));
                assert!(text.ends_with(&format!("{}\n", rules::END)));
            }
        }
    }
}

fn reqs(board: &str, arm: &str) -> Vec<String> {
    spec(board, arm).verdicts.iter().map(|v| v.req.clone()).collect()
}

/// Verify of a tampered project on KiCad's recorded answers to the untampered one: the replay itself proves the
/// run copy unchanged; the verdicts equal the untampered board's; the tamper's fact is there.
fn tamper_replays(board: &str, arm: &str, t: Tamper, exclusions: &[String]) -> pcbc_verify::Verified {
    let clean = verify(board, &corpus(board, arm), &recorded(board, arm));
    let ws = project_copy(board, arm);
    let what = tamper(&ws, board, arm, t, exclusions, &reqs(board, arm));
    let v = verify(board, ws.path(), &recorded(board, arm));
    assert!(v.facts.iter().all(|f| f.code != "ext.failed"), "{board}/{arm} {t:?}: the run copy changed: {:#?}", v.facts.iter().filter(|f| f.code == "ext.failed").collect::<Vec<_>>());
    let (a, b) = (serde_json::to_value(&v.verdicts).unwrap(), serde_json::to_value(&clean.verdicts).unwrap());
    assert!(a == b, "{board}/{arm} {t:?}: {:#?}", differences(&a, &b, 8));
    assert!(tamper_fact(&v, t, &what), "{board}/{arm} {t:?}: no fact");
    v
}

#[test]
fn an_exclusion_is_dropped_and_reported() {
    for arm in ARMS {
        let key = "clearance|1000|2000|00000000-0000-4000-8000-000000000001|00000000-0000-4000-8000-000000000002".to_string();
        let v = tamper_replays("buck", arm, Tamper::Exclusion, std::slice::from_ref(&key));
        assert!(v.facts.iter().any(|f| f.code == "arbiter.exclusion" && f.items == [key.clone()]));
    }
}

#[test]
fn a_lowered_severity_is_restored_and_reported() {
    for arm in ARMS {
        tamper_replays("c3_usb", arm, Tamper::SeverityIgnore, &[]);
    }
}

/// A rule the project adds outside pcbc's block is the owner's: the record lists it under `rules_outside`, and the run
/// copy, whose file is pcbc's block alone, does not hold it.
#[test]
fn a_loosened_project_rule_is_replaced_and_reported() {
    for board in BOARDS {
        for arm in ARMS {
            tamper_replays(board, arm, Tamper::DruLoosen, &[]);
        }
    }
}

/// The owner's classes are his (§34.5): a shrunk class is no drift, and the run copy, which states every class whole,
/// changes no verdict.
#[test]
fn a_shrunk_net_class_is_replaced_and_reported() {
    for arm in ARMS {
        tamper_replays("buck", arm, Tamper::NetclassShrink, &[]);
    }
}

/// A `pcbc:link:` group that names copper of another net is reported (`link.hint_differs`) and replaced
/// (`arbiter.groups_replaced`), never used: the run copy, and so every answer, is the untampered board's.
#[test]
fn a_lying_link_group_is_reported_not_trusted() {
    for board in BOARDS {
        for arm in ARMS.into_iter().filter(|a| has_link(board, a)) {
            tamper_replays(board, arm, Tamper::GroupLie, &[]);
        }
    }
}

/// KiCad's recorded answers read back as facts on every board: the canary in every run, c3_usb pcbc-r1's schematic
/// parity 53 net conflicts, 19 footprint-symbol mismatches and 2 extra footprints, every DRC, ERC, parity and
/// unconnected finding a fact of its code, and nothing else of KiCad's. 28 of the 53 are "Pad missing net given by
/// schematic (unconnected-(…))": a pad with no net whose sheet pin is KiCad's lone `unconnected-(…)` net, which the pin
/// reports and pcbc's parity reports with it (§32.7).
#[test]
fn recorded_kicad_answers_become_facts() {
    for board in BOARDS {
        for arm in ARMS {
            let v = verify(board, &corpus(board, arm), &recorded(board, arm));
            let a = v.arbiter.as_ref().unwrap();
            assert!(a.ran && a.kicad.canary, "{board}/{arm}");
            let count = |code: &str| v.facts.iter().filter(|f| f.code == code).count();
            assert_eq!(count("verify.drc"), a.kicad.drc.values().sum::<usize>(), "{board}/{arm}");
            assert_eq!(count("verify.sch_pcb"), a.kicad.sch_pcb.values().sum::<usize>(), "{board}/{arm}");
            assert_eq!(count("verify.erc"), a.kicad.erc.values().sum::<usize>(), "{board}/{arm}");
            assert_eq!(count("verify.unconnected"), a.kicad.unconnected, "{board}/{arm}");
            assert_eq!(count("verify.rules_dropped") + count("ext.failed") + count("ext.timeout"), 0, "{board}/{arm}");
            assert_eq!(a.outputs.keys().collect::<Vec<_>>(), ["drc.json", "erc.json", "refilled.kicad_pcb"]);
            if (board, arm) == ("c3_usb", "pcbc-r1") {
                let want: BTreeMap<String, usize> =
                    [("extra_footprint", 2), ("footprint_symbol_mismatch", 19), ("net_conflict", 53)].into_iter().map(|(k, n)| (k.to_string(), n)).collect();
                assert_eq!(a.kicad.sch_pcb, want);
            }
        }
    }
}

/// The saved and refilled fills of every board, per (net, layer), against an independent computation (the shoelace
/// on exact decimals over every `filled_polygon` of the project's board and of KiCad's refill of the arbiter's copy;
/// §26), to 0.001 mm²; a difference is `arbiter.fill_stale` with both areas.
#[test]
fn a_stale_fill_is_reported_with_both_areas() {
    for (board, arm, net, layer, saved, refilled) in KNOWN_FILLS {
        let v = verify(board, &corpus(board, arm), &recorded(board, arm));
        let a = v.arbiter.as_ref().unwrap();
        let r = a.fills.iter().find(|r| r.net == *net && r.layer == *layer).unwrap_or_else(|| panic!("{board}/{arm} {net} {layer}"));
        assert!((r.saved_mm2 - saved).abs() <= 0.001 && (r.refilled_mm2 - refilled).abs() <= 0.001, "{board}/{arm} {net} {layer}: {r:?}");
        let fact = v.facts.iter().find(|f| f.code == "arbiter.fill_stale" && f.items == [net.to_string(), layer.to_string()]);
        assert_eq!(fact.is_some(), r.stale, "{board}/{arm} {net} {layer}");
        if let Some(f) = fact {
            assert!((f.numbers["saved"].value - saved).abs() <= 0.001 && (f.numbers["refilled"].value - refilled).abs() <= 0.001);
        }
    }
}

/// (board, arm, net, layer, saved mm², refilled mm²): the independent computation's answers (§26.4:
/// `tests/independent/fills.py` on each corpus board and on its recording's `refilled.fills`, as it prints them), held to
/// 0.001 mm². KiCad
/// refills the run copy under the compiled rules of the gate's physics on the h2h profile (0.127 mm), so a fill that
/// stood clear of that already is not stale.
const KNOWN_FILLS: &[(&str, &str, &str, &str, f64, f64)] = &[
    ("buck", "kicad-r1", "GND", "B.Cu", 626.1868, 627.7891),
    ("buck", "kicad-r1", "GND", "F.Cu", 509.5842, 515.8399),
    ("buck", "kicad-r2", "GND", "B.Cu", 322.4963, 324.8072),
    ("buck", "kicad-r2", "GND", "F.Cu", 196.8580, 202.7535),
    ("buck", "limits-r1", "GND", "B.Cu", 359.4087, 361.0109),
    ("buck", "limits-r1", "GND", "F.Cu", 271.9577, 277.3838),
    ("buck", "limits-r2", "GND", "B.Cu", 439.3886, 440.9909),
    ("buck", "limits-r2", "GND", "F.Cu", 343.8475, 353.0064),
    ("buck", "pcbc-r1", "GND", "B.Cu", 516.4043, 519.1216),
    ("buck", "pcbc-r1", "GND", "F.Cu", 453.5273, 457.9077),
    ("buck", "pcbc-r2", "GND", "B.Cu", 343.7471, 345.7762),
    ("c3_usb", "kicad-r1", "GND", "B.Cu", 659.3800, 659.3800),
    ("c3_usb", "kicad-r1", "GND", "F.Cu", 543.4690, 553.5836),
    ("c3_usb", "kicad-r2", "GND", "B.Cu", 584.5527, 584.5527),
    ("c3_usb", "kicad-r2", "GND", "F.Cu", 461.9509, 472.3145),
    ("c3_usb", "limits-r1", "GND", "B.Cu", 548.9222, 563.0597),
    ("c3_usb", "limits-r1", "GND", "F.Cu", 398.3911, 422.8622),
    ("c3_usb", "limits-r2", "GND", "B.Cu", 580.3041, 580.3041),
    ("c3_usb", "limits-r2", "GND", "F.Cu", 428.9925, 439.6054),
    ("c3_usb", "pcbc-r1", "GND", "B.Cu", 594.6259, 598.6459),
    ("c3_usb", "pcbc-r2", "GND", "B.Cu", 629.3042, 633.4884),
];

/// Two runs give one record, byte for byte, but for `timing_ms`; the record names every input it read.
#[test]
fn verify_is_deterministic() {
    for (board, arm) in [("buck", "kicad-r2"), ("c3_usb", "limits-r1")] {
        let a = verify(board, &corpus(board, arm), &recorded(board, arm));
        let b = verify(board, &corpus(board, arm), &recorded(board, arm));
        assert_eq!(pcbc_verify::record::json_text(&untimed(&a.doc)), pcbc_verify::record::json_text(&untimed(&b.doc)));
        assert_ne!(a.doc["timing_ms"], Value::Null);
    }
}

/// The stamp names the physics file's reads, every project file read (`project/…`) and every file KiCad was given
/// (`run/…`), and changes when any of them does.
#[test]
fn the_stamp_names_every_input_and_changes_with_each() {
    let (board, arm) = ("buck", "pcbc-r1");
    let v = verify(board, &corpus(board, arm), &recorded(board, arm));
    let reads: Vec<&String> = v.stamp.reads.keys().collect();
    for want in ["project/buck.kicad_pro", "project/buck.kicad_pcb", "project/buck.kicad_sch", "project/buck.kicad_dru", "run/buck.kicad_pcb", "run/buck.kicad_dru", "run/buck.kicad_pro", "run/buck.kicad_sch"] {
        assert!(reads.iter().any(|r| *r == want), "{want}: {reads:?}");
    }
    assert!(reads.iter().any(|r| r.ends_with("buck.gate-h2h.physics.star")) && reads.iter().any(|r| r.ends_with("buck_reqs.star")), "{reads:?}");
    assert_eq!(v.stamp.tools["kicad-cli"], pcbc_ext::PINNED_KICAD);
    // A changed project file (a comment in the rules file, which changes nothing else) changes the stamp.
    let ws = project_copy(board, arm);
    let dru = format!("{board}.kicad_dru");
    let mut t = ws.read(&dru).unwrap();
    t.extend_from_slice(b"\n# a comment\n");
    ws.write(&dru, &t).unwrap();
    let edited = without_kicad(board, arm, ws.path());
    let unedited = without_kicad(board, arm, project_copy(board, arm).path());
    assert_ne!(edited.stamp.sha, unedited.stamp.sha);
    assert_ne!(unedited.stamp.sha, v.stamp.sha, "the run's files are in the stamp");
}

/// Verify without the pinned kicad-cli is `arbiter.no_kicad`, an error, so the run is not ok: KiCad answers nothing,
/// the verdicts are on the saved fills, and the circuit is KiCad's export through the project's cache, which keeps it
/// for the next run; with no kicad-cli at all no circuit is read (`sch.no_kicad`) and nothing is judged.
#[test]
fn verify_without_kicad_is_a_fact() {
    let ws = project_copy("buck", "kicad-r1");
    let v = without_kicad("buck", "kicad-r1", ws.path());
    assert!(v.facts.iter().any(|f| f.code == "arbiter.no_kicad"));
    assert!(!v.ok && v.arbiter.is_none() && v.kicad_moved.is_empty());
    assert!(v.facts.iter().all(|f| !f.code.starts_with("verify.")));
    let filled: Vec<&String> = v.verdicts.iter().filter_map(|x| x.checker.as_ref()).filter(|c| c.contains("fill")).collect();
    assert!(!filled.is_empty() && filled.iter().all(|c| c.contains("on the saved fill")), "{filled:?}");
    assert_eq!(v.doc["circuit"]["cached"], false, "the first run exports the circuit");
    let again = without_kicad("buck", "kicad-r1", ws.path());
    assert_eq!(again.doc["circuit"]["cached"], true, "the first run cached the circuit");
    let none = pcbc_verify::verify(ws.path(), Some(&physics("buck")), no_kicad(), &opts());
    let codes: Vec<&str> = none.facts.iter().filter(|f| f.is_error()).map(|f| f.code.as_str()).collect();
    assert_eq!(codes, ["arbiter.no_kicad", "sch.no_kicad"]);
    assert!(none.verdicts.is_empty() && none.doc["circuit"].is_null() && !none.ok);
}

/// A project whose board cannot be read (a dangling symlink) is a fact, with KiCad's recorded answers and without
/// KiCad, and the run is not ok: verify never judges an unread board as a clean one.
#[test]
fn a_board_that_cannot_be_read_fails_the_run() {
    let ws = project_copy("buck", "kicad-r2");
    std::fs::remove_file(ws.path().join("buck.kicad_pcb")).unwrap();
    std::os::unix::fs::symlink(ws.path().join("gone.kicad_pcb"), ws.path().join("buck.kicad_pcb")).unwrap();
    for judged in [no_kicad(), pcbc_verify::Judged::Arbiter(&recorded("buck", "kicad-r2"))] {
        let v = pcbc_verify::verify(ws.path(), Some(&physics("buck")), judged, &cached_opts("buck", "kicad-r2"));
        let missing: Vec<&pcbc_model::Fact> = v.facts.iter().filter(|f| f.code == "project.missing").collect();
        assert_eq!(missing.len(), 1, "{:#?}", v.facts);
        assert!(missing[0].is_error() && missing[0].items == ["buck.kicad_pcb"]);
        assert!(!v.ok && v.doc["ok"] == false);
        assert!(v.arbiter.is_none());
    }
}


/// buck's physics file in a workspace with what it loads and the corpus's part library, `extra` appended.
fn buck_physics_with(extra: &str) -> pcbc_ext::Workspace {
    fn copy(from: &std::path::Path, to: &std::path::Path, ws: &pcbc_ext::Workspace) {
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let rel = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy(&e.path(), &rel, ws);
            } else {
                ws.write(rel.to_str().unwrap(), &std::fs::read(e.path()).unwrap()).unwrap();
            }
        }
    }
    let ws = pcbc_ext::Workspace::new("physics").unwrap();
    let corpus = root().join("tests/corpus/h2h-2026-11");
    copy(&corpus.join("components"), std::path::Path::new("components"), &ws);
    for f in ["buck_reqs.star", "h2h_2026_11.star"] {
        ws.write(f, &std::fs::read(corpus.join(f)).unwrap()).unwrap();
    }
    let mut text = std::fs::read_to_string(physics("buck")).unwrap();
    text.push_str(extra);
    ws.write("buck.physics.star", text.as_bytes()).unwrap();
    ws
}

/// KiCad applies a pad's local clearance (its own, else its footprint's) before any rule, floored only at the board
/// minimum (`kat_local_pad_clearance_against_a_rules_file`), so an override can hold a pad below a compiled clearance in
/// KiCad's DRC: that is `arbiter.local_clearance`, with the three numbers. Hand-computed: a 0.3 mm KeepAway of FB from
/// SW; R_FB_TOP.2 (FB) set to 0.01 mm is held by KiCad at the board minimum, the h2h profile's 0.127 mm, below 0.3 mm;
/// its footprint set to 0.2 mm holds both its pads at 0.2 mm, below 0.3 mm for the FB pad and above the fab's floor
/// compiled for the 5V pad; 0.5 mm is above every compiled clearance (KiCad then is the stricter method), and 0 is
/// KiCad's "no override".
#[test]
fn a_local_clearance_below_the_compiled_rules_is_reported() {
    let spec = buck_physics_with("\nKeepAway(\"FB\", \"SW\", mm = 0.3, source = \"test: a keep-away above the fab's floor\")\n");
    let numbers = pcbc_verify::load(&circuit("buck", "kicad-r2"), &spec.path().join("buck.physics.star")).numbers;
    let text = std::fs::read_to_string(corpus("buck", "kicad-r2").join("buck.kicad_pcb")).unwrap();
    let k = read_board(&text);
    let r1 = k.footprints.iter().position(|f| f.reference == "R_FB_TOP").unwrap();
    assert_eq!(k.footprints[r1].pads.iter().map(|p| p.net.as_deref().unwrap()).collect::<Vec<_>>(), ["5V", "FB"]);
    assert!(pcbc_verify::verify::local_clearances(&numbers, &k).is_empty(), "no override on the board");
    let with = |pad: Option<i64>, footprint: Option<i64>| {
        let mut k = k.clone();
        k.footprints[r1].pads[1].overrides.clearance = pad;
        k.footprints[r1].overrides.clearance = footprint;
        pcbc_verify::verify::local_clearances(&numbers, &k)
            .iter()
            .map(|f| {
                assert_eq!(f.code, "arbiter.local_clearance");
                assert!(!f.is_error());
                (f.items[0].clone(), f.numbers["local"].value, f.numbers["kicad"].value, f.numbers["compiled"].value)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(with(Some(10_000), None), [("R_FB_TOP.2".to_string(), 0.01, 0.127, 0.3)]);
    assert_eq!(with(None, Some(200_000)), [("R_FB_TOP.2".to_string(), 0.2, 0.2, 0.3)]);
    assert_eq!(with(Some(500_000), None), []);
    assert_eq!(with(Some(0), None), []);
    assert_eq!(with(Some(0), Some(0)), []);
    // Read from the board's text and reported by verify before KiCad runs, so without KiCad too.
    let ws = project_copy("buck", "kicad-r2");
    let pad = "(net \"FB\")\n\t\t\t(uuid \"9332f0dc-75cc-4be4-a391-c0c68b2c6da7\")";
    assert_eq!(text.matches(pad).count(), 1);
    ws.write("buck.kicad_pcb", text.replace(pad, &pad.replace("(uuid", "(clearance 0.01)\n\t\t\t(uuid")).as_bytes()).unwrap();
    let v = pcbc_verify::verify(ws.path(), Some(&spec.path().join("buck.physics.star")), no_kicad(), &cached_opts("buck", "kicad-r2"));
    let facts: Vec<&pcbc_model::Fact> = v.facts.iter().filter(|f| f.code == "arbiter.local_clearance").collect();
    assert_eq!(facts.len(), 1, "{:#?}", v.facts.iter().map(|f| &f.code).collect::<Vec<_>>());
    assert_eq!(facts[0].items, ["R_FB_TOP.2"]);
}

/// A recording without KiCad's refilled fills is a fact, and verify judges no fill as refilled: the run is not ok, and
/// `kicad_moved` lists each verdict KiCad's answers moved on the saved fills, by `kicad` alone (since §37.18 they move
/// no status, so on buck kicad-r2 it lists none).
#[test]
fn a_missing_refill_is_a_fact_never_the_saved_fill() {
    let (board, arm) = ("buck", "kicad-r2");
    let ws = pcbc_ext::Workspace::new("recording").unwrap();
    for e in std::fs::read_dir(recording(board, arm)).unwrap().flatten() {
        if e.file_name() != "refilled.fills" {
            ws.write(&e.file_name().to_string_lossy(), &std::fs::read(e.path()).unwrap()).unwrap();
        }
    }
    let v = pcbc_verify::verify(&corpus(board, arm), Some(&physics(board)), pcbc_verify::Judged::Arbiter(&pcbc_verify::Recorded { dir: ws.path().to_path_buf() }), &opts());
    let missing: Vec<&pcbc_model::Fact> = v.facts.iter().filter(|f| f.code == "ext.failed").collect();
    assert_eq!(missing.len(), 1, "{:#?}", v.facts.iter().map(|f| &f.code).collect::<Vec<_>>());
    assert!(missing[0].message.contains("refilled.fills"), "{}", missing[0].message);
    assert!(!v.ok);
    let a = v.arbiter.as_ref().unwrap();
    assert!(a.fills.is_empty() && !a.outputs.contains_key("refilled.kicad_pcb"));
    assert!(v.facts.iter().all(|f| f.code != "arbiter.fill_stale"));
    let saved = without_kicad(board, arm, project_copy(board, arm).path());
    let answered: Vec<_> = saved.verdicts.iter().zip(&v.verdicts).filter(|(s, r)| s.status != r.status).map(|(s, r)| (r.req.clone(), r.property, s.status, r.status)).collect();
    assert_eq!(v.kicad_moved.iter().map(|d| (d.req.clone(), d.property, d.saved, d.refilled)).collect::<Vec<_>>(), answered);
    assert!(v.kicad_moved.iter().all(|d| d.by == ["kicad"] && d.fills.is_empty()), "{:#?}", v.kicad_moved);
}

/// A zone of KiCad's refilled board that the reader does not read is a fact, never a zone with no copper in silence:
/// buck kicad-r2's recording with the first point of the GND_top fill written as no number gives `kicad.malformed` (E),
/// said of the refilled board and naming the zone by its uuid, and the run is not ok; the recording as made gives no `kicad.*`
/// fact.
#[test]
fn a_refilled_zone_the_reader_does_not_read_is_a_fact() {
    let (board, arm) = ("buck", "kicad-r2");
    let ws = pcbc_ext::Workspace::new("recording").unwrap();
    for e in std::fs::read_dir(recording(board, arm)).unwrap().flatten() {
        let mut bytes = std::fs::read(e.path()).unwrap();
        if e.file_name() == "refilled.fills" {
            let text = String::from_utf8(bytes).unwrap();
            let (zone, point) = (text.find("ea168608-3897-4d5e-88a5-f398a4625bce").unwrap(), text.find("(xy 123.804842 85.400976)").unwrap());
            assert!(zone < point && !text[zone..point].contains("(zone"), "the point is GND_top's");
            bytes = text.replacen("(xy 123.804842 85.400976)", "(xy 123.804842 a)", 1).into_bytes();
        }
        ws.write(&e.file_name().to_string_lossy(), &bytes).unwrap();
    }
    let kicad_facts = |v: &pcbc_verify::Verified| -> Vec<pcbc_model::Fact> {
        v.facts.iter().filter(|f| f.code.starts_with("kicad.")).cloned().collect()
    };
    assert_eq!(kicad_facts(&verify(board, &corpus(board, arm), &recorded(board, arm))), []);
    let v = pcbc_verify::verify(&corpus(board, arm), Some(&physics(board)), pcbc_verify::Judged::Arbiter(&pcbc_verify::Recorded { dir: ws.path().to_path_buf() }), &opts());
    let read = kicad_facts(&v);
    assert_eq!(read.iter().map(|f| (f.code.as_str(), f.severity)).collect::<Vec<_>>(), [("kicad.malformed", pcbc_model::Severity::Error)], "{read:#?}");
    assert!(read[0].message.starts_with("KiCad's refilled board: "), "{}", read[0].message);
    assert!(read[0].message.ends_with("(zone ea168608-3897-4d5e-88a5-f398a4625bce)"), "{}", read[0].message);
    assert_eq!(read[0].items.last().map(String::as_str), Some("ea168608-3897-4d5e-88a5-f398a4625bce"));
    assert!(read[0].at.is_none());
    assert!(!v.ok);
}

/// A verdict KiCad moves is listed with its cause (§25.10): on each corpus board's recording, every verdict whose
/// status differs from its status without KiCad (on the saved fills) is in `kicad_moved`, by KiCad's answers on the
/// saved fills (`kicad`) or by KiCad's refill (`fill`, with every fill the refill changed), and no other verdict is.
#[test]
fn kicad_moves_a_verdict_only_with_its_cause() {
    let mut flips: BTreeMap<String, usize> = BTreeMap::new();
    for board in BOARDS {
        for arm in ARMS {
            let judged = verify(board, &corpus(board, arm), &recorded(board, arm));
            let saved = without_kicad(board, arm, project_copy(board, arm).path());
            assert_eq!(judged.verdicts.len(), saved.verdicts.len());
            let mut listed = judged.kicad_moved.iter();
            for (s, r) in saved.verdicts.iter().zip(&judged.verdicts) {
                assert_eq!((&s.req, s.property), (&r.req, r.property));
                if s.status == r.status {
                    continue;
                }
                let d = listed.next().unwrap_or_else(|| panic!("{board}/{arm}: {} {} not listed", r.req, r.property));
                assert_eq!((&d.req, d.property, d.saved, d.refilled), (&r.req, r.property, s.status, r.status), "{board}/{arm}");
                assert!(!d.by.is_empty() && d.by.iter().all(|b| b == "kicad" || b == "fill"), "{board}/{arm}: {d:?}");
                assert_eq!(d.by.iter().any(|b| b == "fill"), !d.fills.is_empty(), "{board}/{arm}: {d:?}");
                assert!(d.fills.iter().all(|x| x.saved_mm2 != x.refilled_mm2));
                *flips.entry(format!("{} {} by {}", d.property, if d.saved == pcbc_model::Status::Pass { "pass to" } else { "to" }, d.by.join("+"))).or_default() += 1;
            }
            assert!(listed.next().is_none(), "{board}/{arm}");
            assert_eq!(judged.doc["kicad_moved"].as_array().unwrap().len(), judged.kicad_moved.len());
        }
    }
    eprintln!("verdicts KiCad moved on the twelve recordings: {flips:?}");
}

/// `the_arbiter_judges_its_own_export_not_the_cache` (§32.8): the project's circuit cache is the editor's state, and a
/// writer can put any circuit there with its digest made right. buck kicad-r1's copy, its run without KiCad given an
/// export with EN renamed ENX (so that run reads EN's statement unresolved and the record changed, and caches that
/// circuit), is judged by the arbiter on its own export: every verdict and the record's circuit equal the clean copy's.
#[test]
fn the_arbiter_judges_its_own_export_not_the_cache() {
    let (board, arm) = ("buck", "kicad-r1");
    let ws = project_copy(board, arm);
    let lie = pcbc_ext::Workspace::new("lying-export").unwrap();
    let text = std::fs::read_to_string(export(board, arm)).unwrap().replace("(name \"EN\")", "(name \"ENX\")");
    lie.write("lie.net", text.as_bytes()).unwrap();
    let opts = pcbc_verify::Options { kicad: Ok(exporter(&lie.path().join("lie.net"))), ..opts() };
    let cached = pcbc_verify::verify(ws.path(), Some(&physics(board)), no_kicad(), &opts);
    assert_eq!(cached.doc["circuit"]["record"], "changed", "the cached circuit is the lie");
    assert!(cached.facts.iter().any(|f| f.code == "spec.unknown_net" && f.message.contains("EN")), "{:#?}", cached.facts);
    assert!(ws.path().join(".pcbc/circuit.net").is_file());
    let lied = verify(board, ws.path(), &recorded(board, arm));
    let clean = verify(board, &corpus(board, arm), &recorded(board, arm));
    let (a, b) = (serde_json::to_value(&lied.verdicts).unwrap(), serde_json::to_value(&clean.verdicts).unwrap());
    assert!(a == b, "{:#?}", differences(&a, &b, 8));
    assert_eq!(lied.doc["circuit"]["record"], "equal");
    assert_eq!(lied.doc["circuit"]["cached"], false);
    assert!(lied.facts.iter().all(|f| f.code != "spec.unknown_net"));
}

/// Who judged each verdict (`by`, docs/window-redesign.md §2, §37.17), on buck kicad-r2's recorded full run: every
/// pass and fail names pcbc, since a verdict is a property pcbc's own tools judge, and none is what KiCad's DRC holds
/// (no clearance, separation or creepage, §37.18); a verdict not checked names no one, and its
/// record entry writes no `by` at all, so a record of unjudged verdicts reads as before. `--progress` changes nothing
/// in the record.
#[test]
fn each_judged_verdict_says_who_judged_it_and_progress_leaves_the_record_alone() {
    let run = |progress: bool| {
        let opts = pcbc_verify::Options { progress, ..opts() };
        pcbc_verify::verify(&corpus("buck", "kicad-r2"), Some(&physics("buck")), pcbc_verify::Judged::Arbiter(&recorded("buck", "kicad-r2")), &opts)
    };
    let v = run(false);
    use pcbc_model::{By, Property, Status};
    let judged: Vec<&pcbc_model::Verdict> = v.verdicts.iter().filter(|x| x.status != Status::NotChecked).collect();
    assert!(!judged.is_empty());
    for x in &judged {
        assert!(!x.by.is_empty(), "{} {:?} {:?} names no judge", x.req, x.property, x.status);
        assert!(x.by.windows(2).all(|w| w[0] < w[1]), "{:?}", x.by);
    }
    assert!(v.verdicts.iter().all(|x| !matches!(x.property, Property::Clearance | Property::Separation | Property::Creepage)));
    assert!(judged.iter().all(|x| x.by == [By::Pcbc]), "{:?}", judged.iter().map(|x| (&x.req, x.property, &x.by)).collect::<Vec<_>>());
    assert!(v.verdicts.iter().filter(|x| x.status == Status::NotChecked).all(|x| x.by.is_empty()));
    for entry in v.doc["verdicts"].as_array().unwrap() {
        assert_eq!(entry.get("by").is_some(), entry["status"] != "not_checked", "{entry}");
    }
    let untimed = |d: &Value| {
        let mut d = d.clone();
        d.as_object_mut().unwrap().remove("timing_ms");
        d
    };
    assert_eq!(untimed(&run(true).doc), untimed(&v.doc), "--progress says the phases and records the same");
    assert_eq!(pcbc_verify::PHASES, ["circuit", "load", "read", "judge", "copy", "kicad.erc", "kicad.drc", "refill"]);
    let timed: BTreeSet<&str> = v.doc["timing_ms"].as_object().unwrap().keys().map(String::as_str).collect();
    assert!(pcbc_verify::PHASES.iter().all(|p| timed.contains(p)), "each phase said is one the record times: {timed:?}");
}

/// `--board` through the arbiter (§34.6): Verify physics' copy of buck kicad-r1's live board, written as
/// `.pcbc/live/buck.kicad_pcb`, is judged in place of the saved board, by the arbiter. The project's saved board has a
/// SW track cut, so the recording, made of the corpus board's run copy, replays only if the run copy is the live
/// board's. The record names the live file and its sha, and every verdict equals the corpus board's.
#[test]
fn the_live_board_is_judged_by_the_arbiter() {
    let (board, arm) = ("buck", "kicad-r1");
    let ws = project_copy(board, arm);
    let bytes = std::fs::read(corpus(board, arm).join("buck.kicad_pcb")).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    let cut = read_board(&text).tracks.iter().find(|t| t.net.as_deref() == Some("SW")).map(|t| t.loc.bytes.clone()).unwrap();
    let saved = format!("{}{}", &text[..cut.start], &text[cut.end..]);
    ws.write("buck.kicad_pcb", saved.as_bytes()).unwrap();
    let live = ".pcbc/live/buck.kicad_pcb";
    ws.write(live, &bytes).unwrap();
    let opts = pcbc_verify::Options { board: Some(live.into()), ..opts() };
    let v = pcbc_verify::verify(ws.path(), Some(&physics(board)), pcbc_verify::Judged::Arbiter(&recorded(board, arm)), &opts);
    assert!(v.facts.iter().all(|f| f.code != "ext.failed"), "the run copy is not the live board's: {:#?}", v.facts.iter().filter(|f| f.code == "ext.failed").collect::<Vec<_>>());
    assert!(v.arbiter.as_ref().is_some_and(|a| a.ran));
    assert_eq!((v.doc["board"]["file"].as_str(), v.doc["board"]["sha"].as_str()), (Some(live), Some(pcbc_model::sha256(&bytes).as_str())));
    assert_ne!(v.doc["board"]["sha"].as_str(), Some(pcbc_model::sha256(saved.as_bytes()).as_str()));
    let clean = verify(board, &corpus(board, arm), &recorded(board, arm));
    assert_eq!(v.doc["board"]["sha"], clean.doc["board"]["sha"]);
    let (a, b) = (serde_json::to_value(&v.verdicts).unwrap(), serde_json::to_value(&clean.verdicts).unwrap());
    assert!(a == b, "{:#?}", differences(&a, &b, 8));
}
