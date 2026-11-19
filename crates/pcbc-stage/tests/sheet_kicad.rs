//! The sheet judged by KiCad (where kicad-cli is installed): each example's and each RC-filter board's sheet reads as
//! the board's netlist, with no ERC error, and with no hard readability finding on KiCad's own text boxes; and the
//! stage run end to end writes its files whole and stamps whether KiCad judged.

#[path = "../../pcbc-sch/tests/common/mod.rs"]
mod common;

use common::{boxed_pin_board, draw, example, rc_board};

fn cli() -> Option<pcbc_ext::KicadCli> {
    match pcbc_ext::KicadCli::find() {
        Ok(c) => Some(c),
        Err(f) => {
            eprintln!("skipped: {}", f.message);
            None
        }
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

