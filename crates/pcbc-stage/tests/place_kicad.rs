//! The placed board judged by KiCad (where kicad-cli is installed): the four examples' boards have no DRC error and
//! no schematic parity finding against the sheet pcbc sch draws (the footprints' paths, values, library ids and the
//! nets as KiCad's sheet netlist names them), and the stage run end to end writes its files whole and stamps whether
//! KiCad judged.

#[path = "../../pcbc-sch/tests/common/mod.rs"]
mod common;

use common::example;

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

fn placed(board: &std::path::Path) -> (pcbc_place::Output, pcbc_sch::Output) {
    let l = pcbc_stage::place::load(board);
    let p = l.sch.power.as_ref().unwrap();
    let sheet = pcbc_sch::draw(&pcbc_sch::Inputs {
        design: &l.design,
        core: &l.sch.core,
        power: [&p.ground, &p.supply, &p.flag],
        title: &l.title,
    });
    let out = pcbc_place::place(&pcbc_place::Input {
        design: &l.design,
        compiled: l.compiled.as_ref(),
        verdicts: &l.verdicts,
        core: &l.layout.core,
        title: &l.title,
        fiducial_land: pcbc_stage::place::fiducial_land(&l.design),
        net_names: Some(pcbc_sch::kicad_net_names(&sheet.prims, &l.design)),
        objective: None,
    });
    (out, sheet)
}

#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn kicad_finds_no_drc_error_and_no_parity_finding_on_the_placed_examples() {
    let Some(cli) = cli() else { return };
    // c3_usb's and node's USB-C land has non-plated pegs 0.26 mm from a GND pad: KiCad judges them by the fab's NPTH
    // number (0.2 mm), not the PTH one (refutation round 4: six false hole_clearance errors).
    for name in ["blinky", "buck", "c3_usb", "node"] {
        let (_s, board) = example(name);
        let (out, sheet) = placed(&board);
        let (facts, report, tools) = pcbc_stage::place::judge(&out, Some(&sheet), &cli);
        assert!(tools.contains_key("kicad-cli"));
        assert!(report.checked);
        let bad: Vec<String> = facts.iter().filter(|f| f.is_error()).map(|f| format!("[{}] {}", f.code, f.message)).collect();
        assert!(bad.is_empty(), "{name}: {bad:#?}");
        assert_eq!(report.parity, Some(0), "{name}: {:#?}", facts.iter().filter(|f| f.code == "place.parity").collect::<Vec<_>>());
        // KiCad finds nothing on the placed board, silk included (the references, the marks, every library drawing
        // against every pad, its own included, the silk and the edge), but a footprint whose library silk the silk pass
        // left out, cut or widened, which no longer matches its library.
        let mismatches = report.by_kind.get("warning:lib_footprint_mismatch").copied().unwrap_or(0);
        assert_eq!(mismatches, report.left_out, "{name}: {:#?}", facts);
        let other: Vec<&String> = report.by_kind.keys().filter(|k| *k != "warning:lib_footprint_mismatch").collect();
        assert!(other.is_empty(), "{name}: {other:?} {:#?}", facts.iter().filter(|f| f.code == "place.drc").collect::<Vec<_>>());
    }
}

/// The nets the board names must be KiCad's sheet netlist's: a board whose pads carry a sheet path the sheet's global
/// label does not give (`/LED` where KiCad names the net `LED`), parity finds in conflict.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn parity_finds_a_board_that_names_nets_otherwise() {
    let Some(cli) = cli() else { return };
    let (_s, board) = example("blinky");
    let l = pcbc_stage::place::load(&board);
    let p = l.sch.power.as_ref().unwrap();
    let sheet = pcbc_sch::draw(&pcbc_sch::Inputs { design: &l.design, core: &l.sch.core, power: [&p.ground, &p.supply, &p.flag], title: &l.title });
    let out = pcbc_place::place(&pcbc_place::Input {
        design: &l.design,
        compiled: l.compiled.as_ref(),
        verdicts: &l.verdicts,
        core: &l.layout.core,
        title: &l.title,
        fiducial_land: pcbc_stage::place::fiducial_land(&l.design),
        net_names: Some(std::collections::BTreeMap::from([("LED".to_string(), "/LED".to_string())])),
        objective: None,
    });
    let (facts, report, _) = pcbc_stage::place::judge(&out, Some(&sheet), &cli);
    assert!(report.parity.unwrap_or(0) > 0, "{facts:#?}");
    assert!(facts.iter().any(|f| f.code == "place.parity" && f.message.contains("net_conflict")));
}

#[test]
fn the_place_stage_replaces_its_files_whole_and_stamps_its_options() {
    let (_s, board) = example("blinky");
    let run = pcbc_stage::place::run(&board, &pcbc_stage::place::Options { kicad: false }, "0", "b");
    assert!(run.ok(), "{:#?}", run.facts);
    assert_eq!(run.stamp.options["kicad"], "no");
    assert!(run.stamp.reads.keys().any(|k| k.ends_with("layout.core.star")));
    assert!(run.stamp.reads.keys().any(|k| k.ends_with("blinky.star")));
    let dir = board.parent().unwrap().join("layout/blinky/placed");
    for f in ["layout.gen.star", "layout.kicad_pcb", "layout.kicad_dru", "layout.kicad_pro"] {
        assert!(dir.join(f).is_file(), "{f}");
    }
    let first = std::fs::read(dir.join("layout.kicad_pcb")).unwrap();
    // The board's footprint library beside it: every footprint the board names, the fiducials' among them.
    let named: std::collections::BTreeSet<&str> = std::str::from_utf8(&first)
        .unwrap()
        .split("(footprint \"pcbc:")
        .skip(1)
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect();
    assert!(named.contains("Fiducial_1mm_Mask2mm") && named.len() == 3, "{named:?}");
    for n in &named {
        assert!(dir.join(format!("pcbc.pretty/{n}.kicad_mod")).is_file(), "{n}");
    }
    assert!(dir.join("fp-lib-table").is_file());
    let again = pcbc_stage::place::run(&board, &pcbc_stage::place::Options { kicad: false }, "0", "b");
    assert!(again.ok());
    assert_eq!(std::fs::read(dir.join("layout.kicad_pcb")).unwrap(), first);
    assert_eq!(std::fs::read(dir.join(".pcbc/place/prev/layout.kicad_pcb")).unwrap(), first);
    let dru = std::fs::read_to_string(dir.join("layout.kicad_dru")).unwrap();
    assert!(dru.contains("(constraint edge_clearance (min 0.2mm))") && dru.contains("jlcpcb.com"), "{dru}");
}
