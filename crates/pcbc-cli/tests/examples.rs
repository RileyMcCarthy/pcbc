//! `pcbc check --json` on the four converted examples. The errors are exactly the inputs the stricter spec asks for
//! and the Python boards never gave (docs/rust-architecture.md §9); a new error, or one going missing, fails here.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

fn check(board: &str) -> (i32, serde_json::Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc"))
        .arg("check")
        .arg(root.join(board))
        .arg("--json")
        .output()
        .expect("run pcbc");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON document");
    (out.status.code().unwrap_or(-1), doc)
}

fn errors(doc: &serde_json::Value) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for f in doc["facts"].as_array().unwrap() {
        if f["severity"] == "error" {
            *out.entry(f["code"].as_str().unwrap().to_string()).or_default() += 1;
        }
    }
    out
}

#[test]
fn blinky_passes() {
    let (code, doc) = check("blinky/blinky.star");
    assert_eq!(code, 0, "{doc:#}");
    assert!(errors(&doc).is_empty());
    assert_eq!(doc["summary"]["instances"], 2);
}

#[test]
fn buck_lacks_only_its_temperature_rises() {
    let (code, doc) = check("buck/buck.star");
    assert_eq!(code, 1);
    assert_eq!(errors(&doc), BTreeMap::from([("path.no_temp_rise".to_string(), 3)]));
    assert_eq!(doc["summary"]["instances"], 13);
}

#[test]
/// c3_usb and node lack their Paths' temperature rises; c3_usb's pair has no gap on a profile with no row. Their
/// Thermal() is a requirement only (owner, 2026-10-31): it lacks its limit, a warning, and its via array is layout's.
fn c3_usb_lacks_its_temperature_rises_and_its_pairs_gap() {
    let (code, doc) = check("c3_usb/c3_usb.star");
    assert_eq!(code, 1);
    assert_eq!(errors(&doc), BTreeMap::from([("pair.no_gap".to_string(), 1), ("path.no_temp_rise".to_string(), 2),]));
    assert_eq!(doc["summary"]["instances"], 19);
}

#[test]
fn node_lacks_its_temperature_rises() {
    let (code, doc) = check("node/node.star");
    assert_eq!(code, 1);
    assert_eq!(errors(&doc), BTreeMap::from([("path.no_temp_rise".to_string(), 3)]));
    assert_eq!(doc["summary"]["instances"], 31);
}

#[test]
fn the_stamp_names_every_file_read() {
    let (_, doc) = check("c3_usb/c3_usb.star");
    let reads = doc["stamp"]["reads"].as_object().unwrap();
    for f in [
        "c3_usb.star",
        "@pcbc//fab/jlcpcb.star",
        "@pcbc//std/usb.star",
        "components/HRO/TYPE-C-31-M-12/part.star",
        "components/HRO/TYPE-C-31-M-12/TYPE-C-31-M-12.kicad_sym",
    ] {
        assert!(reads.contains_key(f), "{f} not in {reads:?}");
    }
}

#[test]
fn a_command_not_yet_ported_says_which_step_brings_it() {
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(["fab", "x.star"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(doc["facts"][0]["message"].as_str().unwrap().contains("step 7"));
}

/// A corpus project copied where the commands may write.
fn project_copy(board: &str, arm: &str) -> std::path::PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../tests/corpus/h2h-2026-11/{board}/{arm}"));
    let dir = std::env::temp_dir().join(format!("pcbc-cli-{board}-{arm}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for e in ["kicad_pro", "kicad_pcb", "kicad_sch", "kicad_dru"] {
        let f = src.join(format!("{board}.{e}"));
        if f.exists() {
            std::fs::copy(&f, dir.join(format!("{board}.{e}"))).unwrap();
        }
    }
    dir
}

/// `pcbc compile --write-rules <project>` writes the Project-variant rules (the canary first), the owned project
/// keys and `limits.md` (its banner, every requirement with its numbers), keeping the files it replaced; a fast verify of the project then finds no drift, and writes its record into
/// the project under the lock.
#[test]
fn write_rules_leaves_no_drift() {
    let dir = project_copy("buck", "kicad-r2");
    let spec = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/buck/buck.star");
    let before = run(&["verify", spec.to_str().unwrap(), "--project", dir.to_str().unwrap(), "--fast", "--json"]).1;
    let before: serde_json::Value = serde_json::from_str(&before).unwrap();
    let drift = |d: &serde_json::Value| {
        d["facts"].as_array().unwrap().iter().filter(|f| matches!(f["code"].as_str(), Some("arbiter.rules_differ") | Some("arbiter.setting_differs"))).count()
    };
    assert!(drift(&before) > 0);
    // The example's spec has error facts of its own (an unstated rise), so the exit code is 1; the rules are written.
    let (_, out) = run(&["compile", spec.to_str().unwrap(), "--write-rules", dir.to_str().unwrap(), "--json"]);
    let out: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["written"].as_array().unwrap().len(), 3, "{out:#}");
    let limits = std::fs::read_to_string(dir.join("limits.md")).unwrap();
    assert!(limits.starts_with("<!-- BUILD OUTPUT") && limits.contains("| NetReq(SW) |") && limits.contains("span_mm = 6 mm"), "{limits}");
    let dru = std::fs::read_to_string(dir.join("buck.kicad_dru")).unwrap();
    assert!(dru[dru.find("(rule ").unwrap()..].starts_with("(rule \"pcbc_canary\""));
    assert!(dir.join(".pcbc/compile/prev/buck.kicad_dru").exists() && dir.join(".pcbc/compile/prev/buck.kicad_pro").exists());
    let (code, after) = run(&["verify", spec.to_str().unwrap(), "--project", dir.to_str().unwrap(), "--fast", "--json"]);
    let after: serde_json::Value = serde_json::from_str(&after).unwrap();
    assert_eq!(drift(&after), 0, "{:#?}", after["facts"]);
    assert_eq!(code, if after["ok"] == true { 0 } else { 1 });
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(".pcbc/verify/fast.json")).unwrap()).unwrap();
    assert_eq!(record["schema"], "pcbc.verify/1");
    assert_eq!(record["stamp"], after["stamp"]);
    let lens = std::fs::read_to_string(dir.join(".pcbc/verify/board.lines")).unwrap();
    assert!(lens.starts_with("# board.lines - the review lens of buck.kicad_pcb") && lens.lines().any(|l| l.starts_with("Footprint(\"U1\"")), "{lens}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project that is not there is `project.missing`, and the run is not ok.
#[test]
fn verify_without_a_project_is_a_fact() {
    let spec = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/buck/buck.star");
    let (code, out) = run(&["verify", spec.to_str().unwrap(), "--project", "/nonexistent/x.kicad_pro", "--fast", "--json"]);
    assert_eq!(code, 1);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(doc["facts"].as_array().unwrap().iter().any(|f| f["code"] == "project.missing"));
}

#[test]
fn check_is_deterministic() {
    let (_, a) = check("node/node.star");
    let (_, b) = check("node/node.star");
    assert_eq!(a.to_string(), b.to_string());
}

fn run(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(args).output().expect("run pcbc");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn every_fact_has_one_shape_and_the_requirements_carry_their_sources() {
    let (_, doc) = check("node/node.star");
    assert_eq!(doc["schema"], "pcbc.check/1");
    for f in doc["facts"].as_array().unwrap() {
        for key in ["code", "severity", "subject", "req", "at", "trace", "message", "numbers", "items", "related", "places"] {
            assert!(f.get(key).is_some(), "{key} missing from {f}");
        }
    }
    let reqs = doc["requirements"].as_array().unwrap();
    assert!(!reqs.is_empty());
    let pair = reqs.iter().find(|r| r["id"] == "Pair(USB_DP/USB_DN)").unwrap();
    assert_eq!(pair["body"]["Pair"]["z_diff_ohm"]["source"]["kind"], "written", "a library dict is plain keywords");
    assert!(pair["body"]["Pair"]["z_diff_ohm"]["source"]["cite"].as_str().unwrap().contains("Universal Serial Bus"));
    assert!(doc["stamp"]["build"].as_str().is_some_and(|b| b.len() == 16));
}

#[test]
fn a_command_not_yet_ported_takes_json_and_answers_with_a_fact() {
    let (code, out) = run(&["build", "x.star", "--json"]);
    assert_eq!(code, 2);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["facts"][0]["code"], "cli.not_yet");
    assert!(doc["facts"][0].get("items").is_some(), "a Fact, not hand-built JSON");
    let (code, out) = run(&["explain", "cli.not_yet"]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn explain_lists_every_code_and_speaks_json() {
    let (code, out) = run(&["explain"]);
    assert_eq!(code, 0);
    assert!(out.lines().count() > 100, "{out}");
    let (_, out) = run(&["explain", "--json", "path.balance"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc[0]["code"], "path.balance");
    assert_eq!(doc[0]["severity"], serde_json::json!(["error"]));
    // Each code's severity, as its emission sites write it (owner, 2026-10-31).
    let (_, text) = run(&["explain", "part.registration"]);
    assert!(text.starts_with("part.registration (error | note): "), "{text}");
    let (_, text) = run(&["explain", "thermal.no_rise"]);
    assert!(text.starts_with("thermal.no_rise (warning): "), "{text}");
}

#[test]
fn lang_names_the_standard_library_and_the_part_call() {
    let (code, out) = run(&["lang", "--json"]);
    assert_eq!(code, 0);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["schema"], "pcbc.lang/1");
    assert!(doc["part_call"]["no_connect"].as_str().unwrap().contains("NC"));
    assert!(out.contains("jlcpcb_2l_1oz") && out.contains("usb2_hs"));
    assert!(doc["part_call"]["pin_names"].as_str().unwrap().contains("pcbc part pins"));
    assert!(doc["draw_call"]["point"].as_str().unwrap().contains("@LAYER"), "the draw grammar");
    let (code, out) = run(&["std", "@pcbc//fab/jlcpcb.star"]);
    assert_eq!(code, 0);
    assert!(out.contains("jlcpcb_2l_1oz = _jlc2("));
    // The text names the command that lists pin names, and says what a missing field raises in plain words.
    let (_, text) = run(&["lang"]);
    assert!(text.contains("pcbc part pins"), "the pin names' source is named");
    assert!(text.contains("(if absent: warning rail.partial)"), "{text}");
    assert!(text.contains("(if absent while step_a= is given: warning rail.partial)"), "{text}");
    assert!(!text.contains("absent when"));
}

/// The text output spells every status and basis as the JSON does, names every net a clearance covers, and prints
/// every verdict; buck's SW pin is judged on its declared 12.36 V (the GST25A12's 12 V +3 %).
#[test]
fn compile_text_speaks_the_jsons_words_and_hides_nothing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let (_, text) = run(&["compile", root.join("buck/buck.star").to_str().unwrap()]);
    let ratings: Vec<&str> = text.lines().filter(|l| l.trim_start().starts_with("rating ")).collect();
    assert!(!ratings.is_empty());
    for l in &ratings {
        assert!([": pass (", ": fail (", ": not_checked ("].iter().any(|w| l.contains(w)), "{l}");
    }
    for debug in ["Pass", "Fail", "NotChecked", "(Derived:", "(Rail:", "(Ground:"] {
        assert!(!text.contains(debug), "{debug} in the text output");
    }
    assert!(!text.contains(" more]"), "a clearance's nets are all named");
    // With TPS54202's pin roles, FB is its divider from 5V and EN its UVLO divider: neither is bounded by VIN.
    assert!(text.contains("clearance [VIN, SW] to [5V, FB]"), "{text}");
    assert!(text.contains("clearance [GND] to [EN]: volts 2.142004 V"), "{text}");
    assert!(text.contains("clearance [GND] to [BOOT]: volts 19.36 V"), "{text}");
    let sw = ratings.iter().find(|l| l.contains("pin_volts_max[SW]")).unwrap();
    assert!(sw.contains(": pass (12.36 V"), "{sw}");
    assert!(text.contains("verdicts:\n") && text.contains("Rail(VIN) clearance: not_checked at verify"), "{text}");
    let (_, doc) = compile("buck/buck.star");
    let sw =
        doc["compiled"]["ratings"].as_array().unwrap().iter().find(|r| r["rating"] == "pin_volts_max[SW]").unwrap();
    assert_eq!(sw["value"]["derived"]["value"].as_f64(), Some(12.36));
    // No float noise among the inputs a rating cites.
    let noisy = doc["compiled"]["ratings"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["value"]["derived"]["inputs"].as_array().cloned().unwrap_or_default())
        .filter_map(|i| i["value"].as_f64())
        .find(|v| (v * 1e6).round() / 1e6 != *v);
    assert_eq!(noisy, None);
}

fn compile(board: &str) -> (i32, serde_json::Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc"))
        .arg("compile")
        .arg(root.join(board))
        .arg("--json")
        .output()
        .expect("run pcbc");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON document");
    (out.status.code().unwrap_or(-1), doc)
}

fn net<'a>(doc: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    doc["compiled"]["nets"].as_array().unwrap().iter().find(|n| n["net"] == name).unwrap()
}

/// Every rail's voltage comes from its Rail(nominal=, tol_pct=); a signal's from the parts that drive it.
#[test]
fn compile_derives_every_nets_voltage() {
    let (_, doc) = compile("c3_usb/c3_usb.star");
    assert_eq!(doc["schema"], "pcbc.compile/1");
    let vbus = net(&doc, "VBUS");
    // USB 2.0 as its VBUS Max Limit ECN amends it: 4.75 V to 5.50 V.
    assert_eq!((vbus["basis"].as_str(), vbus["hi"].as_f64()), (Some("rail"), Some(5.5)));
    // EN: R_EN from 3V3 (+1.5 %), the reset switch to GND and the module's untyped pin: bounded by 3V3, and no one
    // number it surely reaches (two sources, and a switch).
    let en = net(&doc, "EN");
    assert_eq!(en["basis"], "derived");
    assert_eq!(en["hi"].as_f64(), Some(3.3495));
    assert!(en["certain"].is_null(), "{en}");
    // CC1 and the USB data lines arrive through the connector, driven from off the board: the board declares their
    // voltages from the interface's documents (USB 2.0 Table 7-7, Type-C Table 4-28).
    for (n, v) in [("CC1", 2.18), ("USB_DP", 3.6)] {
        let got = net(&doc, n);
        assert_eq!((got["basis"].as_str(), got["hi"].as_f64()), (Some("declared"), Some(v)), "{got}");
    }
    assert_eq!(doc["compiled"]["width_standard"], "max");
}

/// Clearances: every pair of voltage classes, from IPC-2221C Table 6-1, never under the fab's minimum; every one is
/// derived (one that is not stops the build).
#[test]
fn compile_derives_clearances_from_voltages() {
    let (_, doc) = compile("node/node.star");
    let rows = doc["compiled"]["clearances"].as_array().unwrap();
    assert!(!rows.is_empty());
    let mut derived = 0;
    for r in rows {
        assert!(r["volts"]["derived"].is_object(), "{r}");
        derived += 1;
        let ext = &r["external"]["derived"];
        assert_eq!(ext["value"].as_f64(), Some(0.1), "B2 at up to 15 V on outer copper: {r}");
        let int = &r["internal"]["derived"];
        assert_eq!(int["value"].as_f64(), Some(0.09), "B1's 0.05 is under JLC's 0.09: the fab governs");
    }
    assert!(derived > 0);
}

/// node's 90 ohm pair writes no gap, so it takes JLC04161H-7628's published 90 ohm row: 0.2332 mm at 0.15 mm, with the
/// closed form's 0.2303 mm at that gap beside it (docs/impedance.md). Inner layers have no coupled form, so with no
/// layers= the pair runs on the outer ones only (owner, 2026-10-31; a note names In1.Cu and In2.Cu) and its verdict
/// goes on to verify. c3_usb writes no gap on a profile that publishes no row, so compile cannot size its pair
/// (pair.no_gap, an error): its verdict stops at compile saying so, and verify judges the copper laid all the same;
/// compile states the candidate geometries it could take.
#[test]
fn compile_solves_the_pair_and_names_what_it_cannot() {
    let (_, doc) = compile("node/node.star");
    let lines = doc["compiled"]["lines"].as_array().unwrap();
    let f = lines.iter().find(|l| l["layer"] == "F.Cu").unwrap();
    assert_eq!(f["width"]["derived"]["value"].as_f64(), Some(0.2332), "{f}");
    assert_eq!(f["gap_mm"].as_f64(), Some(0.15));
    let closed =
        f["width"]["derived"]["inputs"].as_array().unwrap().iter().find(|i| i["name"] == "closed_form_mm").unwrap();
    assert_eq!(closed["value"].as_f64(), Some(0.2303));
    assert_eq!(f["reference"][0], "GND");
    let b = lines.iter().find(|l| l["layer"] == "B.Cu").unwrap();
    assert_eq!(b["reference"][0], "3V3", "B.Cu returns on the 3V3 plane");
    let layers: Vec<&str> = lines.iter().map(|l| l["layer"].as_str().unwrap()).collect();
    assert_eq!(layers, ["F.Cu", "B.Cu"]);
    let narrowed = doc["facts"].as_array().unwrap().iter().find(|f| f["code"] == "impedance.layers_narrowed").unwrap();
    assert_eq!(narrowed["items"], serde_json::json!(["In1.Cu", "In2.Cu"]));
    let v = doc["verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["req"] == "Pair(USB_DP/USB_DN)" && v["property"] == "impedance")
        .unwrap();
    assert_eq!(v["stage"], "verify", "{v}");
    assert!(v["evidence"].as_array().unwrap().iter().any(|m| m["limit"]["value"].as_f64() == Some(0.2332)));
    let (_, c3) = compile("c3_usb/c3_usb.star");
    let v = c3["verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["req"] == "Pair(USB_DP/USB_DN)" && v["property"] == "impedance")
        .unwrap();
    assert_eq!(v["stage"], "compile", "{v}");
    assert!(v["reason"].as_str().unwrap().contains("gap_mm="), "{v}");
    assert!(c3["facts"].as_array().unwrap().iter().any(|f| f["code"] == "pair.no_gap"));
    // What it may write instead: compile's candidates on F.Cu over its B.Cu GND (§25.8.2), each inside its
    // structure's validity: coupled microstrip at Kirschning-Jansen's least gap, 0.1 h.
    let f = c3["compiled"]["lines"].as_array().unwrap().iter().find(|l| l["layer"] == "F.Cu").unwrap();
    let kj = f["candidates"].as_array().unwrap().iter().find(|c| c["structure"].as_str().unwrap().starts_with("coupled microstrip")).unwrap();
    assert_eq!(kj["gap_mm"].as_f64(), Some(0.153), "{kj}");
    assert!(kj["w_mm"].as_f64().unwrap() >= 0.127, "{kj}");
}

/// A multi-pad end station gets a tee: one lead per pad at an even share, an assumption it states.
#[test]
fn compile_builds_the_tee_of_a_multi_pad_station() {
    let (_, doc) = compile("node/node.star");
    let path =
        doc["compiled"]["paths"].as_array().unwrap().iter().find(|p| p["req"] == "Path(VBUS:J1.VBUS>U2.VIN)").unwrap();
    let leads: Vec<&serde_json::Value> =
        path["links"].as_array().unwrap().iter().filter(|l| l["lead"] == true).collect();
    assert_eq!(leads.len(), 2);
    for l in &leads {
        assert_eq!(l["amps"]["derived"]["value"].as_f64(), Some(0.5));
        assert!(l["amps"]["derived"]["notes"][0].as_str().unwrap().contains("assumption"));
    }
    let pour =
        doc["compiled"]["paths"].as_array().unwrap().iter().find(|p| p["req"] == "Path(3V3:U2.VOUT>J_LOAD.1)").unwrap();
    assert_eq!(pour["pour"], "In2.Cu", "the pour is its copper");
}

/// buck's EN is TPS54202's UVLO divider (511k over 105k, 1 %, from the 12.36 V input): solved at its corners it puts at
/// most 2.142 V on a pin rated 7 V (TPS54202 section 5.1). FB passes: what the rest of the circuit applies to it is
/// the divider from 5V, bounded by 5.125 V (the regulator's own pin is not a source of what is applied to it).
#[test]
fn compile_checks_ratings_against_the_circuit() {
    let (_, doc) = compile("buck/buck.star");
    let rating = |r: &str| {
        doc["compiled"]["ratings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["rating"] == r)
            .unwrap_or_else(|| panic!("{r}"))
            .clone()
    };
    assert_eq!(rating("pin_volts_max[EN]")["status"], "pass");
    assert_eq!(rating("pin_volts_max[EN]")["value"]["derived"]["value"].as_f64(), Some(2.142004));
    assert_eq!(rating("pin_volts_max[FB]")["status"], "pass");
    assert_eq!(rating("pin_volts_max[FB]")["value"]["derived"]["value"].as_f64(), Some(5.125));
    assert_eq!(rating("pin_volts_max[VIN]")["status"], "pass");
    assert!(doc["facts"].as_array().unwrap().iter().all(|f| f["code"] != "part.rating_volts"), "{doc:#}");
}

/// The USB-C receptacle's land (JLC's EasyEDA footprint for C165948, as easyeda2kicad writes it) puts VBUS's custom
/// pad 0.1 mm from GND's: its polygons are 0.6 mm wide and stroked 0.1 mm, so 0.7 mm of copper at a 0.8 mm pitch. At
/// VBUS's 5.5 V IPC-2221C's A7 asks 0.13 mm: an error naming both pins (owner, 2026-10-31).
#[test]
fn the_usb_c_lands_own_pins_are_too_close_for_vbus() {
    for b in ["c3_usb/c3_usb.star", "node/node.star"] {
        let (code, doc) = compile(b);
        assert_eq!(code, 1);
        let f: Vec<&serde_json::Value> =
            doc["facts"].as_array().unwrap().iter().filter(|f| f["code"] == "part.pin_spacing").collect();
        assert_eq!(f.len(), 1, "{b}");
        let m = f[0]["message"].as_str().unwrap();
        assert!(m.starts_with("J1 (TYPE-C-31-M-12)") && m.contains("GND (pad B1A12, GND) and VBUS (pad B4A9, VBUS) are 0.099976 mm apart; 5.5 V between them asks 0.13 mm"), "{m}");
    }
}

#[test]
fn compile_is_deterministic_and_every_example_compiles() {
    for b in ["blinky/blinky.star", "buck/buck.star", "c3_usb/c3_usb.star", "node/node.star"] {
        let (_, a) = compile(b);
        let (_, c) = compile(b);
        assert_eq!(a.to_string(), c.to_string(), "{b}");
        assert!(a["compiled"].is_object(), "{b}");
    }
    let (code, doc) = compile("blinky/blinky.star");
    assert_eq!(code, 0, "{doc:#}");
}

#[test]
fn part_pins_lists_a_parts_pins() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/buck/components/TI/TPS54202DDCR");
    let out =
        Command::new(env!("CARGO_BIN_EXE_pcbc")).arg("part").arg("pins").arg(&root).arg("--json").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["schema"], "pcbc.part/1");
    let names: Vec<&str> = doc["pins"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    for n in ["VIN", "GND", "SW", "FB", "EN", "BOOT"] {
        assert!(names.contains(&n), "{names:?}");
    }
    assert_eq!(doc["part"]["footprint_lcsc"], "C191884");
    assert_eq!(doc["part"]["ratings"]["pin_volts_max"][0][0], "VIN");
    // Its roles, from SLVSD26C Table 4-1 (owner, 2026-10-31).
    let en = doc["pins"].as_array().unwrap().iter().find(|p| p["name"] == "EN").unwrap();
    assert_eq!(en["role"], "input");
    assert!(doc["part"]["pin_roles_source"].as_str().unwrap().contains("Table 4-1"));
    let text = Command::new(env!("CARGO_BIN_EXE_pcbc")).arg("part").arg("pins").arg(&root).output().unwrap();
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("VIN: pads") && text.contains("role power_in"), "{text}");
}

/// `pcbc draw` and `pcbc rip` speak JSON in their shapes and exit 0 on success, 1 on a refusal or a target naming
/// nothing, 2 on a request draw cannot read (docs/rust-architecture.md §25).
#[test]
fn draw_and_rip_speak_json_and_exit_by_their_result() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/blinky");
    let dir = std::env::temp_dir().join(format!("pcbc-cli-draw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("components/KENTO")).unwrap();
    for f in ["blinky.star", "layout.core.star"] {
        std::fs::copy(root.join(f), dir.join(f)).unwrap();
    }
    let part = root.join("components/KENTO/KT-0603R");
    std::fs::create_dir_all(dir.join("components/KENTO/KT-0603R")).unwrap();
    for e in std::fs::read_dir(&part).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.join("components/KENTO/KT-0603R").join(e.file_name())).unwrap();
    }
    let board = dir.join("blinky.star");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(args).output().expect("run pcbc");
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let b = board.to_str().unwrap();
    let (code, out) = run(&["draw", b, "LED", "--pts", "R1.2;D1.1", "--json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, &doc["schema"], &doc["ok"], &doc["route"]), (0, &serde_json::json!("pcbc.draw/1"), &serde_json::json!(true), &serde_json::json!("LED-1")), "{doc:#}");
    assert!(doc["lines"][0].as_str().unwrap().starts_with("Track(\"LED\", id=\"LED-1.1\""));
    let (code, out) = run(&["draw", b, "LED", "--pts", "R1.2;0.05,0", "--json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, &doc["refused"]), (1, &serde_json::json!(true)), "{doc:#}");
    let (code, out) = run(&["draw", b, "LED", "--pts", "R1.2;nowhere", "--json"]);
    assert_eq!(code, 2, "{out}");
    let (code, out) = run(&["rip", b, "LED-1", "--json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, &doc["schema"], doc["removed"].as_array().unwrap().len()), (0, &serde_json::json!("pcbc.rip/1"), 1), "{doc:#}");
    let (code, _) = run(&["rip", b, "LED-1"]);
    assert_eq!(code, 1, "nothing left to rip");
    let _ = std::fs::remove_dir_all(&dir);
}
