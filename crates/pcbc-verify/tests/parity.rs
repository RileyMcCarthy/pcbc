//! pcbc's parity held to KiCad's own (docs/rust-architecture.md §32.7): the board against the sheet, as the pinned
//! KiCad's `pcb drc --schematic-parity` compares them, through §32.7's map, on every recorded project. The recorded
//! projects are the twelve corpus boards (KiCad's parity in their arbiter recordings, `tests/recorded/`) and the parity
//! probes (`tests/fixtures/parity/`: buck kicad-r1 or c3_usb kicad-r1 with one board edit each, and the buck and c3_usb
//! examples as committed, each with KiCad's parity of it, recorded by `record.py` with the pin).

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

/// pcbc's parity of a board against a circuit, the parts bound under the circuit's base physics file.
fn pcbc_on(board: &str, c: &Circuit, k: &KicadBoard) -> Vec<Fact> {
    let s = pcbc_verify::load(c, &physics(board));
    parity::parity(&s.design, c, &parity::bound(c, &s.library), k)
}

/// pcbc's parity of a board against a corpus sheet's circuit.
fn pcbc(board: &str, arm: &str, k: &KicadBoard) -> Vec<Fact> {
    pcbc_on(board, &common::circuit(board, arm), k)
}

/// KiCad's parity findings, read as verify reads a DRC report.
fn findings(parity: Value) -> Vec<Finding> {
    let report = serde_json::json!({ "violations": [], "unconnected_items": [], "schematic_parity": parity });
    pcbc_verify::kicad::drc(report.to_string().as_bytes(), "b.kicad_pcb").unwrap_or_else(|f| panic!("{f:?}")).parity
}

/// One probe: its board's text (its project's board spliced as `record.py` edited it), the circuit of its project's
/// sheet (the recorded export: `corpus/<board>-<arm>.net` or `examples/<board>.net`), KiCad's parity of it.
struct Probe {
    name: String,
    board: String,
    circuit: Circuit,
    k: KicadBoard,
    kicad: Vec<Finding>,
}

impl Probe {
    fn pcbc(&self) -> Vec<Fact> {
        pcbc_on(&self.board, &self.circuit, &self.k)
    }
}

fn probes() -> Vec<Probe> {
    let cases: BTreeMap<String, Value> = serde_json::from_str(&std::fs::read_to_string(probes_dir().join("cases.json")).unwrap()).unwrap();
    cases
        .into_iter()
        .map(|(name, c)| {
            let project = c["project"].as_str().unwrap();
            let (board, export) = match project.strip_prefix("examples/") {
                Some(b) => (b.to_string(), format!("tests/fixtures/circuit/examples/{b}.net")),
                None => {
                    let (board, arm) = project.strip_prefix("tests/corpus/h2h-2026-11/").unwrap().split_once('/').unwrap();
                    (board.to_string(), format!("tests/fixtures/circuit/corpus/{board}-{arm}.net"))
                }
            };
            let original = std::fs::read(common::root().join(project).join(format!("{board}.kicad_pcb"))).unwrap();
            let (start, end) = (c["start"].as_u64().unwrap() as usize, c["end"].as_u64().unwrap() as usize);
            let mut bytes = original[..start].to_vec();
            bytes.extend_from_slice(c["text"].as_str().unwrap().as_bytes());
            bytes.extend_from_slice(&original[end..]);
            let text = String::from_utf8(bytes).unwrap();
            let k = pcbc_kicad::pcb::read(&text, &format!("{board}.kicad_pcb")).unwrap();
            let net = std::fs::read_to_string(common::root().join(export)).unwrap();
            let circuit = pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&net).unwrap());
            let recorded: Value = serde_json::from_str(&std::fs::read_to_string(probes_dir().join(format!("{name}.parity.json"))).unwrap()).unwrap();
            Probe { name, board, circuit, k, kicad: findings(recorded) }
        })
        .collect()
}

fn probe(name: &str) -> Probe {
    probes().into_iter().find(|p| p.name == name).unwrap()
}

fn of<'a>(facts: &'a [Fact], code: &str) -> Vec<&'a Fact> {
    facts.iter().filter(|f| f.code == code).collect()
}

/// `pcbc_parity_equals_kicads_on_every_recorded_project`: on the twelve corpus boards and the 42 probes (the examples
/// among them), pcbc's parity reports what KiCad's parity reports finding by finding, each pad or Reference under each
/// pcbc code as many times, and the other way round: `parity::differs` is empty. KiCad's counts are the recordings': 0
/// on the 8 global-label boards; on the pcbc arms the Footprint fields, the pads' nets and the extra footprints
/// (§32.11.2 item 7).
#[test]
fn pcbc_parity_equals_kicads_on_every_recorded_project() {
    let mut compared = 0;
    for board in common::BOARDS {
        for arm in common::ARMS {
            let k = common::read_board(&std::fs::read_to_string(common::corpus(board, arm).join(format!("{board}.kicad_pcb"))).unwrap());
            let drc = std::fs::read(common::recording(board, arm).join("drc.json")).unwrap();
            let kicad = pcbc_verify::kicad::drc(&drc, "b.kicad_pcb").unwrap_or_else(|f| panic!("{f:?}")).parity;
            let differs = parity::differs(&pcbc(board, arm, &k), &kicad);
            assert!(differs.is_empty(), "{board}/{arm}: {differs:#?}");
            compared += kicad.len();
        }
    }
    let probes = probes();
    assert_eq!(probes.len(), 42);
    for p in &probes {
        let differs = parity::differs(&p.pcbc(), &p.kicad);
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
        let p = probe(name);
        let f = p.pcbc();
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
    let p = probe("path");
    let f = p.pcbc();
    let paths = of(&f, "parity.footprint_path");
    assert_eq!(paths.len(), 1, "{f:#?}");
    assert_eq!((paths[0].severity, paths[0].items.as_slice()), (Severity::Warning, &["U1".to_string()][..]));
    assert!(p.kicad.is_empty());
    assert!(f.iter().filter(|x| x.code.starts_with("parity.") && x.code != "parity.footprint_path").all(|x| !x.is_error()), "{f:#?}");
}

/// Each probe's facts of pcbc's parity, by hand from its edit: the pin's own message for each, mapped to the pcbc code
/// it is. Every probe has its answer here. The examples are unedited: buck's board is its sheet's, and c3_usb's leaves
/// a pad with no net on each pin of its sheet's lone `unconnected-(…)` nets, which the pin reports (§32.7), so its
/// answer is those pins, read from the export.
#[test]
fn each_probe_is_the_parity_fact_its_edit_makes() {
    let want: &[(&str, &[(&str, &str)])] = &[
        ("clean", &[]),
        ("value", &[("parity.value", "C_BOOT")]),
        ("hole_value", &[("parity.value", "H1")]),
        ("path", &[]),
        ("dnp", &[("parity.attributes", "R_EN")]),
        ("not_in_bom", &[("parity.attributes", "R_EN")]),
        ("two_attributes", &[("parity.attributes", "R_EN"), ("parity.attributes", "R_EN")]),
        ("mpn_differs", &[("parity.field", "U1")]),
        ("two_fields", &[("parity.field", "U1")]),
        ("description_differs", &[("parity.field", "R_EN")]),
        ("datasheet_differs", &[("parity.field", "R_EN")]),
        ("field_missing", &[("parity.field", "U1")]),
        ("datasheet_tilde", &[]),
        ("datasheet_absent", &[]),
        ("description_tilde", &[("parity.field", "J_IN")]),
        ("description_absent", &[]),
        ("mpn_tilde", &[("parity.field", "U1")]),
        ("lib_id", &[("parity.footprint_field", "U1")]),
        ("value_and_lib_id", &[("parity.footprint_field", "U1"), ("parity.value", "U1")]),
        ("pad_net", &[("parity.pad_net", "U1.5")]),
        ("pad_no_net", &[("parity.pad_net", "U1.5")]),
        ("pad_unconnected_name", &[("parity.pad_net", "U1.5")]),
        ("pth_pad_net", &[("parity.pad_net", "J_IN.1")]),
        ("pth_pad_no_net", &[("parity.pad_net", "J_IN.1")]),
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
        ("example_buck", &[]),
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
    let probes = probes();
    for p in &probes {
        let mut w: Vec<(String, String)> = match want.iter().find(|(n, _)| *n == p.name) {
            Some((_, w)) => w.iter().map(|(c, i)| (c.to_string(), i.to_string())).collect(),
            None if p.name == "example_c3_usb" => p
                .circuit
                .nets
                .iter()
                .filter(|n| n.name.starts_with("unconnected-(") && n.pins.len() == 1)
                .flat_map(|n| n.pins.iter().map(|(r, number)| ("parity.pad_net".to_string(), format!("{r}.{number}"))))
                .collect(),
            None => panic!("{}: no answer is written for this probe", p.name),
        };
        let f = p.pcbc();
        let mut got: Vec<(String, String)> = f.iter().filter(|x| sheet_codes.contains(&x.code.as_str())).map(|x| (x.code.clone(), x.items[0].clone())).collect();
        got.sort_unstable();
        w.sort_unstable();
        assert_eq!(got, w, "{}", p.name);
    }
    assert_eq!(probes.len(), want.len() + 1);
}

/// `differs` holds the two parities to each other finding by finding, not by (Reference, code) alone: pcbc's
/// `parity.pad_net` on U1.5 (the `pad_net` probe) against KiCad's on U1.99 and its `pin_without_pad` on U1.6 (the
/// `pad_renumbered` probe) differs on all three pads, though both report `parity.pad_net` on U1; and pcbc's two
/// attribute facts on R_EN (`two_attributes`) against KiCad's one (`dnp`) differ by count.
#[test]
fn a_disagreement_on_one_pad_is_not_masked_by_another() {
    let on = |d: &[Fact]| -> Vec<(String, String)> { d.iter().map(|f| (f.items[0].clone(), f.items[1].clone())).collect() };
    let d = parity::differs(&probe("pad_net").pcbc(), &probe("pad_renumbered").kicad);
    assert_eq!(
        on(&d),
        [("U1.5", "parity.pad_net"), ("U1.6", "parity.pin_without_pad"), ("U1.99", "parity.pad_net")].map(|(a, b)| (a.to_string(), b.to_string())),
        "{d:#?}"
    );
    assert!(d.iter().all(|f| f.is_error() && f.code == "verify.parity_differs"));
    let d = parity::differs(&probe("two_attributes").pcbc(), &probe("dnp").kicad);
    assert_eq!(on(&d), [("R_EN".to_string(), "parity.attributes".to_string())], "{d:#?}");
    assert!(d[0].message.contains("pcbc's parity reports [parity.attributes] 2 (") && d[0].message.contains("KiCad's parity reports 1 ("), "{}", d[0].message);
}

/// A through-hole pad is named by KiCad as `PTH pad 1 [5V] of J_IN`, with no layer: §32.7's map reads its pad all the
/// same, so the finding is `parity.pad_net` on J_IN.1, the fact pcbc's parity gives, and no difference.
#[test]
fn a_through_hole_pads_finding_maps_to_its_pad() {
    for name in ["pth_pad_net", "pth_pad_no_net"] {
        let p = probe(name);
        assert_eq!(p.kicad.iter().filter_map(parity::kicad_code).collect::<Vec<_>>(), [("J_IN.1".to_string(), "parity.pad_net")], "{name}");
        assert!(parity::differs(&p.pcbc(), &p.kicad).is_empty(), "{name}");
    }
}
