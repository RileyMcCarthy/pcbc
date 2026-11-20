//! `pcbc spec show`, `set`, `add` and `remove` (docs/rust-architecture.md §34.3.3, §34.3.4, §34.11.1 row E): the binary
//! on copies of the corpus's h2h circuits with appendix A's four physics files (§32.A.1-§32.A.4, read from the document
//! itself) and the corpus's own helper-form files. KiCad is the stand-in kicad-cli of `common`.

mod common;

use common::*;
use serde_json::Value;

/// Appendix A's file `n` (`"A.2"`), as §32.A writes it.
fn appendix(n: &str) -> String {
    let doc = std::fs::read_to_string(root().join("docs/rust-architecture.md")).unwrap();
    let at = doc.find(&format!("#### {n} ")).unwrap_or_else(|| panic!("no §32.{n}"));
    let from = at + doc[at..].find("```python\n").unwrap() + "```python\n".len();
    doc[from..from + doc[from..].find("```\n").unwrap()].to_string()
}

/// The h2h circuit appendix A's file `n` is written for (the corpus's kicad-r1 sheet), with that file as the physics,
/// the fab profile it loads and the corpus's parts beside it.
fn with_appendix(n: &str) -> Project {
    let stem = if n == "A.1" || n == "A.2" { "buck" } else { "c3_usb" };
    let p = Project::arm(stem, "kicad-r1").with_parts();
    std::fs::copy(corpus().join("h2h_2026_11.star"), p.dir.join("h2h_2026_11.star")).unwrap();
    std::fs::write(p.physics(), appendix(n)).unwrap();
    p
}

fn show(p: &Project) -> Value {
    let (code, doc) = p.json(&["spec", "show"], &[]);
    assert_eq!(code, 0, "{doc:#}");
    doc
}

fn sha(p: &Project) -> String {
    show(p)["closure"]["sha"].as_str().unwrap().to_string()
}

/// `pcbc spec <verb> <project> ARGS --expect <the closure now> --json`.
fn write(p: &Project, verb: &str, args: &[&str]) -> (i32, Value) {
    let expect = sha(p);
    let mut all: Vec<&str> = args.to_vec();
    all.extend(["--expect", expect.as_str()]);
    p.json(&["spec", verb], &all)
}

fn row<'a>(doc: &'a Value, id: &str) -> &'a Value {
    doc["statements"].as_array().unwrap().iter().find(|r| r["ids"].as_array().unwrap().iter().any(|i| i == id)).unwrap_or_else(|| panic!("no row {id}"))
}

fn field<'a>(row: &'a Value, name: &str) -> &'a Value {
    row["fields"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap_or_else(|| panic!("no field {name}"))
}

fn text(p: &Project) -> String {
    std::fs::read_to_string(p.physics()).unwrap()
}

/// The call starting on `line` in `text`, by Starlark's parser: its byte extent.
fn extent(text: &str, line: usize) -> (usize, usize) {
    let c = pcbc_lang::edit::all_calls("t", text).unwrap().into_iter().find(|c| c.line == line).unwrap();
    (c.start, c.end)
}

/// `after` is `before` but for the extent `start..end` of `before`.
fn equal_outside(before: &str, after: &str, (start, end): (usize, usize)) -> bool {
    after.len() >= before.len() - (end - start)
        && after[..start] == before[..start]
        && after[after.len() - (before.len() - end)..] == before[end..]
}

/// A value the field may take that differs from what it holds: a number moved by one, a kind changed, a GAP given a
/// number (the profile is the one fab the corpus has).
fn another(f: &Value) -> String {
    let now = f["text"].as_str().unwrap_or("GAP");
    match (f["name"].as_str().unwrap(), now) {
        ("fab", _) => "h2h_2026_11".to_string(),
        ("kind", "\"signal\"") => "\"analog\"".to_string(),
        ("kind", _) => "\"signal\"".to_string(),
        (_, "GAP") => "5".to_string(),
        (_, n) => format!("{}", n.parse::<f64>().unwrap() + 1.0),
    }
}

/// E items 1, 3 and 4. On each of appendix A's files, every required field and every GAP is set with a citation, one
/// write each against the closure the last write left: each write changes only its statement's extent, and `show` then
/// gives the new value and the new citation as the field's own. A.1's `tol_pct = GAP` under the expression
/// `_S + "item 2 …"` is among them: its citation goes at the end of the expression's last literal.
#[test]
fn every_required_or_gap_field_of_appendix_a_is_set_with_a_citation() {
    let mut count = 0;
    for n in ["A.1", "A.2", "A.3", "A.4"] {
        let p = with_appendix(n);
        let doc = show(&p);
        assert_eq!(doc["editable"]["fields"], doc["editable"]["of"], "{n}: appendix A is written flat");
        let targets: Vec<(String, String)> = doc["statements"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|r| {
                let id = r["ids"][0].as_str().unwrap().to_string();
                r["fields"].as_array().unwrap().iter().filter(|f| f["required"] == true || f["state"] == "gap").map(move |f| (id.clone(), f["name"].as_str().unwrap().to_string()))
            })
            .collect();
        assert!(!targets.is_empty());
        for (id, name) in targets {
            let before = text(&p);
            let f = field(row(&show(&p), &id), &name).clone();
            let value = another(&f);
            let cite = format!("E item 1: {id} {name}");
            let (code, out) = write(&p, "set", &[&id, &format!("{name}={value}"), "--cite", &cite]);
            assert_eq!(code, 0, "{n} {id} {name}={value}: {out:#}");
            let line: usize = out["at"].as_str().unwrap().rsplit(':').next().unwrap().parse().unwrap();
            let after = text(&p);
            assert!(equal_outside(&before, &after, extent(&before, line)), "{n} {id} {name}: a byte outside the statement changed");
            let now = show(&p);
            assert_eq!(now["closure"], out["closure"], "{n}: the write printed the closure show reads");
            let g = field(row(&now, &id), &name);
            assert_eq!((g["state"].as_str(), g["text"].as_str()), (Some("set"), Some(value.as_str())), "{n} {id} {name}");
            assert_eq!((g["source"]["from"].as_str(), g["source"]["text"].as_str()), (Some("own"), Some(cite.as_str())), "{n} {id} {name}");
            count += 1;
        }
    }
    // By hand from §32.A: A.1 Board's fab, VIN's and 5V's nominal and tol_pct, the kinds of SW, FB and BOOT/EN (8);
    // A.2 the same with BOOT and EN apart (9); A.3 fab, VBUS's and 3V3's two, the kinds of the two Nets, U1.49's watts
    // (8); A.4 fab, the two Rails' two, the kinds of its four Nets, the watts (10).
    assert_eq!(count, 35);
}

/// A field set away: the statement's id, the field, the value it is set to.
type Away = (&'static str, &'static str, &'static str);

/// E item 2. A field whose citation is its own segment in literal text, set to another value and back with its own
/// citation, gives the file's original bytes: §32.A.2's SW volts, the loop's max_nh and the Under's body; §32.A.4's
/// volts of the BOOT, CC and USB Nets and the pair's three own segments.
#[test]
fn a_value_set_away_and_back_with_its_citation_gives_the_original_bytes() {
    let cases: [(&str, &[Away]); 2] = [
        (
            "A.2",
            &[
                ("Net(SW)", "volts", "13"),
                ("Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)", "max_nh", "3"),
                ("Under(U1)", "body", "[(-1.5, -0.8), (1.5, -0.8), (1.5, 0.8), (-1.5, 0.8)]"),
            ],
        ),
        (
            "A.4",
            &[
                ("Net(BOOT)", "volts", "3"),
                ("Net(CC1)", "volts", "6"),
                ("Net(USB_DP)", "volts", "3.3"),
                ("Pair(USB_DP/USB_DN)", "z_tol_pct", "10"),
                ("Pair(USB_DP/USB_DN)", "uncoupled_mm", "1"),
                ("Pair(USB_DP/USB_DN)", "skew_ps", "4"),
            ],
        ),
    ];
    for (n, fields) in cases {
        let p = with_appendix(n);
        let original = text(&p);
        for (id, name, away) in fields {
            let f = field(row(&show(&p), id), name).clone();
            assert_eq!(f["source"]["from"], "own", "{n} {id} {name}");
            let (old_value, old_cite) = (f["text"].as_str().unwrap().to_string(), f["source"]["text"].as_str().unwrap().to_string());
            let (code, out) = write(&p, "set", &[id, &format!("{name}={away}"), "--cite", "away"]);
            assert_eq!(code, 0, "{out:#}");
            assert_ne!(text(&p), original);
            let (code, out) = write(&p, "set", &[id, &format!("{name}={old_value}"), "--cite", &old_cite]);
            assert_eq!(code, 0, "{out:#}");
            assert_eq!(text(&p), original, "{n} {id} {name}");
        }
    }
}

/// E item 5. A value changed without --cite loses its citation: §32.A.2's SW volts, cited by its own literal
/// segment, keeps an empty segment in its place; §32.A.1's VIN nominal, cited by the statement's part, gains one. Each
/// then shows `spec.no_source` in show and in check, and no other field loses its source.
#[test]
fn a_value_changed_without_a_citation_shows_no_source() {
    for (n, id, name, value, segment) in [("A.2", "Net(SW)", "volts", "13", "; volts: a synchronous"), ("A.1", "Rail(VIN)", "nominal", "24", "")] {
        let p = with_appendix(n);
        let before = show(&p);
        assert_eq!(field(row(&before, id), name)["no_source"], false);
        let (code, out) = write(&p, "set", &[id, &format!("{name}={value}")]);
        assert_eq!(code, 0, "{out:#}");
        let t = text(&p);
        if !segment.is_empty() {
            assert!(!t.contains(segment), "{n}: the old citation is gone");
        }
        assert!(t.contains(&format!("; {name}:\"")), "{n}: {t}");
        let after = show(&p);
        let f = field(row(&after, id), name);
        assert_eq!((f["text"].as_str(), f["source"]["from"].as_str(), f["no_source"].as_bool()), (Some(value), Some("none"), Some(true)), "{n}");
        let unsourced: Vec<&Value> = after["facts"].as_array().unwrap().iter().filter(|f| f["code"] == "spec.no_source").collect();
        assert_eq!(unsourced.len(), 1, "{n}: {unsourced:#?}");
        assert_eq!((unsourced[0]["req"].as_str(), unsourced[0]["items"].clone()), (Some(id), serde_json::json!([name])));
        let (_, check) = p.json(&["check"], &[]);
        let checked: Vec<&Value> = check["facts"].as_array().unwrap().iter().filter(|f| f["code"] == "spec.no_source").collect();
        assert_eq!(checked.len(), 1, "{n}");
        assert_eq!((checked[0]["req"].as_str(), checked[0]["items"].clone()), (Some(id), serde_json::json!([name])));
    }
}

/// E item 6. On the corpus's six helper-form files every field is read-only, naming the function that builds it and
/// where the top file calls it, and `editable` is 0.
#[test]
fn a_helper_form_file_is_read_only() {
    for (stem, file, arm) in [
        ("buck", "buck.physics.star", "kicad-r1"),
        ("buck", "buck.gate-h2h.physics.star", "kicad-r1"),
        ("buck", "buck.gate.physics.star", "given"),
        ("c3_usb", "c3_usb.physics.star", "kicad-r1"),
        ("c3_usb", "c3_usb.gate-h2h-land.physics.star", "kicad-r1"),
        ("c3_usb", "c3_usb.gate.physics.star", "given"),
    ] {
        let p = if arm == "given" { Project::given(stem) } else { Project::arm(stem, arm) }.with_parts().with_physics(file);
        let doc = show(&p);
        assert_eq!(doc["editable"]["fields"], 0, "{file}");
        assert!(doc["editable"]["of"].as_u64().unwrap() > 20, "{file}");
        let by = format!("is built by {stem}() at {stem}.physics.star:4");
        for r in doc["statements"].as_array().unwrap() {
            assert!(r["read_only"].as_str().is_some_and(|w| w.contains(&by)), "{file}: {r:#}");
            assert!(r["fields"].as_array().unwrap().iter().all(|f| f["editable"] == false && f["read_only"] == r["read_only"]), "{file}");
        }
    }
}

/// E item 7: a stale --expect, the top file untouched.
#[test]
fn a_stale_expect_is_a_conflict() {
    let p = with_appendix("A.2");
    let before = text(&p);
    let (code, doc) = p.json(&["spec", "set"], &["Rail(VIN)", "tol_pct=5", "--cite", "x", "--expect", &"0".repeat(64)]);
    assert_eq!(code, 1);
    assert_eq!(codes(&doc, "error"), ["edit.conflict"]);
    assert_eq!((doc["written"].as_bool(), text(&p)), (Some(false), before));
}

/// E item 7: a closure read before an edit to a loaded file only (the fab profile the physics file loads) is stale.
#[test]
fn an_edit_to_a_loaded_file_makes_the_expect_stale() {
    let p = with_appendix("A.2");
    let expect = sha(&p);
    let fab = p.dir.join("h2h_2026_11.star");
    let mut t = std::fs::read_to_string(&fab).unwrap();
    t.push_str("# the owner's note\n");
    std::fs::write(&fab, t).unwrap();
    let before = text(&p);
    let (code, doc) = p.json(&["spec", "set"], &["Rail(VIN)", "tol_pct=5", "--cite", "x", "--expect", &expect]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.conflict".to_string()]));
    assert!(doc["facts"][0]["items"].as_array().unwrap().iter().any(|f| f == "h2h_2026_11.star"));
    assert_eq!(text(&p), before);
}

/// E item 7: a write against a closure read before the owner's window wrote is refused, and the owner's write stands.
#[test]
fn a_write_predating_an_owner_write_is_refused() {
    let p = with_appendix("A.2");
    let model = sha(&p);
    let (code, owner) = p.json(&["spec", "set"], &["Rail(5V)", "nominal=5.1", "--cite", "the owner's bench", "--expect", &model]);
    assert_eq!(code, 0, "{owner:#}");
    let written = text(&p);
    let (code, doc) = p.json(&["spec", "set"], &["Rail(5V)", "nominal=5", "--cite", "SPEC", "--expect", &model]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.conflict".to_string()]));
    assert_eq!(text(&p), written);
    assert!(written.contains("nominal = 5.1"));
}

/// E item 7: a statement a function builds, in the top file or in a loaded one, is not edited, and the fact names the
/// function and its line.
#[test]
fn a_built_statement_is_not_literal() {
    let p = Project::arm("buck", "kicad-r1").with_parts().with_physics("buck.physics.star");
    let before = text(&p);
    let (code, doc) = write(&p, "set", &["Rail(VIN)", "tol_pct=5", "--cite", "x"]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.not_literal".to_string()]));
    assert!(messages(&doc, "edit.not_literal")[0].contains("built by buck() at buck.physics.star:4"), "{doc:#}");
    assert_eq!(text(&p), before);

    let p = with_appendix("A.2");
    let t = text(&p).replace("Ground(\"GND\")\n", "def grounds():\n    Ground(\"GND\")\n\ngrounds()\n");
    std::fs::write(p.physics(), &t).unwrap();
    let (code, doc) = write(&p, "remove", &["Ground(GND)"]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.not_literal".to_string()]));
    assert!(messages(&doc, "edit.not_literal")[0].contains("built by grounds() at buck.physics.star:"), "{doc:#}");
    assert_eq!(text(&p), t);
}

/// E item 7: a value written as an expression, and a citation to drop that stands in a name (`_S`), are not literal;
/// with --cite the value is set and the old citation is superseded.
#[test]
fn an_expression_value_or_a_citation_in_a_name_is_not_literal() {
    let p = with_appendix("A.2");
    let t = text(&p).replace("Rail(\"5V\", nominal = 5,", "Rail(\"5V\", nominal = 10 / 2,");
    std::fs::write(p.physics(), &t).unwrap();
    let (code, doc) = write(&p, "set", &["Rail(5V)", "nominal=5", "--cite", "x"]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.not_literal".to_string()]));
    assert!(messages(&doc, "edit.not_literal")[0].contains("the expression `10 / 2`"));
    assert_eq!(field(row(&show(&p), "Rail(5V)"), "nominal")["read_only"].as_str().map(|w| w.contains("10 / 2")), Some(true));

    let t = text(&p).replace("_S = \"SPEC-buck \"", "_S = \"SPEC-buck; span_mm: SPEC-buck item 5 \"");
    std::fs::write(p.physics(), &t).unwrap();
    let (code, doc) = write(&p, "set", &["Net(SW)", "span_mm=7"]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.not_literal".to_string()]));
    assert!(messages(&doc, "edit.not_literal")[0].contains("--cite"), "{doc:#}");
    assert_eq!(text(&p), t);
    let (code, _) = write(&p, "set", &["Net(SW)", "span_mm=7", "--cite", "the new budget"]);
    assert_eq!(code, 0);
    let f = field(row(&show(&p), "Net(SW)"), "span_mm").clone();
    assert_eq!(f["source"]["text"], "the new budget");
    assert_eq!(f["source"]["superseded"].as_array().unwrap().len(), 1);
}

/// E item 7: a value the language refuses (`lang.type`), and a Path whose station is on another net (`spec.pad_net`),
/// are `edit.invalid`, the error named; nothing is written.
#[test]
fn an_edit_that_adds_an_error_is_invalid() {
    let p = with_appendix("A.2");
    let before = text(&p);
    // Every fact is edit.invalid, and among the errors they name is `code`.
    let refused = |(code, doc): (i32, Value), named: &str| {
        let errors = codes(&doc, "error");
        assert!(code == 1 && !errors.is_empty() && errors.iter().all(|c| c == "edit.invalid"), "{doc:#}");
        let named_codes: Vec<&Value> = doc["facts"].as_array().unwrap().iter().flat_map(|f| f["items"].as_array().unwrap()).collect();
        assert!(named.is_empty() || named_codes.iter().any(|c| *c == named), "{named}: {doc:#}");
    };
    // tol_pct= a word does not bind, so VIN is also left without its Rail (rail.missing).
    refused(write(&p, "set", &["Rail(VIN)", "tol_pct=\"high\"", "--cite", "x"]), "lang.type");
    refused(write(&p, "add", &["Path", "5V", "L1.2", "U1.SW", "amps=1", "temp_rise_c=10", "--source", "x"]), "spec.pad_net");
    refused(write(&p, "set", &["Rail(VIN)", "tol_pct=5, 6", "--cite", "x"]), "");
    refused(write(&p, "set", &["Rail(VIN)", "tol_pct=5", "--cite", "x; nominal: y"]), "");
    refused(write(&p, "remove", &["Rail(VIN)"]), "net.unstated");
    assert_eq!(text(&p), before);
}

/// `add` writes one statement after the last, every other byte kept, and check then reports that statement's owed facts
/// and nothing else new; `remove` cuts one statement with its line, every other byte kept.
#[test]
fn add_and_remove_change_one_statement() {
    let p = with_appendix("A.1");
    let before = text(&p);
    let (_, checked) = p.json(&["check"], &[]);
    let (code, out) = write(&p, "add", &["Path", "5V", "L1.2", "C_OUT2.1", "amps=0.5", "--source", "the owner: C_OUT2 takes half"]);
    assert_eq!(code, 0, "{out:#}");
    let after = text(&p);
    let added = "\nPath(\"5V\", \"L1.2\", \"C_OUT2.1\", amps = 0.5, source = \"the owner: C_OUT2 takes half\")\n";
    assert_eq!(after, format!("{before}{added}"));
    assert_eq!(out["ids"], serde_json::json!(["Path(5V:L1.2>C_OUT2.1)"]));
    assert_eq!(out["at"].as_str(), Some(format!("buck.physics.star:{}", before.lines().count() + 2).as_str()));
    let (_, now) = p.json(&["check"], &[]);
    let old: Vec<(String, String)> = checked["facts"].as_array().unwrap().iter().map(|f| (f["code"].to_string(), f["message"].to_string())).collect();
    let new: Vec<String> = now["facts"].as_array().unwrap().iter().filter(|f| !old.contains(&(f["code"].to_string(), f["message"].to_string()))).map(|f| f["code"].as_str().unwrap().to_string()).collect();
    assert_eq!(new, ["path.no_temp_rise"]);

    let (code, out) = write(&p, "remove", &["Path(5V:L1.2>C_OUT2.1)"]);
    assert_eq!(code, 0, "{out:#}");
    assert_eq!(text(&p), format!("{before}\n"), "the blank line before it stays: remove takes the statement's own line");
    let sense = "Path(\"5V\", \"C_OUT1.1\", \"R_FB_TOP.1\", sense = True, source = _S + \"item 9 (line 50): the divider's top fed from 5V at C_OUT1.1, a feedback (sense) connection carrying no stated current\")\n";
    let (code, _) = write(&p, "remove", &["Path(5V:C_OUT1.1>R_FB_TOP.1)"]);
    assert_eq!(code, 0);
    assert_eq!(text(&p), format!("{before}\n").replacen(sense, "", 1));
}

/// show's rows: the ids, the closure, the circuit's record; KiCad's rules absent with no pcbc block, current when its
/// canary carries the closure, stale when another; a scope of nets, pads (REF:NUMBER, U1.VIN being pad 3) or parts
/// keeps the rows naming them.
#[test]
fn show_gives_the_rows_the_rules_and_the_scope() {
    let p = with_appendix("A.2");
    std::fs::remove_file(p.dir.join("buck.kicad_dru")).ok();
    let doc = show(&p);
    let ids: Vec<&str> = doc["statements"].as_array().unwrap().iter().flat_map(|r| r["ids"].as_array().unwrap().iter().map(|i| i.as_str().unwrap())).collect();
    assert_eq!(
        ids,
        [
            "Board",
            "Ground(GND)",
            "Rail(VIN)",
            "Rail(5V)",
            "Net(SW)",
            "Net(FB)",
            "Net(BOOT)",
            "Net(EN)",
            "Path(SW:U1.SW>L1.1)",
            "Path(5V:L1.2>C_OUT1.1>J_OUT.1)",
            "Path(5V:C_OUT1.1>R_FB_TOP.1)",
            "Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN)",
            "Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)",
            "Under(U1)"
        ]
    );
    assert_eq!((doc["circuit"]["record"].as_str(), doc["kicad_rules"]["state"].as_str()), (Some("equal"), Some("absent")));
    let sha = doc["closure"]["sha"].as_str().unwrap().to_string();
    let canary = |h: &str| format!("(version 1)\n# pcbc begin 000000000000\n(rule \"pcbc canary: KiCad checks 0 of 1 physics requirements here (0 are GAP); 1, and part proving, ratings and circuit needs, are judged only by Verify physics [physics {h}]\"\n  (constraint assertion \"A.Reference != 'C1'\"))\n# pcbc end\n");
    std::fs::write(p.dir.join("buck.kicad_dru"), canary(&sha[..12])).unwrap();
    assert_eq!(show(&p)["kicad_rules"], serde_json::json!({ "state": "current", "physics": &sha[..12] }));
    std::fs::write(p.dir.join("buck.kicad_dru"), canary("0123456789ab")).unwrap();
    assert_eq!(show(&p)["kicad_rules"]["state"], "stale");

    let scoped = |args: &[&str]| -> Vec<String> {
        let (_, d) = p.json(&["spec", "show"], args);
        d["statements"].as_array().unwrap().iter().map(|r| r["ids"][0].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(scoped(&["--nets", "SW"]), ["Net(SW)", "Path(SW:U1.SW>L1.1)", "Under(U1)"]);
    assert_eq!(scoped(&["--pads", "U1:3"]), ["Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN)", "Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)"]);
    assert_eq!(scoped(&["--parts", "R_FB_TOP"]), ["Path(5V:C_OUT1.1>R_FB_TOP.1)"]);
}
