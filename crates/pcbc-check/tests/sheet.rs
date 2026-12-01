//! Projects on the sheet path (docs/rust-architecture.md §32.17, M2): each states its circuit as KiCad's export would
//! (`pcbc_kicad::circuit::testkit`), its requirements as physics-file text, and its parts as a `components/` library.
//! The twins of check's board.star tests (`src/tests.rs`), then binding, the fitted circuit, resolution, the record
//! and open pins.

use pcbc_kicad::circuit::testkit::{Part, Sheet};
use pcbc_kicad::circuit::Circuit;
use pcbc_model::{Design, Fact, Library, Property, ReqBody, Severity, Source, Stage, Status, SymbolDef};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

const LDO_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "LDO" (symbol "LDO_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin power_in line (at 0 0 0) (name "GND") (number "4"))
    (pin power_out line (at 0 0 0) (name "VOUT") (number "3")))))"#;
const LDO_MOD: &str = r#"(footprint "SOT" (property "LCSC Part" "C1") (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 0 0) (size 0.6 1))
  (pad "3" smd rect (at 1 0) (size 0.6 1)) (pad "4" smd rect (at 0 2) (size 2 1)) (model "ldo.step"))"#;
const LDO_PART: &str =
    r#"part = Component(name = "LDO1", prefix = "U", device = "ic", mpn = "LDO1", manufacturer = "Acme", lcsc = "C1")"#;
const CAP_PART: &str = r#"part = Component(name = "X", prefix = "C", device = "capacitor", mpn = "X", manufacturer = "Samsung", lcsc = "C2", value = "1uF", symbol = "@pcbc//symbols/Device_C.kicad_sym", footprint = "@pcbc//footprints/C_0402_1005Metric.kicad_mod")"#;
const RES_PART: &str = r#"part = Component(name = "RX", prefix = "R", device = "resistor", mpn = "RX", manufacturer = "UniOhm", lcsc = "C3", symbol = "@pcbc//symbols/Device_R.kicad_sym", footprint = "@pcbc//footprints/R_0402_1005Metric.kicad_mod")"#;

/// The library every project carries: the LDO (its 3D model beside it), a 1 uF capacitor and a resistor.
const LIBRARY: &[(&str, &str)] = &[
    ("components/Acme/LDO1/part.star", LDO_PART),
    ("components/Acme/LDO1/ldo.kicad_sym", LDO_SYM),
    ("components/Acme/LDO1/ldo.kicad_mod", LDO_MOD),
    ("components/Acme/LDO1/ldo.step", "3D"),
    ("components/Samsung/X/part.star", CAP_PART),
    ("components/UniOhm/RX/part.star", RES_PART),
];

const HEAD: &str = r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
Board(fab = jlcpcb_2l_1oz)
Ground("GND")
Rail("VIN", nominal = 5, tol_pct = 5, ripple_mv = 100, transient_mv = 100, step_a = 0.1, step_ns = 100, source = "USB 2.0")
Rail("3V3", nominal = 3.3, tol_pct = 3, ripple_mv = 30, transient_mv = 30, step_a = 0.1, step_ns = 100, source = "LDO datasheet")
"#;

/// A project directory: its library loaded, and its files written for the physics file to load.
struct Project {
    dir: PathBuf,
    library: Library,
}

impl Project {
    fn new(extra: &[(&str, &str)]) -> Project {
        let dir = std::env::temp_dir().join(format!(
            "pcbc-sheet-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut files: Vec<(&str, &str)> = LIBRARY.to_vec();
        for (name, text) in extra {
            files.retain(|(n, _)| n != name);
            files.push((name, text));
        }
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        let library = pcbc_lang::load_library(&dir);
        Project { dir, library }
    }

    /// The entry of this `Component(name=)`.
    fn entry(&self, name: &str) -> &pcbc_model::PartDef {
        self.library
            .parts
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no entry {name}: {:#?}", self.library.facts))
    }

    fn symbol(&self, name: &str) -> SymbolDef {
        self.entry(name).symbol.clone().expect("a symbol")
    }

    /// A part as a sheet carries one bound to the entry named `name`: its Footprint field the entry's land, its MPN,
    /// LCSC and Value the entry's.
    fn part(&self, reference: &str, name: &str) -> Part {
        let e = self.entry(name);
        let mut p = Part::new(reference, &self.symbol(name))
            .footprint(&format!("lib:{}", e.footprint.as_ref().unwrap().name))
            .mpn(&e.mpn)
            .value(e.value.as_deref().unwrap_or(&e.mpn));
        if let Some(l) = &e.lcsc {
            p = p.lcsc(l);
        }
        p
    }

    /// The physics file, with the record of `circuit` appended as `spec record` writes it.
    fn physics(&self, text: &str, circuit: &Circuit) -> pcbc_model::Physics {
        let record = pcbc_check::record::text(&pcbc_check::record::of(circuit));
        self.physics_as_written(&format!("{text}\n{record}"))
    }

    fn physics_as_written(&self, text: &str) -> pcbc_model::Physics {
        let path = self.dir.join("board.physics.star");
        std::fs::write(&path, text).unwrap();
        pcbc_lang::load_physics(&path)
    }

    fn check(&self, text: &str, circuit: &Circuit) -> (Design, pcbc_check::Report) {
        pcbc_check::check_project(circuit, &self.physics(text, circuit), &self.library)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The base circuit: U1 the LDO from VIN to 3V3, C1 on 3V3 and C2 on VIN.
fn sheet(p: &Project) -> Sheet {
    Sheet::new()
        .part(p.part("U1", "LDO1"))
        .part(p.part("C1", "X"))
        .part(p.part("C2", "X"))
        .net("VIN", &["U1.1", "C2.1"])
        .net("3V3", &["U1.3", "C1.1"])
        .net("GND", &["U1.2", "U1.4", "C1.2", "C2.2"])
}

/// The base project with `extra` physics lines.
fn run(extra: &str) -> (Design, pcbc_check::Report) {
    let p = Project::new(&[]);
    p.check(&format!("{HEAD}{extra}"), &sheet(&p).build())
}

/// The base circuit with more of it, and `extra` physics lines.
fn run_with(more: impl Fn(&Project, Sheet) -> Sheet, extra: &str) -> pcbc_check::Report {
    let p = Project::new(&[]);
    p.check(&format!("{HEAD}{extra}"), &more(&p, sheet(&p)).build()).1
}

fn codes(r: &pcbc_check::Report) -> Vec<String> {
    r.facts.iter().filter(|f| f.severity != Severity::Note).map(|f| f.code.clone()).collect()
}

fn has(r: &pcbc_check::Report, code: &str) -> bool {
    r.facts.iter().any(|f| f.code == code)
}

fn fact<'a>(r: &'a pcbc_check::Report, code: &str) -> &'a Fact {
    r.facts.iter().find(|f| f.code == code).unwrap_or_else(|| panic!("no {code}: {:#?}", r.facts))
}

/// Two nets DP and DN, each of two pins, joined by R1 and R2.
fn pair_nets(p: &Project, s: Sheet) -> Sheet {
    s.part(p.part("R1", "RX")).part(p.part("R2", "RX")).net("DP", &["R1.1", "R2.1"]).net("DN", &["R1.2", "R2.2"])
}

const DP_DN: &str = "Net(\"DP\", \"DN\", kind = \"signal\")\n";

// ---- the twins of src/tests.rs ---------------------------------------------------------------------------------

#[test]
fn a_complete_project_is_ok_and_every_requirement_has_a_verdict() {
    let (_, r) = run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"load\")\n");
    assert!(r.ok, "{:#?}", r.facts);
    assert!(r.facts.iter().all(|f| f.severity == Severity::Note), "{:#?}", r.facts);
    let props: Vec<&str> =
        r.verdicts.iter().filter(|v| v.req.starts_with("Path(")).map(|v| v.property.as_str()).collect();
    assert_eq!(props, ["topology", "current"]);
    assert!(r.verdicts.iter().all(|v| v.status == Status::NotChecked && v.stage != Stage::Spec));
}

#[test]
fn a_current_with_no_temperature_rise_is_an_error_on_its_line() {
    let (_, r) = run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, source = \"load\")\n");
    let f = fact(&r, "path.no_temp_rise");
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("board.physics.star", 6)));
    assert_eq!(f.numbers["amps"].value, 0.3);
    let v = r.verdicts.iter().find(|v| v.property == Property::Current).unwrap();
    assert_eq!(v.stage, Stage::Spec, "the verdict names the missing input");
}

#[test]
fn current_on_a_net_is_refused_naming_where_it_lives() {
    let (_, r) = run("Net(\"X\", kind = \"signal\", amps = 1)\n");
    assert!(fact(&r, "lang.keyword_elsewhere").message.contains("Path"));
}

#[test]
fn a_station_off_the_paths_net_is_an_error() {
    let (_, r) = run("Path(\"3V3\", \"U1.VIN\", \"C1.1\")\n");
    let f = fact(&r, "spec.pad_net");
    assert_eq!(f.message, "Path(3V3:U1.VIN>C1.1): station U1.VIN is pin VIN on net VIN, not on 3V3");
    assert_eq!(f.req.as_deref(), Some("Path(3V3:U1.VIN>C1.1)"));
}

#[test]
fn a_pad_number_resolves_to_its_pin() {
    let (_, r) = run("Path(\"3V3\", \"U1.3\", \"C1.1\")\nPlane(\"GND\", \"B.Cu\")\nThermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    let errors: Vec<&str> = r.facts.iter().filter(|f| f.severity == Severity::Error).map(|f| f.code.as_str()).collect();
    assert!(errors.is_empty(), "U1.3 and U1.4 resolve: {errors:?}");
}

#[test]
fn a_thermal_on_a_pin_of_several_pads_is_refused() {
    let (_, r) = run("Thermal(\"U1.GND\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    assert!(has(&r, "thermal.pin_of_many_pads"));
}

/// A Pair with no gap_mm= takes the fab profile's published row at its impedance: none on two layers (an error), the
/// 90 ohm row on JLC04161H-7628 (a note), and none at 85 ohm there.
#[test]
fn a_pair_with_no_gap_takes_the_profiles_row_or_is_refused() {
    let pair = format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, z_tol_pct = 15, skew_ps = 10, uncoupled_mm = 1, source = \"x\")\n");
    let two = run_with(pair_nets, &pair);
    let f = fact(&two, "pair.no_gap");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.contains("publishes no 90 ohm differential row"), "{}", f.message);
    let p = Project::new(&[]);
    let four = |pair: &str| {
        p.check(&format!("{}{pair}", HEAD.replace("jlcpcb_2l_1oz", "jlcpcb_4l_1oz")), &pair_nets(&p, sheet(&p)).build())
            .1
    };
    let r = four(&pair);
    assert!(!has(&r, "pair.no_gap"), "{:#?}", r.facts);
    let n = fact(&r, "pair.gap_from_row");
    assert_eq!(n.severity, Severity::Note);
    assert!(n.message.contains("width 0.2332 mm at gap 0.15 mm"), "{}", n.message);
    assert!(has(&four(&pair.replace("z_diff_ohm = 90", "z_diff_ohm = 85")), "pair.no_gap"));
}

#[test]
fn em_layers_name_copper_within_layers_and_need_an_impedance() {
    let dp = format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, z_tol_pct = 15, gap_mm = 0.15, skew_ps = 10, uncoupled_mm = 1, source = \"x\", ");
    assert!(has(
        &run_with(pair_nets, &format!("{dp}layers = [\"F.Cu\"], em_layers = [\"B.Cu\"])\n")),
        "impedance.em_outside_layers"
    ));
    assert!(has(&run_with(pair_nets, &format!("{dp}em_layers = [\"In7.Cu\"])\n")), "spec.layer"));
    let within = run_with(pair_nets, &format!("{dp}layers = [\"F.Cu\", \"B.Cu\"], em_layers = [\"B.Cu\"])\n"));
    assert!(within.ok, "{:#?}", within.facts);
    assert!(has(
        &run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", em_layers = [\"B.Cu\"])\n").1,
        "impedance.em_without_impedance"
    ));
}

/// One property written twice with two values on one subject conflicts. A net is stated once, so the physics file's
/// case is two statements of one Pair.
#[test]
fn one_property_written_twice_with_two_values_conflicts() {
    let r = run_with(pair_nets, &format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, source = \"x\")\nPair(\"DP\", \"DN\", z_diff_ohm = 85, source = \"y\")\n"));
    assert_eq!(fact(&r, "spec.conflict").related.len(), 1);
}

#[test]
fn a_library_dict_splices_cited_numbers_and_two_lines_on_one_pair_are_one_requirement() {
    let extra = format!("load(\"@pcbc//std/usb.star\", \"usb2_hs\")\n{DP_DN}Pair(\"DP\", \"DN\", **usb2_hs)\nPair(\"DP\", \"DN\", gap_mm = 0.15, skew_ps = 10, source = \"board\")\n");
    let p = Project::new(&[]);
    let circuit = pair_nets(&p, sheet(&p)).build();
    let (d, r) = p.check(&format!("{HEAD}{extra}"), &circuit);
    let pair = d.spec.iter().find(|r| r.id == "Pair(DP/DN)").unwrap();
    let ReqBody::Pair { z_diff_ohm, .. } = &pair.body else { panic!() };
    assert!(
        matches!(&z_diff_ohm.as_ref().unwrap().source, Source::Written { cite: Some(c) } if c.contains("Universal Serial Bus"))
    );
    for gone in ["pair.no_skew", "pair.no_gap", "pair.no_impedance", "timing.twice"] {
        assert!(!has(&r, gone), "{gone}: {:?}", codes(&r));
    }
    let props: Vec<&str> = r.verdicts.iter().filter(|v| v.req == "Pair(DP/DN)").map(|v| v.property.as_str()).collect();
    assert_eq!(props, ["impedance", "skew", "uncoupled"], "one requirement");
    let skew = r.verdicts.iter().find(|v| v.req == "Pair(DP/DN)" && v.property == Property::Skew).unwrap();
    assert_eq!(skew.affects.len(), 2, "both lines bear on it");
    assert!(has(
        &run_with(pair_nets, &format!("{DP_DN}Pair(\"DP\", \"DN\", standard = {{}})\n")),
        "lang.keyword_elsewhere"
    ));
}

#[test]
fn a_kindless_pair_gets_no_impedance() {
    assert!(has(&run_with(pair_nets, &format!("{DP_DN}Pair(\"DP\", \"DN\")\n")), "pair.no_impedance"));
}

#[test]
fn a_statement_in_a_helper_names_its_line_and_the_call_that_ran_it() {
    let p = Project::new(&[("helpers.star", "def feed(net, a, b):\n    Path(net, a, b, amps = 0.1)\n")]);
    let (d, r) = p.check(
        &format!("{HEAD}load(\"helpers.star\", \"feed\")\nfeed(\"3V3\", \"U1.VOUT\", \"C1.1\")\n"),
        &sheet(&p).build(),
    );
    let f = fact(&r, "path.no_temp_rise");
    assert_eq!(f.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("helpers.star", 2)));
    assert_eq!(f.trace.iter().map(|s| (s.file.as_str(), s.line)).collect::<Vec<_>>(), [("board.physics.star", 7)]);
    assert!(d.reads.contains_key("helpers.star") && d.reads.contains_key("components/Acme/LDO1/ldo.kicad_sym"));
    assert!(d.reads.contains_key("@pcbc//fab/jlcpcb.star"));
}

/// A statement at a helper's top level stops the file; the report is that fact alone, since what a stopped file has
/// not reached is not missing.
#[test]
fn a_statement_at_a_helpers_top_level_is_refused() {
    let p = Project::new(&[("helpers.star", "x = 1\nNet(\"3V3\", kind = \"signal\", volts = 3.3)\n")]);
    let (_, r) = p.check(&format!("{HEAD}load(\"helpers.star\", \"x\")\n"), &sheet(&p).build());
    let errors: Vec<&Fact> = r.facts.iter().filter(|f| f.severity != Severity::Note).collect();
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].code, "load.eval");
    assert!(errors[0].message.contains("top level of a loaded file"), "{}", errors[0].message);
}

#[test]
fn a_symbol_pin_with_no_pad_fails_when_the_part_loads() {
    let bad = LDO_MOD.replace("(pad \"4\" smd rect (at 0 2) (size 2 1))", "");
    let p = Project::new(&[("components/Acme/LDO1/ldo.kicad_mod", &bad)]);
    let f = p.library.facts.iter().find(|f| f.code == "part.pin_without_pad").expect("fact");
    assert!(f.message.contains("GND (pad 4)"), "{}", f.message);
    assert_eq!(f.at.as_ref().map(|s| s.file.as_str()), Some("components/Acme/LDO1/part.star"));
}

#[test]
fn a_board_with_no_board_statement_fails() {
    let p = Project::new(&[]);
    let (_, r) = p.check(&HEAD.replace("Board(fab = jlcpcb_2l_1oz)\n", ""), &sheet(&p).build());
    assert!(has(&r, "board.missing"));
    let (_, owed) = p.check(&HEAD.replace("Board(fab = jlcpcb_2l_1oz)", "Board(fab = GAP)"), &sheet(&p).build());
    assert!(has(&owed, "spec.gap") && !has(&owed, "board.missing"), "an owed fab is its own fact: {:?}", codes(&owed));
}

#[test]
fn a_syntax_error_is_the_only_fact() {
    let p = Project::new(&[]);
    let r = pcbc_check::check_project(&sheet(&p).build(), &p.physics_as_written("Board(\n"), &p.library).1;
    let errors: Vec<&str> = r.facts.iter().filter(|f| f.severity != Severity::Note).map(|f| f.code.as_str()).collect();
    assert_eq!(errors, ["load.syntax"]);
}

/// No built-in safety gate: a 120 V rail needs no environment unless an Isolation says so. A rail's peak is above its
/// top, and its nominal is required.
#[test]
fn a_supplys_voltage_is_its_rails_and_no_safety_gate_stands_in_for_physics() {
    let hv = |p: &Project, s: Sheet| {
        s.part(p.part("C8", "X")).part(p.part("C9", "X")).net("HV", &["C8.1", "C9.1"]).net("GND", &["C8.2", "C9.2"])
    };
    let r = run_with(hv, "Rail(\"HV\", nominal = 120, tol_pct = 10, source = \"mains\")\n");
    assert!(r.ok, "{:#?}", r.facts);
    let p = Project::new(&[]);
    let peak = p
        .check(
            &HEAD.replace("tol_pct = 5, ripple_mv = 100", "tol_pct = 5, peak = 5.1, ripple_mv = 100"),
            &sheet(&p).build(),
        )
        .1;
    assert!(has(&peak, "rail.peak_low"));
    let none = p.check(&HEAD.replace("nominal = 5, ", ""), &sheet(&p).build()).1;
    assert!(
        has(&none, "lang.missing_argument") && !has(&none, "net.unstated"),
        "nominal= is required: {:?}",
        codes(&none)
    );
}

#[test]
fn a_plane_on_a_layer_the_fab_has_not_is_an_error() {
    assert!(has(&run("Plane(\"GND\", \"In1.Cu\")\n").1, "plane.layer"));
}

#[test]
fn two_grounds_tied_by_one_two_pin_part_pass_and_untied_grounds_are_noted() {
    let tied = |p: &Project, s: Sheet| {
        s.part(p.part("R9", "RX").value("0R"))
            .part(p.part("C9", "X"))
            .net("GND", &["R9.1"])
            .net("AGND", &["R9.2", "C9.1"])
            .net("3V3", &["C9.2"])
    };
    let r = run_with(tied, "Ground(\"AGND\")\nBridge(\"GND\", \"AGND\", at = \"R9\")\n");
    assert!(
        r.ok && !r.facts.iter().any(|f| f.code.starts_with("bridge") || f.code == "grounds.untied"),
        "{:#?}",
        r.facts
    );
    let untied = |p: &Project, s: Sheet| s.part(p.part("C9", "X")).net("AGND", &["C9.1"]).net("3V3", &["C9.2"]);
    assert!(has(&run_with(untied, "Ground(\"AGND\")\n"), "grounds.untied"));
}

#[test]
fn every_jlcpcb_profile_loads_with_its_stack() {
    let p = Project::new(&[]);
    for (name, layers) in [
        ("jlcpcb_2l_1oz", 2),
        ("jlcpcb_2l_2oz", 2),
        ("jlcpcb_4l_1oz", 4),
        ("jlcpcb_4l_1oz_3313", 4),
        ("jlcpcb_4l_1oz_2116", 4),
        ("jlcpcb_4l_1oz_1080", 4),
        ("jlcpcb_4l_2oz", 4),
        ("jlcpcb_4l_2oz_3313", 4),
    ] {
        let physics =
            p.physics_as_written(&format!("load(\"@pcbc//fab/jlcpcb.star\", \"{name}\")\nBoard(fab = {name})\n"));
        let fab = &physics.board.as_ref().unwrap_or_else(|| panic!("{name}: {:#?}", physics.facts)).fab;
        assert_eq!(fab.layer_count(), layers, "{name}");
        assert!(matches!(&fab.limits.track_min.source, Source::Fab { cite, .. } if !cite.is_empty()));
    }
}

#[test]
fn two_paths_on_one_link_conflict() {
    assert!(has(
        &run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\")\nPath(\"3V3\", \"C1.1\", \"U1.VOUT\")\n").1,
        "path.link_twice"
    ));
}

#[test]
fn a_sense_path_on_a_poured_net_is_not_kelvin() {
    assert!(has(
        &run("Plane(\"3V3\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True)\n").1,
        "path.sense_on_plane"
    ));
    assert!(has(&run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True)\n").1, "path.sense_every_pad"));
}

#[test]
fn a_loop_closes_through_two_parts_and_two_nets() {
    let ok = run("Loop(\"C1.1\", \"U1.VOUT\", \"U1.2\", \"C1.2\", max_nh = 2, source = \"x\")\n").1;
    assert!(ok.ok, "{:#?}", ok.facts);
    assert!(has(&run("Loop(\"C1.1\", \"U1.VIN\", \"U1.2\", max_nh = 2, source = \"x\")\n").1, "loop.step"));
    assert!(has(
        &run("Loop(\"C1.1\", \"U1.VOUT\", \"U1.2\", \"C1.2\")\nLoop(\"U1.VOUT\", \"U1.2\", \"C1.2\", \"C1.1\")\n").1,
        "loop.twice"
    ));
}

#[test]
fn an_under_names_one_region_and_declared_routes() {
    let body = "body = [(-1, -1), (1, -1), (1, 1), (-1, 1)]";
    let ok = run(&format!("Loop(\"C1.1\", \"U1.VOUT\", \"U1.2\", \"C1.2\", max_nh = 2, source = \"x\")\nUnder(\"U1\", nets = [\"3V3\"], routes = [\"C1.1>U1.VOUT>U1.2>C1.2\"], {body}, source = \"x\")\nUnder(\"U1\", region = [(0, 0), (1, 0), (1, 1)], source = \"x\")\n")).1;
    assert!(ok.ok, "{:#?}", ok.facts);
    let unders: Vec<&str> =
        ok.verdicts.iter().filter(|v| v.property == Property::Under).map(|v| v.req.as_str()).collect();
    assert_eq!(unders, ["Under(U1)", "Under(U1)#2"]);
    assert!(has(
        &run(&format!("Under(\"U1\", {body}, region = [(0, 0), (1, 0), (1, 1)], source = \"x\")\n")).1,
        "under.two_regions"
    ));
    assert!(has(
        &run(&format!("Under(\"U1\", routes = [\"C1.1>U1.VOUT>U1.2>C1.2\"], {body}, source = \"x\")\n")).1,
        "under.route"
    ));
    assert!(has(&run("Under(\"U1\", nets = [\"3V3\"], source = \"x\")\n").1, "under.no_body"));
    let part = run(&format!("Under(\"U9\", {body}, source = \"x\")\n")).1;
    assert_eq!(fact(&part, "spec.unknown_part").message, "Under(U9): U9 is no part of the sheet");
}

#[test]
fn a_thermal_states_its_watts_and_one_limit() {
    for land in [
        "Thermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n",
        "Thermal(\"C1.2\", watts = 0.1, rise_c = 20, source = \"x\")\n",
    ] {
        let r = run(land).1;
        assert!(r.ok, "{:#?}", r.facts);
        assert_eq!(r.verdicts.iter().find(|v| v.property == Property::Thermal).unwrap().stage, Stage::Verify);
    }
    let none = run("Thermal(\"U1.4\", watts = 0.5, source = \"x\")\n").1;
    assert_eq!(fact(&none, "thermal.no_rise").severity, Severity::Warning);
    assert!(has(
        &run("Thermal(\"U1.4\", watts = 0.5, rise_c = 20, tj_max_c = 125, source = \"x\")\n").1,
        "thermal.two_limits"
    ));
    assert!(has(&run("Thermal(\"U1.4\", watts = 0.5, tj_max_c = 125, source = \"x\")\n").1, "thermal.no_ambient"));
    let p = Project::new(&[]);
    let with = |ambient: f64| {
        let head = HEAD.replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("Board(fab = jlcpcb_2l_1oz, ambient_c = {ambient}, source = \"enclosure\")"),
        );
        p.check(&format!("{head}Thermal(\"U1.4\", watts = 0.5, tj_max_c = 125, source = \"x\")\n"), &sheet(&p).build())
            .1
    };
    assert!(with(40.0).ok, "{:#?}", with(40.0).facts);
    assert!(has(&with(130.0), "thermal.tj_under_ambient"));
}

#[test]
fn any_two_nets_are_a_pair_whatever_their_names() {
    let r = run_with(pair_nets, &format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, source = \"x\")\n"));
    assert!(!codes(&r).iter().any(|c| c.contains("kicad")), "{:?}", codes(&r));
}

#[test]
fn a_pair_member_with_three_pads_needs_one_path() {
    let three = |p: &Project, s: Sheet| {
        s.part(p.part("R1", "RX"))
            .part(p.part("R2", "RX"))
            .part(p.part("R3", "RX"))
            .net("DP", &["R1.1", "R2.1", "R3.1"])
            .net("DN", &["R1.2", "R2.2"])
            .net("GND", &["R3.2"])
    };
    let r = run_with(three, &format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, source = \"x\")\n"));
    let f: Vec<&Fact> = r.facts.iter().filter(|f| f.code == "timing.member_path").collect();
    assert_eq!(f.len(), 1, "only DP has three pads: {f:#?}");
    assert!(f[0].message.contains("DP has 3 pads"));
}

#[test]
fn overlapping_pads_and_a_pad_with_two_pins_fail_when_the_part_loads() {
    let sym = LDO_SYM.replace("(name \"VOUT\") (number \"3\")", "(name \"VOUT\") (number \"1\")");
    let land = LDO_MOD.replace("(pad \"2\" smd rect (at 0 0)", "(pad \"2\" smd rect (at -0.8 0)");
    let p =
        Project::new(&[("components/Acme/LDO1/ldo.kicad_sym", &sym), ("components/Acme/LDO1/ldo.kicad_mod", &land)]);
    let c: Vec<&str> = p.library.facts.iter().map(|f| f.code.as_str()).collect();
    assert!(c.contains(&"part.pad_two_pins") && c.contains(&"part.pads_touch"), "{c:?}");
}

#[test]
fn a_physics_file_may_loop_and_format_and_has_no_print() {
    let looped = run("for n in [\"VIN\", \"3V3\"]:\n    Path(n, \"U1.%s\" % (\"VIN\" if n == \"VIN\" else \"VOUT\"), \"C%d.1\" % (2 if n == \"VIN\" else 1))\n").1;
    assert!(looped.ok, "{:#?}", looped.facts);
    assert_eq!(looped.verdicts.iter().filter(|v| v.property == Property::Topology).count(), 2);
    let printed = run("print(1)\n").1;
    assert_eq!(codes(&printed), ["load.eval"], "a physics file writes nothing to stdout, where the JSON goes");
}

#[test]
fn a_signal_nets_voltage_is_not_checks_to_require() {
    let s = |p: &Project, s: Sheet| {
        s.part(p.part("C8", "X")).part(p.part("C9", "X")).net("S", &["C8.1", "C9.1"]).net("GND", &["C8.2", "C9.2"])
    };
    let r = run_with(s, "Net(\"S\", kind = \"signal\")\n");
    assert!(r.ok && codes(&r).is_empty(), "{:#?}", r.facts);
}

#[test]
fn a_source_is_text_and_every_number_is_source_checked() {
    let p = Project::new(&[]);
    let empty = p.check(&HEAD.replace("source = \"USB 2.0\"", "source = \" \""), &sheet(&p).build()).1;
    assert!(has(&empty, "lang.type"), "an empty source= is refused");
    let r = run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", vias_max = 3)\n").1;
    assert_eq!(fact(&r, "spec.no_source").items, ["vias_max"]);
    assert!(has(
        &run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", vias = False, vias_max = 3, source = \"x\")\n").1,
        "path.vias_conflict"
    ));
}

#[test]
fn board_environment_numbers_carry_a_source() {
    let p = Project::new(&[]);
    let with = |extra: &str| {
        let text = HEAD.replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("Board(fab = jlcpcb_2l_1oz, ambient_c = -20, altitude_m = 3000{extra})"),
        );
        p.check(&text, &sheet(&p).build())
    };
    let (d, r) = with("");
    assert_eq!(fact(&r, "board.no_source").items, ["ambient_c", "altitude_m"]);
    assert_eq!(d.board.unwrap().environment.ambient_c.unwrap().value, -20.0, "a freezer is a valid environment");
    assert!(!has(&with(", source = \"enclosure spec rev B\"").1, "board.no_source"));
    let bad = p
        .check(
            &HEAD.replace(
                "Board(fab = jlcpcb_2l_1oz)",
                "Board(fab = jlcpcb_2l_1oz, pollution_degree = 0, overvoltage_category = 9)",
            ),
            &sheet(&p).build(),
        )
        .1;
    assert!(has(&bad, "lang.type") && !has(&bad, "board.missing"), "{:?}", codes(&bad));
}

#[test]
fn isolation_takes_peak_and_rms_apart() {
    assert!(has(
        &run("Isolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, insulation = \"basic\", source = \"x\")\n").1,
        "lang.missing_argument"
    ));
    let both = run("Isolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, volts_rms = 283, insulation = \"basic\", source = \"x\")\n").1;
    let iso: Vec<Property> =
        both.verdicts.iter().filter(|v| v.req.starts_with("Isolation")).map(|v| v.property).collect();
    // Its clearance and creepage are KiCad DRC's (§37.18): its one verdict is the statement's.
    assert_eq!(iso, [Property::Statement]);
    let p = Project::new(&[]);
    let env = format!("{HEAD}Isolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, volts_rms = 283, insulation = \"basic\", source = \"x\")\n")
        .replace("Board(fab = jlcpcb_2l_1oz)", "Board(fab = jlcpcb_2l_1oz, pollution_degree = 2, overvoltage_category = 2, source = \"x\")");
    let r = p.check(&env, &sheet(&p).build()).1;
    let iso: Vec<_> = r.verdicts.iter().filter(|v| v.req.starts_with("Isolation")).collect();
    assert_eq!(iso.len(), 1, "{:#?}", r.facts);
    assert_eq!((iso[0].property, iso[0].stage), (Property::Statement, Stage::Spec));
    assert!(
        iso[0].reason.contains("its clearance and creepage are KiCad DRC's") && iso[0].reason.contains("does not derive an Isolation's spacing yet"),
        "{}",
        iso[0].reason
    );
}

#[test]
fn ranges_and_vocabularies_are_checked() {
    let p = Project::new(&[]);
    let big = p.check(&HEAD.replace("tol_pct = 5,", "tol_pct = 500,"), &sheet(&p).build()).1;
    assert!(has(&big, "lang.type"));
    assert!(has(&run("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", vias_max = 4294967296)\n").1, "lang.type"));
    let neg = |p: &Project, s: Sheet| {
        s.part(p.part("C8", "X")).part(p.part("C9", "X")).net("VNEG", &["C8.1", "C9.1"]).net("GND", &["C8.2", "C9.2"])
    };
    assert!(
        !has(&run_with(neg, "Rail(\"VNEG\", nominal = -12, tol_pct = 5, source = \"op-amp rail\")\n"), "lang.type"),
        "a negative rail is a voltage"
    );
}

const FAB: &str = r#"
F = Fab(name = "acme_2l", manufacturer = "ACME", source = "acme caps", stack = [Copper("F.Cu", 0.035), Dielectric("core", 1.5, dk = DK, source = "Isola 370HR datasheet"), Copper("B.Cu", 0.035)],
    track_min_mm = 0.1, clearance_min_mm = 0.1, pad_track_clearance_mm = 0.1, smd_pad_clearance_mm = 0.15,
    via_drill_min_mm = 0.15, via_diameter_min_mm = 0.25, via_annular_min_mm = 0.05, pth_annular_min_mm = 0.18,
    via_hole_clearance_mm = 0.2, pth_hole_clearance_mm = 0.28, via_hole_to_hole_mm = 0.2, pad_hole_to_hole_mm = 0.45,
    edge_clearance_mm = 0.2, mask_bridge_min_mm = 0.1, pour_min_mm = 0.1, silk_text_mm = 1, silk_line_mm = 0.15,
    silk_clearance_mm = 0.15, silk_stroke_ratio = 0.16, outline_tolerance_mm = 0.2, via_plating_mm = 0.018, npth_hole_clearance_mm = 0.2, via_drill_mm = 0.3, via_diameter_mm = 0.5, width_standard = "max",
    EXTRA)
"#;

#[test]
fn a_fab_profile_is_checked_key_by_key() {
    let p = Project::new(&[]);
    let fab = |dk: &str, extra: &str, board: &str, rest: &str| {
        let head = HEAD.replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("{}{board}", FAB.replace("DK", dk).replace("EXTRA", extra)),
        );
        p.check(&format!("{head}{rest}"), &sheet(&p).build())
    };
    let b = |dk: &str, extra: &str| fab(dk, extra, "Board(fab = F)", "").1;
    let (ok, _) = fab("4.5", "", "Board(fab = F)", "");
    let profile = &ok.board.as_ref().unwrap().fab;
    let pcbc_model::StackItem::Dielectric { dk, .. } = &profile.stack[1] else { panic!() };
    assert!(matches!(&dk.source, Source::Fab { cite, .. } if cite == "Isola 370HR datasheet"));
    assert!(profile.z_bias_se.is_none(), "no calibration is none, not 1.0");
    assert_eq!(codes(&b("0.5", "")), ["lang.type"], "dk below 1 is not physical");
    assert_eq!(
        codes(&b("4.5", "assembly = {\"service\": \"ACME\", \"require_lcsc\": True, \"source\": \"x\"}")),
        ["lang.unknown_keyword"]
    );
    assert_eq!(codes(&b("4.5", "assembly = {\"service\": \"ACME\", \"source\": \"x\"}")), ["lang.missing_argument"]);
    assert_eq!(codes(&b("4.5", "via_fill = \"not offered\"")), ["lang.type"], "via_fill is an IPC-4761 type");
    assert_eq!(codes(&b("4.5", "rows = [{\"structure\": \"diff\", \"z_ohm\": 90, \"width_mm\": 0.2, \"ref_h_mm\": 0.2, \"source\": \"x\"}]")), ["fab.row"]);
    assert_eq!(
        codes(&b("4.5", "rows = [{\"structure\": \"se\", \"z_ohm\": 50, \"width_mm\": 0.2, \"source\": \"x\"}]")),
        ["lang.missing_argument"]
    );
    let filled = fab(
        "4.5",
        "via_fill = \"VII\", cite = {\"via_fill\": \"acme order form\"}",
        "Board(fab = F)",
        "Plane(\"GND\", \"B.Cu\")\nThermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n",
    )
    .1;
    assert!(filled.ok, "{:#?}", filled.facts);
    let small = p.physics_as_written(&format!(
        "{}Board(fab = F)\n",
        FAB.replace("DK", "4.5")
            .replace("via_drill_mm = 0.3, via_diameter_mm = 0.5", "via_drill_mm = 0.1, via_diameter_mm = 0.5")
            .replace("EXTRA", "")
    ));
    assert!(small.facts.iter().any(|f| f.code == "fab.via"), "{:#?}", small.facts);
    let (own, r) = fab("4.5", "", "Board(fab = F, width_standard = \"ipc2221\", source = \"owner, 2026-10-28\")", "");
    assert_eq!(own.board.as_ref().unwrap().fab.width_standard, pcbc_model::WidthStandard::Ipc2221);
    assert!(!has(&r, "board.no_source"));
    let r = fab("4.5", "", "Board(fab = F, width_standard = \"ipc2221\")", "").1;
    assert_eq!(fact(&r, "board.no_source").items, ["width_standard"]);
}

#[test]
fn a_single_ended_impedance_needs_its_band() {
    let r = run("Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", z_se_ohm = 50, reference = \"GND\", source = \"x\")\n").1;
    assert!(has(&r, "path.no_tolerance"));
    let v = r.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Spec);
    let ok = run("Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", z_se_ohm = 50, z_tol_pct = 10, reference = \"GND\", source = \"x\")\n").1;
    assert!(ok.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap().reason.contains("uncalibrated"));
    let unpoured = run(
        "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", z_se_ohm = 50, z_tol_pct = 10, reference = \"GND\", source = \"x\")\n",
    )
    .1;
    assert!(has(&unpoured, "spec.reference"), "{:?}", codes(&unpoured));
}

#[test]
fn a_complete_pair_is_judged_at_verify_whatever_its_names() {
    let r = run_with(pair_nets, &format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.2, skew_ps = 5, uncoupled_mm = 2, source = \"x\")\n"));
    let stage = |p: Property| r.verdicts.iter().find(|v| v.property == p).unwrap().stage;
    assert_eq!(
        (stage(Property::Impedance), stage(Property::Skew), stage(Property::Uncoupled)),
        (Stage::Verify, Stage::Verify, Stage::Verify)
    );
}

#[test]
fn a_pin_of_several_pads_is_a_middle_station() {
    let mid = run("Path(\"GND\", \"C1.2\", \"U1.GND\", \"C2.2\")\n").1;
    assert!(!codes(&mid).iter().any(|c| c.starts_with("path.") || c.starts_with("spec.")), "{:?}", codes(&mid));
    let amps = run("Path(\"GND\", \"C1.2\", \"U1.GND\", \"C2.2\", amps = 1, temp_rise_c = 10, source = \"x\")\n").1;
    assert!(has(&amps, "path.mid_station_pads"), "{:?}", codes(&amps));
}

#[test]
fn a_path_on_a_pair_or_bus_member_names_stations_only() {
    let two = |p: &Project, s: Sheet| {
        s.part(p.part("R1", "RX")).part(p.part("R2", "RX")).net("DP", &["R1.1", "R2.1"]).net("DN", &["R1.2", "R2.2"])
    };
    assert!(has(&run_with(two, &format!("{DP_DN}Pair(\"DP\", \"DN\", z_diff_ohm = 90, length_mm = 50, source = \"x\")\nPath(\"DP\", \"R1.1\", \"R2.1\", length_mm = 10, source = \"x\")\n")), "path.pair_member_field"));
    assert!(has(&run_with(two, &format!("{DP_DN}Bus(\"DP\", \"DN\", skew_ps = 10, source = \"x\")\nPath(\"DP\", \"R1.1\", \"R2.1\", length_mm = 10, source = \"x\")\n")), "path.bus_member_length"));
}

#[test]
fn the_python_path_refusals_hold() {
    let c3 = |p: &Project, s: Sheet| s.part(p.part("C3", "X")).net("3V3", &["C3.1"]).net("GND", &["C3.2"]);
    let t = |extra: &str, code: &str| {
        let r = run_with(c3, extra);
        assert!(has(&r, code), "{code} for {extra}: {:?}", codes(&r));
    };
    t("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, source = \"x\")\nPath(\"3V3\", \"C1.1\", \"C3.1\", amps = 2, temp_rise_c = 10, source = \"x\")\n", "path.balance");
    t("Path(\"3V3\", \"U1.VOUT\", \"C1.1\")\nPath(\"3V3\", \"C1.1\", \"C3.1\")\nPath(\"3V3\", \"C3.1\", \"U1.VOUT\")\n", "path.cycle");
    t("Path(\"3V3\", \"C1.1\", \"U1.VOUT\", sense = True)\n", "path.sense_backwards");
    t(
        "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True, amps = 1, temp_rise_c = 10, source = \"x\")\n",
        "path.sense_amps",
    );
    t("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", temp_rise_c = 10, source = \"x\")\n", "path.rise_no_amps");
    t(
        "Plane(\"GND\", \"B.Cu\")\nPath(\"GND\", \"U1.2\", \"C1.2\", amps = 1, temp_rise_c = 10, source = \"x\")\n",
        "path.return_path",
    );
    t("Plane(\"3V3\", \"F.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, layers = [\"F.Cu\"], source = \"x\")\n", "path.pour_field");
    t(
        "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = {\"U1.VOUT\": 1}, temp_rise_c = 10, source = \"x\")\n",
        "path.draw_first",
    );
    let fine = run_with(c3, "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True)\nPath(\"3V3\", \"U1.VOUT\", \"C3.1\", amps = 0.5, temp_rise_c = 10, source = \"x\")\n");
    assert!(fine.ok, "{:#?}", fine.facts);
}

const SW_SYM: &str = r#"(kicad_symbol_lib (symbol "SW" (symbol "SW_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2")))))"#;
const SW_MOD: &str =
    r#"(footprint "SW" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)))"#;
const SW_PART: &str = "part = Component(name = \"SW\", prefix = \"SW\", device = \"switch\", mpn = \"S\", manufacturer = \"A\", lcsc = \"C5\", symmetric = [180])";

/// The library's own entries are proven on the sheet path, every one the library loads, placed or not.
#[test]
fn symmetric_is_refused_where_a_turn_moves_a_pin_onto_another() {
    let p = Project::new(&[
        ("components/A/S/part.star", SW_PART),
        ("components/A/S/sw.kicad_sym", SW_SYM),
        ("components/A/S/sw.kicad_mod", SW_MOD),
    ]);
    let r = p.check(HEAD, &sheet(&p).build()).1;
    let f = fact(&r, "part.symmetric");
    assert!(f.message.contains("pin VIN (pad 1, power_in) lands on pin GND (pad 2, power_in)"), "{}", f.message);
    let plain = SW_SYM
        .replace("power_in line (at 0 0 0) (name \"VIN\")", "passive line (at 0 0 0) (name \"1\")")
        .replace("power_in line (at 0 0 0) (name \"GND\")", "passive line (at 0 0 0) (name \"2\")");
    let p = Project::new(&[
        ("components/A/S/part.star", SW_PART),
        ("components/A/S/sw.kicad_sym", &plain),
        ("components/A/S/sw.kicad_mod", SW_MOD),
    ]);
    assert!(!has(&p.check(HEAD, &sheet(&p).build()).1, "part.symmetric"));
}

/// A generic passive is its entry on KiCad's vendored land: its pads are the land's, its Value the sheet's read as a
/// quantity, and an entry with no LCSC number is a note when the fab's assembly needs one.
#[test]
fn a_generic_passive_is_its_entry_on_kicads_land() {
    let (d, r) = run("");
    let c1 = d.part(&d.instance("C1").unwrap().part).unwrap();
    assert_eq!((c1.kind, c1.pads.len()), (pcbc_model::PartKind::Passive, 2));
    assert!(c1.pads.iter().all(|p| p.size.0 > 0.0 && p.size.1 > 0.0 && p.at != (0.0, 0.0)), "{:?}", c1.pads);
    assert!(d.reads.contains_key("@pcbc//footprints/C_0402_1005Metric.kicad_mod"));
    assert_eq!(d.instance("C1").unwrap().quantity.as_ref().unwrap().value, 1e-6);
    assert!(!r.facts.iter().any(|f| f.code == "part.no_3d"), "KiCad's model is outside the proof");
    let p = Project::new(&[("components/Samsung/X/part.star", &CAP_PART.replace(", lcsc = \"C2\"", ""))]);
    let s = Sheet::new()
        .part(Part::new("U1", &p.symbol("LDO1")).footprint("lib:SOT").mpn("LDO1").lcsc("C1"))
        .part(p.part("C1", "X"))
        .net("VIN", &["U1.1"])
        .net("3V3", &["U1.3", "C1.1"])
        .net("GND", &["U1.2", "U1.4", "C1.2"]);
    let r = p.check(HEAD, &s.build()).1;
    assert_eq!(fact(&r, "part.lcsc").severity, Severity::Note);
}

#[test]
fn a_pin_name_that_is_another_pins_pad_is_ambiguous() {
    let cross = r#"(kicad_symbol_lib (symbol "X" (symbol "X_1_1"
    (pin passive line (at 0 0 0) (name "1") (number "2"))
    (pin passive line (at 0 0 0) (name "2") (number "1")))))"#;
    let part = "part = Component(name = \"XJ\", prefix = \"J\", device = \"connector\", mpn = \"XJ\", manufacturer = \"A\", lcsc = \"C5\")";
    let p = Project::new(&[
        ("components/A/X/part.star", part),
        ("components/A/X/x.kicad_sym", cross),
        ("components/A/X/x.kicad_mod", SW_MOD),
    ]);
    let s = sheet(&p).part(p.part("J1", "XJ")).net("3V3", &["J1.2"]).net("GND", &["J1.1"]);
    let r = p.check(&format!("{HEAD}Path(\"3V3\", \"J1.1\", \"C1.1\")\n"), &s.build()).1;
    let f = fact(&r, "spec.ambiguous_pin");
    assert!(f.message.contains("J1.1: 1 is the name of pin 2 and the number of pin 2"), "{}", f.message);
}

#[test]
fn a_part_that_does_not_load_hides_no_later_fact() {
    let p = Project::new(&[("components/Broken/part.star", "part = Component(\n")]);
    let r = p
        .check(&format!("{HEAD}Net(\"NOT_A_NET\", kind = \"signal\", volts = 1, source = \"x\")\n"), &sheet(&p).build())
        .1;
    assert!(has(&r, "part.load") && has(&r, "spec.unknown_net"), "{:?}", codes(&r));
    let failed = run("Net(\"Z\", kind = \"power\")\n").1;
    assert_eq!(
        codes(&failed).iter().filter(|c| c.starts_with("lang") || c.starts_with("net.")).count(),
        1,
        "{:?}",
        codes(&failed)
    );
    assert_eq!(codes(&run("X = Copper(\"F.Cu\", -1)\n").1), ["lang.type"], "a value builder's own code, not load.eval");
}

#[test]
fn an_empty_requirement_still_ends_in_a_verdict() {
    let v9 = |p: &Project, s: Sheet| s.part(p.part("C9", "X")).net("V9", &["C9.1"]).net("GND", &["C9.2"]);
    let p = Project::new(&[]);
    let circuit = v9(&p, sheet(&p)).build();
    let (d, r) = p.check(
        &format!("{HEAD}Rail(\"V9\", nominal = 5, tol_pct = 5)\nBus(\"VIN\", \"3V3\", skew_ps = 1, source = \"x\")\n"),
        &circuit,
    );
    assert!(r.facts.iter().any(|f| f.code == "rail.partial" && f.items.len() == 4), "{:#?}", r.facts);
    for req in &d.spec {
        assert!(r.verdicts.iter().any(|v| v.req == req.id), "{} has no verdict", req.id);
    }
}

#[test]
fn a_fact_belongs_to_its_requirement_by_id_not_by_line() {
    let p = Project::new(&[(
        "helpers.star",
        "def feed():\n    Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"x\")\n",
    )]);
    let r = p.check(&format!("{HEAD}load(\"helpers.star\", \"feed\")\nfeed()\nfeed()\n"), &sheet(&p).build()).1;
    let stage = |req: &str| r.verdicts.iter().find(|v| v.req == req && v.property == Property::Topology).unwrap().stage;
    assert_eq!(stage("Path(3V3:U1.VOUT>C1.1)#2"), Stage::Spec, "the second statement carries the link twice");
    assert_eq!(stage("Path(3V3:U1.VOUT>C1.1)"), Stage::Verify, "the first is not blocked by the second's fact");
}

#[test]
fn untied_grounds_name_the_parts_that_bind_both() {
    let more = |p: &Project, s: Sheet| {
        s.part(p.part("U2", "LDO1"))
            .part(p.part("C9", "X"))
            .part(p.part("U3", "LDO1"))
            .net("VIN", &["U2.1"])
            .net("AGND", &["U2.2", "U2.4", "C9.1", "U3.1"])
            .net("3V3", &["U2.3", "C9.2", "U3.3"])
            .net("GND", &["U3.2", "U3.4"])
    };
    let r = run_with(more, "Ground(\"AGND\")\n");
    let f = fact(&r, "grounds.untied");
    assert!(f.message.contains("U3 binds both"), "{}", f.message);
    assert_eq!(f.items, ["U3"]);
    assert_eq!(f.related.len(), 1);
}

const D_SYM: &str = r#"(kicad_symbol_lib (symbol "D" (symbol "D_1_1" (pin passive line (at 0 0 0) (name "A") (number "1")) (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;
const D_MOD: &str = r#"(footprint "D" (pad "1" smd rect (at -0.8 0) (size 0.8 0.8)) (pad "2" smd rect (at 0.8 0) (size 0.8 0.8)) (model "d.step"))"#;
const D_PART: &str = r#"part = Component(name = "D", prefix = "D", device = "diode", mpn = "D", manufacturer = "A", lcsc = "C9", symbol = "d.kicad_sym", footprint = "d.kicad_mod")"#;

/// A diode entry with KiCad's land and, beside it or not, JLC's footprint: the project with D1 from 3V3 to GND.
fn diode(files: &[(&str, &str)], part: &str) -> pcbc_check::Report {
    let mut all: Vec<(&str, &str)> = vec![("components/A/D/part.star", part)];
    all.extend_from_slice(files);
    let p = Project::new(&all);
    let s = sheet(&p).part(p.part("D1", "D")).net("3V3", &["D1.1"]).net("GND", &["D1.2"]);
    p.check(HEAD, &s.build()).1
}

#[test]
fn a_parts_registration_against_jlcs_footprint() {
    let none = diode(
        &[
            ("components/A/D/d.kicad_sym", D_SYM),
            ("components/A/D/d.kicad_mod", D_MOD),
            ("components/A/D/d.step", "3D"),
        ],
        D_PART,
    );
    let f =
        none.facts.iter().find(|f| f.code == "part.registration" && f.message.contains("C9")).expect("registration");
    assert_eq!(f.severity, Severity::Error, "{}", f.message);
    assert!(f.message.contains("no JLC footprint for C9"));
    let jlc_mod = r#"(footprint "J" (property "LCSC Part" "C9") (pad "1" smd rect (at -0.8 0) (size 0.8 0.8)) (pad "2" smd rect (at 0.8 0) (size 0.8 0.8)))"#;
    let jlc_sym = r#"(kicad_symbol_lib (symbol "J" (property "LCSC Part" "C9") (symbol "J_1_1" (pin passive line (at 0 0 0) (name "K") (number "1")) (pin passive line (at 0 0 0) (name "A") (number "2")))))"#;
    let ok = diode(
        &[
            ("components/A/D/d.kicad_sym", D_SYM),
            ("components/A/D/d.kicad_mod", D_MOD),
            ("components/A/D/d.step", "3D"),
            ("components/A/D/jlc.kicad_mod", jlc_mod),
            ("components/A/D/jlc.kicad_sym", jlc_sym),
        ],
        D_PART,
    );
    let reg = ok.registrations.iter().find(|r| r.part == "components/A/D").unwrap();
    assert_eq!((reg.status, reg.theta), (pcbc_model::RegistrationStatus::Registered, Some(180)), "{}", reg.evidence);
}

#[test]
fn a_reference_prefix_and_a_parts_ratings_are_checked() {
    let own = D_MOD.replace("(footprint \"D\"", "(footprint \"D\" (property \"LCSC Part\" \"C9\")");
    let files = [
        ("components/A/D/d.kicad_sym", D_SYM),
        ("components/A/D/d.kicad_mod", own.as_str()),
        ("components/A/D/d.step", "3D"),
    ];
    let ok = diode(&files, D_PART);
    assert!(ok.ok, "{:#?}", ok.facts);
    let wrong = diode(&files, &D_PART.replace("prefix = \"D\"", "prefix = \"LED\""));
    let f = fact(&wrong, "instance.prefix");
    assert_eq!(f.items, ["LED"]);
    assert_eq!(f.places[0].item, "Symbol D1", "on the sheet's symbol");
    assert!(has(
        &diode(&files, &D_PART.replace(")", ", pin_volts_max = {\"Q\": 5}, ratings_source = \"ds\")")),
        "part.rating_pin"
    ));
    assert!(has(&diode(&files, &D_PART.replace(")", ", volts_max = 5)")), "part.no_source"));
    let p = Project::new(&[(
        "components/Acme/LDO1/part.star",
        &LDO_PART.replace(")", ", amps_max = 1, ratings_source = \"ds\")"),
    )]);
    assert!(
        p.check(HEAD, &sheet(&p).build()).1.facts.iter().any(|f| f.code == "part.rating_pins"),
        "amps_max is a two-pin part's rating"
    );
}

#[test]
fn a_connector_is_its_device_not_its_prefix() {
    let plain = SW_SYM
        .replace("power_in line (at 0 0 0) (name \"VIN\")", "passive line (at 0 0 0) (name \"1\")")
        .replace("power_in line (at 0 0 0) (name \"GND\")", "passive line (at 0 0 0) (name \"2\")");
    let with = |prefix: &str, device: &str| {
        let part = format!("part = Component(name = \"XJ\", prefix = \"{prefix}\", device = \"{device}\", mpn = \"XJ\", manufacturer = \"A\", lcsc = \"C5\")");
        let p = Project::new(&[
            ("components/A/X/part.star", &part),
            ("components/A/X/x.kicad_sym", &plain),
            ("components/A/X/x.kicad_mod", SW_MOD),
        ]);
        let s = sheet(&p)
            .part(p.part(&format!("{prefix}1"), "XJ"))
            .net("3V3", &[&format!("{prefix}1.1")])
            .net("GND", &[&format!("{prefix}1.2")]);
        let text = format!("{HEAD}Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.1, temp_rise_c = 10, source = \"x\")\nPath(\"3V3\", \"C1.1\", \"{prefix}1.1\", sense = True)\n");
        p.check(&text, &s.build()).1.facts.into_iter().find(|f| f.code == "path.sense_backwards").map(|f| f.message)
    };
    for prefix in ["J", "CN"] {
        let m = with(prefix, "connector").unwrap_or_else(|| panic!("{prefix}: a connector's pad is refused"));
        assert!(m.contains("connector"), "{m}");
    }
    assert!(with("J", "jumper").is_none_or(|m| !m.contains("connector")), "a J that is a jumper is no connector");
}

#[test]
fn a_draw_names_its_station_by_its_pads() {
    assert!(!has(
        &run("Path(\"3V3\", \"C1.1\", \"U1.VOUT\", amps = {\"U1.3\": 0.2}, temp_rise_c = 10, source = \"x\")\n").1,
        "path.draw_station"
    ));
    let r = run("Path(\"3V3\", \"C1.1\", \"U1.VOUT\", amps = {\"U1.1\": 0.2}, temp_rise_c = 10, source = \"x\")\n").1;
    let f = fact(&r, "path.draw_station");
    assert!(f.message.contains("U1.VOUT (U1.3)") && f.message.contains("pad(s) U1.1"), "{}", f.message);
}

// ---- resolution (§32.2.3, §32.2.4) -----------------------------------------------------------------------------

#[test]
fn a_requirement_naming_a_net_the_sheet_lacks_is_an_error() {
    let r = run("Path(\"5V\", \"U1.VOUT\", \"C1.1\")\nKeepAway(\"3V3\", \"VBUS\", mm = 1, source = \"x\")\n").1;
    let nets: Vec<(&str, &str)> = r
        .facts
        .iter()
        .filter(|f| f.code == "spec.unknown_net")
        .map(|f| (f.req.as_deref().unwrap(), f.message.as_str()))
        .collect();
    assert_eq!(
        nets,
        [
            ("Path(5V:U1.VOUT>C1.1)", "Path(5V:U1.VOUT>C1.1): the sheet has no net 5V"),
            ("KeepAway(3V3<VBUS)", "KeepAway(3V3<VBUS): the sheet has no net VBUS")
        ]
    );
    assert!(!has(&r, "spec.pad_net"), "a station is not held to a net the sheet lacks");
    for v in r.verdicts.iter().filter(|v| v.req.starts_with("Path(5V") || v.req.starts_with("KeepAway")) {
        assert_eq!(v.stage, Stage::Spec, "{v:?}");
    }
    let stated = run("Rail(\"5V\", nominal = 5, tol_pct = 5, source = \"x\")\n").1;
    let f = fact(&stated, "spec.unknown_net");
    assert_eq!((f.message.as_str(), f.req.as_deref()), ("Rail(\"5V\"): the sheet has no net 5V", Some("Rail(5V)")));
}

#[test]
fn an_unstated_sheet_net_is_an_error() {
    let p = Project::new(&[]);
    let r = p.check(&HEAD.replace("Ground(\"GND\")\n", ""), &sheet(&p).build()).1;
    let f = fact(&r, "net.unstated");
    assert_eq!(f.message, "GND: the sheet names it, and no Ground, Rail or Net of board.physics.star states it");
    assert_eq!(f.places[0].item, "Net GND");
    assert_eq!(r.facts.iter().filter(|f| f.code == "net.unstated").count(), 1);
}

/// A net KiCad names itself is stated by nobody: no net.unstated, and its kind is `Unlabelled`.
#[test]
fn an_unlabelled_net_needs_no_statement() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("R1", "RX"))
        .part(p.part("R2", "RX"))
        .net("3V3", &["R1.1"])
        .net("Net-(R1-Pad2)", &["R1.2", "R2.1"])
        .net("GND", &["R2.2"]);
    let (d, r) = p.check(HEAD, &s.build());
    assert!(r.ok && !has(&r, "net.unstated"), "{:#?}", r.facts);
    assert_eq!(d.net("Net-(R1-Pad2)").map(|n| n.kind), Some(pcbc_model::NetKind::Unlabelled));
    assert_eq!(d.instance("R1").unwrap().pins.get("2").map(String::as_str), Some("Net-(R1-Pad2)"));
}

/// Nets are named exactly as KiCad names them: a root local label is `/SW`, and a statement naming `SW` misses it,
/// the fact naming the sheet's nets that end in it.
#[test]
fn root_label_names_are_kicads_exactly() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("R1", "RX"))
        .part(p.part("R2", "RX"))
        .net("/SW", &["R1.1", "R2.1"])
        .net("GND", &["R1.2", "R2.2"]);
    let r = p.check(&format!("{HEAD}Net(\"SW\", kind = \"switch\")\n"), &s.clone().build()).1;
    assert_eq!(
        fact(&r, "spec.unknown_net").message,
        "Net(\"SW\"): the sheet has no net SW; its nets ending in SW: /SW"
    );
    assert_eq!(fact(&r, "spec.unknown_net").items, ["/SW"]);
    assert_eq!(
        fact(&r, "net.unstated").message,
        "/SW: the sheet names it, and no Ground, Rail or Net of board.physics.star states it"
    );
    let ok = p.check(&format!("{HEAD}Net(\"/SW\", kind = \"switch\", rise_ps = 500, source = \"x\")\n"), &s.build()).1;
    assert!(ok.ok, "{:#?}", ok.facts);
}

#[test]
fn a_kicad_made_name_is_no_subject() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("R1", "RX"))
        .part(p.part("R2", "RX"))
        .net("3V3", &["R1.1"])
        .net("Net-(R1-Pad2)", &["R1.2", "R2.1"])
        .net("GND", &["R2.2"]);
    let r = p
        .check(
            &format!("{HEAD}Net(\"Net-(R1-Pad2)\", kind = \"signal\")\nPath(\"Net-(R1-Pad2)\", \"R1.2\", \"R2.1\")\n"),
            &s.build(),
        )
        .1;
    let auto: Vec<&str> = r.facts.iter().filter(|f| f.code == "spec.auto_net").map(|f| f.message.as_str()).collect();
    assert_eq!(auto.len(), 2, "{auto:?}");
    assert!(auto[0].contains("a name KiCad made from a reference and a pin"), "{}", auto[0]);
    assert_eq!(r.verdicts.iter().find(|v| v.req.starts_with("Path(Net-")).unwrap().stage, Stage::Spec);
}

// ---- the record (§32.5) ----------------------------------------------------------------------------------------

/// The record is the circuit as `spec record` writes it: nets but KiCad's lone `unconnected-(…)`, pins naturally
/// sorted, every part, each part's flags. Its text reads back as the record.
#[test]
fn the_record_is_the_circuits_and_reads_back() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("C10", "X").dnp())
        .part(p.part("R1", "RX").out_of_bom())
        .net("3V3", &["C10.1", "R1.1"])
        .net("GND", &["C10.2"]);
    let c = s.build();
    let record = pcbc_check::record::of(&c);
    assert_eq!(record.nets["3V3"], ["C1.1", "C10.1", "R1.1", "U1.3"]);
    assert!(!record.nets.keys().any(|n| n.starts_with("unconnected-")), "R1.2 alone is no recorded net");
    assert_eq!(
        record.parts["U1"],
        pcbc_model::RecordedPart { value: "LDO1".into(), mpn: "LDO1".into(), footprint: "SOT".into() }
    );
    assert_eq!(
        record.flags.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>(),
        [("C10", vec!["dnp".to_string()]), ("R1", vec!["not_in_bom".into()])]
    );
    let text = pcbc_check::record::text(&record);
    assert!(
        text.contains("    flags = {\n        \"C10\": [\"dnp\"],\n        \"R1\": [\"not_in_bom\"],\n    },\n"),
        "{text}"
    );
    let read = p.physics_as_written(&text).record.unwrap();
    assert_eq!(pcbc_model::Record { at: None, ..read }, record);
}

#[test]
fn drift_names_each_changed_net_and_part() {
    let p = Project::new(&[]);
    let base = sheet(&p).build();
    let physics = p.physics(HEAD, &base);
    let moved = sheet(&p).part(p.part("C3", "X").value("2u2")).net("3V3", &["C3.1"]).net("GND", &["C3.2"]).build();
    let facts = pcbc_check::record::compare(&physics, &moved);
    let shown: Vec<(&str, &str)> = facts.iter().map(|f| (f.code.as_str(), f.message.as_str())).collect();
    assert_eq!(
        shown,
        [
            ("spec.netlist_changed", "net 3V3 gains C3.1"),
            ("spec.netlist_changed", "net GND gains C3.2"),
            (
                "spec.netlist_changed",
                "part C3 is new on the sheet: (\"2u2\", \"X\", \"C_0402_1005Metric\"), flags none"
            ),
        ]
    );
    assert!(
        facts.iter().all(|f| f.at.as_ref().is_some_and(|s| s.file == "board.physics.star" && s.line == 7)),
        "at the record"
    );
    assert!(pcbc_check::record::compare(&physics, &base).is_empty(), "a redraw with the same netlist is nothing");
    let none = p.physics_as_written(HEAD);
    assert_eq!(
        pcbc_check::record::compare(&none, &base).iter().map(|f| f.code.as_str()).collect::<Vec<_>>(),
        ["spec.no_record"]
    );
}

#[test]
fn a_renamed_net_with_equal_pins_is_named_as_such() {
    let p = Project::new(&[]);
    let base = sheet(&p).build();
    let physics = p.physics(HEAD, &base);
    let renamed = Sheet::new()
        .part(p.part("U1", "LDO1"))
        .part(p.part("C1", "X"))
        .part(p.part("C2", "X"))
        .net("VIN", &["U1.1", "C2.1"])
        .net("/3V3", &["U1.3", "C1.1"])
        .net("GND", &["U1.2", "U1.4", "C1.2", "C2.2"])
        .build();
    let facts = pcbc_check::record::compare(&physics, &renamed);
    assert_eq!(
        facts.iter().map(|f| (f.code.as_str(), f.items.clone())).collect::<Vec<_>>(),
        [("spec.net_renamed", vec!["3V3".to_string(), "/3V3".into()])]
    );
    let (_, r) = pcbc_check::check_project(&renamed, &physics, &p.library);
    assert!(has(&r, "spec.unknown_net") && has(&r, "net.unstated"), "the Rail names the old name: {:?}", codes(&r));
}

#[test]
fn a_flag_change_is_drift() {
    let p = Project::new(&[]);
    let physics = p.physics(HEAD, &sheet(&p).build());
    let dnp = Sheet::new()
        .part(p.part("U1", "LDO1"))
        .part(p.part("C1", "X"))
        .part(p.part("C2", "X").dnp())
        .net("VIN", &["U1.1", "C2.1"])
        .net("3V3", &["U1.3", "C1.1"])
        .net("GND", &["U1.2", "U1.4", "C1.2", "C2.2"])
        .build();
    let facts = pcbc_check::record::compare(&physics, &dnp);
    assert_eq!(
        facts.iter().map(|f| (f.code.as_str(), f.message.as_str())).collect::<Vec<_>>(),
        [("spec.netlist_changed", "part C2: its flags none are dnp on the sheet")]
    );
}

// ---- binding (§32.3.2) -----------------------------------------------------------------------------------------

#[test]
fn an_unbound_part_is_an_error() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(Part::new("C7", &p.symbol("X")).value("1uF").footprint("lib:C_0603_1608Metric").mpn("X"))
        .part(Part::new("C8", &p.symbol("X")).value("1uF"))
        .net("3V3", &["C7.1", "C8.1"])
        .net("GND", &["C7.2", "C8.2"]);
    let (d, r) = p.check(HEAD, &s.build());
    let unbound: Vec<&str> = r.facts.iter().filter(|f| f.code == "part.unbound").map(|f| f.message.as_str()).collect();
    assert_eq!(
        unbound,
        [
            "C7 binds no part entry: its MPN \"X\", footprint \"C_0603_1608Metric\", and no entry under components/ has that MPN on that footprint",
            "C8 binds no part entry: its MPN empty, footprint empty; a part binds by its MPN field and its Footprint field's name",
        ]
    );
    assert_eq!(d.instance("C7").unwrap().part, "", "fitted, and of no entry");
    assert!(!has(&r, "pin.unbound"), "an unbound part's open pins read its entry: not checked");
}

/// An entry is found by (MPN, footprint name), the library nickname aside; two entries of one key bind neither.
#[test]
fn a_part_is_found_by_mpn_and_footprint() {
    let other = "part = Component(name = \"X2\", prefix = \"C\", device = \"capacitor\", mpn = \"X\", manufacturer = \"B\", lcsc = \"C2\", symbol = \"@pcbc//symbols/Device_C.kicad_sym\", footprint = \"@pcbc//footprints/C_0603_1608Metric.kicad_mod\")";
    let p = Project::new(&[("components/B/X0603/part.star", other)]);
    let s = sheet(&p)
        .part(p.part("C7", "X2").footprint("other:C_0603_1608Metric"))
        .net("3V3", &["C7.1"])
        .net("GND", &["C7.2"]);
    let (d, r) = p.check(HEAD, &s.build());
    assert!(r.ok, "{:#?}", r.facts);
    assert_eq!(d.instance("C7").unwrap().part, "components/B/X0603");
    assert_eq!(d.instance("C1").unwrap().part, "components/Samsung/X");
    let twin = Project::new(&[("components/B/X/part.star", &CAP_PART.replace("name = \"X\"", "name = \"X2\""))]);
    let r = twin.check(HEAD, &sheet(&twin).build()).1;
    let f = fact(&r, "part.ambiguous");
    assert_eq!(f.items, ["components/B/X", "components/Samsung/X"]);
}

#[test]
fn an_unwired_part_still_binds() {
    let p = Project::new(&[]);
    let s = sheet(&p).part(p.part("R5", "RX")).no_connect("R5.1").no_connect("R5.2");
    let (d, r) = p.check(HEAD, &s.clone().build());
    assert_eq!(d.instance("R5").unwrap().part, "components/UniOhm/RX");
    assert!(d.instance("R5").unwrap().pins.is_empty(), "open pins are on no net");
    assert!(!has(&r, "part.unbound"));
    assert_eq!(pcbc_check::record::of(&s.build()).parts["R5"].mpn, "RX", "recorded, wired or not");
}

#[test]
fn a_part_out_of_the_bom_binds_no_entry() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(Part::new("TP1", &p.symbol("RX")).value("TP").out_of_bom())
        .net("3V3", &["TP1.1"])
        .net("GND", &["TP1.2"]);
    let (d, r) = p.check(HEAD, &s.build());
    assert!(r.ok && !has(&r, "part.unbound"), "{:#?}", r.facts);
    assert!(d.instance("TP1").is_none(), "outside the fitted circuit");
    assert_eq!(d.net("3V3").map(|n| n.name.as_str()), Some("3V3"));
}

#[test]
fn sheet_symbol_pins_equal_the_entrys() {
    let p = Project::new(&[]);
    let drawn = pcbc_kicad::symbol::symbol_def(
        &pcbc_kicad::parse(r#"(symbol "LDO" (symbol "LDO_1_1" (pin power_in line (at 0 0 0) (name "VIN") (number "1")) (pin power_in line (at 0 0 0) (name "GND") (number "2")) (pin power_in line (at 0 0 0) (name "GND") (number "4")) (pin output line (at 0 0 0) (name "OUT") (number "3"))))"#).unwrap(),
    )
    .unwrap();
    let s = Sheet::new()
        .part(Part::new("U1", &drawn).footprint("lib:SOT").mpn("LDO1").lcsc("C1").value("LDO1"))
        .part(p.part("C1", "X"))
        .part(p.part("C2", "X"))
        .net("VIN", &["U1.1", "C2.1"])
        .net("3V3", &["U1.3", "C1.1"])
        .net("GND", &["U1.2", "U1.4", "C1.2", "C2.2"]);
    let r = p.check(HEAD, &s.build()).1;
    let f = fact(&r, "part.symbol_differs");
    assert_eq!(f.items, ["pin 3: the sheet's \"OUT\" output, the entry's \"VOUT\" power_out"]);
    assert!(f.message.starts_with("U1: the sheet's embedded symbol differs from entry components/Acme/LDO1's components/Acme/LDO1/ldo.kicad_sym"), "{}", f.message);
}

#[test]
fn the_lcsc_field_equals_the_entrys() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("C7", "X").lcsc("C99"))
        .part(p.part("C8", "X").field("LCSC", ""))
        .net("3V3", &["C7.1", "C8.1"])
        .net("GND", &["C7.2", "C8.2"]);
    let r = p.check(HEAD, &s.build()).1;
    let f: Vec<&str> = r.facts.iter().filter(|f| f.code == "part.lcsc_differs").map(|f| f.message.as_str()).collect();
    assert_eq!(
        f,
        ["C7: the sheet's LCSC C99 is not entry components/Samsung/X's lcsc=C2"],
        "an empty field is no LCSC number"
    );
}

#[test]
fn a_passive_value_is_compared_as_a_quantity() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("C7", "X").value("1u"))
        .part(p.part("C8", "X").value("1 µF"))
        .part(p.part("C9", "X").value("1.5uF"))
        .net("3V3", &["C7.1", "C8.1", "C9.1"])
        .net("GND", &["C7.2", "C8.2", "C9.2"]);
    let r = p.check(HEAD, &s.build()).1;
    let f: Vec<&str> = r.facts.iter().filter(|f| f.code == "part.value_differs").map(|f| f.message.as_str()).collect();
    assert_eq!(f, ["C9: the sheet's Value \"1.5uF\" is not entry components/Samsung/X's value \"1uF\""]);
}

#[test]
fn pins_of_one_name_on_two_nets_are_refused() {
    let p = Project::new(&[]);
    let s = Sheet::new()
        .part(p.part("U1", "LDO1"))
        .part(p.part("C1", "X"))
        .part(p.part("C2", "X"))
        .net("VIN", &["U1.1", "C2.1"])
        .net("3V3", &["U1.3", "C1.1"])
        .net("GND", &["U1.2", "C1.2", "C2.2"])
        .net("AGND", &["U1.4"]);
    let r = p.check(&format!("{HEAD}Ground(\"AGND\")\n"), &s.build()).1;
    assert_eq!(fact(&r, "part.pin_split").items, ["GND on AGND, GND"]);
}

#[test]
fn a_misspelt_bom_field_on_a_placed_symbol_is_named() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(
            Part::new("C7", &p.symbol("X"))
                .value("1uF")
                .footprint("lib:C_0402_1005Metric")
                .field("Mpn", "X")
                .field("LCSC Part", "C2"),
        )
        .net("3V3", &["C7.1"])
        .net("GND", &["C7.2"]);
    let r = p.check(HEAD, &s.build()).1;
    let f = fact(&r, "sch.field_name");
    assert_eq!((f.severity, f.items.clone()), (Severity::Warning, vec!["LCSC Part".to_string(), "Mpn".into()]));
    assert!(fact(&r, "part.unbound").message.contains("MPN empty"), "the field is not read");
}

// ---- the fitted circuit ----------------------------------------------------------------------------------------

#[test]
fn a_dnp_part_is_bound_but_not_fitted() {
    let p = Project::new(&[]);
    let s = sheet(&p).part(p.part("C7", "X").dnp()).net("3V3", &["C7.1"]).net("GND", &["C7.2"]);
    let (d, r) = p.check(HEAD, &s.build());
    assert!(r.ok, "{:#?}", r.facts);
    assert!(d.instance("C7").is_none(), "no device of the fitted circuit");
    let wrong = sheet(&p)
        .part(Part::new("C7", &p.symbol("X")).value("1uF").footprint("lib:C_0805").mpn("X").dnp())
        .net("3V3", &["C7.1"])
        .net("GND", &["C7.2"]);
    assert!(
        has(&p.check(HEAD, &wrong.build()).1, "part.unbound"),
        "a DNP part in the BOM binds: its land is on the board"
    );
}

#[test]
fn a_requirement_on_a_dnp_part_is_an_error() {
    let p = Project::new(&[]);
    let s = sheet(&p).part(p.part("C7", "X").dnp()).net("3V3", &["C7.1"]).net("GND", &["C7.2"]);
    let r = p.check(&format!("{HEAD}Path(\"3V3\", \"U1.VOUT\", \"C7.1\")\nUnder(\"C7\", body = [(0, 0), (1, 0), (1, 1)], source = \"x\")\n"), &s.build()).1;
    let f: Vec<&str> = r.facts.iter().filter(|f| f.code == "spec.not_fitted").map(|f| f.message.as_str()).collect();
    assert_eq!(
        f,
        [
            "Path(3V3:U1.VOUT>C7.1): C7 is marked DNP, outside the fitted circuit: it is no device to judge",
            "Under(C7): C7 is marked DNP, outside the fitted circuit: it is no device to judge"
        ]
    );
    assert!(r
        .verdicts
        .iter()
        .filter(|v| v.req.starts_with("Path(") || v.req.starts_with("Under("))
        .all(|v| v.stage == Stage::Spec));
}

// ---- open pins (§32.3.4) ---------------------------------------------------------------------------------------

#[test]
fn an_open_pin_without_a_no_connect_flag_is_unbound() {
    let p = Project::new(&[]);
    let open = |flag: bool| {
        let mut s = Sheet::new()
            .part(p.part("U1", "LDO1"))
            .part(p.part("C1", "X"))
            .net("3V3", &["U1.3", "C1.1"])
            .net("GND", &["U1.2", "U1.4", "C1.2"]);
        if flag {
            s = s.no_connect("U1.1");
        }
        let text: String = HEAD.lines().filter(|l| !l.starts_with("Rail(\"VIN\"")).map(|l| format!("{l}\n")).collect();
        p.check(&text, &s.build()).1
    };
    let r = open(false);
    let f = fact(&r, "pin.unbound");
    assert_eq!(
        f.message,
        "U1 (LDO1): pins on no net of two or more pins: VIN (flag each with a no-connect on the sheet, or wire it)"
    );
    assert!(!has(&open(true), "pin.unbound"), "a flagged pin may float");
}

#[test]
fn a_two_terminal_part_with_an_open_pin_is_unbound_flag_or_not() {
    let p = Project::new(&[]);
    for flag in [false, true] {
        let mut s = sheet(&p).part(p.part("C7", "X")).net("3V3", &["C7.1"]);
        if flag {
            s = s.no_connect("C7.2");
        }
        let r = p.check(HEAD, &s.build()).1;
        let f = fact(&r, "pin.unbound");
        assert_eq!(f.items, ["2"], "flag {flag}");
        assert!(f.message.contains("C7 is a two-terminal capacitor"), "{}", f.message);
    }
}

// ---- what the independent check of M2 found --------------------------------------------------------------------

/// Each property a requirement's `GAP` stops ends in a verdict naming its `spec.gap` (§32.2.6): a nominal stops every
/// property of its rail, a tolerance the rail's tolerance; a land's watts its thermal. A property the GAP does not reach
/// is judged as ever. A keep-away and a barrier have no property pcbc judges (their spacing is KiCad DRC's, §37.18), so
/// the statement verdict each ends in names the GAP.
#[test]
fn a_gap_ends_each_verdict_it_stops_in_its_own_fact() {
    let head = HEAD
        .replace("Rail(\"VIN\", nominal = 5, tol_pct = 5,", "Rail(\"VIN\", nominal = GAP, tol_pct = 5,")
        .replace("Rail(\"3V3\", nominal = 3.3, tol_pct = 3,", "Rail(\"3V3\", nominal = 3.3, tol_pct = GAP,");
    let p = Project::new(&[]);
    let extra = "Thermal(\"U1.1\", watts = GAP, rise_c = 20, source = \"x\")\nKeepAway(\"3V3\", \"VIN\", mm = GAP, source = \"x\")\nIsolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, volts_rms = 283, insulation = GAP, source = \"x\")\n";
    let r = p.check(&format!("{head}{extra}"), &sheet(&p).build()).1;
    let of = |req: &str| -> Vec<(Property, Stage, String)> {
        r.verdicts
            .iter()
            .filter(|v| v.req == req)
            .map(|v| (v.property, v.stage, v.reason.split(": ").nth(1).unwrap_or("").to_string()))
            .collect()
    };
    let gap = |s: &str| format!("[spec.gap] {s}");
    let vin = gap("Rail(\"VIN\") nominal is GAP");
    assert_eq!(
        of("Rail(VIN)"),
        [
            (Property::Tolerance, Stage::Spec, vin.clone()),
            (Property::Ripple, Stage::Spec, vin.clone()),
            (Property::Transient, Stage::Spec, vin),
        ]
    );
    let v3 = gap("Rail(\"3V3\") tol_pct is GAP");
    let rail = of("Rail(3V3)");
    assert_eq!(rail[..1], [(Property::Tolerance, Stage::Spec, v3)]);
    assert_eq!(
        rail[1..].iter().map(|(p, s, _)| (*p, *s)).collect::<Vec<_>>(),
        [(Property::Ripple, Stage::Verify), (Property::Transient, Stage::Verify)]
    );
    assert_eq!(of("Thermal(U1.1)"), [(Property::Thermal, Stage::Spec, gap("Thermal(\"U1.1\") watts is GAP"))]);
    assert_eq!(of("KeepAway(3V3<VIN)"), [(Property::Statement, Stage::Spec, gap("KeepAway(\"3V3<VIN\") mm is GAP"))]);
    let barrier = gap("Isolation(\"VIN|3V3\") insulation is GAP");
    assert_eq!(of("Isolation(VIN|3V3)"), [(Property::Statement, Stage::Spec, barrier)]);
}

/// A Plane names a net as every statement does (§32.2.3): KiCad's own name is `spec.auto_net`, a name the sheet lacks
/// `spec.unknown_net` with the names ending in it, and neither is said again in board.star's words.
#[test]
fn a_plane_names_its_net_as_kicad_does() {
    let more = |p: &Project, s: Sheet| {
        s.part(p.part("R1", "RX"))
            .part(p.part("R2", "RX"))
            .net("3V3", &["R1.1"])
            .net("Net-(R1-Pad2)", &["R1.2", "R2.1"])
            .net("GND", &["R2.2"])
    };
    let r = run_with(more, "Plane(\"Net-(R1-Pad2)\", \"B.Cu\")\nPlane(\"V3\", \"F.Cu\")\n");
    let said: Vec<(&str, &str)> = r
        .facts
        .iter()
        .filter(|f| f.code.starts_with("spec.") || f.code.starts_with("plane."))
        .map(|f| (f.code.as_str(), f.message.as_str()))
        .collect();
    assert_eq!(said, [
        ("spec.auto_net", "Plane(\"Net-(R1-Pad2)\"): Net-(R1-Pad2) is a name KiCad made from a reference and a pin, which re-annotating the sheet changes; label the net on the sheet to state it"),
        ("spec.unknown_net", "Plane(\"V3\"): the sheet has no net V3; its nets ending in V3: 3V3"),
    ]);
}

/// A Bridge at a part outside the fitted circuit is `spec.not_fitted` alone: a bridge assemble refused is not judged
/// again in board.star's words.
#[test]
fn a_bridge_at_a_part_outside_the_fitted_circuit_is_not_fitted_alone() {
    let more = |p: &Project, s: Sheet| s.part(p.part("R1", "RX").dnp()).net("GND", &["R1.1"]).net("AGND", &["R1.2"]);
    let r = run_with(more, "Ground(\"AGND\")\nBridge(\"GND\", \"AGND\", at = [\"R1\"])\n");
    let errors: Vec<&str> = r.facts.iter().filter(|f| f.severity == Severity::Error).map(|f| f.code.as_str()).collect();
    assert_eq!(errors, ["spec.not_fitted"]);
}

/// Flags are a set: the same flags in another order are no drift.
#[test]
fn flags_in_another_order_are_no_drift() {
    let p = Project::new(&[]);
    let s = sheet(&p).part(p.part("C7", "X").dnp().out_of_bom()).net("3V3", &["C7.1"]).net("GND", &["C7.2"]).build();
    let written = pcbc_check::record::text(&pcbc_check::record::of(&s));
    assert!(written.contains("\"C7\": [\"dnp\", \"not_in_bom\"]"), "{written}");
    let swapped = written.replace("[\"dnp\", \"not_in_bom\"]", "[\"not_in_bom\", \"dnp\"]");
    let physics = p.physics_as_written(&format!("{HEAD}{swapped}"));
    assert!(physics.facts.is_empty(), "{:#?}", physics.facts);
    assert_eq!(pcbc_check::record::compare(&physics, &s), []);
}

/// A requirement naming a part that binds no entry is not judged, its verdicts naming the part's `part.unbound`
/// (§32.3.2: on an unbound part everything that reads its entry is not checked, never passed).
#[test]
fn a_requirement_on_an_unbound_part_is_not_judged() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(Part::new("U2", &p.symbol("LDO1")).value("LDO").footprint("lib:SOT"))
        .net("3V3", &["U2.3"])
        .net("VIN", &["U2.1"])
        .net("GND", &["U2.2", "U2.4"]);
    let text = format!(
        "{HEAD}Path(\"3V3\", \"U2.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"x\")\nThermal(\"U2.GND\", watts = 0.5, rise_c = 20, source = \"x\")\nLoop(\"C2.1\", \"U2.VIN\", \"U2.GND\", \"C2.2\", max_nh = 2, source = \"x\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", source = \"x\")\n"
    );
    let r = p.check(&text, &s.build()).1;
    let why = "[part.unbound] U2 binds no part entry: its MPN empty, footprint \"SOT\"; a part binds by its MPN field and its Footprint field's name";
    let on_u2: Vec<(&str, Property, Stage)> = r
        .verdicts
        .iter()
        .filter(|v| v.req.contains("U2."))
        .inspect(|v| assert!(v.reason.ends_with(why), "{}", v.reason))
        .map(|v| (v.req.as_str(), v.property, v.stage))
        .collect();
    assert_eq!(
        on_u2,
        [
            ("Path(3V3:U2.VOUT>C1.1)", Property::Topology, Stage::Spec),
            ("Path(3V3:U2.VOUT>C1.1)", Property::Current, Stage::Spec),
            ("Thermal(U2.GND)", Property::Thermal, Stage::Spec),
            ("Loop(C2.1>U2.VIN>U2.GND>C2.2)", Property::Inductance, Stage::Spec),
        ]
    );
    assert!(r.unresolved.iter().filter(|id| id.contains("U2.")).count() == 3, "{:?}", r.unresolved);
    let bound = r.verdicts.iter().find(|v| v.req == "Path(3V3:U1.VOUT>C1.1)").unwrap();
    assert_eq!(bound.stage, Stage::Verify, "a part that binds is judged as ever");
}

/// A resistor's or capacitor's Value is the entry's when it is the same quantity, exactly: `passive_value` reads each
/// decimal correctly rounded, so one quantity written two ways is one number, and any other differs.
#[test]
fn a_passive_value_equal_only_as_the_same_quantity() {
    let p = Project::new(&[]);
    let s = sheet(&p)
        .part(p.part("C7", "X").value("1000nF"))
        .part(p.part("C8", "X").value("0.001mF"))
        .part(p.part("C9", "X").value("1.0000000001uF"))
        .net("3V3", &["C7.1", "C8.1", "C9.1"])
        .net("GND", &["C7.2", "C8.2", "C9.2"]);
    let r = p.check(HEAD, &s.build()).1;
    let f: Vec<&str> = r.facts.iter().filter(|f| f.code == "part.value_differs").map(|f| f.message.as_str()).collect();
    assert_eq!(f, ["C9: the sheet's Value \"1.0000000001uF\" is not entry components/Samsung/X's value \"1uF\""]);
}

/// A net stated twice makes two requirements on it, and the conflict between them names the physics file's statement.
#[test]
fn a_conflict_names_the_statement_written() {
    let r = run_with(
        pair_nets,
        "Net(\"DP\", \"DN\", kind = \"signal\", rise_ps = 100, source = \"x\")\nNet(\"DP\", kind = \"signal\", rise_ps = 200, source = \"x\")\n",
    );
    assert!(has(&r, "net.duplicate"));
    assert_eq!(fact(&r, "spec.conflict").message, "rise_ps= is written twice on Net(DP): 100 and 200");
}

/// A switch node and an analog net missing their inputs name the statement a physics file writes them in.
#[test]
fn a_missing_net_input_names_the_physics_statement() {
    let r = run_with(
        pair_nets,
        "Net(\"DP\", kind = \"switch\", volts = 5, source = \"x\")\nNet(\"DN\", kind = \"analog\")\n",
    );
    assert_eq!(
        fact(&r, "switch.no_input").message,
        "switch node DP: no Net(rise_ps=); its hot-loop and coupling budgets need its edge and are not checked"
    );
    assert!(fact(&r, "analog.no_noise").message.starts_with("analog net DN: no Net(noise_mv=);"));
}
