//! The sheet stage end to end: the examples and a synthetic 250-part board drawn from their boards, the written sheet
//! read back, every gen line a fixed point, and (where kicad-cli is installed) KiCad's netlist and ERC of each sheet.

mod common;

use common::{draw, errors, example, synthetic};
use std::time::Instant;

const EXAMPLES: [&str; 4] = ["blinky", "buck", "c3_usb", "node"];

#[test]
fn every_example_draws_with_no_error_and_no_hard_finding() {
    for name in EXAMPLES {
        let (_s, board) = example(name);
        let out = draw(&board);
        assert_eq!(errors(&out), Vec::<String>::new(), "{name}");
        assert_eq!(out.readability.hard, 0, "{name}: {:?}", out.readability.detail);
    }
}

#[test]
fn the_sheet_is_written_from_gens_primitive_lines_and_reads_back_to_them() {
    let (_s, board) = example("c3_usb");
    let out = draw(&board);
    let from_gen = pcbc_sch::emit::gen_prims(&out.gen).unwrap();
    let (_, _, back) = pcbc_kicad::sheet::decompile(&out.sheet).unwrap();
    let want: Vec<_> = pcbc_kicad::sheet::sorted(&from_gen).into_iter().cloned().collect();
    assert_eq!(back, want);
    let lines: Vec<String> = back.iter().map(pcbc_kicad::sheet::prim_line).collect();
    for l in &lines {
        assert!(out.gen.contains(l.as_str()), "gen lacks {l}");
    }
}

#[test]
fn a_board_draws_the_same_sheet_every_time() {
    let (_s, board) = example("node");
    assert_eq!(draw(&board).sheet, draw(&board).sheet);
}

/// The lock lines gen writes (each a valid core line).
fn lock_lines(gen: &str) -> Vec<String> {
    gen.lines().filter(|l| l.starts_with("Sch")).map(str::to_string).collect()
}

/// gen's `# auto:` comments: the relation each pose came from, itself a core line.
fn auto_lines(gen: &str) -> Vec<String> {
    gen.lines()
        .filter_map(|l| l.split_once("# auto: ").map(|(_, r)| r.split(" (named").next().unwrap_or(r).to_string()))
        .collect()
}

/// What makes two core lines one fact: the statement, its key, a field's name, a label's or power symbol's pin.
fn key_of(line: &str) -> String {
    let stmt = line.split('(').next().unwrap_or_default();
    let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    match stmt {
        "SchSheet" => stmt.to_string(),
        "SchText" => format!("{stmt}:{}:{}", quoted.first().unwrap_or(&""), quoted.get(1).unwrap_or(&"")),
        "SchLabel" | "SchPower" => {
            let pin = line.split("pin=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or_default();
            format!("{stmt}:{pin}")
        }
        _ => format!("{stmt}:{}", quoted.first().unwrap_or(&"")),
    }
}

/// The board's own core with `lines` pasted over it (a line replaces the core's line of the same key; a pose line
/// brings its region line), drawn.
fn with_core(board: &std::path::Path, lines: &[String], all: &[String]) -> pcbc_sch::Output {
    let path = board.with_file_name("schematic.core.star");
    let original = std::fs::read_to_string(&path).ok();
    let mut paste: Vec<String> = Vec::new();
    for l in lines {
        if l.starts_with("SchPlace(") && l.contains(" at=(") {
            let key = l.split('"').nth(1).unwrap_or_default();
            if let Some(r) = all.iter().find(|r| r.starts_with("SchRegion(") && r.contains(&format!("\"{key}\""))) {
                if !paste.contains(r) {
                    paste.push(r.clone());
                }
            }
        }
        if !paste.contains(l) {
            paste.push(l.clone());
        }
    }
    let keys: Vec<String> = paste.iter().map(|l| key_of(l)).collect();
    let mut text = String::new();
    for l in original.as_deref().unwrap_or_default().lines() {
        if l.starts_with("Sch") && keys.contains(&key_of(l)) {
            continue;
        }
        text.push_str(l);
        text.push('\n');
    }
    for l in &paste {
        text.push_str(l);
        text.push('\n');
    }
    std::fs::write(&path, text).unwrap();
    let out = draw(board);
    match original {
        Some(o) => std::fs::write(&path, o).unwrap(),
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    out
}

#[test]
fn every_gen_line_pasted_into_the_core_alone_or_all_together_is_a_fixed_point() {
    for name in ["blinky", "buck", "c3_usb", "node"] {
        let (_s, board) = example(name);
        let base = draw(&board);
        let all = lock_lines(&base.gen);
        let together = with_core(&board, &all, &all);
        assert!(errors(&together).is_empty(), "{name}: {:?}", errors(&together));
        assert_eq!(together.sheet, base.sheet, "{name}: every line together");
        let mut singles = all.clone();
        singles.extend(auto_lines(&base.gen));
        for l in &singles {
            let one = with_core(&board, std::slice::from_ref(l), &all);
            assert!(errors(&one).is_empty(), "{name}: {l}: {:?}", errors(&one));
            assert!(one.sheet == base.sheet, "{name}: {l} changed the sheet");
        }
    }
}

#[test]
fn a_lock_that_differs_moves_its_object_and_the_line_is_named() {
    let (_s, board) = example("blinky");
    let base = draw(&board);
    let all = lock_lines(&base.gen);
    let region = all.iter().find(|l| l.starts_with("SchRegion(")).unwrap().clone();
    let moved = with_core(&board, &[region, "SchPlace(\"D1\", at=(25.4, 25.4), rotate=0, mirror=None)".into()], &all);
    assert_ne!(moved.sheet, base.sheet);
    assert!(
        moved.gen.contains("SchPlace(\"D1\", at=(25.4, 25.4), rotate=0, mirror=None)  # locked: schematic.core.star:2"),
        "{}",
        moved.gen
    );
}

#[test]
fn a_synthetic_board_of_252_parts_lays_out_clean_in_seconds() {
    let (s, board) = synthetic(12);
    // PCBC_SYNTHETIC_KEEP=<dir> keeps a copy of the board, to run `pcbc sch` (and KiCad) on it.
    if let Some(dir) = std::env::var_os("PCBC_SYNTHETIC_KEEP") {
        common::copy_dir(&s.0, std::path::Path::new(&dir));
    }
    let design = pcbc_lang::load_board(&board);
    assert_eq!(design.instances.len(), 252);
    let circuit: Vec<String> =
        pcbc_check::circuit_facts(&design).iter().filter(|f| f.is_error()).map(|f| f.message.clone()).collect();
    assert!(circuit.is_empty(), "{circuit:?}");
    let t = Instant::now();
    let out = draw(&board);
    let secs = t.elapsed().as_secs_f64();
    eprintln!("synthetic 252 parts: {secs:.2} s (this build), {:?}", out.readability.line());
    assert_eq!(errors(&out), Vec::<String>::new());
    assert_eq!(out.readability.hard, 0, "{:?}", out.readability.detail);
    assert!(secs < 60.0, "{secs} s");
}

#[test]
fn kicad_reads_each_example_sheet_as_the_boards_netlist_with_no_erc_error() {
    let cli = match pcbc_ext::KicadCli::find() {
        Ok(c) => c,
        Err(f) => {
            eprintln!("skipped: {}", f.message);
            return;
        }
    };
    for name in EXAMPLES {
        let (_s, board) = example(name);
        let out = draw(&board);
        let files = pcbc_ext::SheetFiles {
            sheet: "schematic.kicad_sch",
            files: vec![
                pcbc_ext::Input { name: "schematic.kicad_sch", bytes: out.sheet.as_bytes() },
                pcbc_ext::Input { name: pcbc_sch::LIBRARY_FILE, bytes: out.library.as_bytes() },
                pcbc_ext::Input { name: "sym-lib-table", bytes: out.sym_lib_table.as_bytes() },
                pcbc_ext::Input { name: "schematic.kicad_pro", bytes: out.project.as_bytes() },
            ],
        };
        let net = cli.sch_netlist(&files).unwrap();
        let diffs = pcbc_sch::compare_netlists(&out.expected, &net);
        assert!(diffs.is_empty(), "{name}: {:?}", diffs.iter().map(|f| &f.message).collect::<Vec<_>>());
        let erc = cli.sch_erc(&files).unwrap();
        let bad: Vec<String> =
            erc.iter().filter(|e| e.severity == "error").map(|e| format!("{}: {}", e.kind, e.description)).collect();
        assert!(bad.is_empty(), "{name}: {bad:?}");
        // Only the symbols' own pin types are warned about: every symbol is in the project library, unchanged.
        let other: Vec<&str> = erc.iter().filter(|e| e.kind != "pin_to_pin").map(|e| e.kind.as_str()).collect();
        assert!(other.is_empty(), "{name}: {other:?}");
        // KiCad's own text boxes: no hard finding.
        let svg = cli.sch_svg(&files).unwrap();
        let paper = pcbc_model::sch::Paper::parse(&out.header.paper).unwrap();
        let (v, matched) = pcbc_sch::score::score(&out.board, &out.prims, paper, &out.members, Some(&svg));
        assert!(matched > 0, "{name}: no text matched KiCad's drawing");
        assert_eq!(v.hard, 0, "{name}: {:?}", v.detail);
    }
}

/// A core line the circuit refutes is a fact at its line, and the sheet is drawn without it.
#[test]
fn a_core_line_the_circuit_refutes_is_a_fact_at_its_line() {
    let (s, board) = example("blinky");
    let cases = [
        ("SchPlace(\"R9\", at = (0, 0))", "sch.unknown"),
        ("SchNet(\"NOPE\", wire_mm = 10.16)", "sch.unknown"),
        ("SchLabel(\"LED\", pin = \"R1.1\", side = \"left\")", "sch.relation"),
        ("SchPlace(\"D1\", to = \"D1.A\", pin = \"K\")", "sch.relation"),
        ("SchRegion(\"a\", members = [\"R1\"])\nSchRegion(\"b\", members = [\"R1\"])", "sch.duplicate"),
    ];
    for (line, code) in cases {
        std::fs::write(s.0.join("schematic.core.star"), format!("{line}\n")).unwrap();
        let out = draw(&board);
        let f =
            out.facts.iter().find(|f| f.code == code).unwrap_or_else(|| panic!("{line}: no {code} in {:?}", out.facts));
        assert!(f.at.as_ref().is_some_and(|a| a.file.ends_with("schematic.core.star")), "{line}: {f:?}");
        assert_eq!(out.readability.hard, 0, "{line}: the sheet is still drawn clean");
    }
}

/// How the layout's time grows with the board: 6 to 48 channels (126 to 1008 parts). `cargo test --release -- --ignored
/// scaling --nocapture` prints the table; it fails when doubling the board more than triples the time.
#[test]
#[ignore]
fn scaling() {
    let mut last: Option<f64> = None;
    for blocks in [6, 12, 24, 48] {
        let (_s, board) = synthetic(blocks);
        let t = Instant::now();
        let out = draw(&board);
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "{:5} parts: {secs:.3} s, {} errors, hard {}, paper {}",
            blocks * 21,
            errors(&out).len(),
            out.readability.hard,
            out.readability.paper
        );
        let mut codes: Vec<String> = out.facts.iter().filter(|f| f.is_error()).map(|f| f.code.clone()).collect();
        codes.dedup();
        eprintln!("        error codes: {codes:?}");
        if let Some(prev) = last {
            assert!(secs < 3.0 * prev.max(0.05), "{secs} s after {prev} s");
        }
        last = Some(secs);
    }
}
