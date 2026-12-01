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
const PART: &str =
    r#"part = Component(name = "LDO1", prefix = "U", device = "ic", mpn = "LDO1", manufacturer = "Acme", lcsc = "C1")"#;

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
Rail("VIN", nominal = 5, tol_pct = 5, ripple_mv = 100, transient_mv = 50, step_a = 0.1, step_ns = 100, source = "USB 2.0")
Rail("3V3", nominal = 3.3, tol_pct = 3, ripple_mv = 30, transient_mv = 30, step_a = 0.1, step_ns = 100, source = "LDO datasheet")
"#
    )
}

/// A board with extra part files, and its `Board()` line replaced when `board` is given.
fn load_with(fab: &str, extra: &str, files: &[(&str, &str)], board: Option<&str>) -> Design {
    let dir =
        std::env::temp_dir().join(format!("pcbc-compile-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut text = format!("{}{extra}", head(fab));
    if let Some(b) = board {
        text = text.replace(&format!("Board(fab = {fab})"), b);
    }
    let mut all: Vec<(&str, String)> = vec![
        ("board.star", text),
        ("parts/ldo/part.star", PART.to_string()),
        ("parts/ldo/ldo.kicad_sym", SYM.to_string()),
        ("parts/ldo/ldo.kicad_mod", MOD.to_string()),
        ("parts/ldo/ldo.step", "3D".to_string()),
    ];
    all.extend(files.iter().map(|(n, t)| (*n, t.to_string())));
    for (name, text) in all {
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
    compile_with(fab, extra, &[], None)
}

fn compile_with(fab: &str, extra: &str, files: &[(&str, &str)], board: Option<&str>) -> Out {
    let d = load_with(fab, extra, files, board);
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

/// docs/constraints.md C.10 vector 18: 2 A at 10 C on 1 oz over the 2-layer pour at 1.53 mm: IPC-2221 0.781437 over
/// IPC-2152 0.646, so the larger, published rounded up to the micrometre, is 0.782 on F.Cu; on B.Cu (the pour's own layer, no plane next to it) IPC-2152 raises
/// it to 1.090. Vias: ceil(2 / 0.676) = 3 of 0.3 mm per layer change (vector 21 had 0.707 A on the thin-wall barrel; the annulus
/// inside the drilled hole carries 0.676).
#[test]
fn a_currents_width_per_layer_by_the_profiles_standard_and_its_vias() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 2, temp_rise_c = 10, source = \"load\")\n",
    );
    let req = "Path(3V3:U1.VOUT>C1.1)";
    assert_eq!(width(&out, req, 0, "F.Cu"), 0.782);
    assert!((width(&out, req, 0, "B.Cu") - 1.090).abs() < 0.002, "{}", width(&out, req, 0, "B.Cu"));
    let link = &out.compiled.paths[0].links[0];
    assert_eq!(link.vias_per_change.as_ref().unwrap().value, 3.0);
    assert!((link.via_amps.as_ref().unwrap().value - 0.676).abs() <= 0.002, "{:?}", link.via_amps);
    // Or one larger via (owner, 2026-10-31: only where the current needs it): 110.3 mil² of barrel, a 1.2762 mm drill.
    assert_eq!(link.one_via_drill.as_ref().unwrap().value, 1.2762, "{:?}", link.one_via_drill);
    let f = link.layers.iter().find(|l| l.layer == "F.Cu").unwrap().current.as_ref().unwrap();
    let Outcome::Derived(d) = f else { panic!() };
    assert!(d.formula.contains("IPC-2221B governs"), "{}", d.formula);
    assert!(d.notes.iter().any(|n| n.contains("§0.4b")), "the width standard and its source are on the record");
    let v = out.verdicts.iter().find(|v| v.req == req && v.property == Property::Current).unwrap();
    assert!(v.evidence.iter().any(|m| m.limit.is_some_and(|q| q.value == 0.782)), "{v:#?}");
}

/// Each JLC profile places its base-price via (owner, 2026-10-31): 0.2 mm in 0.45 mm on four layers (the capability
/// page's note 3), 0.3 mm in 0.45 mm on two (the help page's standard hole, note 1's preferred ring); a current one via
/// carries asks for no larger one.
#[test]
fn each_jlc_profile_places_its_base_price_via() {
    for (fab, drill) in [
        ("jlcpcb_2l_1oz", 0.3),
        ("jlcpcb_2l_2oz", 0.3),
        ("jlcpcb_4l_1oz", 0.2),
        ("jlcpcb_4l_1oz_1080", 0.2),
        ("jlcpcb_4l_2oz", 0.2),
    ] {
        let d = load_with(fab, "", &[], None);
        let via = &d.board.as_ref().unwrap().fab.via;
        assert_eq!((via.drill.value, via.diameter.value), (drill, 0.45), "{fab}");
        assert!(format!("{:?}", via.drill.source).contains("base-price"), "{fab}: {:?}", via.drill.source);
    }
    let small = compile(
        "jlcpcb_4l_1oz",
        "Plane(\"GND\", \"In1.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"load\")\n",
    );
    let link = &small.compiled.paths[0].links[0];
    assert_eq!(link.vias_per_change.as_ref().unwrap().value, 1.0);
    assert!(link.one_via_drill.is_none(), "one base-price via carries 0.3 A");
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
    assert_eq!(value(links[0].amps.as_ref().unwrap()), 0.5);
    assert_eq!(value(links[1].amps.as_ref().unwrap()), 0.2);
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
    // 1 A reaches the pour from a station's pad off B.Cu through ceil(1 / 0.676) = 2 of the profile's 0.3 mm vias.
    let n = p.links[0].vias_per_change.as_ref().expect("a pour still has its vias");
    assert_eq!(n.value, 2.0);
    assert!(n.notes.iter().any(|x| x.contains("pour on B.Cu")), "{:?}", n.notes);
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

/// An impedance with no plane next to any layer has no layer pcbc can derive it on: an error naming why, and the
/// verdict stops at compile.
#[test]
fn an_impedance_with_no_reference_names_the_missing_plane() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "S = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPath(\"S\", \"R1.1\", \"R2.1\", z_se_ohm = 50, z_tol_pct = 10, source = \"x\")\n",
    );
    let f = out.facts.iter().find(|f| f.code == "impedance.no_layer").expect("no layer has a closed form");
    assert_eq!(f.severity, pcbc_model::Severity::Error);
    assert!(f.message.contains("no Plane() on a copper layer next to F.Cu"), "{}", f.message);
    let v = out.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Compile);
    assert!(v.reason.contains("no layer it may run on has a closed form"), "{}", v.reason);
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
/// (IPC-2221C B2, 16-30 V: 0.1 mm). Above 30 V the board's altitude decides B2 or B3; coated, B5.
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
    // IPC-2221C (owner, 2026-10-31): B2 is 0.64 mm at 51-100 V, where IPC-2221B gave 0.6.
    assert_eq!(value(&env("altitude_m = 100").external), 0.64, "B2, 51-100 V");
    assert_eq!(value(&env("altitude_m = 4000").external), 1.5, "B3, 51-100 V");
    assert_eq!(value(&env("coated = True").external), 0.13, "B5, 51-100 V");
}

/// A skew budget as a length: 10 ps × c / sqrt(4.4) on 7628's outer layers is 1.4292 mm; a pair opted onto In1.Cu
/// (em_layers=, the 4.6 core beside it) is held to 1.3978 mm.
#[test]
fn a_skew_budget_is_a_length_at_the_slowest_velocity() {
    let pair = |layers: &str| {
        format!("P = Net(\"D_P\")\nM = Net(\"D_N\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = P, p2 = M)\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.15, skew_ps = 10, uncoupled_mm = 1, layers = {layers}, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\n")
    };
    let outer = compile("jlcpcb_4l_1oz", &pair("[\"F.Cu\", \"B.Cu\"]"));
    assert!((value(&outer.compiled.timing[0].length) - 1.4292).abs() < 0.0001, "{:?}", outer.compiled.timing);
    let inner = compile("jlcpcb_4l_1oz", &pair("[\"F.Cu\", \"In1.Cu\"], em_layers = [\"In1.Cu\"]"));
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

/// A net only a capacitor touches has no voltage, so no clearance to it: an error naming it (owner, 2026-10-31: a
/// clearance compile cannot derive stops the build).
#[test]
fn a_net_no_part_drives_has_no_voltage() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "S = Net(\"S\")\nCapacitor(\"C8\", \"1nF\", package = \"0402\", mpn = \"Y\", lcsc = \"C4\", p1 = S, p2 = GND)\n",
    );
    let f = out.facts.iter().find(|f| f.code == "net.volts_not_derived").expect("a fact");
    assert_eq!(f.items, ["S"]);
    assert_eq!(f.severity, pcbc_model::Severity::Error, "the build stops");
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
    // No verdict carries a clearance (§37.18): KiCad's DRC holds it by the rules Sync writes. The limits compile
    // derives for each rail, and why any is not derived, are `clearance_limits`'.
    assert!(out.verdicts.iter().all(|v| v.property != Property::Clearance));
    for net in ["P12", "HV"] {
        let (evidence, missing) = pcbc_compile::clearance_limits(net, &out.compiled);
        assert!(missing.as_deref().is_some_and(|m| m.contains("Board(altitude_m=)")), "{missing:?}");
        let ext = evidence.iter().find(|m| m.name.contains("external"));
        match net {
            // P12 to N12 and to GND are under 30 V: derived, and evidence only as "of those derived".
            "P12" => assert!(ext.expect("the derived rows stay as evidence").name.contains("of those derived")),
            // Every external row of HV is above 30 V: no external number at all, not a smaller one.
            _ => assert!(ext.is_none(), "{evidence:#?}"),
        }
        assert!(evidence.iter().any(|m| m.name.contains("internal")), "inner copper is derived: {evidence:#?}");
    }
    let (_, v3) = pcbc_compile::clearance_limits("3V3", &out.compiled);
    assert!(v3.is_some(), "3V3 to HV is above 30 V too");
    let f = out.facts.iter().find(|f| f.code == "clearance.not_derived").expect("a fact");
    assert!(f.message.contains("Board(altitude_m=)"), "{}", f.message);
    assert_eq!(f.severity, pcbc_model::Severity::Error, "a clearance compile cannot derive stops the build");
    assert!(
        f.items.iter().any(|i| i.contains("[P12]") && i.contains("[HV]") && i.starts_with("external")),
        "{:?}",
        f.items
    );
    assert!(f.items.iter().all(|i| !i.starts_with("internal")), "inner copper needs no altitude: {:?}", f.items);
    // At 12 V no altitude is needed, so a board without one raises nothing.
    let low = compile("jlcpcb_4l_1oz", "");
    assert!(low.facts.iter().all(|f| f.code != "clearance.not_derived"));
    let (evidence, missing) = pcbc_compile::clearance_limits("VIN", &low.compiled);
    assert!(missing.is_none(), "{missing:?}");
    assert!(!evidence.is_empty() && evidence.iter().all(|m| !m.name.contains("of those derived")));
}

/// A part's own pins against the voltage between them (owner, 2026-10-31): IPC-2221C Table 6-1's component-lead
/// columns. A second LDO on a 48 V rail (+5 %: 50.4 V, the 51-100 V row) has VIN's pad 0.4 mm from GND's: uncoated at
/// sea level A7 asks 0.5 mm, an error naming both pins; over 3050 m A8 asks 1.0; under conformal coating A6 asks 0.13
/// and it passes; with no altitude the column is not known and the pair is not judged (clearance.not_derived stops the
/// build for it). The 5 V LDO's pins pass at A7's 0.13 mm.
#[test]
fn a_parts_own_pins_are_judged_by_the_component_lead_columns() {
    let hv = "HV = Power(\"HV\")\nLDO(\"U9\", VIN = HV, GND = GND, VOUT = V3)\nRail(\"HV\", nominal = 48, tol_pct = 5, source = \"x\")\n";
    let at = |board: &str| compile_with("jlcpcb_2l_1oz", hv, &[], Some(board));
    let sea = at("Board(fab = jlcpcb_2l_1oz, altitude_m = 100, source = \"x\")");
    let f = sea.facts.iter().find(|f| f.code == "part.pin_spacing").expect("U9's VIN is too close to GND");
    assert_eq!(f.severity, pcbc_model::Severity::Error);
    assert!(f.message.starts_with("U9 (LDO1)"), "{}", f.message);
    assert!(
        f.message.contains("VIN (pad 1, HV) and GND (pad 2, GND) are 0.4 mm apart; 50.4 V between them asks 0.5 mm"),
        "{}",
        f.message
    );
    assert_eq!(f.items, ["VIN", "GND"]);
    let u9 = sea.compiled.pin_spacing.iter().find(|p| p.reference == "U9").unwrap();
    assert_eq!(u9.short.len(), 1);
    assert!(u9.short[0].required.formula.contains("A7"), "{}", u9.short[0].required.formula);
    let u1 = sea.compiled.pin_spacing.iter().find(|p| p.reference == "U1").unwrap();
    assert!(u1.short.is_empty() && u1.judged > 0, "{u1:#?}");
    assert_eq!(u1.tightest.as_ref().unwrap().required.value, 0.13, "A7 at 5.25 V");
    let high = at("Board(fab = jlcpcb_2l_1oz, altitude_m = 4000, source = \"x\")");
    let u9 = high.compiled.pin_spacing.iter().find(|p| p.reference == "U9").unwrap();
    assert_eq!(u9.short[0].required.value, 1.0, "A8, 51-100 V");
    assert_eq!(
        u9.short.len(),
        1,
        "GND's pad 4 is 1.0 mm below pad 1, which A8 still meets, and VOUT's pad 3 is 1.4 mm off: {u9:#?}"
    );
    let coated = at("Board(fab = jlcpcb_2l_1oz, coated = True, source = \"x\")");
    assert!(coated.facts.iter().all(|f| f.code != "part.pin_spacing"), "A6 asks 0.13: {:#?}", coated.facts);
    let unknown = compile("jlcpcb_2l_1oz", hv);
    assert!(unknown.facts.iter().all(|f| f.code != "part.pin_spacing"));
    let u9 = unknown.compiled.pin_spacing.iter().find(|p| p.reference == "U9").unwrap();
    assert!(u9.not_judged.iter().any(|w| w.contains("U9.VIN (pad 1)") && w.contains("A7 up to 3050 m")), "{u9:#?}");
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

/// An impedance Path may only run on layers whose impedance pcbc derives (owner, 2026-10-31). On a 2-layer board
/// poured with GND on B.Cu, F.Cu is a microstrip over it and B.Cu has no plane to reference: with no layers= it runs on
/// F.Cu alone (a note names B.Cu), and its verdicts go on to verify with F.Cu's width; layers= naming B.Cu is refused;
/// em_layers= opts B.Cu in, recorded on its line, and the verdict says openEMS must judge it there.
#[test]
fn an_impedance_runs_only_where_pcbc_derives_it_unless_opted_into_openems() {
    let path = |extra: &str| {
        compile(
            "jlcpcb_2l_1oz",
            &format!("Plane(\"GND\", \"B.Cu\")\nS = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPath(\"S\", \"R1.1\", \"R2.1\", amps = 0.1, temp_rise_c = 10, z_se_ohm = 50, z_tol_pct = 10{extra}, source = \"x\")\n"),
        )
    };
    let out = path("");
    let lws = &out.compiled.paths[0].links[0].layers;
    assert_eq!(lws.iter().map(|l| l.layer.as_str()).collect::<Vec<_>>(), ["F.Cu"], "{lws:#?}");
    let n = out.facts.iter().find(|f| f.code == "impedance.layers_narrowed").expect("a note");
    assert_eq!((n.severity, n.items.clone()), (pcbc_model::Severity::Note, vec!["B.Cu".to_string()]));
    for p in [Property::Current, Property::Impedance] {
        let v = out.verdicts.iter().find(|v| v.property == p).unwrap();
        assert_eq!(v.stage, Stage::Verify, "{v:#?}");
        assert!(v.evidence.iter().any(|m| m.name.contains("F.Cu")), "{:#?}", v.evidence);
    }
    let named = path(", layers = [\"F.Cu\", \"B.Cu\"]");
    let f = named.facts.iter().find(|f| f.code == "impedance.no_form").expect("B.Cu refused");
    assert_eq!((f.severity, f.items.clone()), (pcbc_model::Severity::Error, vec!["B.Cu".to_string()]));
    let em = path(", em_layers = [\"B.Cu\"]");
    assert!(em.facts.iter().all(|f| !f.code.starts_with("impedance.")), "{:#?}", em.facts);
    let b = em.compiled.lines.iter().find(|l| l.layer == "B.Cu").unwrap();
    assert!(b.em_check && b.width.derived().is_none(), "{b:#?}");
    let v = em.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Verify, "{v:#?}");
    assert!(v.reason.contains("openEMS must judge it on B.Cu"), "{}", v.reason);
}

// ---- Refutation round 2: voltages, ratings, grounds, pairs, skew (docs/rust-architecture.md §13) ----

/// A converter IC: VIN and GND typed power_in, EN, BOOT and SW untyped (as EasyEDA's symbols type them).
const IC_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "BUCK" (symbol "BUCK_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin unspecified line (at 0 0 0) (name "EN") (number "3"))
    (pin unspecified line (at 0 0 0) (name "BOOT") (number "4"))
    (pin unspecified line (at 0 0 0) (name "SW") (number "5")))))"#;
const IC_MOD: &str = r#"(footprint "SOT6" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 0 0) (size 0.6 1))
  (pad "3" smd rect (at 1 0) (size 0.6 1)) (pad "4" smd rect (at -1 2) (size 0.6 1)) (pad "5" smd rect (at 1 2) (size 0.6 1)))"#;
const IC_PART: &str = r#"part = Component(name = "BUCK", prefix = "U", device = "ic", mpn = "BUCK", manufacturer = "A", lcsc = "C7", pin_volts_max = {"EN": 7, "SW": 30}, ratings_source = "datasheet 5.1")"#;
const TWO_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "TWO" (symbol "TWO_1_1"
    (pin passive line (at 0 0 0) (name "1") (number "1"))
    (pin passive line (at 0 0 0) (name "2") (number "2")))))"#;
const TWO_MOD: &str =
    r#"(footprint "TWO" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)))"#;

/// The parts of these tests: the converter, and two-pin parts of a given device under one prefix.
fn parts(two: &[(&str, &str, &str)]) -> Vec<(String, String)> {
    let mut out = vec![
        ("parts/buck/part.star".to_string(), IC_PART.to_string()),
        ("parts/buck/buck.kicad_sym".to_string(), IC_SYM.to_string()),
        ("parts/buck/buck.kicad_mod".to_string(), IC_MOD.to_string()),
    ];
    for (dir, prefix, device) in two {
        out.push((
            format!("parts/{dir}/part.star"),
            format!("part = Component(name = \"{dir}\", prefix = \"{prefix}\", device = \"{device}\", mpn = \"{dir}\", manufacturer = \"A\", lcsc = \"C8\")"),
        ));
        out.push((format!("parts/{dir}/two.kicad_sym"), TWO_SYM.to_string()));
        out.push((format!("parts/{dir}/two.kicad_mod"), TWO_MOD.to_string()));
    }
    out
}

fn compile_parts(extra: &str, two: &[(&str, &str, &str)], board: Option<&str>) -> Out {
    let files = parts(two);
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    compile_with("jlcpcb_2l_1oz", extra, &refs, board)
}

/// 24 V ± 10 % into the converter: the head's other rails, and its EN, BOOT and SW nets.
const VH: &str = "VH = Power(\"VH\")\nRail(\"VH\", nominal = 24, tol_pct = 10, source = \"x\")\n\
    Capacitor(\"C_VH\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = VH, p2 = GND)\n\
    EN = Net(\"EN\")\nBOOT = Net(\"BOOT\")\nSWN = Net(\"SWN\")\nB = part(\"parts/buck\")\n\
    B(\"U5\", VIN = VH, GND = GND, EN = EN, BOOT = BOOT, SW = SWN)\n";

fn net<'a>(out: &'a Out, name: &str) -> &'a pcbc_model::compiled::NetVoltage {
    out.compiled.nets.iter().find(|n| n.net == name).unwrap_or_else(|| panic!("no net {name}"))
}

fn rating<'a>(out: &'a Out, reference: &str, name: &str) -> &'a pcbc_model::compiled::RatingCheck {
    out.compiled
        .ratings
        .iter()
        .find(|r| r.reference == reference && r.rating == name)
        .unwrap_or_else(|| panic!("no rating {reference} {name}: {:#?}", out.compiled.ratings))
}

/// The refutation's buck24: BOOT sits on SW plus the boot capacitor's charge, so it is not bounded by U5's rails
/// (26.4 V, against a truth of 28.5 to 33.4 V); and SW, an inductor on a pin U5 drives, is a switch node. Neither is
/// derived; with their peaks written, BOOT at 33.4 V needs the board's altitude.
#[test]
fn a_bootstrap_node_and_a_switch_node_are_not_derived() {
    let circuit = format!(
        "{VH}L = part(\"parts/ind\")\nL(\"L1\", p1 = SWN, p2 = V3)\n\
         Capacitor(\"C_BOOT\", \"100nF\", package = \"0402\", mpn = \"Y\", lcsc = \"C4\", p1 = BOOT, p2 = SWN)\n\
         Resistor(\"R_EN\", \"100k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = VH, p2 = EN)\n"
    );
    let out = compile_parts(&circuit, &[("ind", "L", "inductor")], None);
    let boot = net(&out, "BOOT");
    assert_eq!(boot.basis, pcbc_model::compiled::VoltageBasis::Unknown, "{boot:#?}");
    assert!(boot.how.contains("C_BOOT couples BOOT to SWN"), "{}", boot.how);
    let sw = net(&out, "SWN");
    assert_eq!(sw.basis, pcbc_model::compiled::VoltageBasis::Unknown);
    assert!(sw.how.contains("L1 is an inductor on SWN") && sw.how.contains("U5.SW"), "{}", sw.how);
    let f = out.facts.iter().find(|f| f.code == "net.volts_not_derived").expect("a fact");
    assert!(f.items.contains(&"BOOT".to_string()) && f.items.contains(&"SWN".to_string()), "{:?}", f.items);
    let row = out.compiled.clearances.iter().find(|c| c.b.contains(&"BOOT".to_string())).unwrap();
    assert!(
        matches!(&row.volts, Outcome::NotDerived { missing, .. } if missing.contains(&"NetReq(\"BOOT\", volts=)".to_string()))
    );
    // With the peaks written (SW at VH's 26.4 V, BOOT 7 V above it), BOOT to GND is 33.4 V: B2/B3 need the altitude.
    let written = compile_parts(
        &format!(
            "{circuit}NetReq(\"SWN\", volts = 26.4, source = \"x\")\nNetReq(\"BOOT\", volts = 33.4, source = \"x\")\n"
        ),
        &[("ind", "L", "inductor")],
        None,
    );
    let row = written
        .compiled
        .clearances
        .iter()
        .find(|c| {
            c.a.contains(&"BOOT".to_string()) && c.b.contains(&"GND".to_string())
                || c.b.contains(&"BOOT".to_string()) && c.a.contains(&"GND".to_string())
        })
        .unwrap();
    assert!(
        matches!(&row.external, Outcome::NotDerived { missing, .. } if missing == &["Board(altitude_m=)"]),
        "{row:#?}"
    );
}

/// The refutation's CC1: a connector pin and a pull-down. What drives a connector's net is off the board, so the net
/// is not derived (it was [0, 0] from the pull-down alone).
#[test]
fn a_connector_net_is_not_derived_whatever_pulls_it() {
    let out = compile_parts(
        "CC = Net(\"CC\")\nJ = part(\"parts/conn\")\nJ(\"J9\", p1 = CC, p2 = GND)\n\
         Resistor(\"R_CC\", \"5.1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = CC, p2 = GND)\n",
        &[("conn", "J", "connector")],
        None,
    );
    let cc = net(&out, "CC");
    assert_eq!(cc.basis, pcbc_model::compiled::VoltageBasis::Unknown, "{cc:#?}");
    assert!(cc.how.contains("J9") && cc.how.contains("off the board"), "{}", cc.how);
    // A device="other" part derives nothing either: what it joins is not known.
    let other = compile_parts(
        "X = Net(\"X\")\nO = part(\"parts/oth\")\nO(\"Z1\", p1 = X, p2 = GND)\n\
         Resistor(\"R_X\", \"5.1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = X, p2 = V3)\n",
        &[("oth", "Z", "other")],
        None,
    );
    assert!(net(&other, "X").how.contains("device=\"other\""), "{}", net(&other, "X").how);
}

/// A pin's rating is judged on what the rest of the circuit applies: R_EN pulls EN to VH (26.4 V) and nothing else
/// sets it, so the 7 V rating fails; the datasheet's UVLO divider (100k over 10k) is bounded only by its sources
/// (26.4 V: not_checked, a warning) until the resistors' tolerances are declared, then solved at their corners
/// (26.4 × 10.1 / 109.1 = 2.444 V) and passed.
#[test]
fn a_pins_rating_is_judged_on_what_the_circuit_applies_and_a_divider_is_solved() {
    let pull = format!(
        "{VH}Resistor(\"R_EN\", \"100k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = VH, p2 = EN{{tol}})\n"
    );
    let bot = "Resistor(\"R_BOT\", \"10k\", package = \"0402\", mpn = \"R2\", lcsc = \"C9\", p1 = EN, p2 = GND{tol})\n";
    let t = |s: &str, tol: &str| s.replace("{tol}", tol);
    let up = compile_parts(&t(&pull, ""), &[], None);
    let en = rating(&up, "U5", "pin_volts_max[EN]");
    assert_eq!(en.status, Status::Fail, "{en:#?}");
    assert!((value(&en.value) - 26.4).abs() < 1e-9);
    assert!(up.facts.iter().any(|f| f.code == "part.rating_volts"));
    let div = compile_parts(&format!("{}{}", t(&pull, ""), t(bot, "")), &[], None);
    let en = rating(&div, "U5", "pin_volts_max[EN]");
    assert_eq!(en.status, Status::NotChecked, "a divider without tolerances is only bounded: {en:#?}");
    assert!(div.facts.iter().all(|f| f.code != "part.rating_volts"), "no false failure");
    let f = div.facts.iter().find(|f| f.code == "part.rating_not_checked").expect("an unchecked rating is a fact");
    assert!(f.items.iter().any(|i| i.starts_with("U5 pin_volts_max[EN]")), "{:?}", f.items);
    let tol = ", tol_pct = 1, ratings_source = \"x\"";
    let solved = compile_parts(&format!("{}{}", t(&pull, tol), t(bot, tol)), &[], None);
    let en = rating(&solved, "U5", "pin_volts_max[EN]");
    assert_eq!(en.status, Status::Pass, "{en:#?}");
    assert!((value(&en.value) - 26.4 * 10.1 / 109.1).abs() < 1e-5, "{en:#?}");
    let v = net(&solved, "EN");
    assert!(v.hi.unwrap() > 13.0, "EN's own bound still counts U5's untyped pin, at VH: {v:#?}");
}

/// Pin roles from the datasheet (owner, 2026-10-31): with EN declared an input, U5's pin sets no level on its net, so
/// the UVLO divider is the whole of EN: solved at its corners, 2.444 V and certain (it was bounded at VH's 26.4 V by
/// U5's untyped pin). Without the roles, part.pin_roles names the pins that leave a net bounded.
#[test]
fn a_pins_declared_role_lets_its_net_be_derived() {
    let circuit = format!(
        "{VH}Resistor(\"R_EN\", \"100k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = VH, p2 = EN, tol_pct = 1, ratings_source = \"x\")\n\
         Resistor(\"R_BOT\", \"10k\", package = \"0402\", mpn = \"R2\", lcsc = \"C9\", p1 = EN, p2 = GND, tol_pct = 1, ratings_source = \"x\")\n"
    );
    let untyped = compile_parts(&circuit, &[], None);
    let note = untyped.check.iter().find(|f| f.code == "part.pin_roles").expect("the untyped pins are named");
    assert_eq!(note.severity, pcbc_model::Severity::Note);
    assert_eq!(note.items, ["EN", "BOOT", "SW"]);
    let roled = IC_PART.replace(
        "ratings_source = \"datasheet 5.1\")",
        "ratings_source = \"datasheet 5.1\", pin_roles = {\"EN\": \"input\", \"BOOT\": \"driver\", \"SW\": \"driver\"}, pin_roles_source = \"datasheet 4.1\")",
    );
    let mut files = parts(&[]);
    files[0].1 = roled;
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let out = compile_with("jlcpcb_2l_1oz", &circuit, &refs, None);
    assert!(out.check.iter().all(|f| f.code != "part.pin_roles" && f.code != "part.no_source"), "{:#?}", out.check);
    let en = net(&out, "EN");
    let want = 26.4 * 10.1 / 109.1;
    assert!((en.hi.unwrap() - want).abs() < 1e-5, "{en:#?}");
    assert!(en.certain.is_some_and(|(_, hi)| hi > 2.0), "a solved divider surely reaches its corners: {en:#?}");
    assert!(!en.how.contains("U5.EN"), "U5's input is not a source: {}", en.how);
    // A role on a pin the symbol does not have is refused.
    files[0].1 = IC_PART.replace(
        "ratings_source = \"datasheet 5.1\")",
        "ratings_source = \"x\", pin_roles = {\"ENX\": \"input\"}, pin_roles_source = \"x\")",
    );
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let bad = compile_with("jlcpcb_2l_1oz", &circuit, &refs, None);
    assert!(bad.check.iter().any(|f| f.code == "part.pin_role" && f.message.contains("ENX")), "{:#?}", bad.check);
}

/// The refutation's div.star: a 10k/10k divider off VIN (5.25 V) with watts_max = 2 mW. Each resistor sees at most
/// 2.65 V; pairing VIN's peak with MID's 0 V charged 2.756 mW and failed the build. Without tolerances the across is
/// only bounded (not_checked); with them it is solved: 5.25 × 10.1 / 20 = 2.651 V, V² / (10k × 0.99) = 0.71 mW, a pass.
#[test]
fn a_dividers_resistors_are_not_charged_their_sources_whole_range() {
    let div = |tol: &str| {
        format!(
            "MID = Net(\"MID\")\n\
             Resistor(\"R1\", \"10k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = VIN, p2 = MID, watts_max = 0.002, ratings_source = \"x\"{tol})\n\
             Resistor(\"R2\", \"10k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = MID, p2 = GND, watts_max = 0.002, ratings_source = \"x\"{tol})\n"
        )
    };
    let plain = compile("jlcpcb_2l_1oz", &div(""));
    let w = rating(&plain, "R1", "watts_max");
    assert_eq!(w.status, Status::NotChecked, "{w:#?}");
    assert!(plain.facts.iter().all(|f| f.code != "part.rating_watts"), "{:#?}", plain.facts);
    let solved = compile("jlcpcb_2l_1oz", &div(", tol_pct = 1"));
    let w = rating(&solved, "R1", "watts_max");
    assert_eq!(w.status, Status::Pass, "{w:#?}");
    let v = 5.25 * 10.1 / 20.0;
    assert!((value(&w.value) - v * v / 9900.0).abs() < 1e-8, "{w:#?}");
    let mid = net(&solved, "MID");
    assert!((mid.hi.unwrap() - v).abs() < 1e-6 && mid.certain.is_some(), "{mid:#?}");
}

/// Two grounds nothing ties: a net measured from one has no voltage against a net measured from the other, so their
/// clearance is not derived and a fact names the tie that would give it; a 0 R between them makes one domain.
#[test]
fn untied_grounds_have_no_voltage_between_them() {
    let iso = "IG = Ground(\"ISO_GND\")\nIV = Power(\"ISO_V\")\nRail(\"ISO_V\", nominal = 3.3, tol_pct = 5, source = \"x\")\n\
               Capacitor(\"C_ISO\", \"1uF\", package = \"0402\", mpn = \"X\", lcsc = \"C2\", p1 = IV, p2 = IG)\n";
    let out = compile("jlcpcb_2l_1oz", iso);
    let row = out
        .compiled
        .clearances
        .iter()
        .find(|c| c.a.contains(&"GND".to_string()) && c.b.contains(&"ISO_GND".to_string()))
        .unwrap_or_else(|| panic!("a GND to ISO_GND row: {:#?}", out.compiled.clearances));
    assert!(
        matches!(&row.volts, Outcome::NotDerived { missing, .. } if missing == &["Bridge(\"GND\", \"ISO_GND\")"]),
        "{row:#?}"
    );
    assert_eq!(net(&out, "ISO_V").ground.as_deref(), Some("ISO_GND"));
    let f = out.facts.iter().find(|f| f.code == "clearance.not_derived").expect("a fact");
    assert!(f.message.contains("Bridge(\"GND\", \"ISO_GND\")"), "{}", f.message);
    let tied = compile(
        "jlcpcb_2l_1oz",
        &format!(
            "{iso}Resistor(\"R_TIE\", \"0R\", package = \"0402\", mpn = \"R0\", lcsc = \"C5\", p1 = GND, p2 = IG)\n"
        ),
    );
    assert!(tied.compiled.nets.iter().all(|n| n.ground.is_none()), "one domain: no ground named");
    assert!(tied.compiled.clearances.iter().all(|c| c.volts.derived().is_some()), "{:#?}", tied.compiled.clearances);
}

/// A pair's gap is judged by the clearance compile derives for its nets on every layer it may run on: at 48 V on a
/// coated board that is B5's 0.13 mm, so 0.12 is under it; at 3.3 V uncoated it is B2's 0.1 (the fab's 0.1 too); above
/// 30 V uncoated with no altitude it is not judged, and a warning says so.
#[test]
fn a_pairs_gap_is_judged_by_the_boards_own_clearance_column() {
    let pair = |v: f64, gap: f64| {
        format!(
            "P = Net(\"D_P\")\nM = Net(\"D_N\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = P, p2 = M)\n\
             NetReq(\"D_P\", volts = {v}, source = \"x\")\nNetReq(\"D_N\", volts = {v}, source = \"x\")\n\
             Pair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = {gap}, skew_ps = 10, uncoupled_mm = 1, layers = [\"F.Cu\"], source = \"x\")\nPlane(\"GND\", \"B.Cu\")\n"
        )
    };
    let coated = compile_with(
        "jlcpcb_2l_1oz",
        &pair(48.0, 0.12),
        &[],
        Some("Board(fab = jlcpcb_2l_1oz, coated = True, source = \"x\")"),
    );
    let f = coated.facts.iter().find(|f| f.code == "pair.gap_under_clearance").expect("under B5");
    assert!(f.message.contains("0.13 mm") && f.message.contains("B5"), "{}", f.message);
    // Coated at 3.3 V, B5 asks 0.075 mm (the conductor column, not the component leads' A6 0.13): the fab's 0.1 governs.
    let coated_low = compile_with(
        "jlcpcb_2l_1oz",
        &pair(3.3, 0.12),
        &[],
        Some("Board(fab = jlcpcb_2l_1oz, coated = True, source = \"x\")"),
    );
    assert!(coated_low.facts.iter().all(|f| f.code != "pair.gap_under_clearance"), "{:#?}", coated_low.facts);
    let bare = compile("jlcpcb_2l_1oz", &pair(3.3, 0.12));
    assert!(bare.facts.iter().all(|f| f.code != "pair.gap_under_clearance"), "B2 asks 0.1: {:#?}", bare.facts);
    let high = compile("jlcpcb_2l_1oz", &pair(48.0, 0.12));
    let f = high.facts.iter().find(|f| f.code == "pair.gap_not_judged").expect("above 30 V with no altitude");
    assert!(f.message.contains("Board(altitude_m=)"), "{}", f.message);
}

/// A Bus's members may run on layers or widths of different velocity, so its length budget holds only for members of
/// one velocity, and the record says so; a Pair's coupled members share one. The Bus has no verdict (§37.18).
#[test]
fn a_bus_skew_length_holds_only_for_members_of_one_velocity() {
    let out = compile(
        "jlcpcb_4l_1oz",
        "A = Net(\"A\")\nB = Net(\"B\")\n\
         Resistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = A, p2 = GND)\n\
         Resistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = B, p2 = GND)\n\
         Bus(\"A\", \"B\", skew_ps = 100, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\n",
    );
    let t = &out.compiled.timing[0];
    assert!(!t.one_velocity);
    assert!((value(&t.length) - 13.9779).abs() < 0.0001, "{t:#?}");
    assert!(t.length.derived().unwrap().notes.iter().any(|n| n.contains("one velocity")), "{t:#?}");
    // A Bus's skew is KiCad DRC's, by the rule of this length (§37.18): no verdict, its statement verdict says so.
    let mine: Vec<_> = out.verdicts.iter().filter(|v| v.req.starts_with("Bus(")).collect();
    assert_eq!(mine.iter().map(|v| v.property).collect::<Vec<_>>(), [Property::Statement], "{mine:#?}");
    assert!(mine[0].reason.contains("its skew and length are KiCad DRC's"), "{}", mine[0].reason);
}

/// IPC-2221B eq. 6-2's charts stop at 35 A, 0.4 in, 10-100 °C and 0.5-3 oz: a width past them says it extrapolates
/// (the refutation's 30 A at 20 °C on In1.Cu: 128.8 mm, on 0.0152 mm copper).
#[test]
fn an_ipc2221_extrapolation_is_stated() {
    let out = compile(
        "jlcpcb_4l_1oz",
        "Plane(\"GND\", \"In1.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 30, temp_rise_c = 20, layers = [\"In2.Cu\"], source = \"load\")\n",
    );
    let lw = &out.compiled.paths[0].links[0].layers[0];
    let Some(Outcome::Derived(c)) = &lw.current else { panic!("{lw:#?}") };
    let note = c.notes.iter().find(|n| n.contains("IPC-2221B eq. 6-2 extrapolates")).expect("a note");
    assert!(note.contains("wider than its 10.16 mm") && note.contains("0.0152 mm copper"), "{note}");
    let small = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, layers = [\"F.Cu\"], source = \"x\")\n",
    );
    let Some(Outcome::Derived(c)) = &small.compiled.paths[0].links[0].layers[0].current else { panic!() };
    assert!(c.notes.iter().all(|n| !n.contains("IPC-2221B eq. 6-2 extrapolates")), "{:?}", c.notes);
}

/// Direction §0.4b: the fab profile or Board() names the width standard. A board naming IPC-2221 sizes B.Cu's 2 A at
/// 10 °C by eq. 6-2 (0.781437 mm, published rounded up: 0.782 mm), where the profile's "max" takes IPC-2152's 1.090 mm.
#[test]
fn a_board_names_its_width_standard_over_the_profiles() {
    let path = "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 2, temp_rise_c = 10, source = \"load\")\n";
    let own = compile_with(
        "jlcpcb_2l_1oz",
        path,
        &[],
        Some("Board(fab = jlcpcb_2l_1oz, width_standard = \"ipc2221\", source = \"owner, 2026-10-28\")"),
    );
    assert_eq!(own.compiled.width_standard, pcbc_model::WidthStandard::Ipc2221);
    let req = "Path(3V3:U1.VOUT>C1.1)";
    assert_eq!(width(&own, req, 0, "B.Cu"), 0.782);
    assert!((width(&compile("jlcpcb_2l_1oz", path), req, 0, "B.Cu") - 1.090).abs() < 0.002);
}

/// A pair with no gap takes the profile's published row only where the row was solved: JLC04161H-7628's 90 ohm row is
/// JITX's `symmetric_routing_layers` layer 0, outer copper over the 0.2104 mm prepreg
/// (https://docs.jitx.com/en/4.0/_modules/jitxlib/jlcpcb/JLC04161H_7628.html). On F.Cu over In1.Cu it gives 0.2332 mm
/// at 0.15 mm; on F.Cu referenced to a plane on In2.Cu (about 1.29 mm away) it does not hold, so the gap is required
/// there: `pair.row_geometry`, and no width credited to the fab's solver.
#[test]
fn a_pair_takes_the_profiles_row_only_over_the_geometry_it_was_solved_for() {
    let pair = |planes: &str| {
        compile(
            "jlcpcb_4l_1oz",
            &format!("P = Net(\"D_P\")\nM = Net(\"D_N\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = P, p2 = M)\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, skew_ps = 10, uncoupled_mm = 1, reference = \"GND\", layers = [\"F.Cu\"], source = \"x\")\n{planes}"),
        )
    };
    let over_in1 = pair("Plane(\"GND\", \"In1.Cu\")\n");
    let l = over_in1.compiled.lines.iter().find(|l| l.layer == "F.Cu").unwrap();
    assert_eq!(value(&l.width), 0.2332, "{l:#?}");
    assert!(over_in1.facts.iter().all(|f| f.code != "pair.row_geometry"), "{:#?}", over_in1.facts);
    let over_in2 = pair("Plane(\"GND\", \"In2.Cu\")\n");
    let l = over_in2.compiled.lines.iter().find(|l| l.layer == "F.Cu").unwrap();
    assert!(l.width.derived().is_none() && l.gap_mm.is_none(), "{l:#?}");
    let f = over_in2.facts.iter().find(|f| f.code == "pair.row_geometry").expect("the row does not hold");
    assert_eq!(f.severity, pcbc_model::Severity::Error);
    assert!(f.message.contains("solved over 0.2104 mm"), "{}", f.message);
}

/// Pins found too close on copper pcbc can only hold by a superset are an error, never a pass: the true gap is not
/// derived (owner, 2026-10-31, L: a clearance compile cannot derive stops the build). The 48 V LDO's VIN pad, a
/// rounded rectangle with a chamfered corner, is 0.4 mm (at least) from GND where A7 asks 0.5 mm.
#[test]
fn pins_too_close_on_superset_copper_stop_the_build() {
    let chamfered = MOD.replace(
        "(pad \"1\" smd rect (at -1 0) (size 0.6 1))",
        "(pad \"1\" smd roundrect (at -1 0) (size 0.6 1) (roundrect_rratio 0.25) (chamfer_ratio 0.2) (chamfer top_left))",
    );
    assert_ne!(chamfered, MOD);
    let part = PART.replace("LDO1", "LDO2");
    let hv = "HV = Power(\"HV\")\nLDO2 = part(\"parts/ldo2\")\nLDO2(\"U9\", VIN = HV, GND = GND, VOUT = V3)\nRail(\"HV\", nominal = 48, tol_pct = 5, source = \"x\")\n";
    let out = compile_with(
        "jlcpcb_2l_1oz",
        hv,
        &[
            ("parts/ldo2/part.star", &part),
            ("parts/ldo2/ldo.kicad_sym", SYM),
            ("parts/ldo2/ldo.kicad_mod", &chamfered),
            ("parts/ldo2/ldo.step", "3D"),
        ],
        Some("Board(fab = jlcpcb_2l_1oz, altitude_m = 100, source = \"x\")"),
    );
    let f = out.facts.iter().find(|f| f.code == "part.pin_spacing_bound").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert_eq!(f.severity, pcbc_model::Severity::Error);
    assert!(f.message.contains("the build stops"), "{}", f.message);
}

/// A rail's decoupling-loop budget is V = L di/dt solved for L: 3V3's 30 mV transient over a 0.1 A step in 100 ns is
/// 30 · 100 / (1000 · 0.1) = 30 nH; VIN's comes from its 50 mV transient, never its 100 mV ripple (a steady
/// peak-to-peak quantity, refutation round 4); a rail that gives only its ripple is not derived and names what is
/// missing.
#[test]
fn a_rails_loop_budget_is_its_transient_over_its_step() {
    let out = compile("jlcpcb_2l_1oz", "VX = Power(\"VX\")\nRail(\"VX\", nominal = 1.8, tol_pct = 3, ripple_mv = 20, source = \"x\")\n");
    let rail = |net: &str| out.compiled.rails.iter().find(|r| r.net == net).unwrap();
    let d = rail("3V3").loop_max_nh.derived().expect("derived");
    assert!((d.value - 30.0).abs() < 1e-12, "{d:?}");
    assert_eq!(d.inputs.len(), 3);
    assert!((value(&rail("VIN").loop_max_nh) - 50.0).abs() < 1e-12);
    match &rail("VX").loop_max_nh {
        Outcome::NotDerived { missing, .. } => {
            assert_eq!(missing, &["Rail(transient_mv=)", "Rail(step_a=)", "Rail(step_ns=)"])
        }
        o => panic!("{o:?}"),
    }
}

/// The facts compile gives a corpus spec (`tests/corpus/h2h-2026-11`), the spec loaded and checked as verify loads it.
fn corpus_facts(spec: &str) -> Vec<Fact> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(spec);
    let design = pcbc_lang::load_board(&path);
    let report = pcbc_check::check(&design);
    let mut facts = report.facts.clone();
    facts.extend(pcbc_compile::compile(&design, &report.verdicts, &report.unresolved).map(|o| o.facts).unwrap_or_default());
    facts
}

fn on_j1<'a>(facts: &'a [Fact], code: &str) -> Option<&'a Fact> {
    facts.iter().find(|f| f.code == code && f.message.starts_with("J1 "))
}

/// `pad_gap_j1_hro_type_c_31_m_12`, the gaps of SPEC-c3_usb's J1 land measured by an independent parser
/// (`tests/independent/padgap.py`: A1B12–A4B9 0.100179, B1A12–B4A9 0.099976, B4A9–B5 0.149848, A6–A7 0.200000 mm):
/// - GND to VBUS at 0.100179 and 0.099976 mm fails IPC-2221C's A7 (`part.pin_spacing`; the first on a pad pcbc holds by a
///   superset, `part.pin_spacing_bound`);
/// - on the h2h profile's 0.10 mm mask dam only B1A12–B4A9 is under it (`part.mask_bridge`), on the Rust profile's
///   0.13 mm both are;
/// - all three are under JLC's 0.15 mm SMD pad-to-pad (`part.pad_gap_fab`, a warning), A6–A7 is not;
/// - KiCad's own HRO land (the gate's J1, 0.20 mm gaps) gives none of the three.
#[test]
fn pad_gap_j1_hro_type_c_31_m_12() {
    let h2h = corpus_facts("tests/corpus/h2h-2026-11/c3_usb.gate-h2h-land.star");
    let a7 = on_j1(&h2h, "part.pin_spacing").expect("A7");
    assert!(a7.message.contains("0.099976"), "{}", a7.message);
    // A1B12's polygon has a notch, so pcbc holds it by its hull: the gap it measures is a lower bound, and here the
    // bound is the independent parser's exact gap.
    let bound = on_j1(&h2h, "part.pin_spacing_bound").expect("A7 on a bound");
    assert!(bound.message.contains("0.100179"), "{}", bound.message);
    let dam = on_j1(&h2h, "part.mask_bridge").expect("the dam");
    assert!(dam.message.contains("dam 0.099976") && !dam.message.contains("0.100179"), "{}", dam.message);
    let fab = on_j1(&h2h, "part.pad_gap_fab").expect("JLC's pad-to-pad");
    assert!(fab.severity == pcbc_model::Severity::Warning);
    for g in ["0.100179", "0.099976", "0.149848"] {
        assert!(fab.message.contains(g), "{g}: {}", fab.message);
    }
    assert!(!fab.message.contains("pad A6) /"), "{}", fab.message);
    let rust = corpus_facts("examples/c3_usb/c3_usb.star");
    let dam = on_j1(&rust, "part.mask_bridge").expect("the Rust profile's dam");
    assert!(dam.message.contains("dam 0.099976") && dam.message.contains("dam 0.100179"), "{}", dam.message);
    let gate = corpus_facts("tests/corpus/h2h-2026-11/c3_usb.gate.star");
    for code in ["part.pin_spacing", "part.mask_bridge", "part.pad_gap_fab"] {
        assert!(on_j1(&gate, code).is_none(), "the gate's J1: {:?}", on_j1(&gate, code));
    }
}

/// A closed form gives no width outside what its source validates (§25.8.2, `Form::check`): a pair at gap 0.1 mm
/// over 1.53 mm is s/h 0.065, under Kirschning-Jansen's 0.1, so its width is not derived and the record names the
/// ratio; a 1 ohm microstrip over the same needs w/h past Hammerstad-Jensen's 100, likewise. Before, the pair's width
/// was published with a note that the form was extrapolated.
#[test]
fn a_width_outside_its_forms_validity_is_not_derived() {
    let out = compile(
        "jlcpcb_2l_1oz",
        "Plane(\"GND\", \"B.Cu\")\nP = Net(\"D_P\")\nM = Net(\"D_N\")\nS = Net(\"S\")\nResistor(\"R1\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = P, p2 = M)\nResistor(\"R2\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nResistor(\"R3\", \"1k\", package = \"0402\", mpn = \"R\", lcsc = \"C3\", p1 = S, p2 = GND)\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 15, gap_mm = 0.1, skew_ps = 10, uncoupled_mm = 1, layers = [\"F.Cu\"], source = \"x\")\nPath(\"S\", \"R2.1\", \"R3.1\", z_se_ohm = 1, z_tol_pct = 10, layers = [\"F.Cu\"], source = \"x\")\n",
    );
    let not_derived = |req: &str| {
        let line = out.compiled.lines.iter().find(|l| l.req.starts_with(req) && l.layer == "F.Cu").unwrap_or_else(|| panic!("{req}: {:#?}", out.compiled.lines));
        match &line.width {
            Outcome::NotDerived { reason, .. } => reason.clone(),
            Outcome::Derived(d) => panic!("{req} derived: {d:?}"),
        }
    };
    let pair = not_derived("Pair");
    assert!(pair.contains("Kirschning-Jansen") && pair.contains("s/h 0.0654"), "{pair}");
    let path = not_derived("Path");
    assert!(path.contains("Hammerstad-Jensen") && path.contains("w/h"), "{path}");
}
