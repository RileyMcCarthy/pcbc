//! Boards written as Starlark, loaded by pcbc-lang and checked: each test states one rule.

use crate::check;
use pcbc_model::{Design, ReqBody, Severity, Source, Status};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

const SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "LDO" (symbol "LDO_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin power_in line (at 0 0 0) (name "GND") (number "4"))
    (pin power_out line (at 0 0 0) (name "VOUT") (number "3")))))"#;
const MOD: &str = r#"(footprint "SOT" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 0 0) (size 0.6 1))
  (pad "3" smd rect (at 1 0) (size 0.6 1)) (pad "4" smd rect (at 0 2) (size 2 1)))"#;
const PART: &str = r#"part = Component(name = "LDO1", prefix = "U", mpn = "LDO1", manufacturer = "Acme", lcsc = "C1")"#;

const HEAD: &str = r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
VIN = Power("VIN")
V3 = Power("3V3")
GND = Ground("GND")
LDO = part("parts/ldo")
LDO("U1", VIN = VIN, GND = GND, VOUT = V3)
Capacitor("C1", "1uF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Board(fab = jlcpcb_2l_1oz)
NetReq("VIN", volts = 5, source = "USB")
NetReq("3V3", volts = 3.3, source = "LDO datasheet")
Rail("VIN", tol_pct = 5, source = "USB 2.0")
Rail("3V3", tol_pct = 3, source = "LDO datasheet")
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
    assert!(r.facts.is_empty(), "{:#?}", r.facts);
    let props: Vec<&str> =
        r.verdicts.iter().filter(|v| v.req.starts_with("Path(")).map(|v| v.property.as_str()).collect();
    assert_eq!(props, ["topology", "current"]);
    assert!(r.verdicts.iter().all(|v| v.status == Status::NotChecked && v.stage != "spec"));
}

#[test]
fn a_current_with_no_temperature_rise_is_an_error_on_its_line() {
    let d = board("Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, source = \"load\")\n");
    let r = check(&d);
    let f = r.facts.iter().find(|f| f.code == "path.no_temp_rise").expect("fact");
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.at.as_ref().map(|s| (s.file.as_str(), s.line)), Some(("board.star", 13)));
    assert_eq!(f.numbers["amps"].value, 0.3);
    let v = r.verdicts.iter().find(|v| v.property == "current").unwrap();
    assert_eq!(v.stage, "spec", "the verdict names the missing input");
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
    assert!(check(&d).ok, "{:#?}", check(&d).facts);
}

#[test]
fn a_thermal_on_a_pin_of_several_pads_is_refused() {
    let d = board("Thermal(\"U1.GND\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    assert!(codes(&d).contains(&"thermal.pin_of_many_pads".to_string()));
}

#[test]
fn one_property_written_twice_with_two_values_conflicts() {
    let d = board("NetReq(\"3V3\", volts = 3.0, source = \"other\")\n");
    let r = check(&d);
    let f = r.facts.iter().find(|f| f.code == "spec.conflict").expect("fact");
    assert_eq!(f.related.len(), 1);
}

#[test]
fn a_standard_supplies_cited_numbers_and_the_line_overrides_them() {
    let extra = "load(\"@pcbc//std/usb.star\", \"usb2_hs\")\nDP = Net(\"DP\")\nDN = Net(\"DN\")\nPair(\"DP\", \"DN\", standard = usb2_hs, z_tol_pct = 10, source = \"board\")\n";
    let d = board(extra);
    let pair = d.spec.iter().find(|r| r.id == "Pair(DP/DN)").unwrap();
    let ReqBody::Pair { z_diff_ohm, z_tol_pct, .. } = &pair.body else { panic!() };
    assert!(
        matches!(&z_diff_ohm.as_ref().unwrap().source, Source::Standard { standard, .. } if standard == "USB 2.0 high speed")
    );
    assert_eq!(z_tol_pct.as_ref().unwrap().value, 10.0);
    assert!(matches!(&z_tol_pct.as_ref().unwrap().source, Source::Written { cite: Some(c) } if c == "board"));
    let c = codes(&d);
    assert!(c.contains(&"pair.no_skew".to_string()) && !c.contains(&"pair.no_impedance".to_string()));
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
    assert_eq!(f.trace.iter().map(|s| (s.file.as_str(), s.line)).collect::<Vec<_>>(), [("board.star", 14)]);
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
    let c = codes(&d);
    assert!(c.contains(&"net.no_volts".to_string()) && c.contains(&"rail.missing".to_string()), "{c:?}");
}

#[test]
fn a_voltage_at_es1_needs_the_safety_environment() {
    assert!(codes(&board("HV = Power(\"HV\")\nNetReq(\"HV\", volts = 120, source = \"mains\")\n"))
        .contains(&"board.no_safety_environment".to_string()));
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
    let c = codes(&d);
    assert!(c.contains(&"path.sense_on_plane".to_string()) && c.contains(&"path.sense_every_pad".to_string()), "{c:?}");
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

#[test]
fn a_thermal_needs_a_plane_of_its_net() {
    let none = board("Thermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    assert!(codes(&none).contains(&"thermal.no_plane".to_string()));
    let poured = board("Plane(\"GND\", \"B.Cu\")\nThermal(\"U1.4\", watts = 0.5, rise_c = 20, source = \"x\")\n");
    assert!(check(&poured).ok, "{:#?}", check(&poured).facts);
}

#[test]
fn a_pair_needs_names_kicad_pairs() {
    let d = board("A = Net(\"DP\")\nB = Net(\"DM\")\nPair(\"DP\", \"DM\", z_diff_ohm = 90, source = \"x\")\n");
    assert!(codes(&d).contains(&"pair.kicad_names".to_string()));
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
