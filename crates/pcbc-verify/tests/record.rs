//! The record a model reads (docs/rust-architecture.md §25.11, §32.8: `pcbc.verify/3`) and the review lens (§25.9.7),
//! on the h2h corpus under its physics files, verified without KiCad; the gate's runs by the arbiter, on KiCad's
//! recorded answers.

mod common;

use pcbc_verify::Verified;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const ARMS: [&str; 6] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"];
const SPECS: [(&str, &[&str]); 2] =
    [("buck", &["buck.physics.star", "buck.gate-h2h.physics.star"]), ("c3_usb", &["c3_usb.physics.star", "c3_usb.gate.physics.star"])];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

/// Verify without KiCad of a copy of the corpus project (the run caches its circuit in the project) under a physics
/// file.
fn without_kicad(physics: &str, board: &str, arm: &str) -> Verified {
    let ws = common::project_copy(board, arm);
    pcbc_verify::verify(ws.path(), Some(&root().join(physics)), common::no_kicad(), &common::cached_opts(board, arm))
}

/// Every corpus board under each of its physics files, verified without KiCad.
fn all() -> Vec<(String, Verified)> {
    let mut out = Vec::new();
    for (b, specs) in SPECS {
        for s in specs {
            for arm in ARMS {
                out.push((format!("{s} {b}/{arm}"), without_kicad(s, b, arm)));
            }
        }
    }
    out
}

fn keys(v: &Value) -> BTreeSet<String> {
    v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

fn set(words: &[&str]) -> BTreeSet<String> {
    words.iter().map(|w| w.to_string()).collect()
}

/// `verify_json_has_one_shape`: the record's keys are §25.11's and §32.8's (`closure` and `board`, P1); every open item, unchecked item, fact, verdict and
/// measure has one set of keys, whatever it holds.
#[test]
fn verify_json_has_one_shape() {
    let top = set(&[
        "schema", "ok", "physics", "closure", "project", "board", "circuit", "summary", "open", "unchecked", "requirements", "verdicts", "facts",
        "arbiter", "rules_outside", "kicad_moved", "baseline", "stamp", "timing_ms",
    ]);
    let circuit = set(&["sheets", "parts", "nets", "record", "kicad", "cached"]);
    let open = set(&["rank", "kind", "code", "req", "property", "fact", "numbers", "places", "physics", "facts"]);
    let limit = set(&["value", "unit", "source"]);
    let unchecked = set(&["req", "property", "stage", "reason", "blocker", "evidence"]);
    let place = set(&["file", "item", "uuid", "layer", "at_mm", "line"]);
    let measure = set(&["name", "measured", "lo", "hi", "limit", "keep", "items", "at"]);
    let mut seen = (0, 0, 0);
    for (name, v) in all() {
        let d = &v.doc;
        assert_eq!(keys(d), top, "{name}");
        assert_eq!(d["schema"], "pcbc.verify/3");
        assert_eq!(keys(&d["circuit"]), circuit, "{name}");
        assert_eq!(keys(&d["board"]), set(&["file", "sha"]), "{name}");
        assert_eq!(d["closure"].as_str().map(str::len), Some(64), "{name}");
        assert_eq!(d["circuit"]["kicad"], pcbc_ext::PINNED_KICAD, "{name}");
        assert_eq!(keys(&d["summary"]), set(&["requirements", "pass", "fail", "not_checked", "errors", "warnings", "notes", "regressions", "improvements"]), "{name}");
        for o in d["open"].as_array().unwrap() {
            assert_eq!(keys(o), open, "{name}: {o}");
            for p in o["places"].as_array().unwrap() {
                assert_eq!(keys(p), place, "{name}: {p}");
            }
            if let Some(l) = o["numbers"].get("limit").filter(|l| !l.is_null()) {
                assert_eq!(keys(l), limit, "{name}: {o}");
            }
            seen.0 += 1;
        }
        for u in d["unchecked"].as_array().unwrap() {
            assert_eq!(keys(u), unchecked, "{name}: {u}");
            seen.1 += 1;
        }
        let fact_keys = keys(&d["facts"][0]);
        for f in d["facts"].as_array().unwrap() {
            assert_eq!(keys(f), fact_keys, "{name}");
        }
        for v in d["verdicts"].as_array().unwrap() {
            for m in v["evidence"].as_array().unwrap() {
                assert_eq!(keys(m), measure, "{name}: {m}");
                assert!(m["limit"].is_null() || !m["keep"].is_null(), "{name}: a measure with a limit says which side it keeps: {m}");
                seen.2 += 1;
            }
        }
    }
    assert!(seen.0 > 100 && seen.1 > 50 && seen.2 > 100, "{seen:?}");
}

/// `every_open_item_has_a_place_or_a_physics_line`: on every corpus board under each physics file, each open item
/// names a place or a line of the physics file, but `arbiter.no_kicad`, which is said of the run and stands on no file.
/// A place on the board is in the project's board file with a line; one on the sheet is a symbol of the project's
/// sheet, by its uuid, or a net of it.
#[test]
fn every_open_item_has_a_place_or_a_physics_line() {
    for (name, v) in all() {
        let board = v.doc["project"].as_str().unwrap().replace(".kicad_pro", ".kicad_pcb");
        let sheet = v.doc["project"].as_str().unwrap().replace(".kicad_pro", ".kicad_sch");
        for o in v.doc["open"].as_array().unwrap() {
            let places = o["places"].as_array().unwrap();
            assert!(!places.is_empty() || o["physics"].is_object() || o["code"] == "arbiter.no_kicad", "{name}: {o}");
            for p in places {
                if p["file"] == sheet.as_str() {
                    let item = p["item"].as_str().unwrap();
                    assert!((item.starts_with("Symbol ") && p["uuid"].is_string()) || item.starts_with("Net "), "{name}: {p}");
                } else {
                    assert_eq!(p["file"], board.as_str(), "{name}: {p}");
                    assert!(p["line"].as_u64().is_some_and(|l| l > 0), "{name}: {p}");
                }
            }
            if let Some(s) = o["physics"].as_object() {
                let file = s["file"].as_str().unwrap();
                assert!(file == sheet || (file.ends_with(".star") && s["line"].as_u64().unwrap() > 0), "{name}: {o}");
            }
        }
    }
}

/// `every_open_item_with_a_limit_names_its_source` (§32.8): on every corpus board under each physics file, every open
/// item held to a number has a limit, and the limit names where it comes from: the requirement's citation for a
/// verdict, the part entry's `ratings_source` for a rating, the fab profile's cite for a fab limit (`judge.sliver`'s
/// clearance), the owner's decision (`judge.tee`'s span), a derivation's standard. A fact held to a number is one whose
/// numbers carry `required`, or a rating's.
#[test]
fn every_open_item_with_a_limit_names_its_source() {
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for (name, v) in all() {
        for o in v.doc["open"].as_array().unwrap() {
            let held = o["kind"] == "verdict" || o["numbers"].get("required").is_some() || o["code"].as_str().is_some_and(|c| c.starts_with("part.rating"));
            let limit = o["numbers"].get("limit").filter(|l| !l.is_null());
            if !held || (o["kind"] == "verdict" && limit.is_none()) {
                continue;
            }
            let l = limit.unwrap_or_else(|| panic!("{name}: held to a number with no limit: {o}"));
            let source = l["source"].as_str().unwrap_or_else(|| panic!("{name}: a limit with no source: {o}"));
            assert!(!source.is_empty(), "{name}: {o}");
            *named.entry(o["code"].as_str().unwrap_or("verdict").to_string()).or_default() += 1;
        }
    }
    for code in ["verdict", "judge.sliver", "judge.tee"] {
        assert!(named.get(code).copied().unwrap_or(0) > 0, "{code}: {named:?}");
    }
}

/// The group an open item stands in (§25.11's order): the spec and project, the board's own findings, the
/// requirements, KiCad's answers, drift, the baseline.
fn group(o: &Value) -> u8 {
    if o["kind"] == "verdict" || !o["req"].is_null() {
        return 2;
    }
    let code = o["code"].as_str().unwrap();
    match code.split('.').next().unwrap() {
        "judge" | "hygiene" | "copper" | "link" => 1,
        "verify" | "ext" => 3,
        "arbiter" if code == "arbiter.no_kicad" || code == "arbiter.tool_older" => 3,
        "arbiter" => 4,
        "baseline" => 5,
        _ => 0,
    }
}

/// `open` holds every error fact and every failing verdict, once each: a failing verdict merges the error facts of its
/// requirement, and no such fact stands alone. Ranks run 1..n, groups in order, and within a group by file, then line.
#[test]
fn open_holds_every_error_and_failure_once_in_order() {
    for (name, v) in all() {
        let d = &v.doc;
        let open = d["open"].as_array().unwrap();
        let failing: BTreeSet<&str> = v.verdicts.iter().filter(|x| x.status == pcbc_model::Status::Fail).map(|x| x.req.as_str()).collect();
        let verdict_items = open.iter().filter(|o| o["kind"] == "verdict").count();
        assert_eq!(verdict_items, v.verdicts.iter().filter(|x| x.status == pcbc_model::Status::Fail).count(), "{name}");
        let mut listed: BTreeMap<u64, usize> = BTreeMap::new();
        for o in open {
            for i in o["facts"].as_array().unwrap() {
                *listed.entry(i.as_u64().unwrap()).or_default() += 1;
            }
        }
        for (i, f) in v.facts.iter().enumerate().filter(|(_, f)| f.is_error()) {
            let n = listed.get(&(i as u64)).copied().unwrap_or(0);
            let merged = f.req.as_deref().is_some_and(|r| failing.contains(r));
            if merged {
                let into = v.verdicts.iter().filter(|x| x.status == pcbc_model::Status::Fail && Some(x.req.as_str()) == f.req.as_deref()).count();
                assert_eq!(n, into, "{name}: {} is in each failing verdict of its requirement", f.code);
            } else {
                assert_eq!(n, 1, "{name}: {} stands alone", f.code);
            }
        }
        let ranks: Vec<u64> = open.iter().map(|o| o["rank"].as_u64().unwrap()).collect();
        assert_eq!(ranks, (1..=open.len() as u64).collect::<Vec<_>>(), "{name}");
        let groups: Vec<u8> = open.iter().map(group).collect();
        assert!(groups.windows(2).all(|w| w[0] <= w[1]), "{name}: {groups:?}");
        for w in open.windows(2).filter(|w| group(&w[0]) == group(&w[1]) && group(&w[0]) != 2) {
            let at = |o: &Value| o["places"][0]["line"].as_u64().map(|l| (o["places"][0]["file"].as_str().unwrap().to_string(), l));
            if let (Some(a), Some(b)) = (at(&w[0]), at(&w[1])) {
                assert!(a <= b, "{name}: {a:?} after {b:?}");
            }
        }
    }
}

/// The text output (§25.11): one line per open item, then the summary. buck kicad-r1 under the gate's physics, its
/// span line by hand from the board file: C_BOOT at (19.3, 8.85) turned 180°, its pad 2 at (0.48, 0) → (18.82, 8.85);
/// L1 at (19.1, 15.3), its pad 1 at (3.13, 0) → (22.23, 15.3); √(3.41² + 6.45²) = 7.29593 mm against SW's 6 mm, stated
/// on line 31 of buck_reqs.star. buck pcbc-r1's sheet names SW `/SW`, so on it the statement does not resolve.
#[test]
fn the_text_output_is_one_line_per_open_item_then_the_summary() {
    let v = without_kicad("buck.gate-h2h.physics.star", "buck", "kicad-r1");
    let text = pcbc_verify::record::text(&v.doc);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), v.doc["open"].as_array().unwrap().len() + 1, "{text}");
    let last = lines.last().unwrap();
    assert!(last.starts_with("failed: 10 requirement(s), "), "{last}");
}

/// `unchecked` holds every verdict not checked, with the fact that blocks it: under the base buck spec, which states
/// no temperature rise, each Path's current names `path.no_temp_rise`.
#[test]
fn unchecked_names_what_blocks_it() {
    let v = without_kicad("buck.physics.star", "buck", "kicad-r1");
    let u = v.doc["unchecked"].as_array().unwrap();
    assert_eq!(u.len(), v.verdicts.iter().filter(|x| x.status == pcbc_model::Status::NotChecked).count());
    let current: Vec<&Value> = u.iter().filter(|x| x["property"] == "current").collect();
    assert_eq!(current.len(), 3);
    assert!(current.iter().all(|x| x["blocker"] == "path.no_temp_rise"), "{current:?}");
}

/// Verify without KiCad says what KiCad did not check; every verdict judged on a fill says it was the saved one, and no
/// verdict is one KiCad moved.
#[test]
fn without_kicad_says_what_kicad_did_not_check_and_names_the_saved_fill() {
    let v = without_kicad("buck.gate-h2h.physics.star", "buck", "limits-r1");
    let a = &v.doc["arbiter"];
    assert_eq!(a["ran"], false);
    let nc: Vec<&str> = a["not_checked"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    let why = "KiCad is not available (arbiter.no_kicad)";
    assert_eq!(nc, [format!("sheet parity: {why}"), format!("ERC: {why}"), format!("KiCad's DRC: {why}"), format!("the refill: {why}")]);
    let filled: Vec<&String> = v.verdicts.iter().filter_map(|x| x.checker.as_ref()).filter(|c| c.contains("fill")).collect();
    assert!(filled.len() >= 3, "{filled:?}");
    assert!(filled.iter().all(|c| c.contains("on the saved fill") && !c.contains("refill")), "{filled:?}");
    assert!(v.kicad_moved.is_empty() && v.doc["kicad_moved"] == Value::Array(vec![]));
}

/// Two runs without KiCad give one record byte for byte but for `timing_ms`, and one lens; the circuit's cache as it
/// was (each run its own copy, so each exports its circuit).
#[test]
fn verify_without_kicad_is_deterministic() {
    for (b, arm) in [("buck", "kicad-r2"), ("c3_usb", "pcbc-r1")] {
        let physics = format!("{b}.gate.physics.star");
        let (x, y) = (without_kicad(&physics, b, arm), without_kicad(&physics, b, arm));
        let untimed = |d: &Value| {
            let mut d = d.clone();
            d.as_object_mut().unwrap().remove("timing_ms");
            pcbc_verify::record::json_text(&d)
        };
        assert_eq!(untimed(&x.doc), untimed(&y.doc));
        assert_eq!(x.lens, y.lens);
    }
}

/// `board.lines`: a two-line banner, then one line per footprint, pad, track, via, zone, drawing and group of the board,
/// sorted. Moving one footprint changes its line and its pads' lines and nothing else.
#[test]
fn board_lines_is_one_sorted_line_per_item_and_a_move_changes_only_its_own() {
    let path = root().join("buck/pcbc-r1/buck.kicad_pcb");
    let text = std::fs::read_to_string(&path).unwrap();
    let k = pcbc_kicad::pcb::read(&text, "buck.kicad_pcb").unwrap();
    let lens = pcbc_verify::lens::lines(&k);
    let lines: Vec<&str> = lens.lines().skip(2).collect();
    let items = k.footprints.len() + k.footprints.iter().map(|f| f.pads.len()).sum::<usize>() + k.tracks.len() + k.vias.len() + k.zones.len() + k.drawings.len() + k.groups.len();
    assert_eq!(lines.len(), items);
    assert!(lines.windows(2).all(|w| w[0] <= w[1]));
    assert!(lens.lines().take(2).all(|l| l.starts_with("# ")));
    // C_BOOT moved 0.1 mm in x: its footprint and its two pads move, nothing else.
    let moved = text.replacen("(at 19.3 8.85 180)", "(at 19.4 8.85 180)", 1);
    assert_ne!(moved, text);
    let k2 = pcbc_kicad::pcb::read(&moved, "buck.kicad_pcb").unwrap();
    let after = pcbc_verify::lens::lines(&k2);
    let (a, b): (BTreeSet<&str>, BTreeSet<&str>) = (lens.lines().collect(), after.lines().collect());
    let gone: Vec<&&str> = a.difference(&b).collect();
    let came: Vec<&&str> = b.difference(&a).collect();
    assert_eq!(gone.len(), 3, "{gone:#?}");
    assert_eq!(came.len(), 3);
    assert!(gone.iter().all(|l| l.starts_with("Footprint(\"C_BOOT\"") || l.starts_with("Pad(\"C_BOOT.")), "{gone:#?}");
    assert!(came.iter().any(|l| l.starts_with("Pad(\"C_BOOT.2\"") && l.contains("at=(18.92, 8.85)")), "{came:#?}");
}

/// A baseline fact is never merged into a verdict's item (§25.11), though it names the requirement: buck kicad-r1,
/// judged by KiCad's recorded answers, against its own record with Under(U1)'s failing verdict set to pass there
/// regresses that verdict, once, and the regression stands alone, last; the text's summary counts it.
#[test]
fn a_baseline_fact_stands_alone_and_the_summary_counts_it() {
    let ws = pcbc_ext::Workspace::new("record-baseline").unwrap();
    let arbiter = common::recorded("buck", "kicad-r1");
    let first = common::verify("buck", &common::corpus("buck", "kicad-r1"), &arbiter);
    let mut doc = first.doc.clone();
    let under = doc["verdicts"].as_array_mut().unwrap().iter_mut().find(|v| v["req"] == "Under(U1)" && v["status"] == "fail").unwrap();
    under["status"] = "pass".into();
    ws.write("record.json", pcbc_verify::record::json_text(&doc).as_bytes()).unwrap();
    let o = pcbc_verify::Options { baseline: Some(pcbc_verify::Baseline::File(ws.path().join("record.json"))), ..common::opts() };
    let copy = common::project_copy("buck", "kicad-r1");
    let v = pcbc_verify::verify(copy.path(), Some(&common::physics("buck")), pcbc_verify::Judged::Arbiter(&arbiter), &o);
    assert!(v.facts.iter().all(|f| f.code != "ext.failed"), "the recording replays: {:#?}", v.facts.iter().filter(|f| f.code == "ext.failed").collect::<Vec<_>>());
    let regressions: Vec<usize> = v.facts.iter().enumerate().filter(|(_, f)| f.code == "baseline.regression").map(|(i, _)| i).collect();
    assert_eq!(regressions.len(), 1, "{:#?}", v.facts.iter().filter(|f| f.code.starts_with("baseline.")).collect::<Vec<_>>());
    let r = regressions[0];
    assert_eq!(v.facts[r].req.as_deref(), Some("Under(U1)"));
    let open = v.doc["open"].as_array().unwrap();
    let item = open.iter().find(|x| x["kind"] == "verdict" && x["req"] == "Under(U1)").unwrap();
    assert!(!item["facts"].as_array().unwrap().contains(&Value::from(r)), "{item}");
    let last = open.last().unwrap();
    assert_eq!((last["kind"].as_str(), last["code"].as_str(), last["facts"].clone()), (Some("fact"), Some("baseline.regression"), serde_json::json!([r])));
    let text = pcbc_verify::record::text(&v.doc);
    let summary = text.lines().last().unwrap();
    assert!(summary.contains(", 1 regression(s), 0 improvement(s); stamp "), "{summary}");
    assert!(!pcbc_verify::record::text(&first.doc).contains("regression(s)"), "without a baseline the summary names none");
}

/// A failing verdict whose deciding measure names no board item, with no fact of its own on the board, stands on what
/// its subject names: Under(U1) on buck kicad-r1 under the gate (SW's centre line under U1, an aggregate) on U1's
/// footprint.
#[test]
fn a_parts_requirement_stands_on_its_footprint() {
    let v = without_kicad("buck.gate-h2h.physics.star", "buck", "kicad-r1");
    let item = v.doc["open"].as_array().unwrap().iter().find(|x| x["kind"] == "verdict" && x["req"] == "Under(U1)").unwrap().clone();
    let places: Vec<&str> = item["places"].as_array().unwrap().iter().map(|p| p["item"].as_str().unwrap()).collect();
    assert_eq!(places, ["Footprint U1"], "{item}");
    assert!(item["numbers"]["measure"].as_str().unwrap().starts_with("SW's track centre line under U1"), "{item}");
}

/// `unchecked` keeps what was measured all the same: each item's evidence is its verdict's measures that hold a value,
/// in order; buck kicad-r2 under the gate has such a verdict.
#[test]
fn unchecked_keeps_what_was_measured() {
    let mut with = 0;
    for (name, v) in all() {
        let u = v.doc["unchecked"].as_array().unwrap();
        let nc: Vec<&pcbc_model::Verdict> = v.verdicts.iter().filter(|x| x.status == pcbc_model::Status::NotChecked).collect();
        assert_eq!(u.len(), nc.len(), "{name}");
        for (item, verdict) in u.iter().zip(nc) {
            let want: Vec<Value> = verdict.evidence.iter().filter(|m| m.measured.is_some()).map(|m| serde_json::to_value(m).unwrap()).collect();
            assert_eq!(item["evidence"].as_array().unwrap(), &want, "{name}: {item}");
            with += usize::from(!want.is_empty());
        }
    }
    assert!(with >= 1);
    let v = without_kicad("buck.gate-h2h.physics.star", "buck", "kicad-r2");
    assert!(v.doc["unchecked"].as_array().unwrap().iter().any(|x| !x["evidence"].as_array().unwrap().is_empty()));
}

/// A fill stands on its zone, on the layer the fill is named on: c3_usb limits-r1's two-layer zone 4ac3ba3d (F.Cu and
/// B.Cu) is on F.Cu by its own name, and its fill on B.Cu on B.Cu.
#[test]
fn a_fill_stands_on_its_zone_on_its_own_layer() {
    let text = std::fs::read_to_string(root().join("c3_usb/limits-r1/c3_usb.kicad_pcb")).unwrap();
    let k = pcbc_kicad::pcb::read(&text, "c3_usb.kicad_pcb").unwrap();
    let p = pcbc_verify::places::Places::new(&k, &Default::default());
    let zone = "4ac3ba3d-53cc-4ac7-99dd-12c8d9013152";
    let own = p.of(zone);
    assert_eq!((own.len(), own[0].layer.as_deref()), (1, Some("F.Cu")));
    let fill = p.of(&format!("fill of zone {zone} on B.Cu (island 2)"));
    assert_eq!(fill.len(), 1);
    assert_eq!((fill[0].uuid.as_deref(), fill[0].layer.as_deref(), fill[0].line), (Some(zone), Some("B.Cu"), own[0].line));
}

/// A verdict's text line prints its measure against its limit by the side it keeps: `>` at most, `<` at least, and
/// `outside lo-hi` for a band (a pair section 110 ohm against 90 ohm ±15 %).
#[test]
fn a_text_line_prints_the_side_its_measure_keeps() {
    let line = |keep: Value, value: f64, limit: f64, unit: &str| {
        let doc = serde_json::json!({
            "ok": false, "baseline": null, "stamp": {"sha": "0123456789abcdef"},
            "summary": {"requirements": 1, "pass": 0, "fail": 1, "not_checked": 0, "errors": 0, "warnings": 0, "notes": 0},
            "open": [{"kind": "verdict", "req": "R", "property": "p", "fact": "f", "places": [], "physics": null,
                      "numbers": {"measured": {"value": value, "unit": unit}, "limit": {"value": limit, "unit": unit}, "keep": keep}}],
        });
        pcbc_verify::record::text(&doc).lines().next().unwrap().to_string()
    };
    assert_eq!(line("at_most".into(), 7.29593, 6.0, "mm"), "error R p 7.29593 mm > 6 mm");
    assert_eq!(line("at_least".into(), 0.4, 0.781437, "mm"), "error R p 0.4 mm < 0.781437 mm");
    assert_eq!(line(serde_json::json!({"within": {"lo": 76.5, "hi": 103.5}}), 110.0, 90.0, "ohm"), "error R p 110 ohm outside 76.5-103.5 ohm");
}
