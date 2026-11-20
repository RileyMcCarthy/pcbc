//! The sheet judged by KiCad (where kicad-cli is installed): each example's and each RC-filter board's sheet reads as
//! the board's netlist, with no ERC error, and with no hard readability finding on KiCad's own text boxes; and the
//! stage run end to end writes its files whole and stamps whether KiCad judged.

#[path = "../../pcbc-sch/tests/common/mod.rs"]
mod common;

use common::{boxed_pin_board, draw, example, rc_board};
use std::collections::{BTreeMap, BTreeSet};

/// The pinned kicad-cli; none installed skips the check, and another version fails it with its `ext.unpinned` fact.
fn cli() -> Option<pcbc_ext::KicadCli> {
    match pcbc_ext::KicadCli::find_pinned() {
        Ok(c) => Some(c),
        Err(f) if f.code == "ext.missing" => {
            eprintln!("skipped: {}", f.message);
            None
        }
        Err(f) => panic!("[{}] {}", f.code, f.message),
    }
}

fn judged_clean(name: &str, out: &pcbc_sch::Output, cli: &pcbc_ext::KicadCli) {
    let j = pcbc_stage::sch::judge(out, cli);
    let bad: Vec<String> =
        j.facts.iter().filter(|f| f.is_error()).map(|f| format!("[{}] {}", f.code, f.message)).collect();
    assert!(bad.is_empty(), "{name}: {bad:#?}");
    assert_eq!(j.report.netlist.as_deref(), Some("equal"), "{name}");
    // Only the symbols' own pin types are warned about: every symbol is in the project library, unchanged.
    let other: Vec<&String> =
        j.report.erc.as_ref().unwrap().by_kind.keys().filter(|k| !k.ends_with(":pin_to_pin")).collect();
    assert!(other.is_empty(), "{name}: {other:?}");
    let v = j.readability.expect("KiCad's drawing was read");
    assert!(j.report.svg_texts_matched.unwrap_or(0) > 0, "{name}: no text matched KiCad's drawing");
    assert_eq!(v.hard, 0, "{name}: {:?}", v.detail);
}

#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn kicad_reads_each_example_sheet_as_the_boards_netlist_with_no_erc_error() {
    let Some(cli) = cli() else { return };
    for name in ["blinky", "buck", "c3_usb", "node"] {
        let (_s, board) = example(name);
        judged_clean(name, &draw(&board), &cli);
    }
}

/// An RC filter off every signal pin of one side of a module (the waist board's tail-connector pattern, where the
/// layout once left nets unnamed and KiCad split them): every net is named and KiCad reads the board's netlist.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn kicad_reads_an_rc_filter_on_every_pin_as_the_boards_netlist() {
    let Some(cli) = cli() else { return };
    for stages in [1, 2] {
        let (_s, board) = rc_board(stages);
        judged_clean(&format!("rc x{stages}"), &draw(&board), &cli);
    }
}

/// A label at the end of a turned stub (two legs meeting at a corner) is on its pin's net in KiCad's netlist.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn kicad_reads_a_turned_stub_as_the_boards_netlist() {
    let Some(cli) = cli() else { return };
    let (_s, board) = boxed_pin_board();
    let out = draw(&board);
    assert!(out.gen.contains("turn=\"bottom\""), "the board's pin is named on a turned stub");
    judged_clean("boxed pin", &out, &cli);
}

#[test]
fn the_stage_replaces_its_files_whole_and_stamps_its_options() {
    let (s, board) = example("blinky");
    let opts = pcbc_stage::sch::Options { kicad: false };
    let first = pcbc_stage::sch::run(&board, &opts, "0", "test");
    assert!(first.ok(), "{:#?}", first.facts);
    // The sheet, gen, the project, the symbol library and its table, the footprint table and blinky's two lands.
    assert_eq!(first.files.len(), 8);
    assert_eq!(first.stamp.options["kicad"], "no");
    let dir = s.0.join("layout/blinky");
    let gen = std::fs::read_to_string(dir.join("schematic.gen.star")).unwrap();
    assert!(gen.contains(&format!("# readability: {}", first.readability.as_ref().unwrap().line())));
    assert!(dir.join(".pcbc/sch/ok/schematic.kicad_sch").is_file());
    let again = pcbc_stage::sch::run(&board, &opts, "0", "test");
    assert!(again.ok());
    assert!(dir.join(".pcbc/sch/prev/schematic.kicad_sch").is_file(), "the previous result moved to prev");
    assert!(!dir.join(".pcbc/sch/staging").exists());
}

/// Every file of a committed project, by its name under the project directory.
fn project_files(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.strip_prefix(dir).unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out
}

/// The six projects stage S0 emits (docs/rust-architecture.md §32.11, §32.18), with the board.star each is emitted
/// from: the four examples and the gate's two given circuits.
fn emitted_projects() -> Vec<(std::path::PathBuf, std::path::PathBuf, String)> {
    let root = common::root();
    let corpus = root.join("tests/corpus/h2h-2026-11");
    let mut projects: Vec<(std::path::PathBuf, std::path::PathBuf, String)> = ["blinky", "buck", "c3_usb", "node"]
        .iter()
        .map(|b| (root.join("examples").join(b), root.join("examples").join(b).join(format!("{b}.star")), b.to_string()))
        .collect();
    for (c, star) in [("buck", "buck.gate.star"), ("c3_usb", "c3_usb.gate.star")] {
        projects.push((corpus.join("given").join(c), corpus.join(star), c.to_string()));
    }
    projects
}

/// Every footprint a project names, by its placed symbols' Footprint fields and its board's footprints, is in its own
/// library, under the nickname `pcbc` its table gives (a fiducial the placer adds included).
#[test]
fn the_emitted_projects_carry_every_footprint_they_name() {
    let tree = |path: std::path::PathBuf| std::fs::read_to_string(path).ok().map(|t| pcbc_kicad::parse(&t).unwrap());
    for (dir, _star, stem) in emitted_projects() {
        let table = std::fs::read_to_string(dir.join("fp-lib-table")).unwrap();
        assert!(table.contains("(name \"pcbc\")") && table.contains(&format!("${{KIPRJMOD}}/{stem}.pretty")), "{table}");
        let mut named = std::collections::BTreeSet::new();
        let sheet = tree(dir.join(format!("{stem}.kicad_sch"))).unwrap();
        for sym in sheet.children("symbol") {
            let field = |name: &str| sym.children("property").find(|p| p.arg(0) == Some(name)).and_then(|p| p.arg(1));
            if !field("Reference").unwrap_or_default().starts_with('#') {
                named.insert((format!("{stem}.kicad_sch"), field("Footprint").unwrap_or_default().to_string()));
            }
        }
        if let Some(board) = tree(dir.join(format!("{stem}.kicad_pcb"))) {
            for fp in board.children("footprint") {
                named.insert((format!("{stem}.kicad_pcb"), fp.arg(0).unwrap_or_default().to_string()));
            }
        }
        assert!(!named.is_empty(), "{}", dir.display());
        for (file, id) in &named {
            let name = id.strip_prefix("pcbc:").unwrap_or_else(|| panic!("{}: {file} names {id}, not in pcbc", dir.display()));
            assert!(dir.join(format!("{stem}.pretty/{name}.kicad_mod")).is_file(), "{}: {file} names {id}", dir.display());
        }
    }
}

/// Each emitted sheet carries every symbol's instance, on its root path under the project it is named for: without them
/// the pinned KiCad's DRC parity names an open pin's net by the symbol's uuid where its export names it by the
/// Reference, so every open pin's pad is a parity conflict (§32.12). `decompile` reads a symbol only with the instance
/// the writer writes.
#[test]
fn the_emitted_sheets_carry_each_symbols_instance() {
    for (dir, _star, stem) in emitted_projects() {
        let text = std::fs::read_to_string(dir.join(format!("{stem}.kicad_sch"))).unwrap();
        let (header, _, prims) = pcbc_kicad::sheet::decompile(&text).unwrap_or_else(|e| panic!("{}: {}", dir.display(), e.0));
        let symbols = prims.iter().filter(|p| matches!(p, pcbc_model::prim::Prim::Symbol(_))).count();
        assert!(symbols > 0, "{}", dir.display());
        assert_eq!(header.project, stem, "{}", dir.display());
        assert_eq!(text.matches("\t\t(instances\n").count(), symbols, "{}", dir.display());
    }
}

/// pcbc writes its project files in the format KiCad 10.0.6 saves: the sheet stage's and the placer's carry the
/// `meta.version` of a project KiCad saved (the h2h corpus's buck kicad-r1).
#[test]
fn pcbcs_project_files_are_in_the_format_kicad_saves() {
    let read = |text: &str| -> serde_json::Value { serde_json::from_str(text).unwrap() };
    let saved = read(&std::fs::read_to_string(common::root().join("tests/corpus/h2h-2026-11/buck/kicad-r1/buck.kicad_pro")).unwrap());
    let (_s, board) = example("buck");
    let placed = read(&pcbc_place::project_text(&pcbc_lang::load_board(&board)));
    let sheet = read(&draw(&board).project);
    assert_eq!((&placed["meta"]["version"], &sheet["meta"]["version"]), (&saved["meta"]["version"], &saved["meta"]["version"]));
}

/// KiCad's own reading of a sheet: each net by the name KiCad writes (no `/` dropped), its pads; power and flag symbols
/// (`#…`) are not pads.
fn kicad_nets(cli: &pcbc_ext::KicadCli, files: &[(String, Vec<u8>)], sheet: &str) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let files = files.iter().map(|(name, bytes)| pcbc_ext::Input { name, bytes }).collect();
    let text = pcbc_ext::circuit::export(cli, &pcbc_ext::SheetFiles { sheet, files }).unwrap().text;
    pcbc_kicad::netlist::read(&text).unwrap().nodes_by_name()
}

/// The six projects, each read by KiCad as committed: its sheet's netlist is its board.star's, net for net by name and
/// pads (every net, one-pad nets included); the only other nets are KiCad's `unconnected-(…)` of one pad no board net
/// holds; its ERC has no error; and (the four examples) its board has no schematic parity finding and every footprint
/// it names is in its library. `tools/emit_projects.py` writes them. The slow tier needs kicad-cli.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn the_emitted_projects_read_as_their_board_stars() {
    let cli = pcbc_ext::KicadCli::find_pinned().unwrap_or_else(|f| panic!("[{}] {}", f.code, f.message));
    for (dir, star, stem) in emitted_projects() {
        let design = pcbc_lang::load_board(&star);
        let load: Vec<&String> = design.load_facts.iter().filter(|f| f.is_error()).map(|f| &f.message).collect();
        assert!(load.is_empty() && !design.stopped, "{}: {load:?}", star.display());
        for inst in &design.instances {
            let part = design.part(&inst.part).unwrap_or_else(|| panic!("{}: no part", inst.reference));
            assert!(inst.pins.keys().all(|p| part.pin(p).is_some()), "{}: a pin its part lacks", inst.reference);
        }
        let want = pcbc_sch::expected_nets(&design);
        let all: Vec<(String, Vec<u8>)> = project_files(&dir)
            .into_iter()
            .filter(|(n, _)| n.starts_with(&format!("{stem}.")) || n.ends_with("-lib-table"))
            .collect();
        let sheet = format!("{stem}.kicad_sch");
        let got = kicad_nets(&cli, &all, &sheet);
        for (name, pads) in &want {
            assert_eq!(got.get(name), Some(pads), "{}: {name}", dir.display());
        }
        let bound: std::collections::BTreeSet<&(String, String)> = want.values().flatten().collect();
        for (name, pads) in got.iter().filter(|(n, _)| !want.contains_key(*n)) {
            assert!(
                name.starts_with("unconnected-(") && pads.len() == 1 && pads.iter().all(|p| !bound.contains(p)),
                "{}: KiCad's net {name} {pads:?} is not the board's",
                dir.display()
            );
        }
        let inputs: Vec<pcbc_ext::Input<'_>> =
            all.iter().map(|(n, b)| pcbc_ext::Input { name: n.as_str(), bytes: b.as_slice() }).collect();
        let files = pcbc_ext::SheetFiles { sheet: &sheet, files: inputs };
        let errors: Vec<String> =
            cli.sch_erc(&files).unwrap().iter().filter(|i| i.severity == "error").map(|i| i.description.clone()).collect();
        assert!(errors.is_empty(), "{}: {errors:?}", dir.display());
        let board = format!("{stem}.kicad_pcb");
        if all.iter().any(|(n, _)| *n == board) {
            let files = pcbc_ext::BoardFiles { board: &board, files: files.files };
            let report = cli.pcb_drc(&files, true).unwrap();
            assert!(report.parity.is_empty(), "{}: {:#?}", dir.display(), report.parity);
            let unlinked: Vec<&String> =
                report.violations.iter().filter(|v| v.kind == "lib_footprint_issues").map(|v| &v.description).collect();
            assert!(unlinked.is_empty(), "{}: {unlinked:?}", dir.display());
        }
    }
}
