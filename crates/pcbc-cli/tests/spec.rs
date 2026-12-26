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

/// A value the field may be set away to from what it holds, by its text: a number moved by one, a kind changed, a GAP
/// given a number. None for any other text: a fab profile (the corpus has one), a list, a boolean.
fn away(f: &Value) -> Option<String> {
    let now = f["text"].as_str().unwrap_or("GAP");
    match (f["name"].as_str().unwrap(), now) {
        ("fab", _) => None,
        ("kind", "\"signal\"") => Some("\"analog\"".to_string()),
        ("kind", _) => Some("\"signal\"".to_string()),
        (_, "GAP") => Some("5".to_string()),
        (_, n) => n.parse::<f64>().ok().map(|v| format!("{}", v + 1.0)),
    }
}

/// E item 2. Every field of appendix A's four files that holds a number, a kind or a GAP, set away with a citation and
/// back with the citation `show` gave it before (its own segment's text, the statement's part, or none, which takes no
/// --cite; a GAP takes none), gives the file's original bytes: whether its citation was its own segment in literal
/// text, the statement's part (A.2's VIN nominal), or a segment standing in a name (A.2's VIN `tol_pct`, cited through
/// `_GATE_V`). So do §32.A.2's Under body, a list, and EN's volts, absent, set with a citation and taken out again.
#[test]
fn a_value_set_away_and_back_with_its_citation_gives_the_original_bytes() {
    let mut count = 0;
    let mut from = std::collections::BTreeSet::new();
    for n in ["A.1", "A.2", "A.3", "A.4"] {
        let p = with_appendix(n);
        let original = text(&p);
        let doc = show(&p);
        for r in doc["statements"].as_array().unwrap() {
            let id = r["ids"][0].as_str().unwrap();
            for f in r["fields"].as_array().unwrap().iter().filter(|f| f["state"] == "set" || f["state"] == "gap") {
                let name = f["name"].as_str().unwrap();
                let Some(to) = away(f) else { continue };
                let (code, out) = write(&p, "set", &[id, &format!("{name}={to}"), "--cite", "away"]);
                assert_eq!(code, 0, "{n} {id} {name}={to}: {out:#}");
                assert_ne!(text(&p), original, "{n} {id} {name}");
                let back = f["text"].as_str().unwrap_or("GAP");
                let cite = f["source"]["text"].as_str().filter(|_| f["state"] == "set");
                let mut args = vec![id.to_string(), format!("{name}={back}")];
                if let Some(c) = cite {
                    args.extend(["--cite".to_string(), c.to_string()]);
                }
                let (code, out) = write(&p, "set", &args.iter().map(String::as_str).collect::<Vec<_>>());
                assert_eq!(code, 0, "{n} {id} {name}={back}: {out:#}");
                assert_eq!(text(&p), original, "{n} {id} {name}: set away and back");
                from.insert(f["source"]["from"].as_str().unwrap().to_string());
                count += 1;
            }
        }
    }
    // By hand from §32.A, each field written as a number, a kind or a GAP (a statement naming several nets is one
    // row): A.1 VIN's and 5V's nominal and tol_pct (4), SW's kind and span_mm, FB's kind, BOOT/EN's kind (4), the three
    // current Paths' amps (3): 11. A.2 the Rails' four, SW's kind, span_mm and volts, FB's kind, BOOT's kind and volts,
    // EN's kind (7), three Paths' amps and temp_rise_c (6), max_nh: 18. A.3 the Rails' four, the two Nets' kinds, the
    // Pair's z_diff_ohm, two Paths' amps, the watts: 10. A.4 the Rails' four, four Nets' kinds and three volts (7), the
    // Pair's four numbers, two Paths' amps and temp_rise_c (4), the watts: 20.
    assert_eq!(count, 11 + 18 + 10 + 20);
    assert_eq!(from, ["none", "own", "statement"].iter().map(|s| s.to_string()).collect(), "each kind of citation is among them");

    let p = with_appendix("A.2");
    let original = text(&p);
    let body = "[(-1.5, -0.8), (1.5, -0.8), (1.5, 0.8), (-1.5, 0.8)]";
    let f = field(row(&show(&p), "Under(U1)"), "body").clone();
    assert_eq!(write(&p, "set", &["Under(U1)", &format!("body={body}"), "--cite", "away"]).0, 0);
    let back = format!("body={}", f["text"].as_str().unwrap());
    assert_eq!(write(&p, "set", &["Under(U1)", &back, "--cite", f["source"]["text"].as_str().unwrap()]).0, 0);
    assert_eq!(text(&p), original, "Under(U1) body");
    let (code, out) = write(&p, "set", &["Net(EN)", "volts=5", "--cite", "the owner's bench"]);
    assert_eq!(code, 0, "{out:#}");
    assert!(text(&p).contains("Net(\"EN\", kind = \"signal\", volts = 5, source = \"volts: the owner's bench\")"));
    let (code, out) = write(&p, "set", &["Net(EN)", "volts=-"]);
    assert_eq!(code, 0, "{out:#}");
    assert_eq!(text(&p), original, "Net(EN) volts added and taken out");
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

/// E item 7: a value the language refuses (`lang.type`), a field the statement does not take, with or without --cite
/// (`lang.unknown_keyword`), and a Path whose station is on another net (`spec.pad_net`), are `edit.invalid`, the error
/// named; nothing is written.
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
    refused(write(&p, "set", &["Rail(VIN)", "bogus=5", "--cite", "x"]), "lang.unknown_keyword");
    refused(write(&p, "set", &["Rail(VIN)", "bogus=5"]), "lang.unknown_keyword");
    refused(write(&p, "set", &["Rail(VIN)", "tol_pct=5", "--cite", "x; nominal: y"]), "");
    refused(write(&p, "remove", &["Rail(VIN)"]), "net.unstated");
    assert_eq!(text(&p), before);
}

/// A value to write that is not one literal (a call, a name, an expression, two values) is `edit.not_literal`, by `set`
/// and by `add`, so no requirement hides inside another's argument; nothing is written.
#[test]
fn a_value_to_write_must_be_a_literal() {
    let p = with_appendix("A.2");
    let before = text(&p);
    let path = "Path(\"5V\", \"L1.2\", \"C_OUT2.1\", amps = 0.5, temp_rise_c = 10, source = \"x\")";
    for (verb, args) in [
        ("set", vec!["Net(FB)", &*format!("volts={path}"), "--cite", "y"]),
        ("set", vec!["Rail(5V)", "nominal=len(_S)", "--cite", "y"]),
        ("set", vec!["Rail(5V)", "nominal=_S"]),
        ("set", vec!["Rail(VIN)", "tol_pct=5, 6", "--cite", "x"]),
        ("add", vec!["Path", "5V", "L1.2", "C_OUT2.1", "amps=len(_S)", "temp_rise_c=10", "--source", "x"]),
    ] {
        let (code, doc) = write(&p, verb, &args);
        assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.not_literal".to_string()]), "{verb} {args:?}: {doc:#}");
        assert!(messages(&doc, "edit.not_literal")[0].contains("is not one literal value"), "{doc:#}");
        assert_eq!(text(&p), before);
    }
}

/// An id no statement answers to is `edit.unknown_id`, listing the ids there are; a top file that does not parse is
/// refused with the parser's `load.syntax`; a positional after a named field in `add` is a usage error. Nothing is
/// written.
#[test]
fn an_unknown_id_or_a_file_that_does_not_parse_is_refused() {
    let p = with_appendix("A.2");
    let before = text(&p);
    for (verb, args) in [("set", vec!["Rail(VCC)", "nominal=5", "--cite", "x"]), ("remove", vec!["Rail(VCC)"])] {
        let (code, doc) = write(&p, verb, &args);
        assert_eq!((code, codes(&doc, "error")), (1, vec!["edit.unknown_id".to_string()]), "{doc:#}");
        assert!(messages(&doc, "edit.unknown_id")[0].contains("Rail(VIN), Rail(5V)"), "{doc:#}");
    }
    let (dir, expect) = (p.dir.display().to_string(), sha(&p));
    let (code, _, err) = p.run(&["spec", "add", &dir, "Path", "5V", "amps=1", "L1.2", "--source", "x", "--expect", &expect]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("follows a named field"), "{err}");
    assert_eq!(text(&p), before);

    let broken = format!("{before}\nRail(\"X\",\n");
    std::fs::write(p.physics(), &broken).unwrap();
    let (code, doc) = write(&p, "set", &["Rail(VIN)", "nominal=13", "--cite", "x"]);
    assert_eq!((code, codes(&doc, "error")), (1, vec!["load.syntax".to_string()]), "{doc:#}");
    assert_eq!(text(&p), broken);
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

/// P2 (§34.3.2): the window gives each pad as KiCad names it, `REF:NUMBER`, and `add` spells the station: `REF.NAME`
/// when that pin's name is no other pin's name and no pin's number on the sheet's symbol, else `REF.NUMBER`. By hand
/// from the corpus sheets' embedded symbols: buck's U1 (TPS54202) pad 1 is pin GND; J_IN's pin 2 is named `2`, a
/// number; C_IN2's pins have no name. c3_usb's U3 (USBLC6-2SC6) pad 5 is pin VBUS and pads 1 and 6 are both I/O1;
/// U2 (AP2112K) pad 1 is VIN. A positional that takes a net is never read as a pad.
#[test]
fn a_pad_as_kicad_names_it_is_spelled_by_pcbc() {
    let p = with_appendix("A.2");
    let before = text(&p);
    let (code, out) = write(&p, "add", &["Path", "GND", "J_IN:2", "C_IN2:2", "U1:1", "amps=1", "--source", "P2 test: three pads picked in order"]);
    assert_eq!(code, 0, "{out:#}");
    let added = "\nPath(\"GND\", \"J_IN.2\", \"C_IN2.2\", \"U1.GND\", amps = 1, source = \"P2 test: three pads picked in order\")\n";
    assert_eq!(text(&p), format!("{before}{added}"));
    assert_eq!(out["ids"], serde_json::json!(["Path(GND:J_IN.2>C_IN2.2>U1.GND)"]));

    let c = with_appendix("A.3");
    let before = text(&c);
    let (code, out) = write(&c, "add", &["Path", "VBUS", "U3:5", "C_VBUS:1", "U2:1", "--source", "P2 test"]);
    assert_eq!(code, 0, "{out:#}");
    assert_eq!(text(&c), format!("{before}\nPath(\"VBUS\", \"U3.VBUS\", \"C_VBUS.1\", \"U2.VIN\", source = \"P2 test\")\n"));
    let before = text(&c);
    let (code, out) = write(&c, "add", &["Loop", "U3:1", "U3:6", "U3:2", "--source", "P2 test"]);
    assert_eq!(code, 0, "{out:#}");
    assert_eq!(text(&c), format!("{before}\nLoop(\"U3.1\", \"U3.6\", \"U3.GND\", source = \"P2 test\")\n"));
}

/// show's rows: the ids, the closure, the circuit's record; KiCad's rules absent with no pcbc block, current when its
/// canary carries the closure, stale when another; a scope of nets, pads (REF:NUMBER, U1.VIN being pad 3) or parts
/// keeps the rows naming them; each row names its nets, pads and parts, and the scope lists what the saved circuit lacks.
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
    let canary = |h: &str| format!("(version 1)\n# pcbc begin 000000000000\n(rule \"pcbc canary: KiCad checks 0 of 1 physics requirements here (0 are GAP); 1, and part proving, ratings and circuit needs, are judged only by pcbc's Check [physics {h}]\"\n  (constraint assertion \"A.Reference != 'C1'\"))\n# pcbc end\n");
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
    // A net's copper shows the Loops through its pads (§34.3.2's table): A.1's record puts U1.1 and C_IN1.2 on GND.
    assert_eq!(scoped(&["--nets", "GND"]), ["Ground(GND)", "Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)"]);

    // Each row names its nets, pads (REF.NUMBER) and parts, by hand from §32.A.2 (U1.SW is pad 2); and the scope says
    // which of its names the saved sheet's circuit does not hold.
    let (_, d) = p.json(&["spec", "show"], &["--nets", "SW,NOPE", "--pads", "U1:3,U1:99,L9:1", "--parts", "U1,X9"]);
    assert_eq!(row(&d, "Path(SW:U1.SW>L1.1)")["names"], serde_json::json!({ "nets": ["SW"], "pads": ["U1.2", "L1.1"], "parts": ["U1", "L1"] }));
    assert_eq!(row(&d, "Net(SW)")["names"], serde_json::json!({ "nets": ["SW"], "pads": [], "parts": [] }));
    // A Loop names its pads' nets, in first-named order: C_IN1.1 and U1.3 on VIN, U1.1 and C_IN1.2 on GND (A.1's record).
    let (_, all) = p.json(&["spec", "show"], &[]);
    assert_eq!(
        row(&all, "Loop(C_IN1.1>U1.VIN>U1.GND>C_IN1.2)")["names"],
        serde_json::json!({ "nets": ["VIN", "GND"], "pads": ["C_IN1.1", "U1.3", "U1.1", "C_IN1.2"], "parts": ["C_IN1", "U1"] })
    );
    assert_eq!(
        d["scope"],
        serde_json::json!({
            "nets": ["SW", "NOPE"], "pads": ["U1:3", "U1:99", "L9:1"], "parts": ["U1", "X9"],
            "absent": { "nets": ["NOPE"], "pads": ["U1:99", "L9:1"], "parts": ["X9"] },
            "pair": null,
        })
    );
    // Two nets KiCad reads as one differential pair by name (`dp_member`'s own answers: CLK_P_1/CLK_N_1, TXP2/TXN2,
    // D+/D-), positive first, whichever order they were given in; any other two nets are none.
    let pair = |nets: &str| p.json(&["spec", "show"], &["--nets", nets]).1["scope"]["pair"].clone();
    assert_eq!(pair("CLK_N_1,CLK_P_1"), serde_json::json!(["CLK_P_1", "CLK_N_1"]));
    assert_eq!(pair("TXP2,TXN2"), serde_json::json!(["TXP2", "TXN2"]));
    assert_eq!(pair("D-,D+"), serde_json::json!(["D+", "D-"]));
    assert_eq!(pair("SW,5V"), Value::Null);
    assert_eq!(pair("CLK_P_1,CLK_N_2"), Value::Null);
    assert_eq!(pair("USB_DP,USB_DN,SW"), Value::Null);
}

/// show gives every part a statement of the file names, whatever the scope, with its Value and its Description as
/// KiCad's export of the saved sheet reads them, so a reader sees what each part is. By hand from buck kicad-r1's
/// sheet: U1 is the TPS54202DDCR buck and L1 its 15uH inductor; the two connectors' Description is empty, so null, and
/// so is a Description that is KiCad's `~`. A part the circuit does not hold is not among them.
#[test]
fn show_gives_each_part_the_file_names_its_value_and_description() {
    let p = with_appendix("A.2");
    let (code, doc) = p.json(&["spec", "show"], &["--nets", "FB"]);
    assert_eq!(code, 0, "{doc:#}");
    let ids: Vec<&str> = doc["statements"].as_array().unwrap().iter().map(|r| r["ids"][0].as_str().unwrap()).collect();
    assert_eq!(ids, ["Net(FB)"], "a scope whose rows name no part");
    let named = serde_json::json!({
        "C_IN1": { "value": "22uF", "description": "22uF 25V X5R 0805" },
        "C_IN2": { "value": "22uF", "description": "22uF 25V X5R 0805" },
        "C_OUT1": { "value": "22uF", "description": "22uF 25V X5R 0805" },
        "J_IN": { "value": "B2B-XH-A", "description": null },
        "J_OUT": { "value": "B2B-XH-A", "description": null },
        "L1": { "value": "15uH", "description": "15uH 20% shielded power inductor 7x6.6 mm" },
        "R_FB_TOP": { "value": "100k", "description": "100k 1% 0402" },
        "U1": { "value": "TPS54202DDCR", "description": "4.5-28 V in, 2 A synchronous buck, 500 kHz, SOT-23-6" },
    });
    assert_eq!(doc["parts"], named);

    std::fs::write(p.physics(), format!("{}\nUnder(\"X9\", nets = [\"SW\"], source = \"a test\")\n", text(&p)))
        .unwrap();
    let doc = show(&p);
    assert_eq!(row(&doc, "Under(X9)")["names"]["parts"], serde_json::json!(["X9"]));
    assert_eq!(doc["parts"], named, "X9 is no part of the sheet");

    let export = std::fs::read_to_string(root().join("tests/fixtures/circuit/corpus/buck-kicad-r1.net")).unwrap();
    let tilde = export.replace(
        "(name \"Description\") \"15uH 20% shielded power inductor 7x6.6 mm\")",
        "(name \"Description\") \"~\")",
    );
    assert_ne!(tilde, export, "the recorded export gives L1 its Description");
    let doc = show(&with_appendix("A.2").answering(&tilde));
    assert_eq!(doc["parts"]["L1"], serde_json::json!({ "value": "15uH", "description": null }));
}

#[test]
fn show_names_every_file_its_answer_reads() {
    let p = with_appendix("A.2");
    let reads: Vec<String> = show(&p)["reads"].as_array().unwrap().iter().map(|r| r.as_str().unwrap().to_string()).collect();
    let at = |name: &str| p.dir.join(name).display().to_string();
    for name in [
        "buck.physics.star",
        "h2h_2026_11.star",
        "buck.kicad_pro",
        "buck.kicad_pcb",
        "buck.kicad_sch",
        "buck.kicad_dru",
        ".pcbc/verify/live/record.json",
        ".pcbc/verify/record.json",
        "components",
        "components/Changjiang",
        "components/Changjiang/FXL0630-150-M/part.star",
        "components/Changjiang/FXL0630-150-M/IND-SMD_L7.0-W6.6_FXL0630.step",
    ] {
        assert!(reads.contains(&at(name)), "{name} in {reads:#?}");
    }
    assert!(!reads.iter().any(|r| r.contains("@pcbc") || r.contains('*') || r.ends_with("?3d")), "{reads:#?}");
    let records: Vec<&String> = reads.iter().filter(|r| r.contains("/.pcbc/")).collect();
    assert_eq!(records, [&at(".pcbc/verify/live/record.json"), &at(".pcbc/verify/record.json")], "the verify records alone");
    let mut sorted = reads.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted, reads);
}

#[test]
fn show_gives_each_error_its_row_or_says_it_above_them() {
    let p = with_appendix("A.2");
    let facts = |doc: &Value| -> Vec<(String, Vec<String>)> {
        doc["statements"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| !r["facts"].as_array().unwrap().is_empty())
            .map(|r| (r["ids"][0].as_str().unwrap().to_string(), r["facts"].as_array().unwrap().iter().map(|f| f["code"].as_str().unwrap().to_string()).collect()))
            .collect()
    };
    let codes = |v: &Value| -> Vec<String> { v.as_array().unwrap().iter().map(|f| f["code"].as_str().unwrap().to_string()).collect() };
    // Check's facts on §32.A.2 standing on a statement's line (recorded by the plugin's fixture before rows carried
    // them): SW's switch net names no input (line 16), FB's analog net no noise budget (line 24). Rail(VIN)'s and
    // Rail(5V)'s rail.partial is shown on their owed fields, so not again on the row.
    let doc = show(&p);
    assert_eq!(facts(&doc), [("Net(SW)".to_string(), vec!["switch.no_input".to_string()]), ("Net(FB)".to_string(), vec!["analog.no_noise".to_string()])]);
    assert!(codes(&doc["facts"]).iter().filter(|c| *c == "rail.partial").count() == 2);
    assert_eq!(codes(&doc["unbound"]), Vec::<String>::new());

    // A statement that does not bind is still a row, its error on it (§34.3.3).
    let a2 = text(&p);
    std::fs::write(p.physics(), format!("{a2}\nNet(\"NOPE\", kind = \"signal\", source = \"a test\")\n")).unwrap();
    let doc = show(&p);
    assert_eq!(facts(&doc).last().unwrap(), &("Net(NOPE)".to_string(), vec!["spec.unknown_net".to_string()]));
    assert_eq!(codes(&doc["unbound"]), Vec::<String>::new());

    // A file that does not parse has no rows: its error is said above them, at its line.
    std::fs::write(p.physics(), format!("{a2}\nthis is not starlark (\n")).unwrap();
    let doc = show(&p);
    assert_eq!((doc["ok"].as_bool(), doc["statements"].as_array().unwrap().len()), (Some(true), 0));
    assert_eq!(codes(&doc["unbound"]), ["load.syntax"]);
    assert_eq!(doc["unbound"][0]["at"]["line"], a2.lines().count() + 2);
}
