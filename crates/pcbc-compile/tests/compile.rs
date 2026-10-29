//! Compile on boards written as Starlark: each test states one derivation and its known answer (the Python tree's
//! vectors in docs/constraints.md C.10, docs/impedance.md, and IPC-2221B Table 6-1).

use pcbc_model::compiled::{Compiled, Outcome};
use pcbc_model::{Design, Fact, Property, Stage, Status, Verdict};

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
const PART: &str = r#"part = Component(name = "LDO1", prefix = "U", mpn = "LDO1", manufacturer = "Acme", lcsc = "C1")"#;

fn head(fab: &str) -> String {
    format!(
        r#"load("@pcbc//fab/jlcpcb.star", "{fab}")
VIN = Power("VIN")
V3 = Power("3V3")
GND = Ground("GND")
LDO = part("parts/ldo")
LDO("U1", VIN = VIN, GND = GND, VOUT = V3)
Capacitor("C1", "1uF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Capacitor("C2", "1uF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Board(fab = {fab})
Rail("VIN", nominal = 5, tol_pct = 5, ripple_mv = 100, step_a = 0.1, step_ns = 100, source = "USB 2.0")
Rail("3V3", nominal = 3.3, tol_pct = 3, ripple_mv = 30, step_a = 0.1, step_ns = 100, source = "LDO datasheet")
"#
    )
}

fn load(fab: &str, extra: &str) -> Design {
    let dir =
        std::env::temp_dir().join(format!("pcbc-compile-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in [
        ("board.star", format!("{}{extra}", head(fab))),
        ("parts/ldo/part.star", PART.to_string()),
        ("parts/ldo/ldo.kicad_sym", SYM.to_string()),
        ("parts/ldo/ldo.kicad_mod", MOD.to_string()),
        ("parts/ldo/ldo.step", "3D".to_string()),
    ] {
        let path: PathBuf = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let design = pcbc_lang::load_board(&dir.join("board.star"));
    let _ = std::fs::remove_dir_all(&dir);
    design
}

struct Out {
    compiled: Compiled,
    facts: Vec<Fact>,
    verdicts: Vec<Verdict>,
    check: Vec<Fact>,
}

fn compile(fab: &str, extra: &str) -> Out {
    let d = load(fab, extra);
    let r = pcbc_check::check(&d);
    let o = pcbc_compile::compile(&d, &r.verdicts, &r.unresolved).expect("a board");
    Out { compiled: o.compiled, facts: o.facts, verdicts: o.verdicts, check: r.facts }
}

fn value(o: &Outcome) -> f64 {
    match o {
        Outcome::Derived(d) => d.value,
        Outcome::NotDerived { missing, reason } => panic!("not derived: {missing:?} {reason}"),
    }
}

fn width(out: &Out, req: &str, link: usize, layer: &str) -> f64 {
    let p = out.compiled.paths.iter().find(|p| p.req == req).unwrap_or_else(|| panic!("{req}: {:#?}", out.check));
    p.links[link]
        .layers
        .iter()
        .find(|l| l.layer == layer)
        .unwrap()
        .width
        .as_ref()
        .and_then(|w| w.derived())
        .unwrap()
        .value
}

/// docs/constraints.md C.10 vector 18: 2 A at 10 C on 1 oz over the 2-layer pour at 1.53 mm: IPC-2221 0.781 over
/// IPC-2152 0.646, so the larger is 0.781 on F.Cu; on B.Cu (the pour's own layer, no plane next to it) IPC-2152 raises
/// it to 1.090. Vector 21: ceil(2 / 0.707) = 3 vias of 0.3 mm per layer change.
#[test]
fn a_currents_width_per_layer_by_the_profiles_standard_and_its_vias() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 2, temp_rise_c = 10, source = \"load\")\n",
    );
    let req = "Path(3V3:U1.VOUT>C1.1)";
    assert!((width(&out, req, 0, "F.Cu") - 0.781).abs() < 0.0006, "{}", width(&out, req, 0, "F.Cu"));
    assert!((width(&out, req, 0, "B.Cu") - 1.090).abs() < 0.002, "{}", width(&out, req, 0, "B.Cu"));
    let link = &out.compiled.paths[0].links[0];
    assert_eq!(link.vias_per_change.as_ref().unwrap().value, 3.0);
    assert!((link.via_amps.as_ref().unwrap().value - 0.707).abs() <= 0.002);
    let f = link.layers.iter().find(|l| l.layer == "F.Cu").unwrap().current.as_ref().unwrap();
    let Outcome::Derived(d) = f else { panic!() };
    assert!(d.formula.contains("IPC-2221B governs"), "{}", d.formula);
    assert!(d.notes.iter().any(|n| n.contains("§0.4b")), "the width standard and its source are on the record");
    let v = out.verdicts.iter().find(|v| v.req == req && v.property == Property::Current).unwrap();
    assert!(v.evidence.iter().any(|m| m.limit.is_some_and(|q| (q.value - 0.7808).abs() < 0.001)), "{v:#?}");
}

/// A small current: the fab's narrowest track governs, and the record says so; IPC-2152's fit below 0.274 A is
/// extrapolated, and the record says that too.
#[test]
fn the_fab_minimum_governs_a_small_current_and_an_extrapolation_is_stated() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.05, temp_rise_c = 10, source = \"load\")\n",
    );
    let lw = &out.compiled.paths[0].links[0].layers[0];
    let w = lw.width.as_ref().and_then(|w| w.derived()).unwrap();
    assert_eq!(w.value, 0.1, "JLC's 2-layer 1 oz track minimum");
    assert!(w.notes.iter().any(|n| n.contains("narrowest track governs")));
    let Some(Outcome::Derived(c)) = &lw.current else { panic!() };
    assert!(c.notes.iter().any(|n| n.contains("extrapolates")), "{:?}", c.notes);
}

/// `amps={station: A}`: each link carries the draws past it.
#[test]
fn draws_set_each_links_current() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", \"C2.1\", amps = {\"C1.1\": 0.3, \"C2.1\": 0.2}, temp_rise_c = 10, source = \"load\")\n",
    );
    let links = &out.compiled.paths[0].links;
    assert_eq!(links[0].amps.as_ref().unwrap().value, 0.5);
    assert_eq!(links[1].amps.as_ref().unwrap().value, 0.2);
}

/// A Path on a poured net: the pour is its copper, and no width is derived.
#[test]
fn a_poured_paths_copper_is_its_pour() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"3V3\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, source = \"load\")\n",
    );
    let p = &out.compiled.paths[0];
    assert_eq!(p.pour.as_deref(), Some("B.Cu"));
    assert!(p.links[0].layers.is_empty());
    let v = out.verdicts.iter().find(|v| v.property == Property::Current).unwrap();
    assert!(v.reason.contains("pour"), "{}", v.reason);
}

/// stackup.py on JLC04161H-7628: 50 ohm over In1.Cu is JLC's own 0.3244 mm row through z_bias_se 0.9147; between
/// planes on F.Cu and In2.Cu, In1.Cu is a stripline of 0.2968 mm (vector 13: formula only, no bias inside).
#[test]
fn single_ended_impedance_on_outer_and_inner_copper() {
    let out = compile(
        "jlcpcb_4l_1oz",
        "Plane(\"GND\", \"In1.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\nS = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPath(\"S\", \"R1.1\", \"R2.1\", z_se_ohm = 50, z_tol_pct = 10, layers = [\"F.Cu\"], source = \"x\")\n",
    );
    let line = out.compiled.lines.iter().find(|l| l.layer == "F.Cu").unwrap();
    assert!((value(&line.width) - 0.3244).abs() <= 0.0005, "{:?}", line.width);
    assert_eq!(line.reference.as_ref().unwrap().0, "GND");
    let (narrow, wide) = line.band.unwrap();
    assert!(narrow < 0.3244 && wide > 0.3244);
    let inner = compile(
        "jlcpcb_4l_1oz",
        "Plane(\"GND\", \"F.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\nS = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPath(\"S\", \"R1.1\", \"R2.1\", z_se_ohm = 50, z_tol_pct = 10, layers = [\"In1.Cu\"], source = \"x\")\n",
    );
    let line = &inner.compiled.lines[0];
    assert_eq!(line.structure, "stripline");
    assert!((value(&line.width) - 0.2968).abs() <= 0.0005, "{:?}", line.width);
}

/// An impedance with no plane next to its layer is not derived, and its verdict names what is missing.
#[test]
fn an_impedance_with_no_reference_names_the_missing_plane() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "S = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPath(\"S\", \"R1.1\", \"R2.1\", z_se_ohm = 50, z_tol_pct = 10, source = \"x\")\n",
    );
    let v = out.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Compile);
    assert!(v.reason.contains("Plane(net, layer)"), "{}", v.reason);
}

/// A current the impedance width cannot carry is a fact.
#[test]
fn a_current_over_its_impedance_width_is_a_fact() {
    let out = compile(
        "jlcpcb_4l_1oz",
        "Plane(\"GND\", \"In1.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 3, temp_rise_c = 10, z_se_ohm = 50, z_tol_pct = 10, layers = [\"F.Cu\"], source = \"x\")\n",
    );
    assert!(out.facts.iter().any(|f| f.code == "path.current_over_impedance"), "{:#?}", out.facts);
}

/// The voltage between two nets is the largest difference their ranges allow: ±12 V rails at 5 % are 25.2 V apart
/// (IPC-2221B B2, 16-30 V: 0.1 mm). Above 30 V the board's altitude decides B2 or B3; coated, A5.
#[test]
fn clearance_from_the_voltage_between_two_nets() {
    let rails = |n: f64| {
        format!("VP = Power(\"VP\")\nVN = Power(\"VN\")\nRail(\"VP\", nominal = {n}, tol_pct = 5, source = \"x\")\nRail(\"VN\", nominal = -{n}, tol_pct = 5, source = \"x\")\nCapacitor(\"C8\", \"1nF\", package = \"0402\", mpn = \"Y\", lcsc = \"C4\", p1 = VP, p2 = VN)\n")
    };
    let row = |out: &Out| {
        out.compiled
            .clearances
            .iter()
            .find(|c| c.a.contains(&"VP".to_string()) && c.b.contains(&"VN".to_string()))
            .unwrap()
            .clone()
    };
    let twelve = compile("jlcpcb_2l_1oz", &rails(12.0));
    let r = row(&twelve);
    assert!((value(&r.volts) - 25.2).abs() < 1e-9);
    assert_eq!(value(&r.external), 0.1);
    let high = compile("jlcpcb_2l_1oz", &rails(24.0));
    let Outcome::NotDerived { missing, .. } = &row(&high).external else { panic!("50.4 V needs the altitude") };
    assert_eq!(missing, &["Board(altitude_m=)"]);
    // Board() is in the head; write a board whose Board() names the environment.
    let env = |extra: &str| {
        let dir = std::env::temp_dir().join(format!(
            "pcbc-compile-env-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let board = format!("{}{}", head("jlcpcb_2l_1oz"), rails(24.0)).replace(
            "Board(fab = jlcpcb_2l_1oz)",
            &format!("Board(fab = jlcpcb_2l_1oz, {extra}, source = \"enclosure spec\")"),
        );
        for (name, text) in [
            ("board.star", board.as_str()),
            ("parts/ldo/part.star", PART),
            ("parts/ldo/ldo.kicad_sym", SYM),
            ("parts/ldo/ldo.kicad_mod", MOD),
            ("parts/ldo/ldo.step", "3D"),
        ] {
            let p = dir.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
        }
        let d = pcbc_lang::load_board(&dir.join("board.star"));
        let _ = std::fs::remove_dir_all(&dir);
        let r = pcbc_check::check(&d);
        let o = pcbc_compile::compile(&d, &r.verdicts, &r.unresolved).unwrap();
        o.compiled
            .clearances
            .into_iter()
            .find(|c| c.a.contains(&"VP".to_string()) && c.b.contains(&"VN".to_string()))
            .unwrap()
    };
    assert_eq!(value(&env("altitude_m = 100").external), 0.6, "B2, 51-100 V");
    assert_eq!(value(&env("altitude_m = 4000").external), 1.5, "B3, 51-100 V");
    assert_eq!(value(&env("coated = True").external), 0.13, "A5, 51-100 V");
}

/// A skew budget as a length: 10 ps × c / sqrt(4.4) on 7628's outer layers is 1.4292 mm; a member allowed onto
/// In1.Cu (the 4.6 core beside it) is held to 1.3978 mm.
#[test]
fn a_skew_budget_is_a_length_at_the_slowest_velocity() {
    let pair = |layers: &str| {
        format!("P = Net(\"D_P\")\nM = Net(\"D_N\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = P, p2 = M)\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.15, skew_ps = 10, uncoupled_mm = 1, layers = {layers}, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\n")
    };
    let outer = compile("jlcpcb_4l_1oz", &pair("[\"F.Cu\", \"B.Cu\"]"));
    assert!((value(&outer.compiled.timing[0].length) - 1.4292).abs() < 0.0001, "{:?}", outer.compiled.timing);
    let inner = compile("jlcpcb_4l_1oz", &pair("[\"F.Cu\", \"In1.Cu\"]"));
    assert!((value(&inner.compiled.timing[0].length) - 1.3978).abs() < 0.0001);
    let v = outer.verdicts.iter().find(|v| v.property == Property::Skew).unwrap();
    assert_eq!(v.stage, Stage::Verify);
    assert_eq!(v.evidence.len(), 1);
}

/// A pair's gap under its nets' clearance is a fact.
#[test]
fn a_pair_gap_under_the_clearance_is_a_fact() {
    let out = compile(
        "jlcpcb_4l_1oz",
        "P = Net(\"D_P\")\nM = Net(\"D_N\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = P, p2 = M)\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.05, skew_ps = 10, uncoupled_mm = 1, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\n",
    );
    assert!(out.facts.iter().any(|f| f.code == "pair.gap_under_clearance"), "{:#?}", out.facts);
}

/// A resistor across a 5 V rail dissipates V²/R at the rail's top; over its watts_max it is a fact. An inductor's
/// current is its Path's.
#[test]
fn ratings_against_the_circuit() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nResistor(\"R5\", \"100\", package = \"0402\", mpn = \"P\", lcsc = \"C5\", p1 = VIN, p2 = GND, watts_max = 0.1, volts_max = 50, ratings_source = \"datasheet\")\n",
    );
    let w = out.compiled.ratings.iter().find(|r| r.rating == "watts_max").unwrap();
    assert_eq!(w.status, Status::Fail);
    assert!((value(&w.value) - 5.25 * 5.25 / 100.0).abs() < 1e-6);
    let v = out.compiled.ratings.iter().find(|r| r.rating == "volts_max").unwrap();
    assert_eq!(v.status, Status::Pass);
    assert!(out.facts.iter().any(|f| f.code == "part.rating_watts"));
    let unsourced = compile(
        "jlcpcb_2l_1oz",
        "Resistor(\"R5\", \"100\", package = \"0402\", mpn = \"P\", lcsc = \"C5\", p1 = VIN, p2 = GND, watts_max = 1)\n",
    );
    assert!(unsourced.check.iter().any(|f| f.code == "part.no_source"));
}

/// A net only a capacitor touches has no voltage, and that is a warning naming it.
#[test]
fn a_net_no_part_drives_has_no_voltage() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "S = Net(\"S\")\nCapacitor(\"C8\", \"1nF\", package = \"0402\", mpn = \"Y\", lcsc = \"C4\", p1 = S, p2 = GND)\n",
    );
    let f = out.facts.iter().find(|f| f.code == "net.volts_not_derived").expect("a fact");
    assert_eq!(f.items, ["S"]);
    let row = out.compiled.clearances.iter().find(|c| c.a == ["S"] || c.b == ["S"]).unwrap();
    let Outcome::NotDerived { missing, .. } = &row.volts else { panic!() };
    assert_eq!(missing, &["NetReq(\"S\", volts=)"]);
}

/// The refutation's hv2 board: ±12 V and 100 V rails on four layers with no `Board(altitude_m=)`. Above 30 V the
/// outer clearance needs the altitude, so it is not derived; the rails' clearance verdicts stop at compile naming it
/// (never a "largest clearance" over only the rows that were derived), and a fact names every pair it leaves open.
#[test]
fn a_clearance_not_derived_is_never_hidden_behind_those_that_are() {
    let out = compile(
        "jlcpcb_4l_1oz",
        "P12 = Power(\"P12\")\nN12 = Power(\"N12\")\nHV = Power(\"HV\")\n\
         Resistor(\"R4\", \"10k\", package = \"0603\", mpn = \"X\", lcsc = \"C3\", p1 = P12, p2 = GND)\n\
         Resistor(\"R5\", \"10k\", package = \"0603\", mpn = \"X\", lcsc = \"C3\", p1 = N12, p2 = GND)\n\
         Resistor(\"R3\", \"1M\", package = \"0603\", mpn = \"Y\", lcsc = \"C4\", p1 = HV, p2 = GND)\n\
         Rail(\"P12\", nominal = 12, tol_pct = 5, source = \"x\")\nRail(\"N12\", nominal = -12, tol_pct = 5, source = \"x\")\n\
         Rail(\"HV\", nominal = 100, tol_pct = 5, source = \"x\")\n",
    );
    let row = out
        .compiled
        .clearances
        .iter()
        .find(|c| c.a.contains(&"P12".to_string()) && c.b.contains(&"HV".to_string()))
        .expect("a P12 to HV row");
    assert!(matches!(&row.external, Outcome::NotDerived { missing, .. } if missing == &["Board(altitude_m=)"]));
    for rail in ["Rail(P12)", "Rail(HV)"] {
        let v = out.verdicts.iter().find(|v| v.req == rail && v.property == Property::Clearance).unwrap();
        assert_eq!(v.stage, Stage::Compile, "{v:#?}");
        assert!(v.reason.contains("Board(altitude_m=)"), "{}", v.reason);
        let ext = v.evidence.iter().find(|m| m.name.contains("external"));
        match rail {
            // P12 to N12 and to GND are under 30 V: derived, and evidence only as "of those derived".
            "Rail(P12)" => assert!(ext.expect("the derived rows stay as evidence").name.contains("of those derived")),
            // Every external row of HV is above 30 V: no external number at all, not a smaller one.
            _ => assert!(ext.is_none(), "{:#?}", v.evidence),
        }
        assert!(v.evidence.iter().any(|m| m.name.contains("internal")), "inner copper is derived: {:#?}", v.evidence);
    }
    let v3 = out.verdicts.iter().find(|v| v.req == "Rail(3V3)" && v.property == Property::Clearance).unwrap();
    assert_eq!(v3.stage, Stage::Compile, "3V3 to HV is above 30 V too: {v3:#?}");
    let f = out.facts.iter().find(|f| f.code == "clearance.not_derived").expect("a fact");
    assert!(f.message.contains("Board(altitude_m=)"), "{}", f.message);
    assert!(
        f.items.iter().any(|i| i.contains("[P12]") && i.contains("[HV]") && i.starts_with("external")),
        "{:?}",
        f.items
    );
    assert!(f.items.iter().all(|i| !i.starts_with("internal")), "inner copper needs no altitude: {:?}", f.items);
    // At 12 V no altitude is needed, so a board without one raises nothing.
    let low = compile("jlcpcb_4l_1oz", "");
    assert!(low.facts.iter().all(|f| f.code != "clearance.not_derived"));
    let v = low.verdicts.iter().find(|v| v.req == "Rail(VIN)" && v.property == Property::Clearance).unwrap();
    assert_eq!(v.stage, Stage::Verify);
    assert!(v.evidence.iter().all(|m| !m.name.contains("of those derived")));
}

/// A Path current with no temperature rise: the compiled record says why each width is absent, as the verdict does.
#[test]
fn a_width_not_derived_names_its_missing_input_in_the_record() {
    let out = compile("jlcpcb_2l_1oz", "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 2, source = \"load\")\n");
    let lw = &out.compiled.paths[0].links[0].layers[0];
    for o in [lw.current.as_ref(), lw.width.as_ref()] {
        let Some(Outcome::NotDerived { missing, .. }) = o else { panic!("{lw:#?}") };
        assert_eq!(missing, &["Path(temp_rise_c=)"]);
    }
    let none = compile("jlcpcb_2l_1oz", "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", length_mm = 20, source = \"x\")\n");
    let lw = &none.compiled.paths[0].links[0].layers[0];
    assert!(lw.current.is_none() && lw.width.is_none(), "no current and no impedance ask for a width: {lw:#?}");
}

/// pf_max= sets a length budget compile does not derive yet: its verdict says that, never that KiCad DRC judges it.
#[test]
fn a_capacitance_budget_compile_does_not_derive_says_so() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "SDA = Net(\"SDA\")\nResistor(\"R1\", \"4k7\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = V3, p2 = SDA)\nNetReq(\"SDA\", pf_max = 400, source = \"UM10204 rev 7 Table 10\")\n",
    );
    let v = out.verdicts.iter().find(|v| v.property == Property::Capacitance).expect("a capacitance verdict");
    assert_eq!(v.stage, Stage::Compile, "{v:#?}");
    assert!(v.reason.starts_with("not derived:") && !v.reason.contains("DRC"), "{}", v.reason);
}

/// A Path with an impedance on a 2-layer board poured with GND on B.Cu: F.Cu is a microstrip over it, B.Cu has no
/// plane to reference. Its current and impedance verdicts stop at compile naming B.Cu's missing plane, with F.Cu's
/// width as evidence, never judged on F.Cu alone.
#[test]
fn a_path_with_one_layer_not_derived_is_not_judged_on_the_others() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nS = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPath(\"S\", \"R1.1\", \"R2.1\", amps = 0.1, temp_rise_c = 10, z_se_ohm = 50, z_tol_pct = 10, source = \"x\")\n",
    );
    let lws = &out.compiled.paths[0].links[0].layers;
    assert!(matches!(lws.iter().find(|l| l.layer == "F.Cu").unwrap().width, Some(Outcome::Derived(_))), "{lws:#?}");
    assert!(matches!(lws.iter().find(|l| l.layer == "B.Cu").unwrap().width, Some(Outcome::NotDerived { .. })));
    for p in [Property::Current, Property::Impedance] {
        let v = out.verdicts.iter().find(|v| v.property == p).unwrap();
        assert_eq!(v.stage, Stage::Compile, "{v:#?}");
        assert!(v.reason.contains("Plane(net, layer)"), "{}", v.reason);
        assert!(v.evidence.iter().any(|m| m.name.contains("F.Cu")), "{:#?}", v.evidence);
        assert!(v.evidence.iter().all(|m| !m.name.contains("B.Cu")), "{:#?}", v.evidence);
    }
}
