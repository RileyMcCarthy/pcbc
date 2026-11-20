//! The h2h corpus on the sheet path (docs/rust-architecture.md §32.18, M2): its twelve circuits as the pinned KiCad
//! exported them (`tests/fixtures/circuit/corpus/`), its part library (`tests/corpus/h2h-2026-11/components/`) and the
//! six physics files of §32.11.2 (`tests/fixtures/physics/h2h-2026-11/`).

use pcbc_kicad::circuit::Circuit;
use pcbc_model::{Fact, Library, Physics, Severity};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn circuit(name: &str) -> Circuit {
    let text = std::fs::read_to_string(root().join(format!("tests/fixtures/circuit/corpus/{name}.net"))).unwrap();
    pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap())
}

fn library() -> &'static Library {
    static LIB: OnceLock<Library> = OnceLock::new();
    LIB.get_or_init(|| pcbc_lang::load_library(&root().join("tests/corpus/h2h-2026-11")))
}

fn physics(file: &str) -> Physics {
    pcbc_lang::load_physics(&root().join("tests/fixtures/physics/h2h-2026-11").join(file))
}

fn facts<'a>(r: &'a pcbc_check::Report, code: &str) -> Vec<&'a Fact> {
    r.facts.iter().filter(|f| f.code == code).collect()
}

const ARMS: [&str; 6] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"];
const GLOBAL: [&str; 4] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"];

fn gate_file(c: &str) -> &'static str {
    if c == "buck" {
        "buck.gate-h2h.physics.star"
    } else {
        "c3_usb.gate-h2h-land.physics.star"
    }
}

/// The 8 global-label boards bind every part (§32.18 M2): each BOM part to one entry, the sheet's symbol, Value and
/// LCSC equal to the entry's, and the reference its prefix's.
#[test]
fn the_global_label_boards_bind_every_part() {
    for (c, parts) in [("buck", 12), ("c3_usb", 19)] {
        let p = physics(gate_file(c));
        for arm in GLOBAL {
            let circuit = circuit(&format!("{c}-{arm}"));
            let (d, r) = pcbc_check::check_project(&circuit, &p, library());
            for code in [
                "part.unbound",
                "part.ambiguous",
                "part.symbol_differs",
                "part.value_differs",
                "part.lcsc_differs",
                "instance.prefix",
                "part.pin_split",
                "pin.unbound",
            ] {
                assert!(facts(&r, code).is_empty(), "{c}-{arm}: {code}: {:#?}", facts(&r, code));
            }
            assert_eq!(d.instances.len(), parts, "{c}-{arm}: every part in the BOM and fitted");
            assert!(d.instances.iter().all(|i| d.part(&i.part).is_some()), "{c}-{arm}");
        }
    }
}

/// The 4 pcbc-arm boards carry no Footprint, MPN or LCSC on any placed symbol, so every part is `part.unbound`: 12 of
/// 12 on buck, 19 of 19 on c3_usb (§32.3.2).
#[test]
fn the_pcbc_arms_bind_no_part() {
    for (c, parts) in [("buck", 12), ("c3_usb", 19)] {
        let p = physics(gate_file(c));
        for arm in ["pcbc-r1", "pcbc-r2"] {
            let circuit = circuit(&format!("{c}-{arm}"));
            assert_eq!(circuit.parts.len(), parts);
            let (_, r) = pcbc_check::check_project(&circuit, &p, library());
            let unbound = facts(&r, "part.unbound");
            assert_eq!(unbound.len(), parts, "{c}-{arm}");
            assert!(unbound.iter().all(|f| f.message.contains("its MPN empty, footprint empty")), "{c}-{arm}");
        }
    }
}

/// The two J1 lands of one MPN bind by their footprints: the h2h sheet's J1 to the land the h2h supplied, the given
/// sheet's to KiCad's.
#[test]
fn a_part_is_found_by_mpn_and_footprint_on_the_corpus() {
    let h2h = pcbc_check::check_project(
        &circuit("c3_usb-kicad-r1"),
        &physics("c3_usb.gate-h2h-land.physics.star"),
        library(),
    )
    .0;
    assert_eq!(h2h.instance("J1").unwrap().part, "components/HRO/TYPE-C-31-M-12");
    let given = pcbc_check::check_project(&circuit("given-c3_usb"), &physics("c3_usb.gate.physics.star"), library()).0;
    assert_eq!(given.instance("J1").unwrap().part, "components/HRO/TYPE-C-31-M-12-KiCad");
}

/// The gate's physics on the circuits it states, by §32.A: on the global-label boards and the given circuits the only
/// error is c3_usb's Pair with no gap on a fab profile that publishes no 90 ohm row, as board.star's check gives; the
/// as-written files give §32.A.1's and §32.A.3's facts.
#[test]
fn the_corpus_physics_gives_section_32a_facts() {
    let errors = |r: &pcbc_check::Report| -> Vec<String> {
        r.facts.iter().filter(|f| f.severity == Severity::Error).map(|f| f.code.clone()).collect()
    };
    for (c, file, arms) in [
        ("buck", "buck.gate-h2h.physics.star", GLOBAL.to_vec()),
        ("c3_usb", "c3_usb.gate-h2h-land.physics.star", GLOBAL.to_vec()),
        ("buck", "buck.gate.physics.star", vec!["given"]),
        ("c3_usb", "c3_usb.gate.physics.star", vec!["given"]),
    ] {
        let p = physics(file);
        for arm in arms {
            let name = if arm == "given" { format!("given-{c}") } else { format!("{c}-{arm}") };
            let r = pcbc_check::check_project(&circuit(&name), &p, library()).1;
            let want: Vec<String> = if c == "c3_usb" { vec!["pair.no_gap".into()] } else { vec![] };
            let changed = if name == "buck-kicad-r2" { 2 } else { 0 };
            let mut got = errors(&r);
            got.retain(|c| c != "spec.netlist_changed");
            assert_eq!(got, want, "{name} {file}");
            assert_eq!(facts(&r, "spec.netlist_changed").len(), changed, "{name} {file}");
        }
    }
    let count = |r: &pcbc_check::Report, code: &str| facts(r, code).len();
    let buck = pcbc_check::check_project(&circuit("buck-kicad-r1"), &physics("buck.physics.star"), library()).1;
    let gaps: Vec<&str> = facts(&buck, "spec.gap").iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        gaps,
        [
            "Rail(\"VIN\") tol_pct is GAP: VIN's highest voltage is not derived; ratings are judged at its nominal 12 V, and no clearance is sized from it",
            "Rail(\"5V\") tol_pct is GAP: 5V's highest voltage is not derived; ratings are judged at its nominal 5 V, and no clearance is sized from it",
            "Net(\"BOOT\") kind is GAP: BOOT's voltage is not derived",
            "Net(\"EN\") kind is GAP: EN's voltage is not derived",
        ]
    );
    assert_eq!(
        (count(&buck, "rail.partial"), count(&buck, "path.no_temp_rise"), count(&buck, "loop.no_budget")),
        (2, 3, 1)
    );
    let c3 = pcbc_check::check_project(&circuit("c3_usb-kicad-r1"), &physics("c3_usb.physics.star"), library()).1;
    assert_eq!(count(&c3, "spec.gap"), 2);
    assert_eq!((count(&c3, "rail.partial"), count(&c3, "path.no_temp_rise"), count(&c3, "thermal.no_rise")), (2, 2, 1));
    for code in ["pair.no_skew", "pair.no_tolerance", "pair.no_uncoupled"] {
        assert_eq!(count(&c3, code), 1, "{code}");
    }
}

/// The records of the six files are the circuits' they are recorded against, as an independent writer read them out
/// of KiCad's exports (`record.py` in the build's scratch, its output pasted): pcbc's own reading and writing of them
/// gives the same record and the same bytes.
#[test]
fn the_corpus_records_are_their_circuits() {
    for (file, against) in [
        ("buck.physics.star", "buck-kicad-r1"),
        ("buck.gate-h2h.physics.star", "buck-kicad-r1"),
        ("buck.gate.physics.star", "given-buck"),
        ("c3_usb.physics.star", "c3_usb-kicad-r1"),
        ("c3_usb.gate-h2h-land.physics.star", "c3_usb-kicad-r1"),
        ("c3_usb.gate.physics.star", "given-c3_usb"),
    ] {
        let p = physics(file);
        let written = pcbc_check::record::of(&circuit(against));
        assert_eq!(pcbc_model::Record { at: None, ..p.record.clone().unwrap() }, written, "{file}");
        let text = std::fs::read_to_string(root().join("tests/fixtures/physics/h2h-2026-11").join(file)).unwrap();
        assert!(text.ends_with(&pcbc_check::record::text(&written)), "{file}: the record's bytes are spec record's");
    }
}

/// §32.5's measurement: the kicad-r1 record against each sheet. 7 of the 8 global-label sheets are equal; buck kicad-r2
/// differs in J_IN's and J_OUT's Value; the pcbc arms give 4 (buck) or 8 (c3_usb) renamed nets and 12 or 19 changed
/// parts; the gate's sheet against the h2h record gains R_EN_BOT on EN and GND, R_EN's Value and MPN and R_EN_BOT,
/// and its connectors' Value, written as their MPN (as on buck kicad-r2).
#[test]
fn the_kicad_r1_records_against_every_sheet() {
    for (c, file, renamed, parts) in [("buck", "buck.physics.star", 4, 12), ("c3_usb", "c3_usb.physics.star", 8, 19)] {
        let p = physics(file);
        for arm in ARMS {
            let f = pcbc_check::record::compare(&p, &circuit(&format!("{c}-{arm}")));
            let count = |code: &str| f.iter().filter(|x| x.code == code).count();
            let (want_renamed, want_changed) = match arm {
                "pcbc-r1" | "pcbc-r2" => (renamed, parts),
                "kicad-r2" if c == "buck" => (0, 2),
                _ => (0, 0),
            };
            assert_eq!(
                (count("spec.net_renamed"), count("spec.netlist_changed")),
                (want_renamed, want_changed),
                "{c}-{arm}: {f:#?}"
            );
        }
    }
    let drift = pcbc_check::record::compare(&physics("buck.physics.star"), &circuit("given-buck"));
    let shown: Vec<&str> = drift.iter().map(|f| f.message.as_str()).collect();
    assert_eq!(
        shown,
        [
            "net EN gains R_EN_BOT.1",
            "net GND gains R_EN_BOT.2",
            "part J_IN: its Value \"B2B-XH-A\" is \"B2B-XH-A(LF)(SN)\" on the sheet",
            "part J_OUT: its Value \"B2B-XH-A\" is \"B2B-XH-A(LF)(SN)\" on the sheet",
            "part R_EN: its Value \"100k\" is \"511k\", its MPN \"0402WGF1003TCE\" is \"0402WGF5113TCE\" on the sheet",
            "part R_EN_BOT is new on the sheet: (\"105k\", \"0402WGF1053TCE\", \"R_0402_1005Metric\"), flags none",
        ]
    );
}

/// Each c3_usb kicad and limits sheet flags 28 pins no-connect, all on U1, U2 and J1, none on a two-terminal part
/// (§32.3.4): none is `pin.unbound`.
#[test]
fn the_corpus_flags_raise_no_unbound_pin() {
    let p = physics("c3_usb.gate-h2h-land.physics.star");
    for arm in GLOBAL {
        let c = circuit(&format!("c3_usb-{arm}"));
        let flagged: Vec<(String, String)> = c
            .parts
            .values()
            .flat_map(|p| p.pins.iter().filter(|x| x.no_connect).map(move |x| (p.reference.clone(), x.number.clone())))
            .collect();
        assert_eq!(flagged.len(), 28, "{arm}");
        let mut on: Vec<&str> = flagged.iter().map(|(r, _)| r.as_str()).collect();
        on.dedup();
        assert_eq!(on, ["J1", "U1", "U2"], "{arm}");
        let r = pcbc_check::check_project(&c, &p, library()).1;
        assert!(facts(&r, "pin.unbound").is_empty(), "{arm}: {:#?}", facts(&r, "pin.unbound"));
    }
}

/// The nets the h2h SPECs call "a power net", which §32.A.1 and §32.A.3 state as `Rail` (the corpus's board.star files
/// declare them as signal nets with `NetReq(volts=)`, since the SPECs give no tolerance).
const SUPPLIES: [(&str, [&str; 2]); 2] = [("buck", ["VIN", "5V"]), ("c3_usb", ["VBUS", "3V3"])];

/// Requirement ids survive the move to the physics file (§32.8): every id S0 recorded of the six corpus top files is
/// the physics file's id, as many times, but `NetReq(X)`: a net is stated once, so every NetReq on X is one
/// requirement, `Rail(X)` where X is one of the SPEC's power nets (`SUPPLIES`, never read from the physics file under
/// test) and `Net(X)` otherwise; and the physics files state no other requirement.
#[test]
fn requirement_ids_map_from_board_star() {
    let fixture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/fixtures/before-physics/requirement_ids.json")).unwrap(),
    )
    .unwrap();
    for (board, file) in [
        ("buck.star", "buck.physics.star"),
        ("buck.gate-h2h.star", "buck.gate-h2h.physics.star"),
        ("buck.gate.star", "buck.gate.physics.star"),
        ("c3_usb.star", "c3_usb.physics.star"),
        ("c3_usb.gate-h2h-land.star", "c3_usb.gate-h2h-land.physics.star"),
        ("c3_usb.gate.star", "c3_usb.gate.physics.star"),
    ] {
        let circuit = board.split('.').next().unwrap();
        let supplies = SUPPLIES.iter().find(|(c, _)| *c == circuit).map(|(_, n)| n).unwrap();
        let supply = |net: &str| supplies.contains(&net);
        let mut nets = std::collections::BTreeSet::new();
        let mut was: Vec<String> = Vec::new();
        for id in fixture[format!("tests/corpus/h2h-2026-11/{board}")].as_array().unwrap_or_else(|| panic!("{board}")) {
            let id = id.as_str().unwrap();
            let (statement, rest) = id.split_once('(').unwrap();
            match statement {
                "NetReq" | "Rail" => {
                    let net = &rest[..rest.rfind(')').unwrap()];
                    nets.insert(format!("{}({net})", if supply(net) { "Rail" } else { "Net" }));
                }
                _ => was.push(id.to_string()),
            }
        }
        was.extend(nets);
        was.sort();
        let mut now: Vec<String> = physics(file).spec.iter().map(|r| r.id.clone()).collect();
        now.sort();
        assert_eq!(now, was, "{board} -> {file}");
    }
}

/// No file is evaluated against both tables but a value file (§32.2.2): the one file the corpus's board.star files and
/// its physics files both read is the frozen fab profile, whose statements, `Fab`, `Copper` and `Dielectric`, are one
/// `Stmt` in both tables.
#[test]
fn the_files_both_tables_read_are_value_files() {
    for (board, file) in [
        ("buck.star", "buck.physics.star"),
        ("buck.gate-h2h.star", "buck.gate-h2h.physics.star"),
        ("buck.gate.star", "buck.gate.physics.star"),
        ("c3_usb.star", "c3_usb.physics.star"),
        ("c3_usb.gate-h2h-land.star", "c3_usb.gate-h2h-land.physics.star"),
        ("c3_usb.gate.star", "c3_usb.gate.physics.star"),
    ] {
        let declared = pcbc_lang::load_board(&root().join("tests/corpus/h2h-2026-11").join(board));
        let p = physics(file);
        let file_of = |k: &String| k.rsplit('/').next().unwrap_or(k).to_string();
        let board_reads: std::collections::BTreeSet<String> =
            declared.reads.keys().filter(|k| k.ends_with(".star")).map(file_of).collect();
        let both: Vec<String> =
            p.reads.keys().filter(|k| k.ends_with(".star")).map(file_of).filter(|k| board_reads.contains(k)).collect();
        assert_eq!(
            both,
            ["h2h_2026_11.star"],
            "{board} and {file}: {:?} / {:?}",
            declared.reads.keys(),
            p.reads.keys()
        );
    }
    let text = std::fs::read_to_string(root().join("tests/corpus/h2h-2026-11/h2h_2026_11.star")).unwrap();
    let mut calls: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for (i, _) in text.match_indices('(') {
        let name = text[..i].rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("");
        if name.starts_with(|c: char| c.is_ascii_uppercase()) {
            calls.insert(name);
        }
    }
    assert_eq!(calls.into_iter().collect::<Vec<_>>(), ["Copper", "Dielectric", "Fab"]);
}
