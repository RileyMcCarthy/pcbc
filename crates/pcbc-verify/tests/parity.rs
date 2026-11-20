//! Fast parity held to KiCad's own (docs/rust-architecture.md §32.7): the board against the sheet, as the pinned KiCad's
//! `pcb drc --schematic-parity` compares them, through §32.7's map, on every recorded project. The recorded projects are
//! the twelve corpus boards (KiCad's parity in their arbiter recordings, `tests/recorded/`) and the parity probes
//! (`tests/fixtures/parity/`: buck kicad-r1 or c3_usb kicad-r1 with one board edit each, and KiCad's parity of it,
//! recorded by `record.py` with the pin).

mod common;

use pcbc_kicad::circuit::Circuit;
use pcbc_kicad::KicadBoard;
use pcbc_model::{Fact, Severity};
use pcbc_verify::kicad::Finding;
use pcbc_verify::parity;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn probes_dir() -> PathBuf {
    common::root().join("tests/fixtures/parity")
}

/// The base physics file of a circuit: the parts bind by it, and parity reads only the circuit and the entries.
fn physics(board: &str) -> PathBuf {
    common::root().join(format!("tests/corpus/h2h-2026-11/{board}.physics.star"))
}

/// Fast parity of a board against a corpus sheet's circuit, the parts bound under the base physics file.
fn fast(board: &str, arm: &str, k: &KicadBoard) -> Vec<Fact> {
    let c: Circuit = common::circuit(board, arm);
    let s = pcbc_verify::load(&c, &physics(board));
    parity::parity(&s.design, &c, &parity::bound(&c, &s.library), k)
}

/// KiCad's parity findings, read as verify reads a DRC report.
fn findings(parity: Value) -> Vec<Finding> {
    let report = serde_json::json!({ "violations": [], "unconnected_items": [], "schematic_parity": parity });
    pcbc_verify::kicad::drc(report.to_string().as_bytes(), "b.kicad_pcb").unwrap_or_else(|f| panic!("{f:?}")).parity
}

/// One probe: its project, its board's text (the corpus board spliced as `record.py` edited it), KiCad's parity of it.
struct Probe {
    name: String,
    board: String,
    arm: String,
    k: KicadBoard,
    kicad: Vec<Finding>,
}

fn probes() -> Vec<Probe> {
    let cases: BTreeMap<String, Value> = serde_json::from_str(&std::fs::read_to_string(probes_dir().join("cases.json")).unwrap()).unwrap();
    cases
        .into_iter()
        .map(|(name, c)| {
            let (board, arm) = c["project"].as_str().unwrap().split_once('/').unwrap();
            let original = std::fs::read(common::corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap();
            let (start, end) = (c["start"].as_u64().unwrap() as usize, c["end"].as_u64().unwrap() as usize);
            let mut bytes = original[..start].to_vec();
            bytes.extend_from_slice(c["text"].as_str().unwrap().as_bytes());
            bytes.extend_from_slice(&original[end..]);
            let text = String::from_utf8(bytes).unwrap();
            let k = pcbc_kicad::pcb::read(&text, &format!("{board}.kicad_pcb")).unwrap();
            let recorded: Value = serde_json::from_str(&std::fs::read_to_string(probes_dir().join(format!("{name}.parity.json"))).unwrap()).unwrap();
            Probe { name, board: board.into(), arm: arm.into(), k, kicad: findings(recorded) }
        })
        .collect()
}

fn of<'a>(facts: &'a [Fact], code: &str) -> Vec<&'a Fact> {
    facts.iter().filter(|f| f.code == code).collect()
}

/// `fast_parity_equals_kicads_on_every_recorded_project`: on the twelve corpus boards and the 33 probes, every
/// (Reference, fast code) fast parity reports KiCad's parity reports, and the other way round: `parity::differs` is
/// empty. KiCad's counts are the recordings': 0 on the 8 global-label boards; on the pcbc arms the Footprint fields,
/// the pads' nets and the extra footprints (§32.11.2 item 7).
#[test]
fn fast_parity_equals_kicads_on_every_recorded_project() {
    let mut compared = 0;
    for board in common::BOARDS {
        for arm in common::ARMS {
            let k = common::read_board(&std::fs::read_to_string(common::corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap());
            let drc = std::fs::read(common::recording(board, arm).join("drc.json")).unwrap();
            let kicad = pcbc_verify::kicad::drc(&drc, "b.kicad_pcb").unwrap_or_else(|f| panic!("{f:?}")).parity;
            let differs = parity::differs(&fast(board, arm, &k), &kicad);
            assert!(differs.is_empty(), "{board}/{arm}: {differs:#?}");
            compared += kicad.len();
        }
    }
    let probes = probes();
    assert_eq!(probes.len(), 33);
    for p in &probes {
        let differs = parity::differs(&fast(&p.board, &p.arm, &p.k), &p.kicad);
        assert!(differs.is_empty(), "{}: {differs:#?}", p.name);
        compared += p.kicad.len();
    }
    assert!(compared > 200, "{compared}");
}

/// `a_value_difference_is_parity_value`: C_BOOT's Value written 99nF on the board, 100nF on its symbol, is
/// `parity.value` (E), and KiCad's "Value (99nF) doesn't match symbol value (100nF)" maps to it; the hole H1's Value is
/// held so too, a symbol with no pin matching its footprint. Its KAT on kicad-cli is the probe's recording, held to the
/// pin's live answer by `the_parity_probes_are_kicads_answers_today` (slow tier).
#[test]
fn a_value_difference_is_parity_value() {
    for (name, reference) in [("value", "C_BOOT"), ("hole_value", "H1")] {
        let p = probes().into_iter().find(|p| p.name == name).unwrap();
        let f = fast(&p.board, &p.arm, &p.k);
        let v = of(&f, "parity.value");
        assert_eq!(v.len(), 1, "{name}: {f:#?}");
        assert!(v[0].is_error() && v[0].items == [reference], "{name}: {:#?}", v[0]);
        assert_eq!(p.kicad.iter().filter_map(parity::kicad_code).collect::<Vec<_>>(), [(reference.to_string(), "parity.value")], "{name}");
    }
}

/// `a_footprint_path_off_its_symbol_is_stated`: U1's path written as another uuid is `parity.footprint_path`, a
/// warning, and KiCad's parity says nothing of it (it matches footprints by Reference), so it is no difference.
#[test]
fn a_footprint_path_off_its_symbol_is_stated() {
    let p = probes().into_iter().find(|p| p.name == "path").unwrap();
    let f = fast(&p.board, &p.arm, &p.k);
    let paths = of(&f, "parity.footprint_path");
    assert_eq!(paths.len(), 1, "{f:#?}");
    assert_eq!((paths[0].severity, paths[0].items.as_slice()), (Severity::Warning, &["U1".to_string()][..]));
    assert!(p.kicad.is_empty());
    assert!(f.iter().filter(|x| x.code.starts_with("parity.") && x.code != "parity.footprint_path").all(|x| !x.is_error()), "{f:#?}");
}

/// Each probe's fast facts, by hand from its edit: the pin's own message for each, mapped to the fast code it is.
#[test]
fn each_probe_is_the_parity_fact_its_edit_makes() {
    let want: &[(&str, &[(&str, &str)])] = &[
        ("clean", &[]),
        ("dnp", &[("parity.attributes", "R_EN")]),
        ("not_in_bom", &[("parity.attributes", "R_EN")]),
        ("two_attributes", &[("parity.attributes", "R_EN"), ("parity.attributes", "R_EN")]),
        ("mpn_differs", &[("parity.field", "U1")]),
        ("description_differs", &[("parity.field", "R_EN")]),
        ("datasheet_differs", &[("parity.field", "R_EN")]),
        ("field_missing", &[("parity.field", "U1")]),
        ("lib_id", &[("parity.footprint_field", "U1")]),
        ("pad_net", &[("parity.pad_net", "U1.5")]),
        ("pad_no_net", &[("parity.pad_net", "U1.5")]),
        ("pad_unconnected_name", &[("parity.pad_net", "U1.5")]),
        ("pad_removed", &[("parity.pin_without_pad", "U1.6")]),
        ("pad_renumbered", &[("parity.pad_net", "U1.99"), ("parity.pin_without_pad", "U1.6")]),
        ("pad_renumbered_no_net", &[("parity.pin_without_pad", "U1.6")]),
        ("missing_fp", &[("parity.part_missing", "R_FB_BOT")]),
        ("missing_hole", &[("parity.part_missing", "H1")]),
        ("extra_fp", &[("parity.part_extra", "R_X")]),
        ("extra_fp_no_net", &[("parity.board_only_attr", "R_Y")]),
        ("extra_board_only", &[]),
        ("duplicate_ref", &[("parity.duplicate_reference", "R_EN")]),
        ("c3_clean", &[]),
        ("c3_nc_pad_removed", &[("parity.pin_without_pad", "U1.4")]),
        ("c3_nc_pad_no_net", &[("parity.pad_net", "U1.4")]),
        ("c3_nc_pad_other_unconnected", &[("parity.pad_net", "U1.4")]),
        ("c3_nc_pad_on_a_net", &[("parity.pad_net", "U1.4")]),
        // U2's path off its symbol: KiCad still names NC pin 4's net by U2's Reference (the sheet carries its
        // instance), so the pad's `unconnected-(U2-NC-Pad4)` holds; a pad named by the symbol's uuid does not.
        ("c3_path_nc", &[]),
        ("c3_path_nc_uuid_name", &[("parity.pad_net", "U2.4")]),
    ];
    let sheet_codes = [
        "parity.part_missing",
        "parity.part_extra",
        "parity.board_only_attr",
        "parity.pad_net",
        "parity.pin_without_pad",
        "parity.footprint_field",
        "parity.value",
        "parity.attributes",
        "parity.field",
        "parity.duplicate_reference",
    ];
    for p in probes() {
        let Some((_, w)) = want.iter().find(|(n, _)| *n == p.name) else { continue };
        let f = fast(&p.board, &p.arm, &p.k);
        let mut got: Vec<(&str, &str)> = f.iter().filter(|x| sheet_codes.contains(&x.code.as_str())).map(|x| (x.code.as_str(), x.items[0].as_str())).collect();
        got.sort_unstable();
        let mut w = w.to_vec();
        w.sort_unstable();
        assert_eq!(got, w, "{}", p.name);
    }
}
