//! The schematic reader against KiCad (docs/rust-architecture.md §32.6, §32.17): every known-answer sheet, the twelve
//! h2h corpus projects and six real projects read here, each held to the netlist kicad-cli 10.0.6 exported from it
//! (`tests/fixtures/schematic/record.py` recorded them; `make_kat.py` wrote the known-answer sheets). The netlist is
//! the answer: nets by name and pins, every part's Value, Footprint and flags, every pin's type and no-connect flag.

use pcbc_kicad::files::{KicadProject, ProjectFile};
use pcbc_kicad::netlist::{self, Netlist};
use pcbc_kicad::schematic::{self, NetBy, Schematic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/schematic")
}

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

fn file(dir: &Path, name: &str) -> ProjectFile {
    let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{}/{name}: {e}", dir.display()));
    ProjectFile { name: name.into(), sha: pcbc_model::sha256(&bytes), bytes }
}

/// A fixture directory as a project: its one `.kicad_pro`, the root sheet of its stem, every other sheet in it.
fn project(dir: &Path) -> KicadProject {
    let names: BTreeSet<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    let pros: Vec<&String> = names.iter().filter(|n| n.ends_with(".kicad_pro")).collect();
    assert_eq!(pros.len(), 1, "{}", dir.display());
    let stem = pros[0].trim_end_matches(".kicad_pro").to_string();
    let root = format!("{stem}.kicad_sch");
    KicadProject {
        dir: dir.to_path_buf(),
        pro: file(dir, pros[0]),
        pcb: None,
        sch: file(dir, &root),
        sheets: names.iter().filter(|n| n.ends_with(".kicad_sch") && **n != root).map(|n| file(dir, n)).collect(),
        dru: None,
        stem,
    }
}

fn read(dir: &Path) -> Schematic {
    schematic::read(&project(dir)).unwrap_or_else(|f| panic!("{}: {}", dir.display(), f.message))
}

fn recording(path: &Path) -> Netlist {
    netlist::read(&std::fs::read_to_string(path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every way the reader's schematic differs from KiCad's netlist of it. KiCad's netlist holds no symbol off the
/// board and no power or flag symbol, so neither is compared.
fn differences(s: &Schematic, k: &Netlist) -> Vec<String> {
    let mut out = Vec::new();
    let on_board: BTreeSet<&str> = s.parts.values().filter(|p| p.on_board).map(|p| p.reference.as_str()).collect();
    let ours: BTreeMap<String, BTreeSet<(String, String)>> = s
        .nets
        .iter()
        .filter_map(|n| {
            let pins: BTreeSet<(String, String)> = n.pins.iter().filter(|(r, _)| on_board.contains(r.as_str())).cloned().collect();
            (!pins.is_empty()).then(|| (n.name.clone(), pins))
        })
        .collect();
    let theirs = k.nodes_by_name();
    for (name, pins) in &theirs {
        match ours.get(name) {
            None => out.push(format!("KiCad's net {name} {pins:?} is not the reader's")),
            Some(p) if p != pins => out.push(format!("{name}: KiCad {pins:?}, the reader {p:?}")),
            Some(_) => {}
        }
    }
    for name in ours.keys().filter(|n| !theirs.contains_key(*n)) {
        out.push(format!("the reader's net {name} {:?} is not KiCad's", ours[name]));
    }
    let mechanical: BTreeMap<&str, &schematic::SchMechanical> = s.mechanical.iter().filter(|m| m.on_board).map(|m| (m.reference.as_str(), m)).collect();
    let ours_refs: BTreeSet<&str> = on_board.iter().copied().chain(mechanical.keys().copied()).collect();
    let theirs_refs: BTreeSet<&str> = k.components.iter().map(|c| c.reference.as_str()).collect();
    if ours_refs != theirs_refs {
        out.push(format!("components: KiCad only {:?}, the reader only {:?}", theirs_refs.difference(&ours_refs).collect::<Vec<_>>(), ours_refs.difference(&theirs_refs).collect::<Vec<_>>()));
    }
    for c in &k.components {
        let r = &c.reference;
        if let Some(p) = s.parts.get(r) {
            let ours = (p.value.as_str(), p.footprint.as_str(), p.dnp, p.in_bom);
            let theirs = (c.value.as_str(), c.footprint.as_str(), c.dnp, c.in_bom);
            if ours != theirs {
                out.push(format!("{r}: KiCad (value, footprint, dnp, in_bom) {theirs:?}, the reader {ours:?}"));
            }
            // KiCad lists its mandatory Datasheet and Description fields on every component, empty when the symbol
            // has none: an empty field and an absent one read alike.
            let their_fields: BTreeMap<&str, &str> =
                c.fields.iter().filter(|(n, v)| *n != "Footprint" && !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
            let our_fields: BTreeMap<&str, &str> = p.fields.iter().filter(|(_, v)| !v.is_empty()).map(|(n, v)| (n.as_str(), v.as_str())).collect();
            if our_fields != their_fields {
                out.push(format!("{r}: KiCad's fields {their_fields:?}, the reader's {our_fields:?}"));
            }
        } else if let Some(m) = mechanical.get(r.as_str()) {
            if (m.footprint.as_str(), m.in_bom) != (c.footprint.as_str(), c.in_bom) {
                out.push(format!("{r} (mechanical): KiCad {:?}, the reader {:?}", (&c.footprint, c.in_bom), (&m.footprint, m.in_bom)));
            }
        }
    }
    for net in &k.nets {
        for n in &net.nodes {
            let Some(pin) = s.parts.get(&n.reference).and_then(|p| p.pins.iter().find(|q| q.number == n.pin)) else { continue };
            let flagged = pin.no_connect && pin.etype != "no_connect" && net.nodes.len() == 1;
            if (pin.etype.as_str(), flagged) != (n.etype.as_str(), n.no_connect) {
                out.push(format!("{}.{}: KiCad (type, no-connect) {:?}, the reader {:?}", n.reference, n.pin, (&n.etype, n.no_connect), (&pin.etype, pin.no_connect)));
            }
        }
    }
    out
}

/// The reader agrees with KiCad on a fixture, and reads it without a fact.
fn agrees(dir: &Path, net: &Path) -> (Schematic, Netlist) {
    let s = read(dir);
    let k = recording(net);
    let d = differences(&s, &k);
    assert!(d.is_empty(), "{}:\n{}", dir.display(), d.join("\n"));
    assert!(s.facts.is_empty(), "{}: {:#?}", dir.display(), s.facts);
    (s, k)
}

fn kat(name: &str) -> (Schematic, Netlist) {
    let dir = fixtures().join("kat").join(name);
    agrees(&dir, &dir.join("kicad.net"))
}

/// The nets as `name: REF.PIN …`, sorted: how a known answer below is written.
fn nets(s: &Schematic) -> Vec<String> {
    s.nets.iter().map(|n| format!("{}: {}", n.name, n.pins.iter().map(|(r, p)| format!("{r}.{p}")).collect::<Vec<_>>().join(" "))).collect()
}

macro_rules! kats {
    ($($test:ident: $name:literal => [$($net:literal),* $(,)?];)*) => {$(
        /// KiCad's answer, as its netlist names the nets (written here from the recording).
        #[test]
        fn $test() {
            let (s, _) = kat($name);
            assert_eq!(nets(&s), [$($net),*]);
        }
    )*};
}

kats! {
    kat_collinear_overlap: "collinear_overlap" => [
        "unconnected-(R1-Pad1): R1.1", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad1): R2.1", "unconnected-(R2-Pad2): R2.2"];
    kat_cross: "cross" => [
        "unconnected-(R1-Pad1): R1.1", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad1): R2.1", "unconnected-(R2-Pad2): R2.2"];
    kat_global_power_on_wire: "global_power_on_wire" => [
        "G: R1.2 R2.2", "GND: R4.2", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad1): R2.1", "unconnected-(R3-Pad1): R3.1",
        "unconnected-(R3-Pad2): R3.2", "unconnected-(R4-Pad1): R4.1"];
    kat_hidden_power_in: "hidden_power_in" => [
        "VHID: R1.1 R2.1 R3.2", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad2): R2.2", "unconnected-(R3-Pad1): R3.1"];
    kat_hier_two_instances: "hier_two_instances" => [
        "/S1/IN: R1.2 R11.1", "/S1/L: R11.2 R21.2", "/S1/VLOC: R21.1", "/S2/IN: R12.1", "/S2/L: R12.2 R22.2", "/S2/VLOC: R22.1",
        "/VLOC: R2.1", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad2): R2.2"];
    kat_label_on_wire: "label_on_wire" => ["/A: R1.2 R2.2", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad1): R2.1"];
    kat_names: "names" => [
        "/AAA: R1.2", "/VL: R3.1 R4.1", "A_G: R1.1", "G1: R2.2", "unconnected-(R2-Pad1): R2.1", "unconnected-(R3-Pad2): R3.2",
        "unconnected-(R4-Pad2): R4.2"];
    kat_pin_on_wire: "pin_on_wire" => [
        "unconnected-(R1-Pad1): R1.1", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad1): R2.1", "unconnected-(R2-Pad2): R2.2"];
    kat_pin_on_wire_junction: "pin_on_wire_junction" => ["Net-(R1-Pad2): R1.2 R2.1", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad2): R2.2"];
    kat_repeated_pin_name: "repeated_pin_name" => ["Net-(R1-Pad1): R1.1 U1.1 U1.2 U1.3", "unconnected-(R1-Pad2): R1.2", "unconnected-(U1-IN-Pad4): U1.4"];
    kat_tee_junction: "tee_junction" => [
        "unconnected-(R1-Pad1): R1.1", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad1): R2.1", "unconnected-(R2-Pad2): R2.2"];
    kat_tee_junction_both: "tee_junction_both" => ["Net-(R1-Pad2): R1.2 R2.1", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad2): R2.2"];
    kat_tee_no_junction: "tee_no_junction" => [
        "unconnected-(R1-Pad1): R1.1", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad1): R2.1", "unconnected-(R2-Pad2): R2.2"];
    kat_hierarchy_name_ties: "hierarchy_name_ties" => [
        "/S1/B: R12.1 R21.1", "/S1/T: R13.1 R2.1", "/ZZ: R1.2 R11.1", "unconnected-(R1-Pad1): R1.1", "unconnected-(R11-Pad2): R11.2",
        "unconnected-(R12-Pad2): R12.2", "unconnected-(R13-Pad2): R13.2", "unconnected-(R2-Pad2): R2.2", "unconnected-(R21-Pad2): R21.2"];
    kat_rounding: "rounding" => [
        "Net-(R1-Pad2): R1.2 R2.1", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad2): R2.2", "unconnected-(R3-Pad1): R3.1",
        "unconnected-(R3-Pad2): R3.2", "unconnected-(R4-Pad1): R4.1", "unconnected-(R4-Pad2): R4.2"];
    kat_auto_names: "auto_names" => [
        "Net-(R3-Pad1): R3.1", "Net-(R4-Pad1): R4.1 R5.1", "Net-(R6-Pad2): R6.2 R7.1", "Net-(U1A-C{slash}D): R2.2 U1.3", "Net-(U1B-B): R1.2 U1.2",
        "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad1): R2.1", "unconnected-(R3-Pad2): R3.2", "unconnected-(R4-Pad2): R4.2",
        "unconnected-(R5-Pad2): R5.2", "unconnected-(R6-Pad1): R6.1", "unconnected-(R7-Pad2): R7.2", "unconnected-(U1A-A-Pad1): U1.1",
        "unconnected-(U1A-B-Pad4): U1.4"];
    kat_shared_unit_pins: "shared_unit_pins" => [
        "X: U1.5", "Y: R1.1 U2.5", "Z: R2.1 U2.5", "unconnected-(R1-Pad2): R1.2", "unconnected-(R2-Pad2): R2.2",
        "unconnected-(U1A-A-Pad1): U1.1", "unconnected-(U1B-B-Pad2): U1.2", "unconnected-(U1B-V-Pad5): U1.5",
        "unconnected-(U2A-A-Pad1): U2.1", "unconnected-(U2B-B-Pad2): U2.2"];
}

/// A pin set to an alternate function: KiCad names the net by the library pin's own name and types the node by the
/// function's (`open_collector` for SDA).
#[test]
fn kat_alternate_pin_function() {
    let (s, k) = kat("alternate_pin_function");
    assert_eq!(
        nets(&s),
        ["Net-(U1-GPIO0): R1.2 U1.1", "Net-(U1-GPIO1): R2.2 U1.2", "unconnected-(R1-Pad1): R1.1", "unconnected-(R2-Pad1): R2.1", "unconnected-(U1-VDD-Pad3): U1.3"]
    );
    let u1 = &s.parts["U1"].pins;
    assert_eq!((u1[0].function.as_deref(), u1[0].etype.as_str()), (Some("SDA"), "open_collector"));
    assert_eq!((u1[1].function.as_deref(), u1[1].etype.as_str()), (None, "bidirectional"));
    assert_eq!(k.nets[0].nodes.iter().find(|n| n.reference == "U1").map(|n| n.etype.as_str()), Some("open_collector"));
}

/// Names the reader gives each net from its drivers, best first, and the kind of each.
#[test]
fn a_nets_drivers_are_its_label_names_best_first() {
    let (s, _) = kat("names");
    let a = s.net("A_G").unwrap();
    assert_eq!(a.by, NetBy::GlobalLabel);
    assert_eq!(a.drivers.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["A_G", "Z_G"]);
    let g1 = s.net("G1").unwrap();
    assert_eq!(g1.drivers.iter().map(|d| (d.name.as_str(), d.by)).collect::<Vec<_>>(), [("G1", NetBy::GlobalLabel), ("GND", NetBy::GlobalPower)]);
    assert_eq!(s.net("/VL").unwrap().by, NetBy::LocalPower);
    assert_eq!(s.net("unconnected-(R2-Pad1)").unwrap().by, NetBy::Unconnected);
    let (h, _) = kat("hier_two_instances");
    assert_eq!(h.instances.iter().map(|i| i.name_path.as_str()).collect::<Vec<_>>(), ["/", "/S1/", "/S2/"]);
    assert_eq!(h.net("/S1/IN").unwrap().by, NetBy::HierLabel);
}

/// The twelve placements of a symbol whose pins are off both axes: `make_kat.py` put a global label where its hand
/// rule puts each pin, and KiCad joined every pin to its label; the reader lands each pin on the same point.
#[test]
fn a_symbol_turned_and_mirrored_lands_its_pins_where_kicad_does() {
    let (s, k) = kat("orientations");
    let theirs = k.nodes_by_name();
    for u in 1..=12 {
        for p in ["1", "2"] {
            let r = format!("U{u}");
            assert_eq!(theirs[&format!("{r}_{p}")], BTreeSet::from([(r.clone(), p.to_string())]), "KiCad");
            assert_eq!(s.net_of(&r, p), Some(format!("{r}_{p}").as_str()), "the reader");
        }
    }
    // U2: turned 90°, at (55.88, 30.48); its pin 1 at (2.54, 5.08) in the library lands at (-5.08, -2.54) from it.
    let pin = &s.parts["U2"].pins[0];
    assert_eq!(pin.at_nm, (55_880_000 - 5_080_000, 30_480_000 - 2_540_000));
    // U5: unturned, mirrored in x: pin 1 lands at (+2.54, +5.08).
    assert_eq!(s.parts["U5"].pins[0].at_nm, (30_480_000 + 2_540_000, 55_880_000 + 5_080_000));
    // Three quarter turns of (2.54, 5.08) is (5.08, -2.54) with y up, (5.08, 2.54) on the sheet, (-5.08, 2.54) mirrored in y.
    assert_eq!(schematic::place_offset((2_540_000, 5_080_000), 3, schematic::Mirror::Y), (-5_080_000, 2_540_000));
}

/// A symbol with no pin is mechanical: never a part, and KiCad's netlist lists it as a component of no net.
#[test]
fn a_pinless_symbol_is_mechanical() {
    let (s, k) = kat("flags_and_mechanical");
    assert!(!s.parts.contains_key("H1"));
    let h1: Vec<(&str, &str, bool)> = s.mechanical.iter().map(|m| (m.reference.as_str(), m.footprint.as_str(), m.on_board)).collect();
    assert_eq!(h1, [("H1", "", true)]);
    assert!(k.component("H1").is_some() && k.nets.iter().all(|n| n.nodes.iter().all(|d| d.reference != "H1")));
}

/// DNP, out of the BOM and off the board, each read from its symbol; KiCad's netlist agrees on the first two and holds
/// no symbol off the board.
#[test]
fn the_flags_are_read() {
    let (s, k) = kat("flags_and_mechanical");
    let flags = |r: &str| (s.parts[r].dnp, s.parts[r].in_bom, s.parts[r].on_board);
    assert_eq!([flags("R1"), flags("R2"), flags("R3")], [(true, true, true), (false, false, true), (false, true, false)]);
    assert_eq!((k.component("R1").unwrap().dnp, k.component("R2").unwrap().in_bom), (true, false));
    assert!(k.component("R3").is_none());
    // R3 is off the board, so its pin names no net; on the sheet it is still on F.
    assert_eq!(s.net_of("R3", "2"), Some("F"));
    // KiCad trims its mandatory fields, and no other.
    let r4 = &s.parts["R4"];
    assert_eq!((s.parts["R1"].value.as_str(), s.parts["R2"].value.as_str()), ("1k", "2k2"));
    assert_eq!((s.parts["R1"].fields["Datasheet"].as_str(), s.parts["R1"].fields["Description"].as_str()), ("https://example.com/r.pdf", "A resistor"));
    assert_eq!((r4.footprint.as_str(), r4.fields["MPN"].as_str()), ("Resistor_SMD:R_0402_1005Metric", " RC0402FR-0710KL "));
    assert_eq!(k.component("R4").unwrap().fields["MPN"], " RC0402FR-0710KL ");
    // In KiCad 10's format a field written `~` is `~`; ds2-kicad's (KiCad 7) read as empty, in KiCad's netlist too.
    assert_eq!((r4.fields["LCSC"].as_str(), k.component("R4").unwrap().fields["LCSC"].as_str()), ("~", "~"));
    let ds2 = read(&fixtures().join("projects/ds2-kicad"));
    assert_eq!(ds2.parts["C1"].fields.get("LCSC").map(String::as_str), Some(""));
}

/// The netlist reader on every recording: each `(comp` and `(node` of the text is read once, and one recording's
/// values are as its text writes them.
#[test]
fn kicads_netlist_reads_as_the_reader_reads_the_sheet() {
    let mut paths: Vec<PathBuf> = Vec::new();
    for sub in ["kat", "projects"] {
        for e in std::fs::read_dir(fixtures().join(sub)).unwrap().flatten() {
            paths.push(e.path().join("kicad.net"));
        }
    }
    for e in std::fs::read_dir(fixtures().join("corpus")).unwrap().flatten() {
        paths.push(e.path());
    }
    assert_eq!(paths.len(), 20 + 7 + 12);
    for p in &paths {
        let text = std::fs::read_to_string(p).unwrap();
        let n = recording(p);
        let lines = |head: &str| text.lines().filter(|l| l.trim() == head).count();
        assert_eq!(n.components.len(), lines("(comp"), "{}", p.display());
        assert_eq!(n.nets.iter().map(|x| x.nodes.len()).sum::<usize>(), lines("(node"), "{}", p.display());
        assert_eq!(n.nets.len(), lines("(net"), "{}", p.display());
        assert_eq!(n.tool, "Eeschema 10.0.6", "{}", p.display());
    }
    let n = recording(&fixtures().join("kat/auto_names/kicad.net"));
    let r3 = n.nets.iter().find(|x| x.name == "unconnected-(R3-Pad2)").unwrap();
    assert_eq!((r3.nodes[0].etype.as_str(), r3.nodes[0].no_connect), ("passive", true));
    let u1 = n.nets.iter().find(|x| x.name == "Net-(U1B-B)").unwrap();
    assert_eq!(u1.nodes.iter().map(|d| (d.reference.as_str(), d.pin.as_str(), d.function.as_deref())).collect::<Vec<_>>(), [("R1", "2", None), ("U1", "2", Some("B_2"))]);
}

/// The twelve corpus projects (§25.14.1), as KiCad reads them: 7 nets on each buck sheet, 39 on each c3_usb sheet.
#[test]
fn reads_every_corpus_sheet_as_kicad_does() {
    let mut read_ = 0;
    for circuit in ["buck", "c3_usb"] {
        for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
            let dir = corpus().join(circuit).join(arm);
            let (s, k) = agrees(&dir, &fixtures().join("corpus").join(format!("{circuit}-{arm}.net")));
            assert_eq!(k.nodes_by_name().len(), if circuit == "buck" { 7 } else { 39 }, "{circuit} {arm}");
            assert_eq!(s.nets.len(), k.nets.len(), "{circuit} {arm}");
            read_ += 1;
        }
    }
    assert_eq!(read_, 12);
}

/// Six real projects (KiCad 6 to 10, one to eight sheets, up to 1253 pins), their sheets copied as fixtures with
/// KiCad's netlists: every net, name and pin as KiCad's, no fact.
#[test]
fn reads_real_projects_as_kicad_does() {
    for (name, nets, sheets) in [("ds2-kicad", 25, 1), ("ds2-pcbc", 25, 1), ("edge-v1", 243, 3), ("edge-v2", 268, 8), ("stepperservo", 83, 1), ("tec", 105, 5)] {
        let dir = fixtures().join("projects").join(name);
        let (s, k) = agrees(&dir, &dir.join("kicad.net"));
        assert_eq!((k.nets.len(), s.instances.len()), (nets, sheets), "{name}");
    }
}

/// p2ctl is unannotated: KiCad keys a pin by (reference, number), so `IC?.1` names several pins. Of its 212 references
/// ending in `?` (its root's `symbol_instances`, counted in the text), 119 are parts' (the other 93 are `#PWR?`): each
/// is `sch.unannotated`, and none is a part.
#[test]
fn an_unannotated_sheet_is_refused() {
    let s = read(&fixtures().join("projects/p2ctl"));
    let unannotated: Vec<_> = s.facts.iter().filter(|f| f.code == "sch.unannotated").collect();
    assert_eq!(unannotated.len(), 119);
    assert!(unannotated.iter().all(|f| f.is_error() && f.places.len() == 1));
    assert!(s.parts.keys().all(|r| !r.ends_with('?')));
    assert!(s.facts.iter().all(|f| f.code == "sch.unannotated"), "{:#?}", s.facts.iter().filter(|f| f.code != "sch.unannotated").collect::<Vec<_>>());
}

/// A sheet stated as text, as a one-file project.
fn sheet(items: &str) -> Schematic {
    let text = format!(
        r#"(kicad_sch (version 20260306) (generator "eeschema") (uuid "00000000-0000-0000-0000-000000000001") (paper "A4")
(lib_symbols (symbol "Device:R" (symbol "R_1_1" (pin passive line (at 0 3.81 270) (length 2.54) (name "~") (number "1"))
  (pin passive line (at 0 -3.81 90) (length 2.54) (name "~") (number "2")))))
{items})"#
    );
    let f = |name: &str, bytes: &[u8]| ProjectFile { name: name.into(), bytes: bytes.to_vec(), sha: String::new() };
    let p = KicadProject { dir: PathBuf::from("."), stem: "t".into(), pro: f("t.kicad_pro", b"{}"), pcb: None, sch: f("t.kicad_sch", text.as_bytes()), sheets: vec![], dru: None };
    schematic::read(&p).unwrap()
}

fn r(reference: &str, x: f64, y: f64, extra: &str) -> String {
    format!(r#"(symbol (lib_id "Device:R") (at {x} {y} 0) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid "u-{reference}-{x}") (property "Reference" "{reference}") (property "Value" "1k") {extra})"#)
}

/// A symbol whose reference starts with `#` is a power symbol's or a flag's: never a part, never a pin that names
/// a net; its pin still counts on the net, so R1.2 with it is no lone pin. The answer is KiCad's rule 6 by hand.
#[test]
fn a_hash_reference_is_no_part() {
    let s = sheet(&format!("{}\n{}", r("R1", 50.8, 50.8, ""), r("#X1", 50.8, 58.42, "")));
    assert_eq!(s.parts.keys().collect::<Vec<_>>(), ["R1"]);
    assert_eq!(nets(&s), ["Net-(R1-Pad2): R1.2", "unconnected-(R1-Pad1): R1.1"]);
    assert!(s.facts.is_empty(), "{:#?}", s.facts);
}

/// Buses are not read: each bus item is `sch.unmapped`, at its line, and so is an item on no list.
#[test]
fn a_bus_is_unmapped() {
    let s = sheet(
        r#"(bus (pts (xy 10 10) (xy 20 10)) (uuid "b1"))
(bus_entry (at 20 10) (size 2.54 2.54) (uuid "b2"))
(frobnicate (at 0 0))"#,
    );
    let f: Vec<(&str, &str, Option<usize>)> = s.facts.iter().map(|f| (f.code.as_str(), f.places[0].item.as_str(), f.places[0].line)).collect();
    assert_eq!(f, [("sch.unmapped", "bus", Some(4)), ("sch.unmapped", "bus_entry", Some(5)), ("sch.unmapped", "frobnicate", Some(6))]);
}

/// An item KiCad never writes so (a wire of one point, a junction with no position) is `kicad.malformed` at its line,
/// and the rest of the sheet is still read.
#[test]
fn a_malformed_item_is_a_fact_at_its_line() {
    let s = sheet(&format!("(wire (pts (xy 10 10)) (uuid \"w\"))\n(junction (uuid \"j\"))\n{}", r("R1", 50.8, 50.8, "")));
    let f: Vec<(&str, &str, Option<usize>)> = s.facts.iter().map(|f| (f.code.as_str(), f.places[0].item.as_str(), f.places[0].line)).collect();
    assert_eq!(f, [("kicad.malformed", "wire", Some(4)), ("kicad.malformed", "junction", Some(5))]);
    assert_eq!(s.parts.keys().collect::<Vec<_>>(), ["R1"]);
}

/// The closed lists of a placed symbol: one the cache lacks, one turned off a right angle, two of one reference.
#[test]
fn a_symbol_the_reader_cannot_place_is_a_fact() {
    let missing = sheet(r#"(symbol (lib_id "Device:C") (at 0 0 0) (unit 1) (uuid "c") (property "Reference" "C1"))"#);
    assert_eq!(missing.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["sch.no_symbol"]);
    let turned = sheet(&r("R1", 50.8, 50.8, "").replace("(at 50.8 50.8 0)", "(at 50.8 50.8 45)"));
    assert_eq!(turned.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["sch.unmapped"]);
    assert!(turned.parts.is_empty());
    let twice = sheet(&format!("{}\n{}", r("R1", 50.8, 50.8, ""), r("R1", 76.2, 50.8, "")));
    let d: Vec<_> = twice.facts.iter().filter(|f| f.code == "sch.duplicate_reference").collect();
    assert_eq!((d.len(), d[0].places.len()), (1, 2));
}

/// A file version with no known-answer test is a warning; the sheet is still read.
#[test]
fn an_unknown_version_is_a_warning() {
    let s = sheet(&r("R1", 50.8, 50.8, ""));
    assert!(s.facts.is_empty());
    let f = |name: &str, bytes: Vec<u8>| ProjectFile { name: name.into(), bytes, sha: String::new() };
    let text = r#"(kicad_sch (version 20990101) (generator "eeschema") (uuid "x") (lib_symbols))"#;
    let p = KicadProject { dir: PathBuf::from("."), stem: "t".into(), pro: f("t.kicad_pro", b"{}".to_vec()), pcb: None, sch: f("t.kicad_sch", text.into()), sheets: vec![], dru: None };
    let s = schematic::read(&p).unwrap();
    assert_eq!(s.facts.iter().map(|f| (f.code.as_str(), f.is_error())).collect::<Vec<_>>(), [("sch.version", false)]);
    let bad = KicadProject { sch: f("t.kicad_sch", b"(kicad_pcb)".to_vec()), ..p };
    assert_eq!(schematic::read(&bad).unwrap_err().code, "kicad.malformed");
}
