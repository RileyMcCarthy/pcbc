//! The KiCad plugin's runs of `pcbc verify` (docs/rust-architecture.md §34.6, §34.3.3; stage P1): `--board` judges the
//! file the plugin wrote from KiCad's live board in place of the saved one, `--record-dir` keeps its records apart from
//! the model's, and `spec show`'s verdict column reads the last record, live or saved, and tells a stale one. KiCad is
//! the stand-in kicad-cli of `common`, which writes the pin's recorded export of the sheet.

mod common;

use common::*;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// The extent of the first `(segment …)` whose `(net …)` is `net`: its bytes from the open parenthesis to the one that
/// closes it, quoted strings skipped.
fn segment_on(text: &str, net: &str) -> (usize, usize) {
    let mut from = 0;
    while let Some(at) = text[from..].find("(segment") {
        let start = from + at;
        let (mut depth, mut quoted, mut end) = (0i32, false, start);
        for (i, c) in text[start..].char_indices() {
            match c {
                '"' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        if text[start..end].contains(&format!("(net \"{net}\")")) {
            return (start, end);
        }
        from = end;
    }
    panic!("no segment on {net}")
}

/// sha-256 of a file by the system's `shasum`, a tool apart from pcbc's.
fn shasum(path: &Path) -> String {
    let out = Command::new("shasum").args(["-a", "256"]).arg(path).output().expect("shasum");
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap().to_string()
}

/// A record with what names its run taken out: the board read (file and sha), the stamp (whose reads name the board's
/// file) and the timings.
fn judged(doc: &Value) -> Value {
    let mut d = doc.clone();
    for k in ["board", "stamp", "timing_ms"] {
        d.as_object_mut().unwrap().remove(k);
    }
    d
}

/// `verify --board` judges the file it names exactly as it would judge that board saved: buck kicad-r1 with one SW
/// segment cut, given as `.pcbc/live/buck.kicad_pcb`, gives the record a copy whose saved board is that file gives,
/// but for the board's name and sha (`shasum`'s) and the stamp; the cut board's verdicts are not the saved board's,
/// so the file given is the board judged. The run writes `<record-dir>/record.json` and `board.lines` and leaves the
/// model's `.pcbc/verify/record.json` and `board.lines` byte-equal; the project's own files are untouched.
#[test]
fn the_live_board_is_judged_as_if_saved_and_its_record_kept_apart() {
    let p = Project::arm("buck", "kicad-r1").with_parts().with_physics("buck.gate-h2h.physics.star");
    let (_, saved) = p.json(&["verify"], &[]);
    let model_record = std::fs::read(p.dir.join(".pcbc/verify/record.json")).unwrap();
    let model_lines = std::fs::read(p.dir.join(".pcbc/verify/board.lines")).unwrap();
    let board = std::fs::read_to_string(p.dir.join("buck.kicad_pcb")).unwrap();
    let (a, b) = segment_on(&board, "SW");
    let cut = format!("{}{}", &board[..a], &board[b..]);
    std::fs::create_dir_all(p.dir.join(".pcbc/live")).unwrap();
    std::fs::write(p.dir.join(".pcbc/live/buck.kicad_pcb"), &cut).unwrap();
    let project_files: Vec<(String, Vec<u8>)> = ["buck.kicad_pcb", "buck.kicad_pro", "buck.kicad_sch"]
        .iter()
        .map(|f| (f.to_string(), std::fs::read(p.dir.join(f)).unwrap()))
        .collect();
    let (code, live) = p.json(&["verify"], &["--board", ".pcbc/live/buck.kicad_pcb", "--record-dir", ".pcbc/verify/live"]);
    assert_eq!(code, if live["ok"] == true { 0 } else { 1 });
    assert_eq!(live["board"]["file"], ".pcbc/live/buck.kicad_pcb");
    assert_eq!(live["board"]["sha"].as_str().unwrap(), shasum(&p.dir.join(".pcbc/live/buck.kicad_pcb")));
    assert_eq!(saved["board"]["file"], "buck.kicad_pcb");
    assert_eq!(saved["board"]["sha"].as_str().unwrap(), shasum(&p.dir.join("buck.kicad_pcb")));
    assert!(live["stamp"]["reads"].as_object().unwrap().contains_key("board/.pcbc/live/buck.kicad_pcb"), "{:#}", live["stamp"]);
    assert!(!live["stamp"]["reads"].as_object().unwrap().contains_key("project/buck.kicad_pcb"));
    assert_ne!(live["verdicts"], saved["verdicts"], "the cut board is the one judged");
    assert_eq!(std::fs::read(p.dir.join(".pcbc/verify/record.json")).unwrap(), model_record);
    assert_eq!(std::fs::read(p.dir.join(".pcbc/verify/board.lines")).unwrap(), model_lines);
    let record: Value = serde_json::from_slice(&std::fs::read(p.dir.join(".pcbc/verify/live/record.json")).unwrap()).unwrap();
    assert_eq!(record["stamp"], live["stamp"]);
    assert!(p.dir.join(".pcbc/verify/live/board.lines").exists());
    for (f, bytes) in &project_files {
        assert_eq!(&std::fs::read(p.dir.join(f)).unwrap(), bytes, "{f}");
    }
    // The cut board saved: the same record but for the board's name, its sha and the stamp.
    std::fs::write(p.dir.join("buck.kicad_pcb"), &cut).unwrap();
    let (_, as_saved) = p.json(&["verify"], &[]);
    assert_eq!(as_saved["board"]["sha"], live["board"]["sha"]);
    assert_eq!(judged(&as_saved), judged(&live));
    assert_eq!(
        std::fs::read(p.dir.join(".pcbc/verify/board.lines")).unwrap(),
        std::fs::read(p.dir.join(".pcbc/verify/live/board.lines")).unwrap(),
        "one board, one lens"
    );
}

/// A board `--board` names that is not there is `load.read` (beside the stand-in's `arbiter.no_kicad`), and nothing is
/// judged; a record directory outside the project's, absolute, or in a stage's working directory (which the stage's
/// next run clears) is a usage error (exit 2), and nothing is written there.
#[test]
fn a_missing_live_board_or_an_outside_record_dir_is_refused() {
    let p = Project::arm("buck", "kicad-r1").with_parts().with_physics("buck.gate-h2h.physics.star");
    let (code, doc) = p.json(&["verify"], &["--board", ".pcbc/live/none.kicad_pcb"]);
    assert_eq!(code, 1);
    assert_eq!(codes(&doc, "error"), ["arbiter.no_kicad", "load.read"], "{doc:#}");
    assert!(doc["verdicts"].as_array().unwrap().is_empty() && doc["board"].is_null());
    let dir = p.dir.display().to_string();
    for bad in ["../elsewhere", "/tmp/records", ".pcbc/../../x", "", ".pcbc/verify/staging", "./.pcbc/verify/prev/x", ".pcbc/verify/ok", ".pcbc/compile/prev"] {
        let (code, _, err) = p.run(&["verify", &dir, "--record-dir", bad]);
        assert_eq!(code, 2, "{bad}: {err}");
    }
    assert!(!p.dir.parent().unwrap().join("elsewhere").exists(), "nothing written outside the project");
    assert!(!p.dir.join(".pcbc/verify/prev/x").exists() && !p.dir.join(".pcbc/verify/ok").exists());
}

fn show(p: &Project) -> Value {
    p.json(&["spec", "show"], &[]).1
}

fn row<'a>(doc: &'a Value, id: &str) -> &'a Value {
    doc["statements"].as_array().unwrap().iter().find(|r| r["ids"].as_array().unwrap().iter().any(|i| i == id)).unwrap_or_else(|| panic!("{id}"))
}

/// The verdicts of `req` in a record file, as (property, status), read from the file.
fn in_record(record: &Value, req: &str) -> Vec<(String, String)> {
    record["verdicts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["req"] == req)
        .map(|v| (v["property"].as_str().unwrap().to_string(), v["status"].as_str().unwrap().to_string()))
        .collect()
}

fn in_row(row: &Value) -> Vec<(String, String)> {
    row["verdicts"]["of"].as_array().unwrap().iter().map(|v| (v["property"].as_str().unwrap().to_string(), v["status"].as_str().unwrap().to_string())).collect()
}

/// `spec show`'s verdict column (§34.3.3): before any verify no row has a verdict; after the plugin's live run each row
/// carries its requirements' verdicts from `.pcbc/verify/live/record.json`, marked live and current; a newer record of
/// an older pcbc's shape (`pcbc.verify/2`) is skipped, and the column stays as it was; after the model's later run,
/// saved; a physics file changed since (a comment, so the closure moves) marks them stale.
#[test]
fn spec_show_gives_each_row_the_last_records_verdicts() {
    let p = Project::arm("buck", "kicad-r1").with_parts().with_physics("buck.gate-h2h.physics.star");
    let none = show(&p);
    assert!(none["verdicts"].is_null());
    let req = "Path(5V:L1.2>C_OUT1.1>J_OUT.1)";
    assert!(row(&none, req)["verdicts"].is_null());
    std::fs::create_dir_all(p.dir.join(".pcbc/live")).unwrap();
    std::fs::copy(p.dir.join("buck.kicad_pcb"), p.dir.join(".pcbc/live/buck.kicad_pcb")).unwrap();
    p.json(&["verify"], &["--board", ".pcbc/live/buck.kicad_pcb", "--record-dir", ".pcbc/verify/live"]);
    let live: Value = serde_json::from_slice(&std::fs::read(p.dir.join(".pcbc/verify/live/record.json")).unwrap()).unwrap();
    let doc = show(&p);
    assert_eq!((doc["verdicts"]["file"].as_str(), doc["verdicts"]["record"].as_str(), doc["verdicts"]["stale"].as_bool()), (Some(".pcbc/verify/live/record.json"), Some("live"), Some(false)));
    assert_eq!(doc["verdicts"]["closure"], doc["closure"]["sha"]);
    let r = row(&doc, req);
    assert_eq!((r["verdicts"]["record"].as_str(), r["verdicts"]["stale"].as_bool()), (Some("live"), Some(false)));
    let want = in_record(&live, req);
    assert!(want.iter().any(|(prop, status)| prop == "topology" && status == "fail"), "buck kicad-r1's 5V Path fails its topology: {want:?}");
    assert_eq!(in_row(r), want);
    // An older pcbc's record, written later: skipped, so the column is still the live record's.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut older = live.clone();
    older["schema"] = "pcbc.verify/2".into();
    std::fs::create_dir_all(p.dir.join(".pcbc/verify")).unwrap();
    std::fs::write(p.dir.join(".pcbc/verify/record.json"), serde_json::to_string(&older).unwrap()).unwrap();
    let skipped = show(&p);
    assert_eq!(skipped["verdicts"], doc["verdicts"]);
    assert_eq!(row(&skipped, req)["verdicts"], r["verdicts"]);
    std::thread::sleep(std::time::Duration::from_millis(20));
    p.json(&["verify"], &[]);
    let doc = show(&p);
    assert_eq!((doc["verdicts"]["file"].as_str(), row(&doc, req)["verdicts"]["record"].as_str()), (Some(".pcbc/verify/record.json"), Some("saved")));
    let physics = std::fs::read_to_string(p.physics()).unwrap();
    std::fs::write(p.physics(), format!("{physics}\n# a comment: the closure moves\n")).unwrap();
    let doc = show(&p);
    assert_eq!(doc["verdicts"]["stale"], true);
    assert_eq!(row(&doc, req)["verdicts"]["stale"], true);
    assert_eq!(in_row(row(&doc, req)), want, "a stale record's verdicts are still shown");
}

/// Stage 2 of docs/window-redesign.md (§34.3.3, §37.17): `verify --progress` says each phase on stderr as it starts,
/// numbered in `PHASES`; with the stand-in kicad-cli there is no arbiter, so the run stops after `judge`, its fourth.
/// `spec show` passes through each verdict's `by`, checker and evidence as the record has them, and the record's time
/// and timing.
#[test]
fn verify_says_its_phases_and_spec_show_says_who_judged_each_verdict() {
    let p = Project::arm("buck", "kicad-r1").with_parts().with_physics("buck.gate-h2h.physics.star");
    std::fs::create_dir_all(p.dir.join(".pcbc/live")).unwrap();
    std::fs::copy(p.dir.join("buck.kicad_pcb"), p.dir.join(".pcbc/live/buck.kicad_pcb")).unwrap();
    let dir = p.dir.display().to_string();
    let (_, out, err) = p.run(&["verify", &dir, "--board", ".pcbc/live/buck.kicad_pcb", "--record-dir", ".pcbc/verify/live", "--progress", "--json"]);
    let said: Vec<&str> = err.lines().filter(|l| l.starts_with("pcbc verify: phase ")).collect();
    let want: Vec<String> = pcbc_verify::PHASES[..4].iter().enumerate().map(|(i, name)| format!("pcbc verify: phase {} of 8: {name}", i + 1)).collect();
    assert_eq!(said, want, "{err}");
    let record: Value = serde_json::from_str(&out).unwrap();
    let doc = show(&p);
    let v = &doc["verdicts"];
    let written = std::fs::metadata(p.dir.join(".pcbc/verify/live/record.json")).unwrap().modified().unwrap();
    assert_eq!(v["at"].as_u64(), Some(written.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()));
    assert!(v["timing_ms"]["total"].is_number());
    let mut judged = 0;
    for row in doc["statements"].as_array().unwrap() {
        for x in row["verdicts"]["of"].as_array().unwrap() {
            let mine = record["verdicts"].as_array().unwrap().iter().find(|r| r["req"] == x["req"] && r["property"] == x["property"]).unwrap();
            assert_eq!((&x["checker"], &x["evidence"]), (&mine["checker"], &mine["evidence"]), "{x}");
            if x["status"] == "not_checked" {
                assert_eq!(x["by"], serde_json::json!([]), "{x}");
            } else {
                judged += 1;
                assert_eq!(x["by"], serde_json::json!(["pcbc"]), "no arbiter runs here, so no KiCad DRC: {x}");
            }
        }
    }
    assert!(judged > 0);
}
