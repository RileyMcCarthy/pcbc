//! `pcbc sch --json` on a copy of an example: one JSON document with the facts, the readability vector, the files
//! written and the stamp; the same board gives the same answer and the same files.

use std::path::{Path, PathBuf};
use std::process::Command;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        if e.file_name() == "layout" {
            continue;
        }
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

fn scratch(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("pcbc-cli-sch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    copy_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name), &p);
    p
}

fn sch(board: &Path, extra: &[&str]) -> (i32, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_pcbc"))
        .arg("sch")
        .arg(board)
        .arg("--json")
        .args(extra)
        .output()
        .expect("run pcbc");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).expect("one JSON document");
    (out.status.code().unwrap_or(-1), doc)
}

#[test]
fn sch_writes_the_sheet_and_answers_in_one_document() {
    let dir = scratch("c3_usb");
    let board = dir.join("c3_usb.star");
    let (code, a) = sch(&board, &["--no-kicad"]);
    assert_eq!(code, 0, "{a:#}");
    assert_eq!(a["schema"], "pcbc.sch/1");
    assert_eq!(a["ok"], true);
    assert_eq!(a["readability"]["hard"], 0);
    assert_eq!(a["kicad"]["checked"], false);
    let files: Vec<&str> = a["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    for name in ["schematic.kicad_sch", "schematic.gen.star", "pcbc.kicad_sym", "sym-lib-table", "schematic.kicad_pro"]
    {
        assert!(files.iter().any(|f| f.ends_with(name)), "{name} not in {files:?}");
    }
    let reads = a["stamp"]["reads"].as_object().unwrap();
    assert!(reads.keys().any(|k| k.ends_with("schematic.core.star")), "the core is a read: {reads:?}");
    let sheet = std::fs::read(dir.join("layout/c3_usb/schematic.kicad_sch")).unwrap();
    let (_, b) = sch(&board, &["--no-kicad"]);
    assert_eq!(a.to_string(), b.to_string(), "the same board gives the same answer");
    assert_eq!(sheet, std::fs::read(dir.join("layout/c3_usb/schematic.kicad_sch")).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

/// With kicad-cli installed, its netlist of the sheet is the board's, its ERC finds no error, and its version is in
/// the stamp.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn sch_has_kicad_judge_the_sheet_where_kicad_cli_is_installed() {
    if let Err(f) = pcbc_ext::KicadCli::find_pinned() {
        assert_eq!(f.code, "ext.missing", "a kicad-cli is installed and is not the pinned one: {}", f.message);
    }
    let dir = scratch("blinky");
    let (code, doc) = sch(&dir.join("blinky.star"), &[]);
    let _ = std::fs::remove_dir_all(&dir);
    if doc["facts"].as_array().unwrap().iter().any(|f| f["code"] == "ext.missing") {
        eprintln!("kicad-cli is not installed: not checked");
        return;
    }
    assert_eq!(code, 0, "{doc:#}");
    assert_eq!(doc["kicad"]["netlist"], "equal");
    assert_eq!(doc["kicad"]["erc"]["errors"], 0);
    assert_eq!(doc["readability"]["text_source"], "kicad-svg");
    assert!(
        doc["stamp"]["tools"].as_object().is_some_and(|t| t.keys().any(|k| k.contains("kicad"))),
        "{:#}",
        doc["stamp"]
    );
}
