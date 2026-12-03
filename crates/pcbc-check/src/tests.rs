//! Boards written as Starlark, loaded by pcbc-lang and checked: each test states one rule.

use crate::check;
use pcbc_model::{Design, Property, ReqBody, Severity, Source, Stage, Status};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

const SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "LDO" (symbol "LDO_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin power_in line (at 0 0 0) (name "GND") (number "4"))
    (pin power_out line (at 0 0 0) (name "VOUT") (number "3")))))"#;
const MOD: &str = r#"(footprint "SOT" (property "LCSC Part" "C1") (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 0 0) (size 0.6 1))
  (pad "3" smd rect (at 1 0) (size 0.6 1)) (pad "4" smd rect (at 0 2) (size 2 1)) (model "ldo.step"))"#;
const PART: &str =
    r#"part = Component(name = "LDO1", prefix = "U", device = "ic", mpn = "LDO1", manufacturer = "Acme", lcsc = "C1")"#;

const HEAD: &str = r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
VIN = Power("VIN")
V3 = Power("3V3")
GND = Ground("GND")
LDO = part("parts/ldo")
LDO("U1", VIN = VIN, GND = GND, VOUT = V3)
Capacitor("C1", "1uF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Board(fab = jlcpcb_2l_1oz)
Rail("VIN", nominal = 5, tol_pct = 5, ripple_mv = 100, transient_mv = 100, step_a = 0.1, step_ns = 100, source = "USB 2.0")
Rail("3V3", nominal = 3.3, tol_pct = 3, ripple_mv = 30, transient_mv = 30, step_a = 0.1, step_ns = 100, source = "LDO datasheet")
"#;

fn load(files: &[(&str, &str)]) -> Design {
    let dir =
        std::env::temp_dir().join(format!("pcbc-check-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let path: PathBuf = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let design = pcbc_lang::load_board(&dir.join("board.star"));
    let _ = std::fs::remove_dir_all(&dir);
    design
}

fn board(extra: &str) -> Design {
    let text = format!("{HEAD}{extra}");
    load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
        ("parts/ldo/ldo.step", "3D"),
    ])
}

fn codes(design: &Design) -> Vec<String> {
    check(design).facts.iter().filter(|f| f.severity != Severity::Note).map(|f| f.code.clone()).collect()
}

#[test]
fn a_complete_board_is_ok_and_every_requirement_has_a_verdict() {
    let d = board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"load\")\n");
    let r = check(&d);
    assert!(r.ok, "{:#?}", r.facts);
    assert!(r.facts.iter().all(|f| f.severity == Severity::Note), "{:#?}", r.facts);
    let props: Vec<&str> =
        r.verdicts.iter().filter(|v| v.req.starts_with("Path(")).map(|v| v.property.as_str()).collect();
    assert_eq!(props, ["topology", "current"]);
    assert!(r.verdicts.iter().all(|v| v.status == Status::NotChecked && v.stage != Stage::Spec));
}

#[test]
fn a_current_with_no_temperature_rise_is_an_error_on_its_line() {
    let d = board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, source = \"load\")\n");
    let r = check(&d);
    let f = r.facts.iter().find(|f| f.code == "path.no_temp_rise").expect("fact");
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("board.star", 11)));
    assert_eq!(f.numbers["amps"].value, 0.3);
    let v = r.verdicts.iter().find(|v| v.property == Property::Current).unwrap();
    assert_eq!(v.stage, Stage::Spec, "the verdict names the missing input");
}

#[test]
fn current_on_a_net_is_refused_naming_where_it_lives() {
    let d = board("NetReq(\"3V3\", amps = 1)\n");
    let f = check(&d).facts.into_iter().find(|f| f.code == "lang.keyword_elsewhere").expect("fact");
    assert!(f.message.contains("Path"), "{}", f.message);
}

#[test]
fn a_station_off_the_paths_net_is_an_error() {
    let d = board("Path(\"3V3\", \"U1.VIN\", \"C1.1\")\n");
    assert!(codes(&d).contains(&"spec.pad_net".to_string()));
}

#[test]
fn a_pad_number_resolves_to_its_pin() {
    let d = board("Path(\"3V3\", \"U1.3\", \"C1.1\")\nPlane(\"GND\", \"B.Cu\")\nThermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    let errors: Vec<String> =
        check(&d).facts.iter().filter(|f| f.severity == Severity::Error).map(|f| f.code.clone()).collect();
    assert!(errors.is_empty(), "U1.3 and U1.4 resolve: {errors:?}");
}

#[test]
fn a_thermal_on_a_pin_of_several_pads_is_refused() {
    let d = board("Thermal(\"U1.GND\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    assert!(codes(&d).contains(&"thermal.pin_of_many_pads".to_string()));
}

/// A Pair with no gap_mm= takes the fab profile's published differential row at its impedance (owner, 2026-10-31): on
/// JLC04161H-7628 the 90 ohm row is a note; JLC publishes no 2-layer row, so there the gap is required, an error.
#[test]
fn a_pair_with_no_gap_takes_the_profiles_row_or_is_refused() {
    let pair = "DP = Net(\"DP\")\nDN = Net(\"DN\")\nPair(\"DP\", \"DN\", z_diff_ohm = 90, z_tol_pct = 15, skew_ps = 10, uncoupled_mm = 1, source = \"x\")\n";
    let two = check(&board(pair));
    let f = two.facts.iter().find(|f| f.code == "pair.no_gap").expect("no row on two layers");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.contains("publishes no 90 ohm differential row"), "{}", f.message);
    let text = format!("{}{pair}", HEAD.replace("jlcpcb_2l_1oz", "jlcpcb_4l_1oz"));
    let d = load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
        ("parts/ldo/ldo.step", "3D"),
    ]);
    let r = check(&d);
    assert!(r.facts.iter().all(|f| f.code != "pair.no_gap"), "{:#?}", r.facts);
    let n = r.facts.iter().find(|f| f.code == "pair.gap_from_row").expect("a note");
    assert_eq!(n.severity, Severity::Note);
    assert!(n.message.contains("width 0.2332 mm at gap 0.15 mm"), "{}", n.message);
    // A target the profile has no row for is refused there too.
    let text = text.replace("z_diff_ohm = 90", "z_diff_ohm = 85");
    let d = load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
        ("parts/ldo/ldo.step", "3D"),
    ]);
    assert!(codes(&d).contains(&"pair.no_gap".to_string()));
}

/// em_layers= opts a layer into the openEMS check (owner, 2026-10-31): it names copper layers, within layers= when
/// that is given, and on a Path only with an impedance to check.
#[test]
fn em_layers_name_copper_within_layers_and_need_an_impedance() {
    let dp = "DP = Net(\"DP\")\nDN = Net(\"DN\")\nPair(\"DP\", \"DN\", z_diff_ohm = 90, z_tol_pct = 15, gap_mm = 0.15, skew_ps = 10, uncoupled_mm = 1, source = \"x\", ";
    let outside = board(&format!("{dp}layers = [\"F.Cu\"], em_layers = [\"B.Cu\"])\n"));
    assert!(codes(&outside).contains(&"impedance.em_outside_layers".to_string()));
    let unknown = board(&format!("{dp}em_layers = [\"In7.Cu\"])\n"));
    assert!(codes(&unknown).contains(&"spec.layer".to_string()));
    let within = board(&format!("{dp}layers = [\"F.Cu\", \"B.Cu\"], em_layers = [\"B.Cu\"])\n"));
    assert!(check(&within).ok, "{:#?}", check(&within).facts);
    let path = board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", em_layers = [\"B.Cu\"])\n");
    assert!(codes(&path).contains(&"impedance.em_without_impedance".to_string()));
}

#[test]
fn one_property_written_twice_with_two_values_conflicts() {
    let d = board("Rail(\"3V3\", nominal = 3.0, tol_pct = 3, source = \"other\")\n");
    let r = check(&d);
    let f = r.facts.iter().find(|f| f.code == "spec.conflict").expect("fact");
    assert_eq!(f.related.len(), 1);
}

#[test]
fn a_library_dict_splices_cited_numbers_and_two_lines_on_one_pair_are_one_requirement() {
    // Direction §0.7: no standards in the language. A library dict is plain keywords with its citation as source=, and
    // a second statement on the same Pair gives the fields the first does not: one requirement, one home per field.
    let extra = "load(\"@pcbc//std/usb.star\", \"usb2_hs\")\nDP = Net(\"DP\")\nDN = Net(\"DN\")\nPair(\"DP\", \"DN\", **usb2_hs)\nPair(\"DP\", \"DN\", gap_mm = 0.15, skew_ps = 10, source = \"board\")\n";
    let d = board(extra);
    let pair = d.spec.iter().find(|r| r.id == "Pair(DP/DN)").unwrap();
    let ReqBody::Pair { z_diff_ohm, .. } = &pair.body else { panic!() };
    assert!(
        matches!(&z_diff_ohm.as_ref().unwrap().source, Source::Written { cite: Some(c) } if c.contains("Universal Serial Bus"))
    );
    let r = check(&d);
    let c = codes(&d);
    for gone in ["pair.no_skew", "pair.no_gap", "pair.no_impedance", "timing.twice"] {
        assert!(!c.contains(&gone.to_string()), "{gone}: {c:?}");
    }
    let props: Vec<&str> = r.verdicts.iter().filter(|v| v.req == "Pair(DP/DN)").map(|v| v.property.as_str()).collect();
    assert_eq!(props, ["impedance", "skew", "uncoupled"], "one requirement");
    assert!(!r.verdicts.iter().any(|v| v.req == "Pair(DP/DN)#2"), "merged into the first");
    let skew = r.verdicts.iter().find(|v| v.req == "Pair(DP/DN)" && v.property == Property::Skew).unwrap();
    assert_eq!(skew.affects.len(), 2, "both lines bear on it");
    assert!(has(
        &board("DP = Net(\"DP\")\nDN = Net(\"DN\")\nPair(\"DP\", \"DN\", standard = {})\n"),
        "lang.keyword_elsewhere"
    ));
}

#[test]
fn a_kindless_pair_gets_no_impedance() {
    let d = board("DP = Net(\"DP\")\nDN = Net(\"DN\")\nPair(\"DP\", \"DN\")\n");
    assert!(codes(&d).contains(&"pair.no_impedance".to_string()));
}

#[test]
fn a_statement_in_a_helper_names_its_line_and_the_call_that_ran_it() {
    let helper = "def feed(net, a, b):\n    Path(net, a, b, amps = 0.1)\n";
    let text = format!("{HEAD}load(\"helpers.star\", \"feed\")\nfeed(\"3V3\", \"U1.VOUT\", \"C1.1\")\n");
    let d = load(&[
        ("board.star", &text),
        ("helpers.star", helper),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let f = check(&d).facts.into_iter().find(|f| f.code == "path.no_temp_rise").expect("fact");
    assert_eq!(f.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("helpers.star", 2)));
    assert_eq!(f.trace.iter().map(|s| (s.file.as_str(), s.line)).collect::<Vec<_>>(), [("board.star", 12)]);
    assert!(d.reads.contains_key("helpers.star") && d.reads.contains_key("parts/ldo/ldo.kicad_sym"));
    assert!(d.reads.contains_key("@pcbc//fab/jlcpcb.star"));
}

#[test]
fn a_statement_at_a_helpers_top_level_is_refused() {
    let text = format!("{HEAD}load(\"helpers.star\", \"x\")\n");
    let d = load(&[
        ("board.star", &text),
        ("helpers.star", "x = 1\nNetReq(\"3V3\", volts = 3.3)\n"),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let r = check(&d);
    assert_eq!(r.facts.len(), 1, "{:#?}", r.facts);
    assert_eq!(r.facts[0].code, "load.eval");
    assert!(r.facts[0].message.contains("top level of a loaded file"), "{}", r.facts[0].message);
}

#[test]
fn a_symbol_pin_with_no_pad_fails_when_the_part_loads() {
    let bad = MOD.replace("(pad \"4\" smd rect (at 0 2) (size 2 1))", "");
    let text = HEAD.to_string();
    let d = load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", &bad),
    ]);
    let f = check(&d).facts.into_iter().find(|f| f.code == "part.pin_without_pad").expect("fact");
    assert!(f.message.contains("GND (pad 4)"), "{}", f.message);
    assert_eq!(f.at.as_ref().map(|s| s.file.as_str()), Some("parts/ldo/part.star"));
}

#[test]
fn a_board_with_no_board_statement_fails() {
    let d = load(&[("board.star", "A = Net(\"A\")\n")]);
    assert!(codes(&d).contains(&"board.missing".to_string()));
}

#[test]
fn a_syntax_error_is_the_only_fact() {
    let d = load(&[("board.star", "Board(\n")]);
    let r = check(&d);
    assert_eq!(r.facts.len(), 1, "{:#?}", r.facts);
    assert_eq!(r.facts[0].code, "load.syntax");
}

#[test]
fn a_ground_takes_no_voltage() {
    assert!(codes(&board("NetReq(\"GND\", volts = 0)\n")).contains(&"net.ground_volts".to_string()));
}

#[test]
fn a_supply_with_no_voltage_is_an_error() {
    let d = load(&[(
        "board.star",
        "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\nBoard(fab = jlcpcb_2l_1oz)\nV = Power(\"V\")\n",
    )]);
    let r = check(&d);
    assert_eq!(fact(&r, "rail.missing").severity, Severity::Error, "every rail declares its voltage (direction §0.7)");
}

#[test]
fn a_supplys_voltage_is_its_rails_and_no_safety_gate_stands_in_for_physics() {
    // Direction §0.7: no built-in safety-standard gate; a 120 V rail needs no environment unless an Isolation says so.
    let d = board("HV = Power(\"HV\")\nRail(\"HV\", nominal = 120, tol_pct = 10, source = \"mains\")\nCapacitor(\"C8\", \"1nF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = HV, p2 = GND)\n");
    assert!(check(&d).ok, "{:#?}", check(&d).facts);
    let twice = board("NetReq(\"VIN\", volts = 5, source = \"x\")\n");
    assert!(has(&twice, "net.volts_on_rail"));
    let r = check(&twice);
    let v = r.verdicts.iter().find(|v| v.req == "NetReq(VIN)").unwrap();
    assert_eq!(v.stage, Stage::Spec);
    assert!(has(&board("Rail(\"VIN\", nominal = 5, tol_pct = 5, peak = 5.1, source = \"x\")\n"), "rail.peak_low"));
    assert!(
        has(&board("Rail(\"V2\", tol_pct = 5, source = \"x\")\nV2 = Power(\"V2\")\n"), "lang.missing_argument"),
        "nominal= is required"
    );
}

#[test]
fn a_plane_on_a_layer_the_fab_has_not_is_an_error() {
    assert!(codes(&board("Plane(\"GND\", \"In1.Cu\")\n")).contains(&"plane.layer".to_string()));
}

#[test]
fn an_undeclared_net_name_is_an_error() {
    assert!(codes(&board(
        "Capacitor(\"C2\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = \"V3X\", p2 = GND)\n"
    ))
    .contains(&"net.undeclared".to_string()));
}

#[test]
fn an_unbound_pin_and_an_unknown_pin_are_errors() {
    let c = codes(&board("LDO(\"U2\", VIN = VIN, GND = GND, VOUTX = V3)\n"));
    assert!(c.contains(&"pin.unbound".to_string()) && c.contains(&"pin.unknown".to_string()), "{c:?}");
}

#[test]
fn two_grounds_tied_by_one_two_pin_part_pass_and_untied_grounds_are_noted() {
    let tied = board("AGND = Ground(\"AGND\")\nResistor(\"R9\", \"0R\", package = \"0402\", mpn = \"X\", lcsc = \"C3\", p1 = GND, p2 = AGND)\nBridge(\"GND\", \"AGND\", at = \"R9\")\n");
    let r = check(&tied);
    assert!(
        r.ok && !r.facts.iter().any(|f| f.code.starts_with("bridge") || f.code == "grounds.untied"),
        "{:#?}",
        r.facts
    );
    let untied = board("AGND = Ground(\"AGND\")\nCapacitor(\"C9\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C3\", p1 = AGND, p2 = V3)\n");
    assert!(check(&untied).facts.iter().any(|f| f.code == "grounds.untied"));
}

#[test]
fn every_jlcpcb_profile_loads_with_its_stack() {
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
        let d =
            load(&[("board.star", &format!("load(\"@pcbc//fab/jlcpcb.star\", \"{name}\")\nBoard(fab = {name})\n"))]);
        let fab = &d.board.as_ref().unwrap_or_else(|| panic!("{name}: {:#?}", d.load_facts)).fab;
        assert_eq!(fab.layer_count(), layers, "{name}");
        assert!(matches!(&fab.limits.track_min.source, Source::Fab { cite, .. } if !cite.is_empty()));
    }
}

#[test]
fn two_paths_on_one_link_conflict() {
    let d = board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\")\nPath(\"3V3\", \"C1.1\", \"U1.VOUT\")\n");
    assert!(codes(&d).contains(&"path.link_twice".to_string()));
}

#[test]
fn a_sense_path_on_a_poured_net_is_not_kelvin() {
    let d = board("Plane(\"3V3\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True)\n");
    assert!(codes(&d).contains(&"path.sense_on_plane".to_string()), "{:?}", codes(&d));
    let every = board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True)\n");
    assert!(codes(&every).contains(&"path.sense_every_pad".to_string()), "{:?}", codes(&every));
}

#[test]
fn a_loop_closes_through_two_parts_and_two_nets() {
    let ok = board("Loop(\"C1.1\", \"U1.VOUT\", \"U1.2\", \"C1.2\", max_nh = 2, source = \"x\")\n");
    assert!(check(&ok).ok, "{:#?}", check(&ok).facts);
    let bad = board("Loop(\"C1.1\", \"U1.VIN\", \"U1.2\", max_nh = 2, source = \"x\")\n");
    assert!(codes(&bad).contains(&"loop.step".to_string()));
    let twice =
        board("Loop(\"C1.1\", \"U1.VOUT\", \"U1.2\", \"C1.2\")\nLoop(\"U1.VOUT\", \"U1.2\", \"C1.2\", \"C1.1\")\n");
    assert!(codes(&twice).contains(&"loop.twice".to_string()));
}

/// An Under names its region once (body= or region=), its routes are declared Loops, and its nets and part exist; one
/// with no region is not checked (`under.no_body`), and two on one part are two rules.
#[test]
fn an_under_names_one_region_and_declared_routes() {
    let body = "body = [(-1, -1), (1, -1), (1, 1), (-1, 1)]";
    let ok = board(&format!("Loop(\"C1.1\", \"U1.VOUT\", \"U1.2\", \"C1.2\", max_nh = 2, source = \"x\")\nUnder(\"U1\", nets = [\"3V3\"], routes = [\"C1.1>U1.VOUT>U1.2>C1.2\"], {body}, source = \"x\")\nUnder(\"U1\", region = [(0, 0), (1, 0), (1, 1)], source = \"x\")\n"));
    assert!(check(&ok).ok, "{:#?}", check(&ok).facts);
    let unders: Vec<_> = check(&ok).verdicts.into_iter().filter(|v| v.property == pcbc_model::Property::Under).collect();
    assert_eq!(unders.iter().map(|v| v.req.as_str()).collect::<Vec<_>>(), ["Under(U1)", "Under(U1)#2"]);
    let two = board(&format!("Under(\"U1\", {body}, region = [(0, 0), (1, 0), (1, 1)], source = \"x\")\n"));
    assert!(codes(&two).contains(&"under.two_regions".to_string()), "{:?}", codes(&two));
    let route = board(&format!("Under(\"U1\", routes = [\"C1.1>U1.VOUT>U1.2>C1.2\"], {body}, source = \"x\")\n"));
    assert!(codes(&route).contains(&"under.route".to_string()), "{:?}", codes(&route));
    let none = board("Under(\"U1\", nets = [\"3V3\"], source = \"x\")\n");
    assert!(codes(&none).contains(&"under.no_body".to_string()), "{:?}", codes(&none));
    let part = board(&format!("Under(\"U9\", {body}, source = \"x\")\n"));
    assert!(codes(&part).contains(&"spec.unknown_part".to_string()), "{:?}", codes(&part));
}

/// A Thermal is a requirement only (owner, 2026-10-31): the watts and one limit, a rise or a junction temperature.
/// How the heat leaves is layout's, so a land with no plane of its net, a passive's pad and a profile that fills no via
/// are not refused here; the verdict waits for verify.
#[test]
fn a_thermal_states_its_watts_and_one_limit() {
    for land in [
        "Thermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n",
        "Thermal(\"C1.2\", watts = 0.1, rise_c = 20, source = \"x\")\n",
    ] {
        let r = check(&board(land));
        assert!(r.ok, "no plane, a passive's pad, no via fill: none is the requirement's: {:#?}", r.facts);
        let v = r.verdicts.iter().find(|v| v.property == Property::Thermal).unwrap();
        assert_eq!(v.stage, Stage::Verify, "{v:#?}");
    }
    let none = check(&board("Thermal(\"U1.4\", watts = 0.5, source = \"x\")\n"));
    let f = fact(&none, "thermal.no_rise");
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!(none.verdicts.iter().find(|v| v.property == Property::Thermal).unwrap().stage, Stage::Spec);
    let both = board("Thermal(\"U1.4\", watts = 0.5, rise_c = 20, tj_max_c = 125, source = \"x\")\n");
    assert!(codes(&both).contains(&"thermal.two_limits".to_string()));
    // A junction limit is a rise only over the board's ambient.
    let tj = board("Thermal(\"U1.4\", watts = 0.5, tj_max_c = 125, source = \"x\")\n");
    assert!(codes(&tj).contains(&"thermal.no_ambient".to_string()));
    let with = |ambient: f64| {
        let head = HEAD.replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("Board(fab = jlcpcb_2l_1oz, ambient_c = {ambient}, source = \"enclosure\")"),
        );
        let text = format!("{head}Thermal(\"U1.4\", watts = 0.5, tj_max_c = 125, source = \"x\")\n");
        load(&[
            ("board.star", &text),
            ("parts/ldo/part.star", PART),
            ("parts/ldo/ldo.kicad_sym", SYM),
            ("parts/ldo/ldo.kicad_mod", MOD),
            ("parts/ldo/ldo.step", "3D"),
        ])
    };
    assert!(check(&with(40.0)).ok, "{:#?}", check(&with(40.0)).facts);
    assert!(codes(&with(130.0)).contains(&"thermal.tj_under_ambient".to_string()));
}

#[test]
fn any_two_nets_are_a_pair_whatever_their_names() {
    // Direction §0.7: the emitted files name a pair so KiCad's pair rules apply; the board's names are its own.
    let d = board("A = Net(\"DP\")\nB = Net(\"DM\")\nPair(\"DP\", \"DM\", z_diff_ohm = 90, source = \"x\")\n");
    assert!(!codes(&d).iter().any(|c| c.contains("kicad")), "{:?}", codes(&d));
}

#[test]
fn a_pair_member_with_three_pads_needs_one_path() {
    let extra = "P = Net(\"DP\")\nN = Net(\"DN\")\nResistor(\"R1\", \"1\", package = \"0402\", mpn = \"X\", lcsc = \"C9\", p1 = P, p2 = N)\n\
                 Resistor(\"R2\", \"1\", package = \"0402\", mpn = \"X\", lcsc = \"C9\", p1 = P, p2 = N)\n\
                 Resistor(\"R3\", \"1\", package = \"0402\", mpn = \"X\", lcsc = \"C9\", p1 = P, p2 = GND)\n\
                 Pair(\"DP\", \"DN\", z_diff_ohm = 90, source = \"x\")\n";
    let d = board(extra);
    let f: Vec<_> = check(&d).facts.into_iter().filter(|f| f.code == "timing.member_path").collect();
    assert_eq!(f.len(), 1, "only DP has three pads: {f:#?}");
    assert!(f[0].message.contains("DP has 3 pads"));
}

#[test]
fn overlapping_pads_and_a_pad_with_two_pins_fail_when_the_part_loads() {
    let sym = SYM.replace("(name \"VOUT\") (number \"3\")", "(name \"VOUT\") (number \"1\")");
    let land = MOD.replace("(pad \"2\" smd rect (at 0 0)", "(pad \"2\" smd rect (at -0.8 0)");
    let d = load(&[
        ("board.star", HEAD),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", &sym),
        ("parts/ldo/ldo.kicad_mod", &land),
    ]);
    let c = codes(&d);
    assert!(c.contains(&"part.pad_two_pins".to_string()) && c.contains(&"part.pads_touch".to_string()), "{c:?}");
}

#[test]
fn a_board_may_loop_and_format_and_has_no_print() {
    let looped = board("for i in range(2):\n    Capacitor(f\"C{i + 10}\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = V3, p2 = GND)\n");
    assert!(check(&looped).ok, "{:#?}", check(&looped).facts);
    assert!(looped.instance("C10").is_some() && looped.instance("C11").is_some());
    let printed = board("print(1)\n");
    assert_eq!(codes(&printed), ["load.eval"], "a board writes nothing to stdout, where the JSON goes");
}

// ---- refutation round 1 (2026-10-26): each test fails if its rule is taken out --------------------------------

fn has(design: &Design, code: &str) -> bool {
    check(design).facts.iter().any(|f| f.code == code)
}

fn fact<'a>(r: &'a crate::Report, code: &str) -> &'a pcbc_model::Fact {
    r.facts.iter().find(|f| f.code == code).unwrap_or_else(|| panic!("no {code}: {:#?}", r.facts))
}

const C2: &str = "Capacitor(\"C2\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = V3, p2 = GND)\n";

#[test]
fn a_signal_nets_voltage_is_not_checks_to_require() {
    // Direction §0.7: a signal net's voltage is derived from the parts that drive it (compile), so check asks for none.
    let d = board("S = Net(\"S\")\nCapacitor(\"C8\", \"1nF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = S, p2 = GND)\n");
    assert!(check(&d).ok);
    assert!(codes(&d).is_empty(), "{:#?}", check(&d).facts);
}

#[test]
fn a_source_is_text_and_every_number_is_source_checked() {
    let empty = board("Rail(\"3V3\", nominal = 3.3, tol_pct = 3, source = \" \")\n");
    assert!(has(&empty, "lang.type"), "an empty source= is refused");
    let r = check(&board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", vias_max = 3)\n"));
    assert_eq!(fact(&r, "spec.no_source").items, ["vias_max"]);
    assert!(has(
        &board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", vias = False, vias_max = 3, source = \"x\")\n"),
        "path.vias_conflict"
    ));
}

#[test]
fn board_environment_numbers_carry_a_source() {
    let text = |extra: &str| {
        HEAD.replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("Board(fab = jlcpcb_2l_1oz, ambient_c = -20, altitude_m = 3000{extra})"),
        )
    };
    let none = load(&[
        ("board.star", &text("")),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let r = check(&none);
    assert_eq!(fact(&r, "board.no_source").items, ["ambient_c", "altitude_m"]);
    assert_eq!(none.board.unwrap().environment.ambient_c.unwrap().value, -20.0, "a freezer is a valid environment");
    let cited = load(&[
        ("board.star", &text(", source = \"enclosure spec rev B\"")),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    assert!(!has(&cited, "board.no_source"));
    let bad = HEAD.replace(
        "Board(fab = jlcpcb_2l_1oz)",
        "Board(fab = jlcpcb_2l_1oz, pollution_degree = 0, overvoltage_category = 9)",
    );
    let d = load(&[
        ("board.star", &bad),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let c = codes(&d);
    assert!(c.contains(&"lang.type".to_string()) && !c.contains(&"board.missing".to_string()), "{c:?}");
}

#[test]
fn isolation_takes_peak_and_rms_apart() {
    let one = board("Isolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, insulation = \"basic\", source = \"x\")\n");
    assert!(has(&one, "lang.missing_argument"), "volts_rms= is required");
    let both = board("Isolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, volts_rms = 283, insulation = \"basic\", source = \"x\")\n");
    let r = check(&both);
    let iso: Vec<_> = r.verdicts.iter().filter(|v| v.req.starts_with("Isolation")).collect();
    // An Isolation's clearance and creepage are KiCad DRC's (§37.18): pcbc judges nothing of it, so its one verdict is
    // the statement's, saying why.
    assert_eq!(iso.iter().map(|v| v.property).collect::<Vec<_>>(), [Property::Statement]);
    // With the environment given, the statement verdict says DRC holds the spacing, and that compile derives no IEC
    // 60664-1 spacing for it yet.
    let env = format!("{HEAD}Isolation(a = [\"VIN\"], b = [\"3V3\"], volts = 400, volts_rms = 283, insulation = \"basic\", source = \"x\")\n")
        .replace("Board(fab = jlcpcb_2l_1oz)", "Board(fab = jlcpcb_2l_1oz, pollution_degree = 2, overvoltage_category = 2, source = \"x\")");
    let d = load(&[
        ("board.star", &env),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let r = check(&d);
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
    assert!(has(&board("Rail(\"VIN\", nominal = 5, tol_pct = 500, source = \"x\")\n"), "lang.type"));
    assert!(has(&board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", vias_max = 4294967296)\n"), "lang.type"));
    let ok = board("VN = Power(\"VNEG\")\nRail(\"VNEG\", nominal = -12, tol_pct = 5, source = \"op-amp rail\")\n");
    assert!(!has(&ok, "lang.type"), "a negative rail is a voltage");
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

fn fab_board(dk: &str, extra: &str, rest: &str) -> Design {
    let head = HEAD.replace(
        "Board(fab = jlcpcb_2l_1oz)",
        &format!("{}Board(fab = F)", FAB.replace("DK", dk).replace("EXTRA", extra)),
    );
    let text = format!("{head}{rest}");
    load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ])
}

#[test]
fn a_fab_profile_is_checked_key_by_key() {
    let ok = fab_board("4.5", "", "");
    let fab = &ok.board.as_ref().unwrap_or_else(|| panic!("{:#?}", ok.load_facts)).fab;
    let pcbc_model::StackItem::Dielectric { dk, .. } = &fab.stack[1] else { panic!() };
    assert!(
        matches!(&dk.source, Source::Fab { cite, .. } if cite == "Isola 370HR datasheet"),
        "a stack number carries its own source"
    );
    let pcbc_model::StackItem::Copper { thickness, .. } = &fab.stack[0] else { panic!() };
    assert!(matches!(&thickness.source, Source::Fab { cite, .. } if cite == "acme caps"));
    assert!(fab.z_bias_se.is_none(), "no calibration is none, not 1.0");
    assert_eq!(codes(&fab_board("0.5", "", "")), ["lang.type"], "dk below 1 is not physical");
    let typo = fab_board("4.5", "assembly = {\"service\": \"ACME\", \"require_lcsc\": True, \"source\": \"x\"}", "");
    assert_eq!(codes(&typo), ["lang.unknown_keyword"]);
    let yes = fab_board("4.5", "assembly = {\"service\": \"ACME\", \"requires_lcsc\": \"yes\", \"source\": \"x\"}", "");
    assert_eq!(codes(&yes), ["lang.type"]);
    let missing = fab_board("4.5", "assembly = {\"service\": \"ACME\", \"source\": \"x\"}", "");
    assert_eq!(codes(&missing), ["lang.missing_argument"]);
    let free = fab_board("4.5", "via_fill = \"not offered\"", "");
    assert_eq!(codes(&free), ["lang.type"], "via_fill is an IPC-4761 type");
    let row = fab_board(
        "4.5",
        "rows = [{\"structure\": \"diff\", \"z_ohm\": 90, \"width_mm\": 0.2, \"ref_h_mm\": 0.2, \"source\": \"x\"}]",
        "",
    );
    assert_eq!(codes(&row), ["fab.row"], "a diff row names its gap");
    let odd = fab_board(
        "4.5",
        "rows = [{\"structure\": \"coplanar-ish\", \"z_ohm\": 90, \"width_mm\": 0.2, \"ref_h_mm\": 0.2, \"source\": \"x\"}]",
        "",
    );
    assert_eq!(codes(&odd), ["lang.type"]);
    // A row says what it was solved over: without its reference height it would hold on any layer.
    let unplaced =
        fab_board("4.5", "rows = [{\"structure\": \"se\", \"z_ohm\": 50, \"width_mm\": 0.2, \"source\": \"x\"}]", "");
    assert_eq!(codes(&unplaced), ["lang.missing_argument"]);
    let filled = fab_board(
        "4.5",
        "via_fill = \"VII\", cite = {\"via_fill\": \"acme order form\"}",
        "Plane(\"GND\", \"B.Cu\")\nThermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n",
    );
    assert!(check(&filled).ok, "{:#?}", check(&filled).facts);
    // The via a profile places must be one it makes; the width standard is the profile's.
    let small = load(&[(
        "board.star",
        &format!(
            "{}Board(fab = F)\n",
            FAB.replace("DK", "4.5")
                .replace("via_drill_mm = 0.3, via_diameter_mm = 0.5", "via_drill_mm = 0.1, via_diameter_mm = 0.5")
                .replace("EXTRA", "")
        ),
    )]);
    assert!(small.load_facts.iter().any(|f| f.code == "fab.via"), "{:#?}", small.load_facts);
    assert_eq!(ok.board.as_ref().unwrap().fab.width_standard, pcbc_model::WidthStandard::Max);
    // Direction §0.4b: the profile or Board() names the width standard; Board()'s takes its source=.
    let named = |board_line: &str| {
        let head = HEAD.replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("{}{board_line}", FAB.replace("DK", "4.5").replace("EXTRA", "")),
        );
        load(&[
            ("board.star", &head),
            ("parts/ldo/part.star", PART),
            ("parts/ldo/ldo.kicad_sym", SYM),
            ("parts/ldo/ldo.kicad_mod", MOD),
        ])
    };
    let own = named("Board(fab = F, width_standard = \"ipc2221\", source = \"owner, 2026-10-28\")");
    let fab = &own.board.as_ref().unwrap().fab;
    assert_eq!(fab.width_standard, pcbc_model::WidthStandard::Ipc2221);
    assert_eq!(fab.width_standard_source, pcbc_model::Source::Written { cite: Some("owner, 2026-10-28".into()) });
    assert!(!has(&own, "board.no_source"));
    let r = check(&named("Board(fab = F, width_standard = \"ipc2221\")"));
    assert_eq!(fact(&r, "board.no_source").items, ["width_standard"]);
}

#[test]
fn a_single_ended_impedance_needs_its_band() {
    let d = board("Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", z_se_ohm = 50, reference = \"GND\", source = \"x\")\n");
    assert!(has(&d, "path.no_tolerance"));
    let v = check(&d).verdicts.into_iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Spec);
    assert!(v.reason.contains("path.no_tolerance"));
    let ok = board("Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", z_se_ohm = 50, z_tol_pct = 10, reference = \"GND\", source = \"x\")\n");
    let v = check(&ok).verdicts.into_iter().find(|v| v.property == Property::Impedance).unwrap();
    assert!(v.reason.contains("uncalibrated"), "the 2-layer profile has no calibration: {}", v.reason);
}

#[test]
fn a_complete_pair_is_judged_at_verify_whatever_its_names() {
    let d = board("A = Net(\"DP\")\nB = Net(\"DM\")\nPair(\"DP\", \"DM\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.2, skew_ps = 5, uncoupled_mm = 2, source = \"x\")\n");
    let r = check(&d);
    let stage = |p: Property| r.verdicts.iter().find(|v| v.property == p).unwrap().stage;
    assert_eq!(stage(Property::Impedance), Stage::Verify);
    assert_eq!(stage(Property::Skew), Stage::Verify);
    assert_eq!(stage(Property::Uncoupled), Stage::Verify);
}

/// A pin's pads in the middle of a Path are one station, joined inside the part: a Path with no current is accepted
/// (a flow-through ESD array's pads 1 and 6); one with amps= is not, since its current would pass inside the part.
#[test]
fn a_pin_of_several_pads_is_a_middle_station() {
    let mid = board(&format!("{C2}Path(\"GND\", \"C1.2\", \"U1.GND\", \"C2.2\")\n"));
    assert!(!codes(&mid).iter().any(|c| c.starts_with("path.")), "{:?}", codes(&mid));
    // With a current the Path would pass it between the pin's pads inside the part, which nothing rates.
    let amps = board(&format!("{C2}Path(\"GND\", \"C1.2\", \"U1.GND\", \"C2.2\", amps = 1, temp_rise_c = 10, source = \"x\")\n"));
    assert!(has(&amps, "path.mid_station_pads"), "{:?}", codes(&amps));
}

#[test]
fn a_path_on_a_pair_or_bus_member_names_stations_only() {
    let extra = "P = Net(\"DP\")\nN = Net(\"DN\")\nResistor(\"R1\", \"1\", package = \"0402\", mpn = \"X\", lcsc = \"C9\", p1 = P, p2 = N)\n\
                 Resistor(\"R2\", \"1\", package = \"0402\", mpn = \"X\", lcsc = \"C9\", p1 = P, p2 = N)\n";
    let pair = board(&format!("{extra}Pair(\"DP\", \"DN\", z_diff_ohm = 90, length_mm = 50, source = \"x\")\nPath(\"DP\", \"R1.1\", \"R2.1\", length_mm = 10, source = \"x\")\n"));
    assert!(has(&pair, "path.pair_member_field"));
    let bus = board(&format!("{extra}Bus(\"DP\", \"DN\", skew_ps = 10, source = \"x\")\nPath(\"DP\", \"R1.1\", \"R2.1\", length_mm = 10, source = \"x\")\n"));
    assert!(has(&bus, "path.bus_member_length"));
}

#[test]
fn the_python_path_refusals_hold() {
    let t = |extra: &str, code: &str| {
        let d = board(&format!("{C2}{extra}"));
        assert!(has(&d, code), "{code} for {extra}: {:?}", codes(&d));
    };
    t("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, source = \"x\")\nPath(\"3V3\", \"C1.1\", \"C2.1\", amps = 2, temp_rise_c = 10, source = \"x\")\n", "path.balance");
    t("Path(\"3V3\", \"U1.VOUT\", \"C1.1\")\nPath(\"3V3\", \"C1.1\", \"C2.1\")\nPath(\"3V3\", \"C2.1\", \"U1.VOUT\")\n", "path.cycle");
    t("Path(\"3V3\", \"C1.1\", \"U1.VOUT\", sense = True)\n", "path.sense_backwards");
    t(
        "Path(\"3V3\", \"U1.VOUT\", \"C1.1\")\nPath(\"3V3\", \"C2.1\", \"C1.1\", sense = True)\n",
        "path.sense_backwards",
    );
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
    let fine = board(&format!("{C2}Path(\"3V3\", \"U1.VOUT\", \"C1.1\", sense = True)\nPath(\"3V3\", \"U1.VOUT\", \"C2.1\", amps = 0.5, temp_rise_c = 10, source = \"x\")\n"));
    assert!(check(&fine).ok, "{:#?}", check(&fine).facts);
}

const SW_SYM: &str = r#"(kicad_symbol_lib (symbol "SW" (symbol "SW_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2")))))"#;
const SW_MOD: &str =
    r#"(footprint "SW" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)))"#;

#[test]
fn symmetric_is_refused_where_a_turn_moves_a_pin_onto_another() {
    let part = |sym: &str| {
        let text = format!("{HEAD}S = part(\"parts/sw\")\nS(\"SW1\", VIN = VIN, GND = GND)\n");
        load(&[
            ("board.star", &text),
            ("parts/ldo/part.star", PART),
            ("parts/ldo/ldo.kicad_sym", SYM),
            ("parts/ldo/ldo.kicad_mod", MOD),
            ("parts/sw/part.star", "part = Component(name = \"SW\", prefix = \"SW\", device = \"switch\", mpn = \"S\", manufacturer = \"A\", lcsc = \"C5\", symmetric = [180])"),
            ("parts/sw/sw.kicad_sym", sym),
            ("parts/sw/sw.kicad_mod", SW_MOD),
        ])
    };
    let r = check(&part(SW_SYM));
    let f = fact(&r, "part.symmetric");
    assert!(f.message.contains("pin VIN (pad 1, power_in) lands on pin GND (pad 2, power_in)"), "{}", f.message);
    let plain = SW_SYM
        .replace("power_in line (at 0 0 0) (name \"VIN\")", "passive line (at 0 0 0) (name \"1\")")
        .replace("power_in line (at 0 0 0) (name \"GND\")", "passive line (at 0 0 0) (name \"2\")");
    let text = format!("{HEAD}S = part(\"parts/sw\")\nS(\"SW1\", p1 = VIN, p2 = GND)\n");
    let d = load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
        ("parts/sw/part.star", "part = Component(name = \"SW\", prefix = \"SW\", device = \"switch\", mpn = \"S\", manufacturer = \"A\", lcsc = \"C5\", symmetric = [180])"),
        ("parts/sw/sw.kicad_sym", &plain),
        ("parts/sw/sw.kicad_mod", SW_MOD),
    ]);
    assert!(!has(&d, "part.symmetric"), "two plain numbered passive pins are interchangeable: {:?}", codes(&d));
}

#[test]
fn a_generic_passive_is_its_own_declaration_on_kicads_land() {
    let lines = |order: &[usize]| {
        let all = [
            "Resistor(\"R1\", \"1k\", package = \"0402\", mpn = \"M\", lcsc = \"C21190\", p1 = V3, p2 = GND)\n",
            "Resistor(\"R2\", \"1k\", package = \"0402\", mpn = \"M\", lcsc = \"C99999\", p1 = V3, p2 = GND)\n",
            "Resistor(\"R3\", \"1k\", package = \"0402\", mpn = \"M\", p1 = V3, p2 = GND)\n",
        ];
        board(&order.iter().map(|i| all[*i]).collect::<String>())
    };
    for order in [[0, 1, 2], [2, 0, 1]] {
        let d = lines(&order);
        let c = codes(&d);
        let notes: Vec<String> =
            check(&d).facts.iter().filter(|f| f.severity == Severity::Note).map(|f| f.code.clone()).collect();
        assert!(
            notes.contains(&"part.lcsc".to_string()) && c.contains(&"part.passive_mismatch".to_string()),
            "{order:?}: {c:?} {notes:?}"
        );
    }
    let d = board("");
    let c1 = d.part(&d.instance("C1").unwrap().part).unwrap();
    assert_eq!(c1.pads.len(), 2);
    assert!(c1.pads.iter().all(|p| p.size.0 > 0.0 && p.size.1 > 0.0 && p.at != (0.0, 0.0)), "{:?}", c1.pads);
    assert!(d.reads.contains_key("@pcbc//footprints/C_0402_1005Metric.kicad_mod"));
    assert_eq!(d.instance("C1").unwrap().quantity.as_ref().unwrap().value, 1e-6);
    assert!(has(
        &board("Capacitor(\"C9\", \"banana\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = V3, p2 = GND)\n"),
        "part.value"
    ));
}

#[test]
fn a_pin_is_bound_once_by_one_spelling_or_left_nc_on_purpose() {
    let plain = SW_SYM
        .replace("power_in line (at 0 0 0) (name \"VIN\")", "passive line (at 0 0 0) (name \"1\")")
        .replace("power_in line (at 0 0 0) (name \"GND\")", "passive line (at 0 0 0) (name \"2\")");
    let with = |call: &str| {
        let text = format!("{HEAD}X = Net(\"X\")\nS = part(\"parts/sw\")\n{call}\n");
        load(&[
            ("board.star", &text),
            ("parts/ldo/part.star", PART),
            ("parts/ldo/ldo.kicad_sym", SYM),
            ("parts/ldo/ldo.kicad_mod", MOD),
            (
                "parts/sw/part.star",
                "part = Component(name = \"SW\", prefix = \"SW\", device = \"switch\", mpn = \"S\", manufacturer = \"A\", lcsc = \"C5\")",
            ),
            ("parts/sw/sw.kicad_sym", &plain),
            ("parts/sw/sw.kicad_mod", SW_MOD),
        ])
    };
    // The refutation's case: p1= and then "1" through a splat; the last one silently won.
    let twice = with("S(\"SW1\", p1 = X, **{\"1\": VIN, \"2\": GND})");
    let c = codes(&twice);
    assert!(c.contains(&"instance.pin_spelling".to_string()), "{c:?}");
    assert_eq!(
        twice.instance("SW1").unwrap().pins.get("1").map(String::as_str),
        Some("X"),
        "the refused binding is not taken"
    );
    // A refused spelling is one fact per pin, not also `pin.unbound` for the same pins.
    let spelled = codes(&with("S(\"SW1\", **{\"1\": X, \"2\": GND})"));
    assert_eq!(spelled.iter().filter(|c| *c == "instance.pin_spelling").count(), 2, "{spelled:?}");
    assert!(!spelled.contains(&"pin.unbound".to_string()), "{spelled:?}");
    assert!(check(&with("S(\"SW1\", p1 = X, p2 = GND)\nResistor(\"R5\", \"1k\", package = \"0402\", mpn = \"M\", lcsc = \"C1\", p1 = X, p2 = GND)")).ok);
    let nc = board("LDO(\"U2\", VIN = VIN, GND = GND, VOUT = NC)\n");
    assert!(check(&nc).ok, "{:#?}", check(&nc).facts);
    assert_eq!(nc.instance("U2").unwrap().no_connect, ["VOUT"]);
    assert!(has(&board("LDO(\"U2\", VIN = VIN, GND = GND, VOUT = V3, IO9 = NC)\n"), "pin.unknown"));
    assert!(has(&board("LDO(\"U.2\", VIN = VIN, GND = GND, VOUT = V3)\n"), "instance.reference"));
}

const SW_CROSS: &str = r#"(kicad_symbol_lib (symbol "X" (symbol "X_1_1"
    (pin passive line (at 0 0 0) (name "1") (number "2"))
    (pin passive line (at 0 0 0) (name "2") (number "1")))))"#;

#[test]
fn a_pin_name_that_is_another_pins_pad_is_ambiguous() {
    let text = format!(
        "{HEAD}X = part(\"parts/x\")\nX(\"J1\", p1 = V3, p2 = GND)\nPath(\"3V3\", \"J1.1\", \"C1.1\")\nBound = 1\n"
    );
    let d = load(&[
        ("board.star", &text),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
        (
            "parts/x/part.star",
            "part = Component(name = \"X\", prefix = \"J\", device = \"connector\", mpn = \"X\", manufacturer = \"A\", lcsc = \"C5\")",
        ),
        ("parts/x/x.kicad_sym", SW_CROSS),
        ("parts/x/x.kicad_mod", SW_MOD),
    ]);
    assert!(has(&d, "spec.ambiguous_pin"), "{:?}", codes(&d));
}

#[test]
fn a_part_that_does_not_load_hides_no_later_fact() {
    let d = board("N = part(\"parts/nope\")\nN(\"U9\", A = VIN)\nNetReq(\"NOT_A_NET\", volts = 1, source = \"x\")\n");
    let c = codes(&d);
    assert!(c.contains(&"part.load".to_string()) && c.contains(&"spec.unknown_net".to_string()), "{c:?}");
    let failed_net = board("Z = Net(\"Z\", kind = \"power\")\nResistor(\"R9\", \"1k\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = Z, p2 = GND)\n");
    let c = codes(&failed_net);
    assert_eq!(
        c.iter()
            .filter(|c| c.starts_with("lang") || c.starts_with("net.undeclared") || c.starts_with("instance"))
            .count(),
        1,
        "{c:?}"
    );
    let builder = board("X = Copper(\"F.Cu\", -1)\n");
    assert_eq!(codes(&builder), ["lang.type"], "a value builder's own code, not load.eval");
}

#[test]
fn an_empty_requirement_still_ends_in_a_verdict() {
    let d = board("S = Net(\"S\")\nCapacitor(\"C8\", \"1nF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = S, p2 = GND)\nNetReq(\"S\")\nV9 = Power(\"V9\")\nRail(\"V9\", nominal = 5, tol_pct = 5)\nCapacitor(\"C9\", \"1nF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = V9, p2 = GND)\n");
    let r = check(&d);
    assert!(has(&d, "spec.empty"));
    assert!(r.facts.iter().any(|f| f.code == "rail.partial" && f.items.len() == 4), "{:#?}", r.facts);
    for req in &d.spec {
        assert!(r.verdicts.iter().any(|v| v.req == req.id), "{} has no verdict", req.id);
    }
}

#[test]
fn a_fact_belongs_to_its_requirement_by_id_not_by_line() {
    let helper =
        "def feed():\n    Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"x\")\n";
    let text = format!("{HEAD}load(\"helpers.star\", \"feed\")\nfeed()\nfeed()\n");
    let d = load(&[
        ("board.star", &text),
        ("helpers.star", helper),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let r = check(&d);
    let stage = |req: &str| {
        r.verdicts
            .iter()
            .find(|v| v.req == req && v.property == Property::Topology)
            .unwrap_or_else(|| panic!("{req}: {:#?}", r.verdicts))
            .stage
    };
    assert_eq!(stage("Path(3V3:U1.VOUT>C1.1)#2"), Stage::Spec, "the second statement carries the link twice");
    assert_eq!(stage("Path(3V3:U1.VOUT>C1.1)"), Stage::Verify, "the first is not blocked by the second's fact");
}

#[test]
fn untied_grounds_name_the_parts_that_bind_both() {
    let d = board("AGND = Ground(\"AGND\")\nLDO(\"U2\", VIN = VIN, GND = AGND, VOUT = V3)\nCapacitor(\"C9\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C3\", p1 = AGND, p2 = V3)\nLDO(\"U3\", VIN = AGND, GND = GND, VOUT = V3)\n");
    let r = check(&d);
    let f = fact(&r, "grounds.untied");
    assert!(f.message.contains("U3 binds both"), "{}", f.message);
    assert_eq!(f.items, ["U3"]);
    assert_eq!(f.related.len(), 1);
}

#[test]
fn every_code_a_rule_names_is_explained() {
    let known: Vec<&str> = crate::CODES.iter().map(|c| c.code).collect();
    for c in crate::verdicts::UNRESOLVED {
        assert!(known.contains(c), "{c}");
    }
    for body in [
        ReqBody::NetReq { volts: None, rise_ps: None, pf_max: None, span_mm: None, noise_mv: None },
        ReqBody::Rail { nominal: None, tol_pct: None, peak: None, ripple_mv: None, transient_mv: None, step_a: None, step_ns: None },
        ReqBody::Pair {
            z_diff_ohm: None,
            z_tol_pct: None,
            skew_ps: None,
            uncoupled_mm: None,
            gap_mm: None,
            layers: None,
            em_layers: None,
            reference: None,
            length_mm: None,
            vias_max: None,
        },
        ReqBody::Bus { clock_hz: None, skew_ps: None, length_mm: None },
        ReqBody::Loop { max_nh: None },
        ReqBody::Thermal { watts: None, rise_c: None, tj_max_c: None },
        ReqBody::KeepAway { mm: None },
        ReqBody::Isolation { volts: None, volts_rms: None, insulation: None },
    ] {
        for (_, _, _, _, blockers) in crate::verdicts::plan(&body) {
            for c in *blockers {
                assert!(known.contains(c), "{c}");
            }
        }
    }
}

#[test]
fn a_part_placed_by_a_helper_carries_the_call_that_placed_it() {
    let helper = "def ldo(part, ref, vin):\n    part(ref, VIN = vin)\n";
    let text = format!("{HEAD}load(\"helpers.star\", \"ldo\")\nldo(LDO, \"U2\", VIN)\n");
    let d = load(&[
        ("board.star", &text),
        ("helpers.star", helper),
        ("parts/ldo/part.star", PART),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
    ]);
    let r = check(&d);
    let f = fact(&r, "pin.unbound");
    assert_eq!(f.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("helpers.star", 2)));
    assert_eq!(f.trace.iter().map(|s| (s.file.as_str(), s.line)).collect::<Vec<_>>(), [("board.star", 12)]);
    assert_eq!(f.items, ["GND", "VOUT"]);
}

/// A diode fetched with KiCad's land and JLC's own footprint beside it: `files` is the part directory's.
fn diode(files: &[(&str, &str)], part: &str) -> crate::Report {
    let board = "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\nA = Net(\"A\")\nGND = Ground(\"GND\")\nD = part(\"parts/d\")\nD(\"D1\", A = A, K = GND)\nBoard(fab = jlcpcb_2l_1oz)\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = A, p2 = GND)\n";
    let mut all: Vec<(&str, &str)> = vec![("board.star", board), ("parts/d/part.star", part)];
    all.extend_from_slice(files);
    check(&load(&all))
}

const D_SYM: &str = r#"(kicad_symbol_lib (symbol "D" (symbol "D_1_1" (pin passive line (at 0 0 0) (name "A") (number "1")) (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;
const D_MOD: &str = r#"(footprint "D" (pad "1" smd rect (at -0.8 0) (size 0.8 0.8)) (pad "2" smd rect (at 0.8 0) (size 0.8 0.8)) (model "d.step"))"#;
const D_PART: &str = r#"part = Component(name = "D", prefix = "D", device = "diode", mpn = "D", manufacturer = "A", lcsc = "C9", symbol = "d.kicad_sym", footprint = "d.kicad_mod")"#;

/// Direction §4d, the Python tree's cpl.registration: a part whose orientation matters with no JLC footprint on disk
/// is not registered (an error); JLC's land beside it registers through JLC's own symbol's cathode, here turned 180
/// degrees (JLC numbers the cathode 1); a JLC land that fits at no quarter turn is a wrong land.
#[test]
fn a_parts_registration_against_jlcs_footprint() {
    let none =
        diode(&[("parts/d/d.kicad_sym", D_SYM), ("parts/d/d.kicad_mod", D_MOD), ("parts/d/d.step", "3D")], D_PART);
    let f = fact(&none, "part.registration");
    assert_eq!(f.severity, Severity::Error, "{}", f.message);
    assert!(f.message.contains("no JLC footprint for C9"));
    let jlc_mod = r#"(footprint "J" (property "LCSC Part" "C9") (pad "1" smd rect (at -0.8 0) (size 0.8 0.8)) (pad "2" smd rect (at 0.8 0) (size 0.8 0.8)))"#;
    let jlc_sym = r#"(kicad_symbol_lib (symbol "J" (property "LCSC Part" "C9") (symbol "J_1_1" (pin passive line (at 0 0 0) (name "K") (number "1")) (pin passive line (at 0 0 0) (name "A") (number "2")))))"#;
    let files = [
        ("parts/d/d.kicad_sym", D_SYM),
        ("parts/d/d.kicad_mod", D_MOD),
        ("parts/d/d.step", "3D"),
        ("parts/d/jlc.kicad_mod", jlc_mod),
        ("parts/d/jlc.kicad_sym", jlc_sym),
    ];
    let ok = diode(&files, D_PART);
    let reg = ok.registrations.iter().find(|r| r.part == "parts/d").unwrap();
    assert_eq!((reg.status, reg.theta), (pcbc_model::RegistrationStatus::Registered, Some(180)), "{}", reg.evidence);
    assert!(reg.orientation_matters);
    assert!(!ok
        .facts
        .iter()
        .any(|f| f.code == "part.registration"
            && f.subject == Some(pcbc_model::Subject::Library { part: "parts/d".into() })));
    let wide = r#"(footprint "J" (property "LCSC Part" "C9") (pad "1" smd rect (at -3 0) (size 0.8 0.8)) (pad "2" smd rect (at 3 0) (size 0.8 0.8)))"#;
    let wrong = diode(
        &[
            ("parts/d/d.kicad_sym", D_SYM),
            ("parts/d/d.kicad_mod", D_MOD),
            ("parts/d/d.step", "3D"),
            ("parts/d/jlc.kicad_mod", wide),
            ("parts/d/jlc.kicad_sym", jlc_sym),
        ],
        D_PART,
    );
    let f = fact(&wrong, "part.registration");
    assert!(f.message.contains("no quarter turn") && f.message.contains("wrong land"), "{}", f.message);
    // The board footprint that is JLC's own is registered as it is.
    let own = D_MOD.replace("(footprint \"D\"", "(footprint \"D\" (property \"LCSC Part\" \"C9\")");
    let id = diode(&[("parts/d/d.kicad_sym", D_SYM), ("parts/d/d.kicad_mod", &own), ("parts/d/d.step", "3D")], D_PART);
    let reg = id.registrations.iter().find(|r| r.part == "parts/d").unwrap();
    assert_eq!(reg.status, pcbc_model::RegistrationStatus::Identity);
    assert!(!id.facts.iter().any(|f| f.code == "part.no_3d"));
    let no3d = diode(&[("parts/d/d.kicad_sym", D_SYM), ("parts/d/d.kicad_mod", &own)], D_PART);
    assert!(no3d.facts.iter().any(|f| f.code == "part.no_3d"), "the footprint names d.step and it is not there");
}

/// A reference names its part's kind; a rating names real pins and two-pin ratings sit on two-pin parts.
#[test]
fn a_reference_prefix_and_a_parts_ratings_are_checked() {
    let own = D_MOD.replace("(footprint \"D\"", "(footprint \"D\" (property \"LCSC Part\" \"C9\")");
    let files = [("parts/d/d.kicad_sym", D_SYM), ("parts/d/d.kicad_mod", own.as_str()), ("parts/d/d.step", "3D")];
    let ok = diode(&files, D_PART);
    assert!(ok.ok, "{:#?}", ok.facts);
    let wrong_prefix = D_PART.replace("prefix = \"D\"", "prefix = \"LED\"");
    assert_eq!(fact(&diode(&files, &wrong_prefix), "instance.prefix").items, ["LED"]);
    assert!(crate::circuit::prefix_fits("R_FB_TOP", "R") && crate::circuit::prefix_fits("SW_RST", "SW"));
    assert!(!crate::circuit::prefix_fits("RST1", "R") && !crate::circuit::prefix_fits("U7", "C"));
    let pin = D_PART.replace(")", ", pin_volts_max = {\"Q\": 5}, ratings_source = \"ds\")");
    assert!(diode(&files, &pin).facts.iter().any(|f| f.code == "part.rating_pin"));
    let unsourced = D_PART.replace(")", ", volts_max = 5)");
    assert!(diode(&files, &unsourced).facts.iter().any(|f| f.code == "part.no_source"));
    let three = board("Thing = part(\"parts/ldo\")\n").library[0].clone();
    assert_eq!(three.pins.len(), 3);
    let amps = PART.replace(")", ", amps_max = 1, ratings_source = \"ds\")");
    let d = load(&[
        ("board.star", HEAD),
        ("parts/ldo/part.star", &amps),
        ("parts/ldo/ldo.kicad_sym", SYM),
        ("parts/ldo/ldo.kicad_mod", MOD),
        ("parts/ldo/ldo.step", "3D"),
    ]);
    assert!(has(&d, "part.rating_pins"), "amps_max is a two-pin part's rating");
}

/// A sense Path's far station on a connector is refused by the part's `device=`, never its reference prefix: the same
/// circuit with the connector named CN1 (the refutation's sense_CN board, which passed) and J1.
#[test]
fn a_connector_is_its_device_not_its_prefix() {
    let plain = SW_SYM
        .replace("power_in line (at 0 0 0) (name \"VIN\")", "passive line (at 0 0 0) (name \"1\")")
        .replace("power_in line (at 0 0 0) (name \"GND\")", "passive line (at 0 0 0) (name \"2\")");
    let with = |prefix: &str, device: &str| {
        let text = format!(
            "{HEAD}X = part(\"parts/x\")\nX(\"{prefix}1\", p1 = V3, p2 = GND)\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.1, temp_rise_c = 10, source = \"x\")\nPath(\"3V3\", \"C1.1\", \"{prefix}1.1\", sense = True)\n"
        );
        let part = format!(
            "part = Component(name = \"X\", prefix = \"{prefix}\", device = \"{device}\", mpn = \"X\", manufacturer = \"A\", lcsc = \"C5\")"
        );
        let d = load(&[
            ("board.star", &text),
            ("parts/ldo/part.star", PART),
            ("parts/ldo/ldo.kicad_sym", SYM),
            ("parts/ldo/ldo.kicad_mod", MOD),
            ("parts/x/part.star", &part),
            ("parts/x/x.kicad_sym", &plain),
            ("parts/x/x.kicad_mod", SW_MOD),
        ]);
        check(&d).facts.into_iter().find(|f| f.code == "path.sense_backwards").map(|f| f.message)
    };
    for prefix in ["J", "CN"] {
        let m = with(prefix, "connector").unwrap_or_else(|| panic!("{prefix}: a connector's pad is refused"));
        assert!(m.contains("connector"), "{m}");
    }
    assert!(with("J", "jumper").is_none_or(|m| !m.contains("connector")), "a J that is a jumper is no connector");
}

/// A draw names its station by its pads: `U1.3` is pad 3, pin VOUT's only pad, so it is the station `U1.VOUT` (the
/// refutation's `amps={"D1.1": 0.02}` for the station `D1.A`), and its current reaches the link.
#[test]
fn a_draw_names_its_station_by_its_pads() {
    let d = board("Path(\"3V3\", \"C1.1\", \"U1.VOUT\", amps = {\"U1.3\": 0.2}, temp_rise_c = 10, source = \"x\")\n");
    assert!(!has(&d, "path.draw_station"), "{:?}", codes(&d));
    let st = [pcbc_model::PadRef::parse("C1.1").unwrap(), pcbc_model::PadRef::parse("U1.VOUT").unwrap()];
    let draws = [(
        pcbc_model::PadRef::parse("U1.3").unwrap(),
        pcbc_model::Num::new(0.2, pcbc_model::Unit::A, pcbc_model::Source::Written { cite: None }),
    )];
    assert_eq!(d.link_amps(&st, None, &draws), [Some(0.2)]);
    let wrong =
        board("Path(\"3V3\", \"C1.1\", \"U1.VOUT\", amps = {\"U1.1\": 0.2}, temp_rise_c = 10, source = \"x\")\n");
    let r = check(&wrong);
    let f = fact(&r, "path.draw_station");
    assert!(f.message.contains("U1.VOUT (U1.3)") && f.message.contains("pad(s) U1.1"), "{}", f.message);
}
