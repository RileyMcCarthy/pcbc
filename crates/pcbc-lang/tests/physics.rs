//! The physics file and the part library (docs/rust-architecture.md §32.2, §32.3.2, §32.17 M2): what `load_physics`
//! and `load_library` read and refuse, and the twins of the board loader's tests (`tests/lang.rs`) on physics files.

use pcbc_model::{NetKind, Physics, Severity, Subject};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn dir(files: &[(&str, &str)]) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("pcbc-physics-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    dir
}

/// The physics file `files` names `p.physics.star`, loaded.
fn load(files: &[(&str, &str)]) -> Physics {
    let d = dir(files);
    let p = pcbc_lang::load_physics(&d.join("p.physics.star"));
    let _ = std::fs::remove_dir_all(&d);
    p
}

fn one(text: &str) -> Physics {
    load(&[("p.physics.star", text)])
}

fn codes(p: &Physics) -> Vec<&str> {
    p.facts.iter().map(|f| f.code.as_str()).collect()
}

const FAB: &str = "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\n";

const SYM: &str = r#"(kicad_symbol_lib (symbol "D" (symbol "D_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1")) (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;
const MOD: &str =
    r#"(footprint "D" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)))"#;
const PART: &str =
    r#"part = Component(name = "D", prefix = "D", device = "diode", mpn = "D", manufacturer = "A", lcsc = "C1")"#;

/// GAP stands only in a required field of a net, requirement or board statement whose value is a number, a word or a
/// fab profile (§32.2.6): Rail's nominal and tol_pct, Net's kind, Board's fab, Thermal's watts, KeepAway's mm and
/// Isolation's volts, volts_rms and insulation. Anywhere else, an optional field or a subject (a net, a pin, a part)
/// among them, it is `lang.type`; each GAP that stands is one `spec.gap` per subject it leaves open.
#[test]
fn gap_is_accepted_only_in_required_fields() {
    let fields = pcbc_lang::physics::gap_fields();
    assert_eq!(
        fields,
        [
            ("Rail", "nominal"),
            ("Rail", "tol_pct"),
            ("Net", "kind"),
            ("Board", "fab"),
            ("Thermal", "watts"),
            ("KeepAway", "mm"),
            ("Isolation", "volts"),
            ("Isolation", "volts_rms"),
            ("Isolation", "insulation"),
        ]
    );
    let owed = one(&format!(
        "{FAB}Board(fab = GAP)\nRail(\"VIN\", nominal = GAP, tol_pct = GAP)\nNet(\"BOOT\", \"EN\", kind = GAP)\nThermal(\"U1.4\", watts = GAP, rise_c = 20, source = \"x\")\nKeepAway(\"A\", \"B\", mm = GAP)\nIsolation(a = [\"A\"], b = [\"B\"], volts = GAP, volts_rms = GAP, insulation = GAP)\n"
    ));
    let gaps: Vec<(&str, String)> = owed
        .facts
        .iter()
        .filter(|f| f.code == "spec.gap")
        .map(|f| (f.items[0].as_str(), f.subject.as_ref().unwrap().key()))
        .collect();
    assert_eq!(
        gaps,
        [
            ("fab", "board".to_string()),
            ("nominal", "VIN".into()),
            ("tol_pct", "VIN".into()),
            ("kind", "BOOT".into()),
            ("kind", "EN".into()),
            ("watts", "U1.4".into()),
            ("mm", "A<B".into()),
            ("volts", "A|B".into()),
            ("volts_rms", "A|B".into()),
            ("insulation", "A|B".into()),
        ],
        "{:#?}",
        owed.facts
    );
    assert_eq!(codes(&owed).iter().filter(|c| **c != "spec.gap").count(), 0, "{:#?}", owed.facts);
    assert!(owed.board.is_none(), "an owed fab is no profile");
    assert_eq!(owed.stated("BOOT").map(|n| n.kind), Some(NetKind::Owed));
    let f = owed.facts.iter().find(|f| f.items == ["kind"]).unwrap();
    assert_eq!(f.message, "Net(\"BOOT\") kind is GAP: BOOT's voltage is not derived");
    let tol = one(&format!("{FAB}Rail(\"VIN\", nominal = 12, tol_pct = GAP, source = \"x\")\n"));
    assert_eq!(
        tol.facts[0].message,
        "Rail(\"VIN\") tol_pct is GAP: VIN's highest voltage is not derived; ratings are judged at its nominal 12 V, and no clearance is sized from it",
        "§32.2.6's words"
    );
    assert_eq!(tol.facts[0].req.as_deref(), Some("Rail(VIN)"), "the requirement's own fact");
    for refused in [
        "Rail(\"VIN\", nominal = 5, tol_pct = 5, peak = GAP)",
        "Net(\"SW\", kind = \"switch\", span_mm = GAP)",
        "Path(\"VIN\", \"J1.1\", \"U1.1\", amps = 1, temp_rise_c = GAP)",
        "Path(GAP, \"J1.1\", \"U1.1\")",
        "Path(\"VIN\", \"J1.1\", GAP)",
        "Isolation(a = GAP, b = [\"B\"], volts = 1, volts_rms = 1, insulation = \"basic\")",
        "Bridge(\"GND\", \"AGND\", at = GAP)",
        "Net(GAP, kind = \"signal\")",
        "Under(GAP)",
    ] {
        let p = one(&format!("{FAB}{refused}\n"));
        assert_eq!(codes(&p), ["lang.type"], "{refused}: {:#?}", p.facts);
        assert!(p.facts[0].message.contains("is GAP"), "{}", p.facts[0].message);
    }
    let fab = one(&format!(
        "{FAB}F = Fab(name = \"x\", manufacturer = \"x\", source = \"x\", stack = [Copper(\"F.Cu\", 0.035)], track_min_mm = GAP)\n"
    ));
    assert_eq!(codes(&fab), ["lang.type"], "a fab profile is a value, which owes nothing: {:#?}", fab.facts);
}

/// GAP has no operations: arithmetic on it is Starlark's own error, at its line.
#[test]
fn gap_has_no_operations() {
    let p = one(&format!("{FAB}x = GAP + 1\n"));
    assert_eq!(codes(&p), ["load.eval"]);
    assert_eq!(p.facts[0].at.as_ref().map(|s| s.line), Some(2));
    assert!(p.stopped);
}

/// The physics table states requirements, the board, values, part files, net statements and the record: no circuit,
/// no schematic and no layout.
#[test]
fn the_physics_table_has_no_circuit_schematic_or_layout_role() {
    use pcbc_lang::table::Role;
    for s in pcbc_lang::physics::STATEMENTS {
        assert!(!matches!(s.role, Role::Circuit | Role::Schematic | Role::Layout), "{}", s.name);
    }
    let names: Vec<&str> = pcbc_lang::physics::STATEMENTS.iter().map(|s| s.name).collect();
    for gone in ["NetReq", "Power", "part", "Resistor", "Capacitor", "Place", "Track", "Via", "SchPlace"] {
        assert!(!names.contains(&gone), "{gone}");
    }
    let doc = pcbc_lang::physics::describe();
    let statements = doc["statements"].as_array().unwrap();
    let rail = statements.iter().find(|s| s["statement"] == "Rail").unwrap();
    assert_eq!(rail["role"], "net");
    let tol = rail["named"].as_array().unwrap().iter().find(|f| f["name"] == "tol_pct").unwrap();
    assert_eq!(
        (tol["schema"]["min"].as_f64(), tol["schema"]["min_exclusive"].as_bool()),
        (Some(0.0), Some(false)),
        "a gate rail's tolerance may be 0"
    );
    let netlist = statements.iter().find(|s| s["statement"] == "Netlist").unwrap();
    assert_eq!(netlist["role"], "record");
}

/// A board.star statement is no name in a physics file: Starlark's unknown-name error, `load.eval`.
#[test]
fn a_board_statement_is_unknown_in_a_physics_file() {
    for stmt in [
        "NetReq(\"VIN\", volts = 5)",
        "Power(\"VIN\")",
        "x = NC",
        "Place(\"U1\", at = (0, 0))",
        "Resistor(\"R1\", \"1k\")",
    ] {
        let p = one(&format!("{FAB}{stmt}\n"));
        assert_eq!(codes(&p), ["load.eval"], "{stmt}: {:#?}", p.facts);
        assert!(
            p.facts[0].message.contains("not defined") || p.facts[0].message.contains("Variable"),
            "{}",
            p.facts[0].message
        );
    }
    let p = one("Component(name = \"D\", prefix = \"D\", device = \"diode\", mpn = \"D\", manufacturer = \"A\")\n");
    assert_eq!(codes(&p), ["load.eval"]);
    assert!(p.facts[0].message.contains("part.star's"), "{}", p.facts[0].message);
}

const RECORD: &str = "Netlist(nets = {\"VIN\": [\"C1.1\", \"U1.3\"]}, parts = {\"C1\": (\"1uF\", \"X\", \"C_0402_1005Metric\"), \"U1\": (\"LDO\", \"LDO1\", \"SOT\")}, flags = {\"C1\": [\"dnp\"]})\n";

/// The record stands in the top file, once: a loaded file stating it, at its top level or in a function the top
/// file calls, is `load.eval`, and so is a second record.
#[test]
fn the_record_is_only_in_the_top_file() {
    let p = one(RECORD);
    let r = p.record.as_ref().expect("the record");
    assert_eq!(r.nets["VIN"], ["C1.1", "U1.3"]);
    assert_eq!((r.parts["C1"].value.as_str(), r.parts["C1"].footprint.as_str()), ("1uF", "C_0402_1005Metric"));
    assert_eq!(r.flags["C1"], ["dnp"]);
    assert_eq!(r.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("p.physics.star", 1)));
    let loaded = load(&[("p.physics.star", "load(\"r.star\", \"x\")\n"), ("r.star", &format!("x = 1\n{RECORD}"))]);
    assert_eq!(codes(&loaded), ["load.eval"]);
    assert!(loaded.facts[0].message.contains("top level of a loaded file"), "{}", loaded.facts[0].message);
    let helper = load(&[
        ("p.physics.star", "load(\"r.star\", \"rec\")\nrec()\n"),
        ("r.star", &format!("def rec():\n    {RECORD}")),
    ]);
    assert_eq!(codes(&helper), ["load.eval"]);
    assert!(helper.facts[0].message.contains("top physics file's own statement"), "{}", helper.facts[0].message);
    let twice = one(&format!("{RECORD}{RECORD}"));
    assert_eq!(codes(&twice), ["load.eval"]);
    assert!(twice.facts[0].message.contains("written twice"), "{}", twice.facts[0].message);
    for bad in [
        "Netlist(nets = {\"VIN\": [\"C1\"]}, parts = {}, flags = {})",
        "Netlist(nets = {}, parts = {\"C1\": (\"1uF\", \"X\")}, flags = {})",
        "Netlist(nets = {}, parts = {}, flags = {\"C1\": [\"not_on_board\"]})",
        "Netlist(nets = {}, parts = {})",
    ] {
        let p = one(&format!("{bad}\n"));
        assert!(matches!(codes(&p)[..], ["lang.type"] | ["lang.missing_argument"]), "{bad}: {:#?}", p.facts);
    }
}

/// A record `spec record` would never write is refused, and stops the file as a refused record does: a pin written
/// twice in one net, a flag written twice on one part, a flag or a net's pin on a part the record does not hold.
#[test]
fn a_record_spec_record_would_not_write_is_refused() {
    let parts = "parts = {\"C1\": (\"1uF\", \"X\", \"C_0402_1005Metric\")}";
    for (bad, said) in [
        (
            format!("Netlist(nets = {{\"VIN\": [\"C1.1\", \"C1.1\"]}}, {parts}, flags = {{}})"),
            "Netlist(): net VIN holds C1.1 twice; the record holds each pin once",
        ),
        (
            format!("Netlist(nets = {{}}, {parts}, flags = {{\"C1\": [\"dnp\", \"dnp\"]}})"),
            "Netlist(): flags of C1 name dnp twice; the record names each flag once",
        ),
        (
            format!("Netlist(nets = {{}}, {parts}, flags = {{\"ZZ9\": [\"dnp\"]}})"),
            "Netlist(): flags name ZZ9, which parts= does not hold; the record flags only its parts",
        ),
        (
            format!("Netlist(nets = {{\"VIN\": [\"C1.1\", \"U1.3\"]}}, {parts}, flags = {{}})"),
            "Netlist(): net VIN holds U1.3, and parts= does not hold U1; the record's pins are its parts'",
        ),
    ] {
        let p = one(&format!("{bad}\nGround(\"GND\")\n"));
        assert_eq!(codes(&p), ["lang.type"], "{bad}");
        assert_eq!(p.facts[0].message, said);
        assert!(p.stopped && p.record.is_none(), "{bad}");
    }
}

/// Each net is stated once, by Ground, Rail or Net: a second statement of it is `net.duplicate`, naming the first.
#[test]
fn a_net_is_stated_once() {
    let p = one(&format!(
        "{FAB}Ground(\"GND\")\nRail(\"VIN\", nominal = 5, tol_pct = 5, source = \"x\")\nNet(\"VIN\", \"SW\", kind = \"switch\")\nGround(\"GND\")\n"
    ));
    let dup: Vec<(String, u32)> = p
        .facts
        .iter()
        .filter(|f| f.code == "net.duplicate")
        .map(|f| (f.subject.as_ref().unwrap().key(), f.related[0].line))
        .collect();
    assert_eq!(dup, [("VIN".to_string(), 3), ("GND".to_string(), 2)], "{:#?}", p.facts);
    let kinds: Vec<(&str, &str, NetKind)> =
        p.nets.iter().map(|n| (n.net.as_str(), n.statement.as_str(), n.kind)).collect();
    assert_eq!(
        kinds,
        [("GND", "Ground", NetKind::Ground), ("VIN", "Rail", NetKind::Power), ("SW", "Net", NetKind::Switch)]
    );
    // A statement that does not bind still states its nets: they are not unstated a second time.
    let refused = one("Rail(\"V9\", nominal = 5)\nNet(\"S\", kind = \"power\")\n");
    assert_eq!(codes(&refused), ["lang.missing_argument", "lang.type"]);
    assert_eq!(
        refused.nets.iter().map(|n| (n.net.as_str(), n.kind)).collect::<Vec<_>>(),
        [("V9", NetKind::Power), ("S", NetKind::Owed)]
    );
}

/// A Net that states only a kind is a statement, not an empty requirement: no `Net(X)` requirement, no `spec.empty`. A
/// Net that writes a number is one requirement per net, `Net(X)`, as NetReq's verdicts are planned.
#[test]
fn a_net_with_only_a_kind_is_not_empty() {
    let p = one("Net(\"FB\", kind = \"analog\", source = \"SPEC item 6\")\nNet(\"BOOT\", \"LED\", kind = \"signal\", volts = 3.3, source = \"x\")\n");
    assert!(p.facts.is_empty(), "{:#?}", p.facts);
    let ids: Vec<&str> = p.spec.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["Net(BOOT)", "Net(LED)"]);
    assert_eq!(p.spec[0].body.number("volts").map(|n| n.value), Some(3.3));
    assert_eq!(p.spec[0].subject, Subject::Net { net: "BOOT".into() });
}

/// A loaded physics file round-trips through JSON (`Physics` serialises as the verify record and the stage cache
/// will), the corpus's six files with their GAPs and records among them.
#[test]
fn a_loaded_physics_file_round_trips_through_json() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/physics/h2h-2026-11");
    for f in ["buck.physics.star", "buck.gate.physics.star", "c3_usb.gate-h2h-land.physics.star"] {
        let p = pcbc_lang::load_physics(&root.join(f));
        assert!(!p.stopped && p.record.is_some() && p.board.is_some(), "{f}: {:#?}", p.facts);
        let back: Physics = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p, "{f}");
    }
}

/// The physics table says which absence is which fact, as the board table does.
#[test]
fn the_physics_table_says_which_absence_is_which_fact() {
    let doc = pcbc_lang::physics::describe();
    let field = |stmt: &str, name: &str| {
        let s = doc["statements"].as_array().unwrap().iter().find(|s| s["statement"] == stmt).unwrap().clone();
        s["named"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap().clone()
    };
    assert_eq!(field("Rail", "ripple_mv")["absent"]["fact"], "rail.partial");
    assert_eq!(field("Thermal", "rise_c")["absent"]["fact"], "thermal.no_rise");
    assert_eq!(field("Angles", "source")["absent"]["fact"], "copper.no_source");
    assert_eq!(field("Net", "kind")["required"], true, "no default kind (§32.19 question 11)");
    assert!(doc["gap"].as_array().unwrap().iter().any(|g| g["statement"] == "Board" && g["field"] == "fab"));
}

/// A physics file loads `@pcbc//` and files beside it, and its helpers' statements name their line and the call that
/// ran them.
#[test]
fn a_physics_file_loads_the_standard_library_and_helpers() {
    let p = load(&[
        ("p.physics.star", &format!("{FAB}load(\"reqs.star\", \"reqs\")\nBoard(fab = jlcpcb_2l_1oz)\nreqs()\n")),
        ("reqs.star", "def reqs():\n    Path(\"VIN\", \"J1.1\", \"U1.1\", amps = 1, source = \"x\")\n"),
    ]);
    assert!(p.facts.is_empty(), "{:#?}", p.facts);
    assert_eq!(p.board.as_ref().unwrap().fab.name, "jlcpcb_2l_1oz");
    assert_eq!((p.spec[0].at.file.as_str(), p.spec[0].at.line), ("reqs.star", 2));
    assert_eq!(p.spec[0].trace.iter().map(|s| (s.file.as_str(), s.line)).collect::<Vec<_>>(), [("p.physics.star", 4)]);
    assert!(p.reads.contains_key("@pcbc//fab/jlcpcb.star") && p.reads.contains_key("reqs.star"));
    let empty = one("Rail(\"VIN\", nominal = 5, tol_pct = 5, source = \" \")\n");
    assert_eq!(codes(&empty), ["lang.type"], "an empty source= is refused");
}

/// Angles moves here from the layout's vocabulary: declared once, with its source.
#[test]
fn angles_is_a_board_fact_declared_once() {
    let p = one("Angles(extra = [(1, 2)], source = \"a part at 63.4 degrees\")\n");
    assert_eq!(p.angles.as_ref().map(|a| a.extra.clone()), Some(vec![(1, 2)]));
    let twice = one("Angles(extra = [(1, 2)], source = \"x\")\nAngles(extra = [(1, 3)])\n");
    assert_eq!(codes(&twice), ["copper.duplicate"]);
    let unsourced = one("Angles(extra = [(1, 2)])\n");
    let f = &unsourced.facts[0];
    assert_eq!((f.code.as_str(), f.severity), ("copper.no_source", Severity::Warning));
}

/// A Component may name the vendored KiCad symbol and land (`@pcbc//`), together: a generic passive, proven as the
/// vendored land, with KiCad's library model outside its proof.
#[test]
fn a_component_may_name_the_stdlib_symbol_and_land() {
    let d = dir(&[(
        "components/Samsung/CL05B104KO5NNNC/part.star",
        "part = Component(name = \"CL05B104KO5NNNC\", prefix = \"C\", device = \"capacitor\", mpn = \"CL05B104KO5NNNC\", manufacturer = \"Samsung\", lcsc = \"C1525\", value = \"100nF\", tol_pct = 10, ratings_source = \"x\", symbol = \"@pcbc//symbols/Device_C.kicad_sym\", footprint = \"@pcbc//footprints/C_0402_1005Metric.kicad_mod\")",
    )]);
    let lib = pcbc_lang::load_library(&d);
    let _ = std::fs::remove_dir_all(&d);
    assert!(lib.facts.is_empty(), "{:#?}", lib.facts);
    let p = &lib.parts[0];
    assert_eq!(p.key, "components/Samsung/CL05B104KO5NNNC");
    assert_eq!(p.kind, pcbc_model::PartKind::Passive);
    assert_eq!(p.footprint.as_ref().unwrap().name, "C_0402_1005Metric");
    assert_eq!(
        (p.symbol_file.as_deref(), p.footprint_file.as_deref()),
        (Some("@pcbc//symbols/Device_C.kicad_sym"), Some("@pcbc//footprints/C_0402_1005Metric.kicad_mod"))
    );
    assert_eq!(
        p.pins.iter().map(|x| (x.name.as_str(), x.pads.clone())).collect::<Vec<_>>(),
        [("1", vec!["1".to_string()]), ("2", vec!["2".into()])]
    );
    assert!(p.models_3d.is_empty());
    assert_eq!(p.ratings.tol_pct.as_ref().map(|n| n.value), Some(10.0));
    assert!(lib.reads.contains_key("@pcbc//footprints/C_0402_1005Metric.kicad_mod"));
    let unknown = dir(&[(
        "components/x/part.star",
        "part = Component(name = \"X\", prefix = \"C\", device = \"capacitor\", mpn = \"X\", manufacturer = \"A\", symbol = \"@pcbc//symbols/Device_C.kicad_sym\", footprint = \"@pcbc//footprints/C_0201.kicad_mod\")",
    )]);
    let lib = pcbc_lang::load_library(&unknown);
    let _ = std::fs::remove_dir_all(&unknown);
    assert_eq!(lib.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(), ["part.footprint"]);
}

/// One file from the standard library and the other from the part directory is no proven pair: `lang.type`.
#[test]
fn a_component_may_not_mix_stdlib_and_local_files() {
    for (sym, fp) in [
        ("\"@pcbc//symbols/Device_C.kicad_sym\"", "\"d.kicad_mod\""),
        ("\"d.kicad_sym\"", "\"@pcbc//footprints/C_0402_1005Metric.kicad_mod\""),
        ("None", "\"@pcbc//footprints/C_0402_1005Metric.kicad_mod\""),
    ] {
        let d = dir(&[
            ("components/x/part.star", &format!("part = Component(name = \"X\", prefix = \"C\", device = \"capacitor\", mpn = \"X\", manufacturer = \"A\", symbol = {sym}, footprint = {fp})")),
            ("components/x/d.kicad_sym", SYM),
            ("components/x/d.kicad_mod", MOD),
        ]);
        let lib = pcbc_lang::load_library(&d);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(
            lib.facts.iter().map(|f| f.code.as_str()).collect::<Vec<_>>(),
            ["lang.type"],
            "{sym} {fp}: {:#?}",
            lib.facts
        );
        assert!(lib.parts.is_empty());
    }
}

/// The library is every `components/**/part.star`, in path order, whatever its directory is called; a part.star that
/// does not evaluate is `part.load` on its file. The corpus's: its ten parts, both J1 lands among them, and its twelve
/// passive entries.
#[test]
fn the_library_loads_every_part_star_under_components() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11");
    let lib = pcbc_lang::load_library(&corpus);
    let keys: Vec<&str> = lib.parts.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys.len(), 22, "{keys:?}");
    assert!(keys.contains(&"components/HRO/TYPE-C-31-M-12-KiCad") && keys.contains(&"components/HRO/TYPE-C-31-M-12"));
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "path order");
    assert_eq!(lib.parts.iter().filter(|p| p.kind == pcbc_model::PartKind::Passive).count(), 12);
    assert!(lib.facts.iter().all(|f| f.severity != Severity::Error), "{:#?}", lib.facts);
    let d = dir(&[
        ("components/a/deep/er/part.star", PART),
        ("components/a/deep/er/d.kicad_sym", SYM),
        ("components/a/deep/er/d.kicad_mod", MOD),
        ("components/b/part.star", "part = Component(\n"),
        ("elsewhere/part.star", PART),
    ]);
    let lib = pcbc_lang::load_library(&d);
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(lib.parts.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["components/a/deep/er"]);
    let f = lib.facts.iter().find(|f| f.code == "part.load").expect("part.load");
    assert_eq!(f.at.as_ref().map(|s| s.file.as_str()), Some("components/b/part.star"));
}

/// The library's reads are the stamp's: a listing that chose a part's only file, and a model appearing.
#[test]
fn the_librarys_listings_and_models_are_read() {
    let fp = r#"(footprint "D" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)) (model "d.step"))"#;
    let d =
        dir(&[("components/d/part.star", PART), ("components/d/d.kicad_sym", SYM), ("components/d/d.kicad_mod", fp)]);
    let one = pcbc_lang::load_library(&d);
    assert!(one.reads.contains_key("components/d/*.kicad_mod"), "{:?}", one.reads.keys());
    assert_eq!(one.parts[0].models_3d[0].found, None);
    std::fs::write(d.join("components/d/d.step"), "solid").unwrap();
    let two = pcbc_lang::load_library(&d);
    assert_eq!(two.parts[0].models_3d[0].found.as_deref(), Some("components/d/d.step"));
    assert_ne!(one.reads, two.reads);
    std::fs::write(d.join("components/d/zz.kicad_mod"), MOD).unwrap();
    let three = pcbc_lang::load_library(&d);
    assert!(three.facts.iter().any(|f| f.code == "part.footprint"), "two lands and none named");
    let _ = std::fs::remove_dir_all(&d);
}
