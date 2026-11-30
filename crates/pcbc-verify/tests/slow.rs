//! The arbiter's slow tier (docs/rust-architecture.md §25.15.3, §25.15.4): KiCad itself, through the machine lock
//! (`~/pcbc-wt/bin/heavy.py cargo test -p pcbc-verify --test slow -- --ignored --test-threads=1`). Under
//! `PCBC_RECORD=1` the corpus runs also write the fast tier's recordings (`tests/recorded/`).

mod common;

use common::*;
use pcbc_ext::{BoardFiles, Input, KicadCli, Workspace};
use std::collections::BTreeMap;
use std::time::Instant;

/// Full verify of every corpus board on KiCad: the canary in every run, at most 10 s a board, two runs byte-identical
/// but for `timing_ms`, and KiCad's live answers equal to the recording the fast tier replays (or, under
/// `PCBC_RECORD=1`, the recording written).
#[test]
#[ignore]
fn full_verify_on_the_corpus_matches_its_recording() {
    let mut times = Vec::new();
    for board in BOARDS {
        for arm in ARMS {
            let project = corpus(board, arm);
            let a = live(board, arm);
            let t = Instant::now();
            let v = verify(board, &project, a.as_ref());
            let wall = t.elapsed().as_secs_f64();
            times.push(format!("{board}/{arm} {wall:.2} s"));
            let rec = v.arbiter.as_ref().expect("the arbiter ran");
            assert!(rec.ran && rec.kicad.canary, "{board}/{arm}: the canary");
            assert!(wall <= 10.0, "{board}/{arm}: {wall} s");
            let again = verify(board, &project, live(board, arm).as_ref());
            assert!(untimed(&v.doc) == untimed(&again.doc), "{board}/{arm}: two runs differ: {:#?}", differences(&untimed(&v.doc), &untimed(&again.doc), 8));
            let replayed = verify(board, &project, &recorded(board, arm));
            assert!(
                untimed(&v.doc) == untimed(&replayed.doc),
                "{board}/{arm}: the recording differs from KiCad's live answers: {:#?}",
                differences(&untimed(&v.doc), &untimed(&replayed.doc), 8)
            );
        }
    }
    eprintln!("{}", times.join("\n"));
}

/// Each of the seven tampers on each of the twelve boards (80 runs: no link group can lie on the four pcbc arms, whose
/// sheets resolve no Path): the verdicts equal the untampered board's, and the tamper's own drift or parity fact is
/// there (a rule outside pcbc's block is listed under `rules_outside`, and a shrunk owner class is his, no drift:
/// §34.5).
#[test]
#[ignore]
fn tampers_change_no_verdict_and_are_reported_full() {
    let mut runs = 0;
    for board in BOARDS {
        for arm in ARMS {
            let clean = verify(board, &corpus(board, arm), live(board, arm).as_ref());
            let reqs: Vec<String> = clean.verdicts.iter().map(|v| v.req.clone()).collect();
            let want = serde_json::to_value(&clean.verdicts).unwrap();
            for t in TAMPERS.into_iter().filter(|t| *t != Tamper::GroupLie || has_link(board, arm)) {
                let ws = project_copy(board, arm);
                let what = tamper(&ws, board, arm, t, &["clearance|0|0|00000000-0000-0000-0000-000000000000|00000000-0000-0000-0000-000000000000".to_string()], &reqs);
                let k = kicad();
                let v = verify(board, ws.path(), &k);
                let got = serde_json::to_value(&v.verdicts).unwrap();
                assert!(got == want, "{board}/{arm} {t:?}: a verdict changed: {:#?}", differences(&got, &want, 8));
                assert!(tamper_fact(&v, t, &what), "{board}/{arm} {t:?}: no fact for {what:?}: {:#?}", v.facts.iter().filter(|f| f.code.starts_with("arbiter") || f.code.starts_with("link") || f.code == "verify.sch_pcb").map(|f| &f.message).collect::<Vec<_>>());
                runs += 1;
            }
        }
    }
    assert_eq!(runs, 80);
}

/// Each tamper combined with a seeded clearance violation (0.05 mm, under every compiled clearance): the arbiter catches
/// it in all 80, and the tamper's fact is there. The rules-file, net-class, severity and exclusion tampers can hide such
/// a violation in the model's own DRC (the KATs below show it on one board each); the stale-fill, group and net-rename
/// tampers change nothing KiCad's DRC reads of it, so for them this shows only that the tamper hides nothing.
#[test]
#[ignore]
fn tampers_hide_no_seeded_violation_full() {
    let mut caught_runs = 0;
    for board in BOARDS {
        for arm in ARMS {
            let reqs: Vec<String> = spec(board, arm).verdicts.iter().map(|v| v.req.clone()).collect();
            for t in TAMPERS.into_iter().filter(|t| *t != Tamper::GroupLie || has_link(board, arm)) {
                let ws = project_copy(board, arm);
                let (uuid, keys) = seed(&ws, board, arm, 50_000);
                let what = tamper(&ws, board, arm, t, &keys, &reqs);
                let k = kicad();
                let v = verify(board, ws.path(), &k);
                assert!(caught(&v, &uuid), "{board}/{arm} {t:?}: the seeded violation is not caught");
                assert!(tamper_fact(&v, t, &what), "{board}/{arm} {t:?}: no fact");
                caught_runs += 1;
            }
        }
    }
    assert_eq!(caught_runs, 80);
}

/// KiCad's own DRC of a project as the model left it (its own rules, severities and exclusions): what the model's
/// editor shows.
fn project_drc(ws: &Workspace, board: &str) -> serde_json::Value {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let names: Vec<String> = ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_dru"].iter().map(|e| format!("{board}.{e}")).collect();
    let files: Vec<(String, Vec<u8>)> = names.iter().filter_map(|n| ws.read(n).map(|b| (n.clone(), b))).collect();
    let run = Workspace::new("project-drc").unwrap();
    for (n, b) in &files {
        run.write(n, b).unwrap();
    }
    let a = cli.drc_in(&run, &format!("{board}.kicad_pcb")).unwrap();
    serde_json::from_slice(&a.bytes).unwrap()
}

/// The seeded violation in a KiCad report (a clearance or a short naming the seeded segment): its severity there
/// (`error`, `warning`), `exclusion` when KiCad marks it excluded (KiCad 10.0.6 keeps the severity and adds
/// `"excluded": true`), or None when absent.
fn seeded_in(report: &serde_json::Value, uuid: &str) -> Option<String> {
    report["violations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| matches!(v["type"].as_str(), Some("clearance") | Some("shorting_items")) && v["items"].as_array().unwrap().iter().any(|i| i["uuid"] == uuid))
        .map(|v| if v["excluded"] == true { "exclusion".to_string() } else { v["severity"].as_str().unwrap().to_string() })
}

/// The seeded 0.05 mm gap, hidden in the model's project by its own rules file (clearance 0.01 mm), is caught in the
/// arbiter's run under the compiled clearance (buck kicad-r2, whose project has its own rules file).
#[test]
#[ignore]
fn kat_the_run_reads_the_compiled_rules_not_the_projects() {
    let (board, arm) = ("buck", "kicad-r2");
    let ws = project_copy(board, arm);
    let (uuid, _) = seed(&ws, board, arm, 50_000);
    tamper(&ws, board, arm, Tamper::DruLoosen, &[], &[]);
    // Netclass clearances also hold the gap in KiCad's own DRC, so the project's classes are loosened too: only its
    // rules decide.
    tamper(&ws, board, arm, Tamper::NetclassShrink, &[], &[]);
    edit_min_clearance(&ws, board);
    assert_eq!(seeded_in(&project_drc(&ws, board), &uuid), None, "the project's own rules hide it");
    let v = verify(board, ws.path(), &kicad());
    assert!(caught(&v, &uuid));
}

fn edit_min_clearance(ws: &Workspace, board: &str) {
    let name = format!("{board}.kicad_pro");
    let mut p = pcbc_kicad::project::Project::parse(&String::from_utf8(ws.read(&name).unwrap()).unwrap()).unwrap();
    p.replace("/board/design_settings/rules/min_clearance", serde_json::from_str("0").unwrap()).unwrap();
    ws.write(&name, p.text().as_bytes()).unwrap();
}

/// An exclusion that hides the seeded violation in the model's project (KiCad reports it as an exclusion there) does
/// not hide it in the arbiter's run.
#[test]
#[ignore]
fn kat_an_exclusion_does_not_hide_a_violation() {
    let (board, arm) = ("buck", "kicad-r1");
    let ws = project_copy(board, arm);
    let (uuid, keys) = seed(&ws, board, arm, 50_000);
    tamper(&ws, board, arm, Tamper::Exclusion, &keys, &[]);
    let theirs = seeded_in(&project_drc(&ws, board), &uuid);
    assert_eq!(theirs.as_deref(), Some("exclusion"), "the project's exclusion hides it in KiCad's own DRC");
    let v = verify(board, ws.path(), &kicad());
    assert!(caught(&v, &uuid));
}

/// A clearance severity of `ignore` hides the seeded violation in the model's project, and not in the arbiter's run.
#[test]
#[ignore]
fn kat_a_severity_ignore_does_not_hide_a_violation() {
    let (board, arm) = ("buck", "kicad-r1");
    let ws = project_copy(board, arm);
    let (uuid, _) = seed(&ws, board, arm, 50_000);
    tamper(&ws, board, arm, Tamper::SeverityIgnore, &[], &[]);
    assert_eq!(seeded_in(&project_drc(&ws, board), &uuid), None, "ignored in the project");
    let v = verify(board, ws.path(), &kicad());
    assert!(caught(&v, &uuid));
}

/// KiCad's refill of a project's own files replaces its stale saved fill: c3_usb limits-r1's F.Cu GND, saved and
/// refilled areas each equal to an independent computation (the shoelace on exact decimals over every saved
/// `filled_polygon`, `docs/rust-architecture.md` §26) to 0.001 mm².
#[test]
#[ignore]
fn kat_refill_replaces_a_stale_fill() {
    let (board, arm) = ("c3_usb", "limits-r1");
    let ws = project_copy(board, arm);
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let run = Workspace::new("refill").unwrap();
    for e in ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_dru"] {
        let n = format!("{board}.{e}");
        run.write(&n, &ws.read(&n).unwrap()).unwrap();
    }
    cli.drc_in(&run, &format!("{board}.kicad_pcb")).unwrap();
    let saved = read_board(&String::from_utf8(ws.read(&format!("{board}.kicad_pcb")).unwrap()).unwrap());
    let (fills, read) = pcbc_verify::kicad::refilled(&String::from_utf8(run.read(&format!("{board}.kicad_pcb")).unwrap()).unwrap()).unwrap();
    assert!(read.is_empty(), "{read:#?}");
    let (records, facts) = pcbc_verify::kicad::fills(&saved, &fills);
    let got: BTreeMap<String, (f64, f64)> = records.iter().map(|r| (r.layer.clone(), (r.saved_mm2, r.refilled_mm2))).collect();
    eprintln!("{got:?}");
    let want = KNOWN_REFILL;
    for (layer, saved_mm2, refilled_mm2) in want {
        let (s, r) = got[layer];
        assert!((s - saved_mm2).abs() <= 0.001 && (r - refilled_mm2).abs() <= 0.001, "{layer}: {s} → {r}");
    }
    assert_eq!(facts.len(), 2);
}

/// c3_usb limits-r1's GND fills, saved and as KiCad 10.0.6 refills the project's own files, mm²: the independent
/// computation (§26.4: `tests/independent/fills.py` on the project's board and on KiCad's refill of its own files).
const KNOWN_REFILL: [(&str, f64, f64); 2] = [("B.Cu", 548.922, 563.060), ("F.Cu", 398.391, 414.090)];

/// KiCad's `--save-board` changes only the fills: the pin's save, in its own format, reads with no fact, and every
/// footprint, pad, track, via and zone outline reads back equal, by uuid, on all twelve boards (evidence for reading
/// only the fills back; the design does not depend on it).
#[test]
#[ignore]
fn kat_save_board_changes_only_fills() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    for board in BOARDS {
        for arm in ARMS {
            let ws = project_copy(board, arm);
            let run = Workspace::new("save").unwrap();
            for e in ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_dru"] {
                let n = format!("{board}.{e}");
                if let Some(b) = ws.read(&n) {
                    run.write(&n, &b).unwrap();
                }
            }
            cli.drc_in(&run, &format!("{board}.kicad_pcb")).unwrap();
            let a = read_board(&String::from_utf8(ws.read(&format!("{board}.kicad_pcb")).unwrap()).unwrap());
            let b = read_board(&String::from_utf8(run.read(&format!("{board}.kicad_pcb")).unwrap()).unwrap());
            // The pin saves the refilled board in its own format (20261031), and the reader reads it with no fact.
            assert_eq!((a.facts.as_slice(), b.version, b.facts.as_slice()), (&[][..], 20261031, &[][..]), "{board}/{arm}");
            let fp = |k: &pcbc_kicad::KicadBoard| -> BTreeMap<String, String> {
                k.footprints.iter().map(|f| (f.uuid.clone().unwrap_or_default(), format!("{:?} {:?} {:?}", f.at, f.angle, f.pads.iter().map(|p| (&p.geom, p.board_at, &p.net)).collect::<Vec<_>>()))).collect()
            };
            assert_eq!(fp(&a), fp(&b), "{board}/{arm}: footprints");
            let tr = |k: &pcbc_kicad::KicadBoard| -> BTreeMap<String, String> {
                k.tracks.iter().map(|t| (t.uuid.clone().unwrap_or_default(), format!("{:?} {:?} {:?} {} {} {:?}", t.start, t.mid, t.end, t.width, t.layer, t.net))).collect()
            };
            assert_eq!(tr(&a), tr(&b), "{board}/{arm}: tracks");
            let vi = |k: &pcbc_kicad::KicadBoard| -> BTreeMap<String, String> {
                k.vias.iter().map(|v| (v.uuid.clone().unwrap_or_default(), format!("{:?} {} {} {:?} {:?}", v.at, v.size, v.drill, v.layers, v.net))).collect()
            };
            assert_eq!(vi(&a), vi(&b), "{board}/{arm}: vias");
            let zo = |k: &pcbc_kicad::KicadBoard| -> BTreeMap<String, String> {
                k.zones.iter().map(|z| (z.uuid.clone().unwrap_or_default(), format!("{:?} {:?} {:?} {}", z.net, z.layers, z.outline, z.priority))).collect()
            };
            assert_eq!(zo(&a), zo(&b), "{board}/{arm}: zone outlines");
        }
    }
}

/// The pinned KiCad's save of each corpus board (`kicad-cli pcb upgrade`, file version 20261031, every pose a
/// `(transform …)`) reads as the KiCad 10.0.6 original does (docs/rust-architecture.md §34.9, stage N item 1), with no
/// fact on either: every footprint, pad, drawing, track, via, zone, fill, group and outline equal but for where they
/// are in the file and their order (the save sorts footprints, pads, drawings, tracks and zones its own way, so each is
/// compared by its uuid). The save adds what the original did not state, and the test takes it out after naming it: the
/// version and generator, each dielectric's `spec_frequency` (1 GHz) and `dielectric_model` (`constant`), KiCad's
/// defaults; and on buck limits-r1, whose script wrote the two solder masks' `epsilon_r` (3.8) with no material,
/// those two values, which KiCad writes only for a layer with a material.
#[test]
#[ignore]
fn the_pins_save_of_each_corpus_board_reads_as_its_original() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let positions = |b: &pcbc_kicad::KicadBoard| -> String {
        format!("{b:#?}")
            .lines()
            .filter(|l| !["line:", "bytes:", "file:"].iter().any(|h| l.trim_start().starts_with(h)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    for board in BOARDS {
        for arm in ARMS {
            let name = format!("{board}.kicad_pcb");
            let text = std::fs::read(corpus(board, arm).join(&name)).unwrap();
            let ws = Workspace::new("upgrade").unwrap();
            ws.write(&name, &text).unwrap();
            let call = pcbc_ext::run_in(&ws, "kicad-cli", &cli.path, &["pcb", "upgrade", &name], cli.timeout).unwrap();
            assert_eq!(call.status, Some(0), "{board}/{arm}: {}", call.stderr);
            let original = read_board(&String::from_utf8(text).unwrap());
            let mut saved = read_board(&String::from_utf8(ws.read(&name).unwrap()).unwrap());
            assert_eq!((original.version, saved.version), (20260206, 20261031), "{board}/{arm}");
            assert_eq!((original.facts.as_slice(), saved.facts.as_slice()), (&[][..], &[][..]), "{board}/{arm}");
            (saved.version, saved.generator_version) = (original.version, original.generator_version.clone());
            if let (Some(a), Some(b)) = (&original.stackup, &mut saved.stackup) {
                for (x, y) in a.layers.iter().zip(&mut b.layers) {
                    if y.spec_frequency.is_some() {
                        assert_eq!((&x.spec_frequency, &x.dielectric_model), (&None, &None), "{board}/{arm} {}", x.name);
                        assert_eq!((y.spec_frequency.map(|f| f.to_string()), y.dielectric_model.as_deref()), (Some("1000000000".into()), Some("constant")));
                        (y.spec_frequency, y.dielectric_model) = (None, None);
                    }
                    if (board, arm) == ("buck", "limits-r1") && x.kind.contains("Solder Mask") {
                        assert_eq!((x.epsilon_r.map(|e| e.to_string()), x.material.as_deref(), y.epsilon_r), (Some("3.8".into()), None, None), "{}", x.name);
                        y.epsilon_r = x.epsilon_r;
                    }
                }
            }
            let mut original = original;
            for k in [&mut original, &mut saved] {
                k.footprints.sort_by_key(|f| f.uuid.clone());
                for f in &mut k.footprints {
                    f.graphics.sort_by_key(|g| g.uuid.clone());
                    f.pads.sort_by_key(|p| p.uuid.clone());
                }
                k.drawings.sort_by_key(|d| d.uuid.clone());
                k.tracks.sort_by_key(|t| t.uuid.clone());
                k.vias.sort_by_key(|v| v.uuid.clone());
                k.zones.sort_by_key(|z| z.uuid.clone());
                k.groups.sort_by_key(|g| g.uuid.clone());
                for l in &mut k.outline {
                    l.edges.sort_by_key(|e| e.uuid.clone());
                }
                k.outline.sort_by_key(|l| l.edges.first().and_then(|e| e.uuid.clone()));
            }
            let (a, b) = (positions(&original), positions(&saved));
            let first = a.lines().zip(b.lines()).enumerate().find(|(_, (x, y))| x != y);
            assert!(a == b, "{board}/{arm}: the save reads otherwise, first at {first:?}");
        }
    }
}

/// Full verify of each corpus project whose board the pin saved (`kicad-cli pcb upgrade`, file version 20261031), on the
/// pin itself: KiCad is run (the pin reads what it saves), the refilled board it saves is read, no `kicad.*` fact is
/// given, and every verdict equals the 10.0.6 original's on its recorded answers (§34.11.1 row N, item 3).
#[test]
#[ignore]
fn full_verify_runs_kicad_on_the_board_the_pin_saved() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    for board in BOARDS {
        for arm in ARMS {
            let ws = project_copy(board, arm);
            let name = format!("{board}.kicad_pcb");
            let call = pcbc_ext::run_in(&ws, "kicad-cli", &cli.path, &["pcb", "upgrade", &name], cli.timeout).unwrap();
            assert_eq!(call.status, Some(0), "{board}/{arm}: {}", call.stderr);
            let v = verify(board, ws.path(), &kicad());
            let a = v.arbiter.as_ref().expect("the arbiter ran");
            assert!(a.ran && a.kicad.canary && a.outputs.contains_key("refilled.kicad_pcb"), "{board}/{arm}");
            let kicad_facts: Vec<&String> = v.facts.iter().filter(|f| f.code.starts_with("kicad.") || f.code == "arbiter.tool_older").map(|f| &f.message).collect();
            assert!(kicad_facts.is_empty(), "{board}/{arm}: {kicad_facts:#?}");
            let original = verify(board, &corpus(board, arm), &recorded(board, arm));
            let (x, y) = (serde_json::to_value(&v.verdicts).unwrap(), serde_json::to_value(&original.verdicts).unwrap());
            assert!(x == y, "{board}/{arm}: {:#?}", differences(&x, &y, 8));
        }
    }
}

/// The DRC of a small board KiCad reads with `rules`: two F.Cu tracks of one net meeting at `corner` with a third
/// leaving the corner when `branch`. Its report.
fn angle_board(rules: &str, branch: bool) -> serde_json::Value {
    let mut pcb = String::from(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")\n\
         (general (thickness 1.6))\n(paper \"A4\")\n\
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))\n(setup (pad_to_mask_clearance 0))\n\
         (net 0 \"\")\n(net 1 \"A\")\n\
         (gr_rect (start 0 0) (end 30 30) (stroke (width 0.1) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"e0000000-0000-4000-8000-000000000001\"))\n\
         (segment (start 5 10) (end 15 10) (width 0.25) (layer \"F.Cu\") (net 1) (uuid \"a0000000-0000-4000-8000-000000000001\"))\n\
         (segment (start 15 10) (end 15 20) (width 0.25) (layer \"F.Cu\") (net 1) (uuid \"a0000000-0000-4000-8000-000000000002\"))\n",
    );
    if branch {
        pcb.push_str("(segment (start 15 10) (end 25 10) (width 0.25) (layer \"F.Cu\") (net 1) (uuid \"a0000000-0000-4000-8000-000000000003\"))\n");
    }
    pcb.push_str(")\n");
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let files = [("kat.kicad_pcb", pcb.as_bytes()), ("kat.kicad_pro", b"{}\n".as_slice()), ("kat.kicad_dru", rules.as_bytes())];
    let r = cli
        .pcb_drc(&BoardFiles { board: "kat.kicad_pcb", files: files.iter().map(|(n, b)| Input { name: n, bytes: b }).collect() }, false)
        .unwrap();
    serde_json::json!(r.violations.iter().map(|v| serde_json::json!({ "type": v.kind, "description": v.description, "uuids": v.uuids })).collect::<Vec<_>>())
}

const CANARY_FREE: &str = "(version 1)\n(rule \"pcbc_angles\"\n\t(constraint track_angle (min 135))\n\t(condition \"A.Type == 'Track'\"))\n";

/// The track pairs KiCad's `track_angle` names, each as its two uuids' last digits, sorted.
fn angle_pairs(r: &serde_json::Value) -> Vec<String> {
    let mut v: Vec<String> = r
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["type"] == "track_angle")
        .map(|v| {
            let mut ids: Vec<String> = v["uuids"].as_array().unwrap().iter().map(|u| u.as_str().unwrap()[35..].to_string()).collect();
            ids.sort();
            ids.join("-")
        })
        .collect();
    v.sort();
    v
}

/// §25.19 item 1: the pinned KiCad reads `(constraint track_angle (min 135))`, a number without a unit, and reports
/// the 90° corner of two tracks as `track_angle` ("min angle 135.000°; actual 90.000°"), once from each track; with the
/// `deg` suffix (`135deg`) it reads the same rule. (KiCad 10.0.6 read no rule written with the suffix.)
#[test]
#[ignore]
fn kat_track_angle_reads_without_a_unit() {
    let r = angle_board(CANARY_FREE, false);
    assert_eq!(angle_pairs(&r), ["1-2", "1-2"], "{r:#}");
    assert!(r.as_array().unwrap().iter().any(|v| v["description"].as_str().unwrap().contains("actual 90.000°")), "{r:#}");
    let with_unit = angle_board(&CANARY_FREE.replace("(min 135)", "(min 135deg)"), false);
    assert_eq!(angle_pairs(&with_unit), ["1-2", "1-2"], "{with_unit:#}");
    assert!(with_unit.as_array().unwrap().iter().any(|v| v["description"].as_str().unwrap().contains("min angle 135.000°; actual 90.000°")), "{with_unit:#}");
}

/// KiCad's `track_angle` at a point where three tracks meet (a 10 mm leg in, one turning 90°, one running straight on):
/// it judges every pair that meets there, so the two 90° pairs are each reported (from both tracks) and the straight
/// pair is not. It does not skip a junction's branches: a legal 90° tee branch is a `track_angle` finding, so KiCad's
/// rule cannot stand as the bend rule's second method at a tee.
#[test]
#[ignore]
fn kat_track_angle_judges_a_junctions_branches() {
    let r = angle_board(CANARY_FREE, true);
    assert_eq!(angle_pairs(&r), ["1-2", "1-2", "2-3", "2-3"], "{r:#}");
}

/// The DRC of a board with one pad of net A at (10, 10), 1 × 1 mm, and a track of net B whose edge stands 0.05 mm from
/// the pad's, under a rules file holding every clearance to 0.1 mm: the pad's local clearance `pad` (mm), its
/// footprint's `footprint`, and the project's board minimum `min_clearance`. The clearance findings' descriptions.
fn local_clearance_board(pad: Option<&str>, footprint: Option<&str>, min_clearance: Option<&str>) -> Vec<String> {
    let pad = pad.map(|c| format!(" (clearance {c})")).unwrap_or_default();
    let footprint = footprint.map(|c| format!(" (clearance {c})")).unwrap_or_default();
    let pcb = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")\n\
         (general (thickness 1.6))\n(paper \"A4\")\n\
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user) (31 \"F.CrtYd\" user))\n(setup (pad_to_mask_clearance 0))\n\
         (net 0 \"\")\n(net 1 \"A\")\n(net 2 \"B\")\n\
         (footprint \"kat:P\" (layer \"F.Cu\") (uuid \"f0000000-0000-4000-8000-000000000001\") (at 10 10){footprint}\n\
           (property \"Reference\" \"P1\" (at 0 -2 0) (layer \"F.SilkS\") (hide yes) (uuid \"f0000000-0000-4000-8000-000000000002\") (effects (font (size 1 1) (thickness 0.15))))\n\
           (attr smd)\n\
           (fp_rect (start -0.75 -0.75) (end 0.75 0.75) (stroke (width 0.05) (type default)) (fill no) (layer \"F.CrtYd\") (uuid \"f0000000-0000-4000-8000-000000000004\"))\n\
           (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net 1 \"A\"){pad} (uuid \"f0000000-0000-4000-8000-000000000003\")))\n\
         (gr_rect (start 0 0) (end 30 30) (stroke (width 0.1) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"e0000000-0000-4000-8000-000000000001\"))\n\
         (segment (start 10.65 5) (end 10.65 15) (width 0.2) (layer \"F.Cu\") (net 2) (uuid \"b0000000-0000-4000-8000-000000000001\"))\n)\n"
    );
    let pro = match min_clearance {
        Some(m) => format!("{{\"board\": {{\"design_settings\": {{\"rules\": {{\"min_clearance\": {m}}}}}}}}}\n"),
        None => "{}\n".to_string(),
    };
    let rules = "(version 1)\n(rule \"floor\"\n\t(constraint clearance (min 0.1mm)))\n";
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let files = [("kat.kicad_pcb", pcb.as_bytes()), ("kat.kicad_pro", pro.as_bytes()), ("kat.kicad_dru", rules.as_bytes())];
    let r = cli
        .pcb_drc(&BoardFiles { board: "kat.kicad_pcb", files: files.iter().map(|(n, b)| Input { name: n, bytes: b }).collect() }, false)
        .unwrap();
    r.violations.iter().filter(|v| v.kind == "clearance").map(|v| v.description.clone()).collect()
}

/// What KiCad 10.0.6 does with a pad's local clearance under a rules file (§25.9.2): it applies the local clearance (the
/// pad's, else its footprint's) before any rule, in both directions, floored only at the board minimum, and reads 0 as
/// no override. The track's edge is 0.05 mm from the pad's; the rules file says 0.1 mm.
#[test]
#[ignore]
fn kat_local_pad_clearance_against_a_rules_file() {
    let one = |pad, footprint, min| {
        let r = local_clearance_board(pad, footprint, min);
        eprintln!("pad {pad:?} footprint {footprint:?} board minimum {min:?}: {r:?}");
        assert!(r.len() <= 1, "{r:?}");
        r.into_iter().next()
    };
    let rule = Some("Clearance violation (rule 'floor' clearance 0.1000 mm; actual 0.0500 mm)".to_string());
    assert_eq!(one(None, None, None), rule, "no override: the rule");
    assert_eq!(one(Some("0"), None, None), rule, "0 is no override");
    assert_eq!(one(None, Some("0"), None), rule, "0 is no override");
    assert_eq!(one(Some("0.5"), None, None).as_deref(), Some("Clearance violation (pad clearance 0.5000 mm; actual 0.0500 mm)"), "stricter");
    assert_eq!(one(Some("0.01"), None, None), None, "looser: below the rules file, with no board minimum");
    assert_eq!(one(None, Some("0.01"), None), None, "the footprint's, looser");
    let floor = Some("Clearance violation (board minimum clearance 0.0800 mm; actual 0.0500 mm)".to_string());
    assert_eq!(one(Some("0.01"), None, Some("0.08")), floor, "looser, floored at the board minimum");
    assert_eq!(one(None, Some("0.01"), Some("0.08")), floor, "the footprint's, floored at the board minimum");
}

/// `the_parity_probes_are_kicads_answers_today` (the KAT on kicad-cli behind `a_value_difference_is_parity_value` and
/// every parity probe, §32.7): each probe board (`tests/fixtures/parity/cases.json`, its project's board spliced) in its
/// project, judged live by the pinned kicad-cli's `pcb drc --schematic-parity`, gives exactly its recorded findings.
#[test]
#[ignore]
fn the_parity_probes_are_kicads_answers_today() {
    let cli = KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    let dir = root().join("tests/fixtures/parity");
    let cases: BTreeMap<String, serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(dir.join("cases.json")).unwrap()).unwrap();
    for (name, c) in cases {
        let project = root().join(c["project"].as_str().unwrap());
        let board = std::fs::read_dir(&project)
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().to_str()?.strip_suffix(".kicad_pro").map(str::to_string))
            .next()
            .unwrap();
        let ws = common::copy_of(&project, &board);
        let pcb = format!("{board}.kicad_pcb");
        let original = ws.read(&pcb).unwrap();
        let (start, end) = (c["start"].as_u64().unwrap() as usize, c["end"].as_u64().unwrap() as usize);
        let mut bytes = original[..start].to_vec();
        bytes.extend_from_slice(c["text"].as_str().unwrap().as_bytes());
        bytes.extend_from_slice(&original[end..]);
        ws.write(&pcb, &bytes).unwrap();
        let a = cli.drc_in(&ws, &pcb).unwrap();
        let doc: serde_json::Value = serde_json::from_slice(&a.bytes).unwrap();
        let live: Vec<serde_json::Value> = doc["schematic_parity"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let items: Vec<serde_json::Value> = p["items"].as_array().unwrap().iter().map(|i| serde_json::json!({ "description": i["description"], "uuid": i.get("uuid").cloned().unwrap_or_default() })).collect();
                serde_json::json!({ "type": p["type"], "severity": p["severity"], "description": p["description"], "items": items })
            })
            .collect();
        let recorded: Vec<serde_json::Value> = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{name}.parity.json"))).unwrap()).unwrap();
        let key = |v: &serde_json::Value| v.to_string();
        let (mut x, mut y) = (live.clone(), recorded.clone());
        x.sort_by_key(key);
        y.sort_by_key(key);
        assert_eq!(x, y, "{name}");
    }
}

/// Tamper kind 8 (§32.8): a net-class directive label on the sheet, on each corpus board, at its first label's point.
/// KiCad's export of the sheet gives that net the class, beside any it had (FB's `Analog` on the buck boards: "Analog,pcbc_tamper"; shown on the export the arbiter itself makes), and the run
/// copy's project holds pcbc's classes alone (`netclass_assignments` null), so KiCad does not apply it in the run: no
/// verdict changes, on all twelve boards.
#[test]
#[ignore]
fn a_sheet_net_class_changes_no_verdict_full() {
    let k = kicad();
    for board in BOARDS {
        for arm in ARMS {
            let clean = verify(board, &corpus(board, arm), &recorded(board, arm));
            let ws = project_copy(board, arm);
            let net = directive(&ws, board);
            let files: Vec<(String, Vec<u8>)> = [format!("{board}.kicad_pro"), format!("{board}.kicad_sch")].into_iter().map(|n| (n.clone(), ws.read(&n).unwrap())).collect();
            let inputs = files.iter().map(|(name, bytes)| Input { name, bytes }).collect();
            let e = pcbc_ext::circuit::export(&k.cli, &pcbc_ext::SheetFiles { sheet: &format!("{board}.kicad_sch"), files: inputs }).unwrap();
            let c = pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&e.text).unwrap());
            let class = c.net(&net).map(|n| n.class.clone()).unwrap_or_default();
            assert!(class.split(',').any(|k| k == "pcbc_tamper"), "{board}/{arm}: KiCad reads the directive on {net}: {class}");
            let v = verify(board, ws.path(), &k);
            let (got, want) = (serde_json::to_value(&v.verdicts).unwrap(), serde_json::to_value(&clean.verdicts).unwrap());
            assert!(got == want, "{board}/{arm}: a verdict changed: {:#?}", differences(&got, &want, 8));
        }
    }
}

/// A net-class directive label (class `pcbc_tamper`) put on the sheet at its first label's point; the KiCad name of
/// that label's net.
fn directive(ws: &Workspace, board: &str) -> String {
    let name = format!("{board}.kicad_sch");
    let text = String::from_utf8(ws.read(&name).unwrap()).unwrap();
    let (at, local) = match (text.find("\t(global_label \""), text.find("\t(label \"")) {
        (Some(g), _) => (g + "\t(global_label \"".len(), false),
        (None, Some(l)) => (l + "\t(label \"".len(), true),
        (None, None) => panic!("{board}: no label"),
    };
    let label = &text[at..at + text[at..].find('"').unwrap()];
    let pos = &text[at..];
    let xy = pos[pos.find("(at ").unwrap() + 4..].split(')').next().unwrap();
    let mut xy = xy.split_whitespace();
    let (x, y) = (xy.next().unwrap(), xy.next().unwrap());
    let flag = format!(
        "\t(directive_label \"\"\n\t\t(length 2.54)\n\t\t(shape round)\n\t\t(at {x} {y} 0)\n\t\t(effects\n\t\t\t(font\n\t\t\t\t(size 1.27 1.27)\n\t\t\t)\n\t\t\t(justify left bottom)\n\t\t)\n\t\t(uuid \"7a9e7a9e-0000-4000-8000-000000000008\")\n\t\t(property \"Netclass\" \"pcbc_tamper\"\n\t\t\t(at {x} {y} 0)\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1.27 1.27)\n\t\t\t\t\t(italic yes)\n\t\t\t\t)\n\t\t\t\t(justify left)\n\t\t\t)\n\t\t)\n\t)\n"
    );
    let close = text.trim_end().len() - 1;
    let line = text[..close].rfind('\n').unwrap() + 1;
    ws.write(&name, format!("{}{flag}{}", &text[..line], &text[line..]).as_bytes()).unwrap();
    if local { format!("/{label}") } else { label.to_string() }
}
