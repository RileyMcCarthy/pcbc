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
