//! The circuit of a KiCad export (docs/rust-architecture.md §32.6, §32.17). Each answer below is read by hand from the
//! fixture's sheet and from KiCad's own export of it, recorded by `tests/fixtures/circuit/record.py` with pcbc's pinned
//! KiCad; never from the code under test.

use pcbc_kicad::circuit::{of_export, Circuit, NetBy};
use pcbc_kicad::netlist::{self, Netlist};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/circuit")
}

fn recording(path: &Path) -> Netlist {
    netlist::read(&std::fs::read_to_string(path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn circuit(name: &str) -> Circuit {
    of_export(&recording(&fixtures().join(name).join("kicad.net")))
}

/// The nets as `name: REF.PIN …`, sorted: how a known answer below is written.
fn nets(c: &Circuit) -> Vec<String> {
    c.nets.iter().map(|n| format!("{}: {}", n.name, n.pins.iter().map(|(r, p)| format!("{r}.{p}")).collect::<Vec<_>>().join(" "))).collect()
}

fn codes(c: &Circuit) -> Vec<(&str, Vec<String>)> {
    c.facts.iter().map(|f| (f.code.as_str(), f.items.clone())).collect()
}

/// `flags_and_mechanical`: R1 is DNP, R2 out of the BOM, R3 not on the board, R4 carries a footprint and two user
/// fields, H1 is a hole with no pin; a global label `F` stands on R1.2, R2.2 and R3.2. KiCad trims a mandatory field
/// (`1k ` is `1k`), keeps a user field as written (` RC0402FR-0710KL `, `~`), and leaves R3 out of its export, so R3 is
/// absent and F holds two pins.
#[test]
fn the_flags_and_fields_are_kicads() {
    let c = circuit("flags_and_mechanical");
    assert!(c.facts.is_empty(), "{:?}", c.facts);
    assert_eq!(c.parts.keys().collect::<Vec<_>>(), ["R1", "R2", "R4"]);
    let (r1, r2, r4) = (&c.parts["R1"], &c.parts["R2"], &c.parts["R4"]);
    assert_eq!((r1.value.as_str(), r1.dnp, r1.in_bom), ("1k", true, true));
    assert_eq!((r1.fields["Datasheet"].as_str(), r1.fields["Description"].as_str()), ("https://example.com/r.pdf", "A resistor"));
    assert_eq!((r2.value.as_str(), r2.dnp, r2.in_bom), ("2k2", false, false));
    assert_eq!(r4.footprint, "Resistor_SMD:R_0402_1005Metric");
    assert_eq!((r4.fields["MPN"].as_str(), r4.fields["LCSC"].as_str(), r4.lib_id.as_str()), (" RC0402FR-0710KL ", "~", "Device:R"));
    assert!(!r4.fields.contains_key("Footprint"));
    assert_eq!((r1.uuid_path.as_str(), r1.loc.file.as_str(), r1.loc.item.as_str()), ("/f575f03e-5e64-56d2-83fd-949760b92561", "fx.kicad_sch", "Symbol R1"));
    assert_eq!(c.mechanical.iter().map(|m| (m.reference.as_str(), m.in_bom)).collect::<Vec<_>>(), [("H1", true)]);
    assert_eq!(
        nets(&c),
        ["F: R1.2 R2.2", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad1): R2.1", "unconnected-(R4-Pad1): R4.1", "unconnected-(R4-Pad2): R4.2"]
    );
    assert_eq!(c.kicad, "10.99.0-6353-g0ef63a79e8");
}

/// A pin set to an alternate function (U1.1, the library's GPIO0, set to SDA): its name is the library pin's, its
/// function SDA, its type the function's (`open_collector`), and KiCad names its net by the library pin's name.
#[test]
fn a_pins_name_is_its_library_symbols_and_its_function_the_chosen_one() {
    let c = circuit("alternate_pin_function");
    let u1: Vec<(&str, &str, Option<&str>, &str, &str)> =
        c.parts["U1"].pins.iter().map(|p| (p.number.as_str(), p.name.as_str(), p.function.as_deref(), p.etype.as_str(), p.net.as_str())).collect();
    assert_eq!(
        u1,
        [
            ("1", "GPIO0", Some("SDA"), "open_collector", "Net-(U1-GPIO0)"),
            ("2", "GPIO1", None, "bidirectional", "Net-(U1-GPIO1)"),
            ("3", "VDD", None, "power_in", "unconnected-(U1-VDD-Pad3)")
        ]
    );
    assert_eq!(c.parts["R1"].pins[0].name, "", "a resistor's pins have no name");
    assert_eq!(c.net("Net-(U1-GPIO0)").unwrap().by, NetBy::Auto);
}

/// Two instances of one sub-sheet: each its own sheet path, each part's uuid path its instance's, and the parts' file
/// the sub-sheet's. The local label L is one net per instance, the hierarchical label IN joins S1's sheet pin, and
/// the local power VLOC is one net per instance and one on the root.
#[test]
fn each_sheet_instance_is_kicads() {
    let c = circuit("hier_two_instances");
    let inst: Vec<(&str, &str)> = c.instances.iter().map(|i| (i.name_path.as_str(), i.file.as_str())).collect();
    assert_eq!(inst, [("/", "fx.kicad_sch"), ("/S1/", "sub.kicad_sch"), ("/S2/", "sub.kicad_sch")]);
    let r11 = &c.parts["R11"];
    assert_eq!(
        (r11.uuid_path.as_str(), r11.loc.file.as_str()),
        ("/761bd106-e449-5a04-b88b-730c589a7964/d050251e-3f22-5570-8106-15fc3421d41d", "sub.kicad_sch")
    );
    assert_eq!(c.parts["R12"].uuid_path, "/4e98ec7b-ec68-5f0c-9b35-a289ab58ae07/d050251e-3f22-5570-8106-15fc3421d41d");
    assert_eq!(
        nets(&c),
        [
            "/S1/IN: R1.2 R11.1",
            "/S1/L: R11.2 R21.2",
            "/S1/VLOC: R21.1",
            "/S2/IN: R12.1",
            "/S2/L: R12.2 R22.2",
            "/S2/VLOC: R22.1",
            "/VLOC: R2.1",
            "unconnected-(R1-Pad1): R1.1",
            "unconnected-(R2-Pad2): R2.2"
        ]
    );
    assert!(c.facts.is_empty(), "{:?}", c.facts);
}

/// `shared_unit_pins`: pin 5 of `SHARED` is drawn by both its units. U2's unit A puts it on Y and unit B on Z; U1's
/// unit A on X, its unit B's copy alone. KiCad's export lists each copy on its own net, so each part's pin 5 is on two
/// nets: `sch.pin_on_two_nets` on U1 and on U2, and the pin kept on each net.
#[test]
fn a_shared_pin_wired_apart_is_on_two_nets() {
    let c = circuit("shared_unit_pins");
    assert_eq!(c.nets_of("U1", "5"), ["X", "unconnected-(U1B-V-Pad5)"]);
    assert_eq!(c.nets_of("U2", "5"), ["Y", "Z"]);
    assert_eq!(
        codes(&c),
        [
            ("sch.pin_on_two_nets", vec!["X".to_string(), "unconnected-(U1B-V-Pad5)".into(), "U1.5".into()]),
            ("sch.pin_on_two_nets", vec!["Y".to_string(), "Z".into(), "U2.5".into()])
        ]
    );
}

/// `dup_pin_number`: U1's symbol draws pin 1 at two points, each wired to its own resistor; KiCad's export puts U1.1
/// on `Net-(U1-G)` and `Net-(U1-G)_1`.
#[test]
fn one_number_drawn_at_two_points_is_on_two_nets() {
    let c = circuit("dup_pin_number");
    assert_eq!(c.nets_of("U1", "1"), ["Net-(U1-G)", "Net-(U1-G)_1"]);
    assert_eq!(codes(&c), [("sch.pin_on_two_nets", vec!["Net-(U1-G)".to_string(), "Net-(U1-G)_1".into(), "U1.1".into()])]);
}

/// `duplicate_reference`: R2 of `flags_and_mechanical` renamed R1. KiCad's export merges the two into one component
/// with two uuids and one unit, and R1.1 on two nets; the reference is refused once, with no second fact for its pin.
#[test]
fn two_symbols_of_one_reference_are_refused() {
    let c = circuit("duplicate_reference");
    assert_eq!(codes(&c), [("sch.duplicate_reference", vec!["R1".to_string()])]);
    assert_eq!(c.nets_of("R1", "1"), ["unconnected-(R1-Pad1)", "unconnected-(R1-Pad1)_1"]);
}

/// `unit_placed_twice`: `shared_unit_pins` with U2's unit B drawn as a second unit A. KiCad's export merges the two
/// into one component with two uuids and the symbol's two units, and does not say which unit each uuid draws; but U2.1,
/// a pin only unit A draws, is on two nets, and U2.2, a pin only unit B draws, is on none, so one unit is placed and
/// two symbols carry it: U2 is refused once, with no second fact for its pins. U1 is as in `shared_unit_pins`.
#[test]
fn a_unit_drawn_twice_is_refused() {
    let c = circuit("unit_placed_twice");
    assert_eq!(c.nets_of("U2", "1"), ["unconnected-(U2A-A-Pad1)", "unconnected-(U2A-A-Pad1)_1"]);
    assert!(c.nets_of("U2", "2").is_empty());
    assert_eq!(
        codes(&c),
        [
            ("sch.duplicate_reference", vec!["U2".to_string()]),
            ("sch.pin_on_two_nets", vec!["X".to_string(), "unconnected-(U1B-V-Pad5)".into(), "U1.5".into()])
        ]
    );
}

/// `unannotated`: R2 of `alternate_pin_function` renamed `R?`. It is refused, it is no part, and its pins are in no
/// net: the net it shared with U1.2 holds U1.2 alone, and its lone pin's net is gone.
#[test]
fn an_unannotated_reference_is_refused() {
    let c = circuit("unannotated");
    assert_eq!(codes(&c), [("sch.unannotated", vec!["R?".to_string()])]);
    assert_eq!(c.parts.keys().collect::<Vec<_>>(), ["R1", "U1"]);
    assert_eq!(nets(&c), ["Net-(U1-GPIO0): R1.2 U1.1", "Net-(U1-GPIO1): U1.2", "unconnected-(R1-Pad1): R1.1", "unconnected-(U1-VDD-Pad3): U1.3"]);
}

/// No-connect flags: `nc_flag_three`'s flag on R4.1, where R3.1 and R5.1 also meet, flags the net of three pins
/// (KiCad names it `unconnected-(…)`), and no pin alone; `nc_type_coincident`'s U1.2 is a pin of type no_connect,
/// unflagged, a net of its own.
#[test]
fn a_no_connect_flag_marks_its_net() {
    let c = circuit("nc_flag_three");
    let flagged: Vec<(&str, bool)> = c.nets.iter().map(|n| (n.name.as_str(), n.no_connect)).collect();
    assert_eq!(flagged, [("unconnected-(R3-Pad1)", true), ("unconnected-(R3-Pad2)", false), ("unconnected-(R4-Pad2)", false), ("unconnected-(R5-Pad2)", false)]);
    assert!(c.parts.values().flat_map(|p| &p.pins).all(|p| !p.no_connect));
    let t = circuit("nc_type_coincident");
    let u1 = &t.parts["U1"].pins[1];
    assert_eq!((u1.etype.as_str(), u1.no_connect, u1.net.as_str()), ("no_connect", false, "unconnected-(U1-NC-Pad2)"));
}

/// The twelve corpus projects (§25.14.1): 7 nets on each buck sheet and 39 on each c3_usb sheet; the global-label
/// sheets name buck's 5V, BOOT, EN, FB, GND, SW, VIN, and the pcbc arm's root labels give `/BOOT`, `/EN`, `/FB`,
/// `/SW` (§32.2.3); buck kicad-r1's 4 holes and 3 fiducials have no pin and are out of the BOM (§32.3.2); each c3_usb
/// kicad and limits sheet flags 28 pins no-connect (§32.3.4). No fact on any.
#[test]
fn the_corpus_circuits_are_kicads() {
    for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
        let buck = of_export(&recording(&fixtures().join(format!("corpus/buck-{arm}.net"))));
        let names: Vec<&str> = buck.nets.iter().map(|n| n.name.as_str()).collect();
        let want: &[&str] =
            if arm.starts_with("pcbc") { &["/BOOT", "/EN", "/FB", "/SW", "5V", "GND", "VIN"] } else { &["5V", "BOOT", "EN", "FB", "GND", "SW", "VIN"] };
        assert_eq!(names, want, "buck {arm}");
        assert_eq!(buck.parts.len(), 12, "buck {arm}");
        assert!(buck.facts.is_empty(), "buck {arm}: {:?}", buck.facts);
        let c3 = of_export(&recording(&fixtures().join(format!("corpus/c3_usb-{arm}.net"))));
        assert_eq!((c3.nets.len(), c3.parts.len()), (39, 19), "c3_usb {arm}");
        assert!(c3.facts.is_empty(), "c3_usb {arm}: {:?}", c3.facts);
        if !arm.starts_with("pcbc") {
            assert_eq!(c3.parts.values().flat_map(|p| &p.pins).filter(|p| p.no_connect).count(), 28, "c3_usb {arm}");
        }
    }
    let r1 = of_export(&recording(&fixtures().join("corpus/buck-kicad-r1.net")));
    let mech: Vec<(&str, bool)> = r1.mechanical.iter().map(|m| (m.reference.as_str(), m.in_bom)).collect();
    assert_eq!(mech.len(), 7);
    assert!(mech.iter().all(|(r, bom)| (r.starts_with('H') || r.starts_with("FID")) && !bom), "{mech:?}");
}

/// The path a board footprint names its symbol by is the circuit's `uuid_path`, on the eight corpus boards KiCad's
/// own update from the sheet wrote: every footprint's `(path …)` is its part's or mechanical part's, and every part and
/// mechanical part has its footprint (parity matches them by it, §32.7). A board-only footprint (buck limits-r1's
/// three fiducials) names no path, and the pcbc arms' boards, which pcbc wrote, name none.
#[test]
fn each_uuid_path_is_its_footprints_path() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11");
    for (c, board) in [("buck", "buck.kicad_pcb"), ("c3_usb", "c3_usb.kicad_pcb")] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
            let circuit = of_export(&recording(&fixtures().join(format!("corpus/{c}-{arm}.net"))));
            let text = std::fs::read_to_string(corpus.join(c).join(arm).join(board)).unwrap();
            let pcb = pcbc_kicad::pcb::read(&text, board).unwrap_or_else(|f| panic!("{c}/{arm}: {f:?}"));
            let on_board: std::collections::BTreeMap<String, String> =
                pcb.footprints.iter().filter_map(|f| Some((f.reference.clone(), f.path.clone()?))).collect();
            let of_sheet: std::collections::BTreeMap<String, String> = circuit
                .parts
                .values()
                .map(|p| (p.reference.clone(), p.uuid_path.clone()))
                .chain(circuit.mechanical.iter().map(|m| (m.reference.clone(), m.uuid_path.clone())))
                .collect();
            if arm.starts_with("pcbc") {
                assert!(on_board.is_empty(), "{c}/{arm}: {on_board:?}");
            } else {
                assert_eq!(on_board, of_sheet, "{c}/{arm}");
            }
        }
    }
}

/// The netlist reader on every recording, the pinned KiCad's and the two of KiCad 10.0.6 kept as parser fixtures:
/// each `(comp`, `(libpart`, `(node` and `(net` of the text is read once.
#[test]
fn kicads_netlist_reads_every_component_libpart_node_and_net() {
    let mut paths: Vec<PathBuf> = Vec::new();
    for dir in [fixtures(), fixtures().join("corpus"), fixtures().join("kicad-10.0.6")] {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "net") {
                paths.push(p);
            } else if p.join("kicad.net").is_file() {
                paths.push(p.join("kicad.net"));
            }
        }
    }
    paths.sort();
    assert_eq!(paths.len(), 11 + 12 + 2 + 2, "the fixtures, the corpus's projects and given circuits, and KiCad 10.0.6's two");
    for p in &paths {
        let text = std::fs::read_to_string(p).unwrap();
        let n = recording(p);
        let count = |head: &str| text.lines().filter(|l| l.trim() == head).count();
        assert_eq!(n.components.len(), count("(comp"), "{}", p.display());
        assert_eq!(n.libparts.len(), count("(libpart"), "{}", p.display());
        assert_eq!(n.nets.len(), count("(net"), "{}", p.display());
        assert_eq!(n.nets.iter().map(|x| x.nodes.len()).sum::<usize>(), count("(node"), "{}", p.display());
    }
    let old = recording(&fixtures().join("kicad-10.0.6/buck-kicad-r1.net"));
    assert_eq!((old.kicad(), old.nets.len()), ("10.0.6", 7));
}
