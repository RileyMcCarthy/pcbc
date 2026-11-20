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
/// link and neck groups, each member carrying its one link, with a link group on every board.
#[test]
fn copy_is_the_project_byte_for_byte_but_its_groups() {
    for board in BOARDS {
        let spec = pcbc_verify::load(&spec(board));
        for arm in ARMS {
            let text = std::fs::read_to_string(corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap();
            let k = read_board(&text);
            let (j, r) = pcbc_verify::full::judged(&spec.numbers, &k);
            let groups = copy::groups(&j, &r, &k, board);
            let copied = copy::board(&text, &k, &groups).unwrap();
            let kc = read_board(&copied);
            assert_eq!(copy::without_groups(&copied, &kc).unwrap(), copy::without_groups(&text, &k).unwrap(), "{board}/{arm}");
            let names: Vec<&str> = kc.groups.iter().map(|g| g.name.as_str()).collect();
            assert_eq!(names, groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), "{board}/{arm}");
            assert!(names.iter().all(|n| n.starts_with("pcbc:link:") || n.starts_with("pcbc:neck:")), "{board}/{arm}: {names:?}");
            assert!(names.iter().any(|n| n.starts_with("pcbc:link:")), "{board}/{arm}: no link group");
            let members: BTreeSet<&String> = kc.groups.iter().flat_map(|g| g.members.iter()).collect();
            assert_eq!(members.len(), kc.groups.iter().map(|g| g.members.len()).sum::<usize>(), "{board}/{arm}: an item in two groups");
            // No group differs from its inferred link: the hints read the copy's groups as agreeing.
            let (j2, r2) = pcbc_verify::full::judged(&spec.numbers, &kc);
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
        let spec = pcbc_verify::load(&spec(board));
        for arm in ARMS {
            let dir = corpus(board, arm);
            let text = std::fs::read_to_string(dir.join(format!("{board}.kicad_pro"))).unwrap();
            let k = read_board(&std::fs::read_to_string(dir.join(format!("{board}.kicad_pcb"))).unwrap());
            let owned = pcbc_verify::project::compiled(&spec.design, &spec.numbers, &pcbc_verify::full::kicad_namer(&k));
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

/// Every compiled rules file, both variants, on every board, starts with the canary, on a footprint the board has.
#[test]
fn the_canary_heads_every_compiled_rules_file() {
    for board in BOARDS {
        let spec = pcbc_verify::load(&spec(board));
        for arm in ARMS {
            let k = read_board(&std::fs::read_to_string(corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap());
            let canary = pcbc_verify::full::canary_reference(&k);
            assert!(k.footprints.iter().any(|f| f.reference == canary));
            let groups = BTreeSet::from(["pcbc:link:x".to_string()]);
            for which in [RulesFor::Project, RulesFor::Run(&groups)] {
                let r = rules::compiled(&spec, &canary, &pcbc_verify::full::kicad_namer(&k), which);
                assert_eq!(r[0].name, pcbc_kicad::dru::CANARY);
                let text = rules::text(&r);
                let first = text.find("(rule ").unwrap();
                assert!(text[first..].starts_with(&format!("(rule \"{}\"", pcbc_kicad::dru::CANARY)), "{board}/{arm}");
                assert!(text.contains(&format!("A.Reference == '{canary}'")));
            }
        }
    }
}

fn reqs(board: &str) -> Vec<String> {
    pcbc_verify::load(&spec(board)).verdicts.iter().map(|v| v.req.clone()).collect()
}

/// Full verify of a tampered project on KiCad's recorded answers to the untampered one: the replay itself proves the
/// run copy unchanged; the verdicts equal the untampered board's; the tamper's fact is there.
fn tamper_replays(board: &str, arm: &str, t: Tamper, exclusions: &[String]) -> pcbc_verify::Verified {
    let clean = verify(board, &corpus(board, arm), &recorded(board, arm));
    let ws = project_copy(board, arm);
    let what = tamper(&ws, board, t, exclusions, &reqs(board));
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

#[test]
fn a_loosened_project_rule_is_replaced_and_reported() {
    for board in BOARDS {
        for arm in ARMS {
            tamper_replays(board, arm, Tamper::DruLoosen, &[]);
        }
    }
}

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
        for arm in ARMS {
            tamper_replays(board, arm, Tamper::GroupLie, &[]);
        }
    }
}

/// KiCad's recorded answers read back as facts on every board: the canary in every run, c3_usb pcbc-r1's schematic
/// parity 53 net conflicts, 19 footprint-symbol mismatches and 2 extra footprints, every DRC, ERC, parity and
/// unconnected finding a fact of its code, and nothing else of KiCad's. 28 of the 53 are "Pad missing net given by
/// schematic (unconnected-(…))", a pad with no net whose sheet pin is on no net, which the parity map does not yet take
/// (§35.7).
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
            assert_eq!(a.outputs.keys().collect::<Vec<_>>(), ["drc.json", "erc.json", "netlist.net", "refilled.kicad_pcb"]);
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
/// `tests/independent/fills.py` on each corpus board and on its recording's `refilled.fills`), to 0.001 mm².
const KNOWN_FILLS: &[(&str, &str, &str, &str, f64, f64)] = &[
    ("buck", "kicad-r1", "GND", "B.Cu", 626.187, 641.082),
    ("buck", "kicad-r1", "GND", "F.Cu", 509.584, 531.394),
    ("buck", "kicad-r2", "GND", "B.Cu", 322.496, 332.443),
    ("buck", "kicad-r2", "GND", "F.Cu", 196.858, 208.595),
    ("buck", "limits-r1", "GND", "B.Cu", 359.409, 361.339),
    ("buck", "limits-r1", "GND", "F.Cu", 271.958, 282.810),
    ("buck", "limits-r2", "GND", "B.Cu", 439.389, 449.919),
    ("buck", "limits-r2", "GND", "F.Cu", 343.848, 363.635),
    ("buck", "pcbc-r1", "GND", "B.Cu", 516.404, 519.484),
    ("buck", "pcbc-r1", "GND", "F.Cu", 453.527, 459.640),
    ("buck", "pcbc-r2", "GND", "B.Cu", 343.747, 346.126),
    ("c3_usb", "kicad-r1", "GND", "B.Cu", 659.380, 670.112),
    ("c3_usb", "kicad-r1", "GND", "F.Cu", 543.469, 571.111),
    ("c3_usb", "kicad-r2", "GND", "B.Cu", 584.553, 592.965),
    ("c3_usb", "kicad-r2", "GND", "F.Cu", 461.951, 487.838),
    ("c3_usb", "limits-r1", "GND", "B.Cu", 548.922, 570.557),
    ("c3_usb", "limits-r1", "GND", "F.Cu", 398.391, 437.790),
    ("c3_usb", "limits-r2", "GND", "B.Cu", 580.304, 588.656),
    ("c3_usb", "limits-r2", "GND", "F.Cu", 428.993, 455.620),
    ("c3_usb", "pcbc-r1", "GND", "B.Cu", 594.626, 598.997),
    ("c3_usb", "pcbc-r2", "GND", "B.Cu", 629.304, 633.862),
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

/// The stamp names board.star's reads, every project file read (`project/…`) and every file KiCad was given
/// (`run/…`), and changes when any of them does.
#[test]
fn the_stamp_names_every_input_and_changes_with_each() {
    let (board, arm) = ("buck", "pcbc-r1");
    let v = verify(board, &corpus(board, arm), &recorded(board, arm));
    let reads: Vec<&String> = v.stamp.reads.keys().collect();
    for want in ["project/buck.kicad_pro", "project/buck.kicad_pcb", "project/buck.kicad_sch", "project/buck.kicad_dru", "run/buck.kicad_pcb", "run/buck.kicad_dru", "run/buck.kicad_pro", "run/buck.kicad_sch"] {
        assert!(reads.iter().any(|r| *r == want), "{want}: {reads:?}");
    }
    assert!(reads.iter().any(|r| r.ends_with("buck.star")), "{reads:?}");
    assert_eq!(v.stamp.tools["kicad-cli"], pcbc_ext::PINNED_KICAD);
    // A changed project file (a comment in the rules file, which changes nothing else) changes the stamp.
    let ws = project_copy(board, arm);
    let dru = format!("{board}.kicad_dru");
    let mut t = ws.read(&dru).unwrap();
    t.extend_from_slice(b"\n# a comment\n");
    ws.write(&dru, &t).unwrap();
    let w = pcbc_verify::verify(&spec(board), ws.path(), pcbc_verify::Judged::Fast, &opts());
    let fast = pcbc_verify::verify(&spec(board), &corpus(board, arm), pcbc_verify::Judged::Fast, &opts());
    assert_ne!(w.stamp.sha, fast.stamp.sha);
    assert_ne!(fast.stamp.sha, v.stamp.sha, "the mode and the run's files are in the stamp");
}

/// Fast mode never starts KiCad; full mode without kicad-cli is `arbiter.no_kicad`, an error, so the run is not ok.
#[test]
fn full_without_kicad_is_a_fact_and_fast_runs_no_kicad() {
    let v = pcbc_verify::verify(
        &spec("buck"),
        &corpus("buck", "kicad-r1"),
        pcbc_verify::Judged::NoKicad(Box::new(pcbc_model::Fact::error("arbiter.no_kicad", "none"))),
        &opts(),
    );
    assert!(v.facts.iter().any(|f| f.code == "arbiter.no_kicad"));
    assert!(!v.ok);
    let fast = pcbc_verify::verify(&spec("buck"), &corpus("buck", "kicad-r1"), pcbc_verify::Judged::Fast, &opts());
    assert!(fast.arbiter.is_none() && fast.doc["mode"] == "fast");
    assert!(fast.facts.iter().all(|f| !f.code.starts_with("verify.")));
}

/// A project whose board cannot be read (a dangling symlink) is a fact in both modes, and the run is not ok: verify
/// never judges an unread board as a clean one.
#[test]
fn a_board_that_cannot_be_read_fails_the_run() {
    let ws = project_copy("buck", "kicad-r2");
    std::fs::remove_file(ws.path().join("buck.kicad_pcb")).unwrap();
    std::os::unix::fs::symlink(ws.path().join("gone.kicad_pcb"), ws.path().join("buck.kicad_pcb")).unwrap();
    for judged in [pcbc_verify::Judged::Fast, pcbc_verify::Judged::Full(&recorded("buck", "kicad-r2"))] {
        let v = pcbc_verify::verify(&spec("buck"), ws.path(), judged, &opts());
        let missing: Vec<&pcbc_model::Fact> = v.facts.iter().filter(|f| f.code == "project.missing").collect();
        assert_eq!(missing.len(), 1, "{:#?}", v.facts);
        assert!(missing[0].is_error() && missing[0].items == ["buck.kicad_pcb"]);
        assert!(!v.ok && v.doc["ok"] == false);
        assert!(v.arbiter.is_none());
    }
}


/// examples/buck in a workspace, its board.star with `extra` appended.
fn buck_spec_with(extra: &str) -> pcbc_ext::Workspace {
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
    let ws = pcbc_ext::Workspace::new("spec").unwrap();
    copy(&root().join("examples/buck"), std::path::Path::new(""), &ws);
    let mut text = std::fs::read_to_string(ws.path().join("buck.star")).unwrap();
    text.push_str(extra);
    ws.write("buck.star", text.as_bytes()).unwrap();
    ws
}

/// KiCad applies a pad's local clearance (its own, else its footprint's) before any rule, floored only at the board
/// minimum (`kat_local_pad_clearance_against_a_rules_file`), so an override can hold a pad below a compiled clearance in
/// KiCad's DRC: that is `arbiter.local_clearance`, with the three numbers. Hand-computed: a 0.3 mm KeepAway of FB from
/// SW; R_FB_TOP.2 (FB) set to 0.01 mm is held by KiCad at the board minimum, the fab's 0.1 mm, below 0.3 mm; its footprint
/// set to 0.2 mm holds both its pads at 0.2 mm, below 0.3 mm for the FB pad and above the 0.1 mm compiled for the 5V
/// pad; 0.5 mm is above every compiled clearance (KiCad then is the stricter method), and 0 is KiCad's "no override".
#[test]
fn a_local_clearance_below_the_compiled_rules_is_reported() {
    let spec = buck_spec_with("\nKeepAway(\"FB\", \"SW\", mm = 0.3, source = \"test: a keep-away above the fab's floor\")\n");
    let numbers = pcbc_verify::load(&spec.path().join("buck.star")).numbers;
    let text = std::fs::read_to_string(corpus("buck", "kicad-r2").join("buck.kicad_pcb")).unwrap();
    let k = read_board(&text);
    let r1 = k.footprints.iter().position(|f| f.reference == "R_FB_TOP").unwrap();
    assert_eq!(k.footprints[r1].pads.iter().map(|p| p.net.as_deref().unwrap()).collect::<Vec<_>>(), ["5V", "FB"]);
    assert!(pcbc_verify::full::local_clearances(&numbers, &k).is_empty(), "no override on the board");
    let with = |pad: Option<i64>, footprint: Option<i64>| {
        let mut k = k.clone();
        k.footprints[r1].pads[1].overrides.clearance = pad;
        k.footprints[r1].overrides.clearance = footprint;
        pcbc_verify::full::local_clearances(&numbers, &k)
            .iter()
            .map(|f| {
                assert_eq!(f.code, "arbiter.local_clearance");
                assert!(!f.is_error());
                (f.items[0].clone(), f.numbers["local"].value, f.numbers["kicad"].value, f.numbers["compiled"].value)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(with(Some(10_000), None), [("R_FB_TOP.2".to_string(), 0.01, 0.1, 0.3)]);
    assert_eq!(with(None, Some(200_000)), [("R_FB_TOP.2".to_string(), 0.2, 0.2, 0.3)]);
    assert_eq!(with(Some(500_000), None), []);
    assert_eq!(with(Some(0), None), []);
    assert_eq!(with(Some(0), Some(0)), []);
    // Read from the board's text and reported by verify, in fast mode as in full.
    let ws = project_copy("buck", "kicad-r2");
    let pad = "(net \"FB\")\n\t\t\t(uuid \"9332f0dc-75cc-4be4-a391-c0c68b2c6da7\")";
    assert_eq!(text.matches(pad).count(), 1);
    ws.write("buck.kicad_pcb", text.replace(pad, &pad.replace("(uuid", "(clearance 0.01)\n\t\t\t(uuid")).as_bytes()).unwrap();
    let v = pcbc_verify::verify(&spec.path().join("buck.star"), ws.path(), pcbc_verify::Judged::Fast, &opts());
    let facts: Vec<&pcbc_model::Fact> = v.facts.iter().filter(|f| f.code == "arbiter.local_clearance").collect();
    assert_eq!(facts.len(), 1, "{:#?}", v.facts.iter().map(|f| &f.code).collect::<Vec<_>>());
    assert_eq!(facts[0].items, ["R_FB_TOP.2"]);
}

/// A recording without KiCad's refilled fills is a fact, and full mode judges no fill as refilled: the run is not ok.
#[test]
fn a_missing_refill_is_a_fact_never_the_saved_fill() {
    let (board, arm) = ("buck", "kicad-r2");
    let ws = pcbc_ext::Workspace::new("recording").unwrap();
    for e in std::fs::read_dir(recording(board, arm)).unwrap().flatten() {
        if e.file_name() != "refilled.fills" {
            ws.write(&e.file_name().to_string_lossy(), &std::fs::read(e.path()).unwrap()).unwrap();
        }
    }
    let v = pcbc_verify::verify(&spec(board), &corpus(board, arm), pcbc_verify::Judged::Full(&pcbc_verify::Recorded { dir: ws.path().to_path_buf() }), &opts());
    let missing: Vec<&pcbc_model::Fact> = v.facts.iter().filter(|f| f.code == "ext.failed").collect();
    assert_eq!(missing.len(), 1, "{:#?}", v.facts.iter().map(|f| &f.code).collect::<Vec<_>>());
    assert!(missing[0].message.contains("refilled.fills"), "{}", missing[0].message);
    assert!(!v.ok);
    let a = v.arbiter.as_ref().unwrap();
    assert!(a.fills.is_empty() && !a.outputs.contains_key("refilled.kicad_pcb"));
    assert!(v.facts.iter().all(|f| f.code != "arbiter.fill_stale"));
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
            let (zone, point) = (text.find("ea168608-3897-4d5e-88a5-f398a4625bce").unwrap(), text.find("(xy 123.804843 85.300977)").unwrap());
            assert!(zone < point && !text[zone..point].contains("(zone"), "the point is GND_top's");
            bytes = text.replacen("(xy 123.804843 85.300977)", "(xy 123.804843 a)", 1).into_bytes();
        }
        ws.write(&e.file_name().to_string_lossy(), &bytes).unwrap();
    }
    let kicad_facts = |v: &pcbc_verify::Verified| -> Vec<pcbc_model::Fact> {
        v.facts.iter().filter(|f| f.code.starts_with("kicad.")).cloned().collect()
    };
    assert_eq!(kicad_facts(&verify(board, &corpus(board, arm), &recorded(board, arm))), []);
    let v = pcbc_verify::verify(&spec(board), &corpus(board, arm), pcbc_verify::Judged::Full(&pcbc_verify::Recorded { dir: ws.path().to_path_buf() }), &opts());
    let read = kicad_facts(&v);
    assert_eq!(read.iter().map(|f| (f.code.as_str(), f.severity)).collect::<Vec<_>>(), [("kicad.malformed", pcbc_model::Severity::Error)], "{read:#?}");
    assert!(read[0].message.starts_with("KiCad's refilled board: "), "{}", read[0].message);
    assert!(read[0].message.ends_with("(zone ea168608-3897-4d5e-88a5-f398a4625bce)"), "{}", read[0].message);
    assert_eq!(read[0].items.last().map(String::as_str), Some("ea168608-3897-4d5e-88a5-f398a4625bce"));
    assert!(read[0].at.is_none());
    assert!(!v.ok);
}

/// Verdicts differ between fast and full only with their cause listed (§25.10): on each corpus board's recording,
/// every verdict whose status differs from fast's is in `fast_full`, by KiCad's answers on the saved fills (`kicad`)
/// or by KiCad's refill (`fill`, with every fill the refill changed), and no other verdict is.
#[test]
fn fast_and_full_differ_only_with_their_cause() {
    let mut flips: BTreeMap<String, usize> = BTreeMap::new();
    for board in BOARDS {
        for arm in ARMS {
            let full = verify(board, &corpus(board, arm), &recorded(board, arm));
            let fast = pcbc_verify::verify(&spec(board), &corpus(board, arm), pcbc_verify::Judged::Fast, &opts());
            assert_eq!(full.verdicts.len(), fast.verdicts.len());
            let mut listed = full.fast_full.iter();
            for (f, u) in fast.verdicts.iter().zip(&full.verdicts) {
                assert_eq!((&f.req, f.property), (&u.req, u.property));
                if f.status == u.status {
                    continue;
                }
                let d = listed.next().unwrap_or_else(|| panic!("{board}/{arm}: {} {} not listed", u.req, u.property));
                assert_eq!((&d.req, d.property, d.fast, d.full), (&u.req, u.property, f.status, u.status), "{board}/{arm}");
                assert!(!d.by.is_empty() && d.by.iter().all(|b| b == "kicad" || b == "fill"), "{board}/{arm}: {d:?}");
                assert_eq!(d.by.iter().any(|b| b == "fill"), !d.fills.is_empty(), "{board}/{arm}: {d:?}");
                assert!(d.fills.iter().all(|x| x.saved_mm2 != x.refilled_mm2));
                *flips.entry(format!("{} {} by {}", d.property, if d.fast == pcbc_model::Status::Pass { "pass to" } else { "to" }, d.by.join("+"))).or_default() += 1;
            }
            assert!(listed.next().is_none(), "{board}/{arm}");
            assert_eq!(full.doc["fast_full"].as_array().unwrap().len(), full.fast_full.len());
        }
    }
    eprintln!("verdicts that differ between fast and full on the twelve recordings: {flips:?}");
}
