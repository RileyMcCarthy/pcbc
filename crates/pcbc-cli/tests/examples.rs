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
    assert_eq!(doc["summary"]["instances"], 12);
}

#[test]
fn c3_usb_lacks_only_its_temperature_rises() {
    let (code, doc) = check("c3_usb/c3_usb.star");
    assert_eq!(code, 1);
    assert_eq!(
        errors(&doc),
        BTreeMap::from([("path.no_temp_rise".to_string(), 2), ("thermal.no_rise".to_string(), 1)])
    );
    assert_eq!(doc["summary"]["instances"], 19);
}

#[test]
fn node_lacks_only_its_temperature_rises() {
    let (code, doc) = check("node/node.star");
    assert_eq!(code, 1);
    assert_eq!(
        errors(&doc),
        BTreeMap::from([("path.no_temp_rise".to_string(), 3), ("thermal.no_rise".to_string(), 1)])
    );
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
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc")).args(["route", "x.star"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(doc["facts"][0]["message"].as_str().unwrap().contains("step 5"));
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
        for key in ["code", "severity", "subject", "req", "at", "trace", "message", "numbers", "items", "related"] {
            assert!(f.get(key).is_some(), "{key} missing from {f}");
        }
    }
    let reqs = doc["requirements"].as_array().unwrap();
    assert!(!reqs.is_empty());
    let pair = reqs.iter().find(|r| r["id"] == "Pair(USB_DP/USB_DN)").unwrap();
    assert_eq!(pair["body"]["Pair"]["z_diff_ohm"]["source"]["kind"], "standard");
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
}

#[test]
fn lang_names_the_standard_library_and_the_part_call() {
    let (code, out) = run(&["lang", "--json"]);
    assert_eq!(code, 0);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["schema"], "pcbc.lang/1");
    assert!(doc["part_call"]["no_connect"].as_str().unwrap().contains("NC"));
    assert!(out.contains("jlcpcb_2l_1oz") && out.contains("usb2_hs"));
    let (code, out) = run(&["std", "@pcbc//fab/jlcpcb.star"]);
    assert_eq!(code, 0);
    assert!(out.contains("jlcpcb_2l_1oz = _jlc2("));
}
