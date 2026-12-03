//! Compile on the sheet path (docs/rust-architecture.md §32.17 M4): the twins of `compile.rs`. Each test states its
//! circuit as KiCad's export would (`pcbc_kicad::circuit::testkit`), its parts as `components/` entries (a passive's
//! value, tolerance and ratings are its entry's, §32.3.2), its requirements as physics-file text with the circuit's
//! record appended as `spec record` writes it; check and compile then run as verify runs them. Every known answer is
//! `compile.rs`'s (docs/constraints.md C.10, docs/impedance.md, IPC-2221B/C), but for the names of the inputs a
//! derivation lacks, which are the physics file's statements (`Net("S", volts=)` for board.star's `NetReq`).

use pcbc_kicad::circuit::testkit::{Part, Sheet};
use pcbc_model::compiled::{Compiled, Outcome};
use pcbc_model::{Design, Fact, Property, Severity, Stage, Status, Verdict};
use std::collections::BTreeMap;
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

/// One library entry: its directory under `components/` and its files (part.star first).
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    dir: String,
    files: Vec<(String, String)>,
}

/// One placed part: its Reference, its entry and each pin's net by number.
#[derive(Clone, Debug)]
struct P {
    reference: String,
    entry: Entry,
    pins: Vec<(String, String)>,
}

/// A two-terminal passive of the standard library on its `package` land, its entry the MPN's: `kind` is R or C,
/// `part` its value, MPN and LCSC number, `pins` its two nets, `rated` the entry's ratings as keyword arguments
/// (`, watts_max = 0.1, …`).
fn passive(kind: char, reference: &str, part: (&str, &str, &str), pins: (&str, &str), package: &str, rated: &str) -> P {
    let ((value, mpn, lcsc), (p1, p2)) = (part, pins);
    let (device, sym, fp) = match kind {
        'R' => ("resistor", "Device_R", format!("R_{package}")),
        _ => ("capacitor", "Device_C", format!("C_{package}")),
    };
    let fp = match package {
        "0402" => format!("{fp}_1005Metric"),
        "0603" => format!("{fp}_1608Metric"),
        other => panic!("no {other} land in the standard library's list here"),
    };
    let part = format!(
        "part = Component(name = \"{mpn}\", prefix = \"{kind}\", device = \"{device}\", mpn = \"{mpn}\", manufacturer = \"A\", lcsc = \"{lcsc}\", value = \"{value}\", symbol = \"@pcbc//symbols/{sym}.kicad_sym\", footprint = \"@pcbc//footprints/{fp}.kicad_mod\"{rated})"
    );
    P {
        reference: reference.into(),
        entry: Entry { dir: format!("A/{mpn}"), files: vec![("part.star".into(), part)] },
        pins: vec![("1".into(), p1.into()), ("2".into(), p2.into())],
    }
}

fn res(reference: &str, value: &str, mpn: &str, lcsc: &str, p1: &str, p2: &str) -> P {
    passive('R', reference, (value, mpn, lcsc), (p1, p2), "0402", "")
}

fn cap(reference: &str, value: &str, mpn: &str, lcsc: &str, p1: &str, p2: &str) -> P {
    passive('C', reference, (value, mpn, lcsc), (p1, p2), "0402", "")
}

/// A resistor whose entry states ratings (`, watts_max = 0.002, ratings_source = "x"`).
fn rated(reference: &str, value: &str, mpn: &str, lcsc: &str, p1: &str, p2: &str, rated: &str) -> P {
    passive('R', reference, (value, mpn, lcsc), (p1, p2), "0402", rated)
}

/// A part of its own entry (`part`, its symbol and its footprint), its pins on `pins`.
fn own(reference: &str, dir: &str, part: &str, sym: &str, fp: &str, pins: &[(&str, &str)]) -> P {
    let mut files = vec![("part.star".to_string(), part.to_string()), ("p.kicad_sym".to_string(), sym.to_string()), ("p.kicad_mod".to_string(), fp.to_string())];
    if fp.contains("(model \"ldo.step\")") {
        files.push(("ldo.step".into(), "3D".into()));
    }
    P { reference: reference.into(), entry: Entry { dir: dir.into(), files }, pins: pins.iter().map(|(n, net)| (n.to_string(), net.to_string())).collect() }
}

/// The LDO from `vin` to `vout`, its two GND pins on GND.
fn ldo(reference: &str, vin: &str, vout: &str) -> P {
    own(reference, "Acme/LDO1", LDO_PART, LDO_SYM, LDO_MOD, &[("1", vin), ("2", "GND"), ("4", "GND"), ("3", vout)])
}

/// The converter (its entry `part`): VIN, GND, EN, BOOT and SW.
fn buck(reference: &str, part: &str, vin: &str, en: &str, boot: &str, sw: &str) -> P {
    own(reference, "A/BUCK", part, IC_SYM, IC_MOD, &[("1", vin), ("2", "GND"), ("3", en), ("4", boot), ("5", sw)])
}

/// A two-pin part of a given device under one prefix.
fn two(reference: &str, name: &str, prefix: &str, device: &str, p1: &str, p2: &str) -> P {
    let part = format!("part = Component(name = \"{name}\", prefix = \"{prefix}\", device = \"{device}\", mpn = \"{name}\", manufacturer = \"A\", lcsc = \"C8\")");
    own(reference, &format!("A/{name}"), &part, TWO_SYM, TWO_MOD, &[("1", p1), ("2", p2)])
}

/// `compile.rs`'s head: U1 the LDO from VIN to 3V3, C1 and C2 (1 uF) on 3V3.
fn head() -> Vec<P> {
    vec![ldo("U1", "VIN", "3V3"), cap("C1", "1uF", "X", "C2", "3V3", "GND"), cap("C2", "1uF", "X", "C2", "3V3", "GND")]
}

/// The physics file's head: the profile `fab`, its Board line (`Board(fab = …)` unless `board` is given), GND, and the
/// two rails `compile.rs` states.
fn physics_head(fab: &str, board: Option<&str>) -> String {
    let board = board.map_or_else(|| format!("Board(fab = {fab})"), str::to_string);
    format!(
        r#"load("@pcbc//fab/jlcpcb.star", "{fab}")
{board}
Ground("GND")
Rail("VIN", nominal = 5, tol_pct = 5, ripple_mv = 100, transient_mv = 50, step_a = 0.1, step_ns = 100, source = "USB 2.0")
Rail("3V3", nominal = 3.3, tol_pct = 3, ripple_mv = 30, transient_mv = 30, step_a = 0.1, step_ns = 100, source = "LDO datasheet")
"#
    )
}

struct Out {
    design: Design,
    compiled: Compiled,
    facts: Vec<Fact>,
    verdicts: Vec<Verdict>,
    check: Vec<Fact>,
}

/// Check and compile of the head with `more` parts and `extra` physics lines on the profile `fab`.
fn compile(fab: &str, more: &[P], extra: &str) -> Out {
    compile_on(fab, None, head().into_iter().chain(more.iter().cloned()).collect(), extra)
}

/// As `compile`, the Board line `board`.
fn compile_board(fab: &str, board: &str, more: &[P], extra: &str) -> Out {
    compile_on(fab, Some(board), head().into_iter().chain(more.iter().cloned()).collect(), extra)
}

fn compile_on(fab: &str, board: Option<&str>, parts: Vec<P>, extra: &str) -> Out {
    let dir = std::env::temp_dir().join(format!("pcbc-compile-sheet-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    let mut entries: BTreeMap<String, &Entry> = BTreeMap::new();
    for p in &parts {
        let e = entries.entry(p.entry.dir.clone()).or_insert(&p.entry);
        assert_eq!(*e, &p.entry, "two entries in {}: a test states one MPN twice", p.entry.dir);
    }
    for e in entries.values() {
        for (name, text) in &e.files {
            let path = dir.join("components").join(&e.dir).join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
    }
    let library = pcbc_lang::load_library(&dir);
    let mut sheet = Sheet::new();
    let mut nets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in &parts {
        let name = p.entry.dir.rsplit('/').next().unwrap();
        let e = library.parts.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("no entry {name}: {:#?}", library.facts));
        let mut part = Part::new(&p.reference, e.symbol.as_ref().unwrap())
            .footprint(&format!("lib:{}", e.footprint.as_ref().unwrap().name))
            .mpn(&e.mpn)
            .value(e.value.as_deref().unwrap_or(&e.mpn));
        if let Some(l) = &e.lcsc {
            part = part.lcsc(l);
        }
        sheet = sheet.part(part);
        for (n, net) in &p.pins {
            nets.entry(net.clone()).or_default().push(format!("{}.{n}", p.reference));
        }
    }
    for (net, pins) in &nets {
        sheet = sheet.net(net, &pins.iter().map(String::as_str).collect::<Vec<_>>());
    }
    let circuit = sheet.build();
    let record = pcbc_check::record::text(&pcbc_check::record::of(&circuit));
    let path = dir.join("board.physics.star");
    std::fs::write(&path, format!("{}{extra}\n{record}", physics_head(fab, board))).unwrap();
    let loaded = pcbc_lang::load_physics(&path);
    let (design, r) = pcbc_check::check_project(&circuit, &loaded, &library);
    let _ = std::fs::remove_dir_all(&dir);
    let o = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved).unwrap_or_else(|| panic!("no board: {:#?}", r.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>()));
    Out { design, compiled: o.compiled, facts: o.facts, verdicts: o.verdicts, check: r.facts }
}

fn value(o: &Outcome) -> f64 {
    match o {
        Outcome::Derived(d) => d.value,
        Outcome::NotDerived { missing, reason } => panic!("not derived: {missing:?} {reason}"),
    }
}

fn width(out: &Out, req: &str, link: usize, layer: &str) -> f64 {
    let p = out.compiled.paths.iter().find(|p| p.req == req).unwrap_or_else(|| panic!("{req}: {:#?}", out.check));
    p.links[link].layers.iter().find(|l| l.layer == layer).unwrap().width.as_ref().and_then(|w| w.derived()).unwrap().value
}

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

const PATH_2A: &str = "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 2, temp_rise_c = 10, source = \"load\")\n";

/// `a_currents_width_per_layer_by_the_profiles_standard_and_its_vias`: C.10 vector 18, 2 A at 10 C on 1 oz over the
/// 2-layer pour at 1.53 mm: 0.782 mm on F.Cu, 1.090 on B.Cu; ceil(2 / 0.676) = 3 vias of 0.3 mm per change, or one of
/// 1.2762 mm drill.
#[test]
fn a_currents_width_per_layer_by_the_profiles_standard_and_its_vias() {
    let out = compile("jlcpcb_2l_1oz", &[], PATH_2A);
    let req = "Path(3V3:U1.VOUT>C1.1)";
    assert_eq!(width(&out, req, 0, "F.Cu"), 0.782);
    assert!((width(&out, req, 0, "B.Cu") - 1.090).abs() < 0.002, "{}", width(&out, req, 0, "B.Cu"));
    let link = &out.compiled.paths[0].links[0];
    assert_eq!(link.vias_per_change.as_ref().unwrap().value, 3.0);
    assert!((link.via_amps.as_ref().unwrap().value - 0.676).abs() <= 0.002, "{:?}", link.via_amps);
    assert_eq!(link.one_via_drill.as_ref().unwrap().value, 1.2762, "{:?}", link.one_via_drill);
    let f = link.layers.iter().find(|l| l.layer == "F.Cu").unwrap().current.as_ref().unwrap();
    let Outcome::Derived(d) = f else { panic!() };
    assert!(d.formula.contains("IPC-2221B governs"), "{}", d.formula);
    assert!(d.notes.iter().any(|n| n.contains("§0.4b")), "the width standard and its source are on the record");
    let v = out.verdicts.iter().find(|v| v.req == req && v.property == Property::Current).unwrap();
    assert!(v.evidence.iter().any(|m| m.limit.is_some_and(|q| q.value == 0.782)), "{v:#?}");
}

/// `each_jlc_profile_places_its_base_price_via`: 0.2 mm in 0.45 mm on four layers, 0.3 mm in 0.45 mm on two; 0.3 A
/// needs no larger via.
#[test]
fn each_jlc_profile_places_its_base_price_via() {
    for (fab, drill) in [("jlcpcb_2l_1oz", 0.3), ("jlcpcb_2l_2oz", 0.3), ("jlcpcb_4l_1oz", 0.2), ("jlcpcb_4l_1oz_1080", 0.2), ("jlcpcb_4l_2oz", 0.2)] {
        let d = compile(fab, &[], "").design;
        let via = &d.board.as_ref().unwrap().fab.via;
        assert_eq!((via.drill.value, via.diameter.value), (drill, 0.45), "{fab}");
        assert!(format!("{:?}", via.drill.source).contains("base-price"), "{fab}: {:?}", via.drill.source);
    }
    let small = compile("jlcpcb_4l_1oz", &[], "Plane(\"GND\", \"In1.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.3, temp_rise_c = 10, source = \"load\")\n");
    let link = &small.compiled.paths[0].links[0];
    assert_eq!(link.vias_per_change.as_ref().unwrap().value, 1.0);
    assert!(link.one_via_drill.is_none(), "one base-price via carries 0.3 A");
}

/// `the_fab_minimum_governs_a_small_current_and_an_extrapolation_is_stated`: 0.05 A takes the fab's 0.1 mm, and
/// IPC-2152's fit below 0.274 A extrapolates; the record says both.
#[test]
fn the_fab_minimum_governs_a_small_current_and_an_extrapolation_is_stated() {
    let out = compile("jlcpcb_2l_1oz", &[], "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 0.05, temp_rise_c = 10, source = \"load\")\n");
    let lw = &out.compiled.paths[0].links[0].layers[0];
    let w = lw.width.as_ref().and_then(|w| w.derived()).unwrap();
    assert_eq!(w.value, 0.1, "JLC's 2-layer 1 oz track minimum");
    assert!(w.notes.iter().any(|n| n.contains("narrowest track governs")));
    let Some(Outcome::Derived(c)) = &lw.current else { panic!() };
    assert!(c.notes.iter().any(|n| n.contains("extrapolates")), "{:?}", c.notes);
}

/// `draws_set_each_links_current`: each link carries the draws past it, 0.5 A then 0.2 A.
#[test]
fn draws_set_each_links_current() {
    let out = compile(
        "jlcpcb_2l_1oz",
        &[],
        "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", \"C2.1\", amps = {\"C1.1\": 0.3, \"C2.1\": 0.2}, temp_rise_c = 10, source = \"load\")\n",
    );
    let links = &out.compiled.paths[0].links;
    assert_eq!(value(links[0].amps.as_ref().unwrap()), 0.5);
    assert_eq!(value(links[1].amps.as_ref().unwrap()), 0.2);
}

/// `a_poured_paths_copper_is_its_pour`: the pour is the copper, no width; 1 A reaches it through ceil(1 / 0.676) = 2
/// vias.
#[test]
fn a_poured_paths_copper_is_its_pour() {
    let out = compile("jlcpcb_2l_1oz", &[], "Plane(\"3V3\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, source = \"load\")\n");
    let p = &out.compiled.paths[0];
    assert_eq!(p.pour.as_deref(), Some("B.Cu"));
    assert!(p.links[0].layers.is_empty());
    let n = p.links[0].vias_per_change.as_ref().expect("a pour still has its vias");
    assert_eq!(n.value, 2.0);
    assert!(n.notes.iter().any(|x| x.contains("pour on B.Cu")), "{:?}", n.notes);
    let v = out.verdicts.iter().find(|v| v.property == Property::Current).unwrap();
    assert!(v.reason.contains("pour"), "{}", v.reason);
}

/// S between R1.1 and R2.1, their other pins on GND.
fn s_net() -> Vec<P> {
    vec![res("R1", "1k", "R", "C3", "S", "GND"), res("R2", "1k", "R", "C3", "S", "GND")]
}

/// `single_ended_impedance_on_outer_and_inner_copper`: 50 ohm over In1.Cu is JLC's 0.3244 mm row; In1.Cu between
/// planes is a 0.2968 mm stripline.
#[test]
fn single_ended_impedance_on_outer_and_inner_copper() {
    let z = |planes: &str, layer: &str| {
        compile("jlcpcb_4l_1oz", &s_net(), &format!("{planes}Net(\"S\", kind = \"signal\")\nPath(\"S\", \"R1.1\", \"R2.1\", z_se_ohm = 50, z_tol_pct = 10, layers = [\"{layer}\"], source = \"x\")\n"))
    };
    let out = z("Plane(\"GND\", \"In1.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\n", "F.Cu");
    let line = out.compiled.lines.iter().find(|l| l.layer == "F.Cu").unwrap();
    assert!((value(&line.width) - 0.3244).abs() <= 0.0005, "{:?}", line.width);
    assert_eq!(line.reference.as_ref().unwrap().0, "GND");
    let (narrow, wide) = line.band.unwrap();
    assert!(narrow < 0.3244 && wide > 0.3244);
    let inner = z("Plane(\"GND\", \"F.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\n", "In1.Cu");
    let line = &inner.compiled.lines[0];
    assert_eq!(line.structure, "stripline");
    assert!((value(&line.width) - 0.2968).abs() <= 0.0005, "{:?}", line.width);
}

/// `an_impedance_with_no_reference_names_the_missing_plane`: no plane next to any layer: `impedance.no_layer`, and
/// the verdict stops at compile.
#[test]
fn an_impedance_with_no_reference_names_the_missing_plane() {
    let out = compile("jlcpcb_2l_1oz", &s_net(), "Net(\"S\", kind = \"signal\")\nPath(\"S\", \"R1.1\", \"R2.1\", z_se_ohm = 50, z_tol_pct = 10, source = \"x\")\n");
    let f = out.facts.iter().find(|f| f.code == "impedance.no_layer").expect("no layer has a closed form");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.contains("no Plane() on a copper layer next to F.Cu"), "{}", f.message);
    let v = out.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Compile);
    assert!(v.reason.contains("no layer it may run on has a closed form"), "{}", v.reason);
}

/// `a_current_over_its_impedance_width_is_a_fact`.
#[test]
fn a_current_over_its_impedance_width_is_a_fact() {
    let out = compile(
        "jlcpcb_4l_1oz",
        &[],
        "Plane(\"GND\", \"In1.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 3, temp_rise_c = 10, z_se_ohm = 50, z_tol_pct = 10, layers = [\"F.Cu\"], source = \"x\")\n",
    );
    assert!(out.facts.iter().any(|f| f.code == "path.current_over_impedance"), "{:#?}", out.facts);
}

/// ±`n` V rails at 5 %, C8 between them.
fn rails(n: f64) -> (Vec<P>, String) {
    (
        vec![cap("C8", "1nF", "Y", "C4", "VP", "VN")],
        format!("Rail(\"VP\", nominal = {n}, tol_pct = 5, source = \"x\")\nRail(\"VN\", nominal = -{n}, tol_pct = 5, source = \"x\")\n"),
    )
}

/// The clearance row between the classes of nets `x` and `y`, either way round.
fn row(out: &Out, x: &str, y: &str) -> pcbc_model::compiled::Clearance {
    let has = |side: &[String], n: &str| side.iter().any(|s| s == n);
    out.compiled
        .clearances
        .iter()
        .find(|c| has(&c.a, x) && has(&c.b, y) || has(&c.a, y) && has(&c.b, x))
        .unwrap_or_else(|| panic!("no {x} to {y} row: {:#?}", out.compiled.clearances))
        .clone()
}

fn vp_vn(out: &Out) -> pcbc_model::compiled::Clearance {
    row(out, "VP", "VN")
}

/// `clearance_from_the_voltage_between_two_nets`: ±12 V rails at 5 % are 25.2 V apart (B2, 16-30 V: 0.1 mm); above
/// 30 V the altitude decides B2 (0.64 mm at 51-100 V) or B3 (1.5 mm); coated, B5 (0.13 mm).
#[test]
fn clearance_from_the_voltage_between_two_nets() {
    let (p, x) = rails(12.0);
    let r = vp_vn(&compile("jlcpcb_2l_1oz", &p, &x));
    assert!((value(&r.volts) - 25.2).abs() < 1e-9);
    assert_eq!(value(&r.external), 0.1);
    let (p, x) = rails(24.0);
    let Outcome::NotDerived { missing, .. } = &vp_vn(&compile("jlcpcb_2l_1oz", &p, &x)).external else { panic!("50.4 V needs the altitude") };
    assert_eq!(missing, &["Board(altitude_m=)"]);
    let env = |extra: &str| vp_vn(&compile_board("jlcpcb_2l_1oz", &format!("Board(fab = jlcpcb_2l_1oz, {extra}, source = \"enclosure spec\")"), &p, &x));
    assert_eq!(value(&env("altitude_m = 100").external), 0.64, "B2, 51-100 V");
    assert_eq!(value(&env("altitude_m = 4000").external), 1.5, "B3, 51-100 V");
    assert_eq!(value(&env("coated = True").external), 0.13, "B5, 51-100 V");
}

/// D_P and D_N joined by R1.
fn dp_dn() -> Vec<P> {
    vec![res("R1", "1k", "R", "C3", "D_P", "D_N")]
}

/// `a_skew_budget_is_a_length_at_the_slowest_velocity`: 10 ps × c / sqrt(4.4) on 7628's outer layers is 1.4292 mm;
/// on In1.Cu (em_layers=, the 4.6 core beside it) 1.3978 mm.
#[test]
fn a_skew_budget_is_a_length_at_the_slowest_velocity() {
    let pair = |layers: &str| {
        compile(
            "jlcpcb_4l_1oz",
            &dp_dn(),
            &format!("Net(\"D_P\", \"D_N\", kind = \"signal\")\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.15, skew_ps = 10, uncoupled_mm = 1, layers = {layers}, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\nPlane(\"3V3\", \"In2.Cu\")\n"),
        )
    };
    let outer = pair("[\"F.Cu\", \"B.Cu\"]");
    assert!((value(&outer.compiled.timing[0].length) - 1.4292).abs() < 0.0001, "{:?}", outer.compiled.timing);
    let inner = pair("[\"F.Cu\", \"In1.Cu\"], em_layers = [\"In1.Cu\"]");
    assert!((value(&inner.compiled.timing[0].length) - 1.3978).abs() < 0.0001);
    let v = outer.verdicts.iter().find(|v| v.property == Property::Skew).unwrap();
    assert_eq!(v.stage, Stage::Verify);
    assert_eq!(v.evidence.len(), 1);
}

/// `a_pair_gap_under_the_clearance_is_a_fact`.
#[test]
fn a_pair_gap_under_the_clearance_is_a_fact() {
    let out = compile(
        "jlcpcb_4l_1oz",
        &dp_dn(),
        "Net(\"D_P\", \"D_N\", kind = \"signal\")\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.05, skew_ps = 10, uncoupled_mm = 1, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\n",
    );
    assert!(out.facts.iter().any(|f| f.code == "pair.gap_under_clearance"), "{:#?}", out.facts);
}

/// `ratings_against_the_circuit`: R5 (100 ohm) across VIN dissipates 5.25² / 100 W at the rail's top, over its 0.1 W;
/// its 50 V passes. A rating with no source is `part.no_source`.
#[test]
fn ratings_against_the_circuit() {
    let out = compile(
        "jlcpcb_2l_1oz",
        &[rated("R5", "100", "P", "C5", "VIN", "GND", ", watts_max = 0.1, volts_max = 50, ratings_source = \"datasheet\"")],
        "Plane(\"GND\", \"B.Cu\")\n",
    );
    let w = out.compiled.ratings.iter().find(|r| r.rating == "watts_max").unwrap();
    assert_eq!(w.status, Status::Fail);
    assert!((value(&w.value) - 5.25 * 5.25 / 100.0).abs() < 1e-6);
    let v = out.compiled.ratings.iter().find(|r| r.rating == "volts_max").unwrap();
    assert_eq!(v.status, Status::Pass);
    assert!(out.facts.iter().any(|f| f.code == "part.rating_watts"));
    let unsourced = compile("jlcpcb_2l_1oz", &[rated("R5", "100", "P", "C5", "VIN", "GND", ", watts_max = 1")], "");
    assert!(unsourced.check.iter().any(|f| f.code == "part.no_source"), "{:#?}", unsourced.check);
}

/// `a_net_no_part_drives_has_no_voltage`: S, only a capacitor on it, has no voltage: `net.volts_not_derived` (E), and
/// its clearance names the missing `Net("S", volts=)`.
#[test]
fn a_net_no_part_drives_has_no_voltage() {
    let out = compile("jlcpcb_2l_1oz", &[cap("C8", "1nF", "Y", "C4", "S", "GND")], "Net(\"S\", kind = \"signal\")\n");
    let f = out.facts.iter().find(|f| f.code == "net.volts_not_derived").expect("a fact");
    assert_eq!(f.items, ["S"]);
    assert_eq!(f.severity, Severity::Error, "the build stops");
    let s = out.compiled.clearances.iter().find(|c| c.a == ["S"] || c.b == ["S"]).unwrap();
    let Outcome::NotDerived { missing, .. } = &s.volts else { panic!() };
    assert_eq!(missing, &["Net(\"S\", volts=)"]);
}

/// `a_clearance_not_derived_is_never_hidden_behind_those_that_are`: ±12 V and 100 V rails on four layers with no
/// altitude: the outer clearance above 30 V is not derived, `clearance_limits` names why for each rail, and a fact
/// names every pair it leaves open; at 12 V alone nothing is raised.
#[test]
fn a_clearance_not_derived_is_never_hidden_behind_those_that_are() {
    let r = |reference: &str, value: &str, mpn: &str, lcsc: &str, net: &str| passive('R', reference, (value, mpn, lcsc), (net, "GND"), "0603", "");
    let out = compile(
        "jlcpcb_4l_1oz",
        &[r("R4", "10k", "RX", "C3", "P12"), r("R5", "10k", "RX", "C3", "N12"), r("R3", "1M", "RY", "C4", "HV")],
        "Rail(\"P12\", nominal = 12, tol_pct = 5, source = \"x\")\nRail(\"N12\", nominal = -12, tol_pct = 5, source = \"x\")\nRail(\"HV\", nominal = 100, tol_pct = 5, source = \"x\")\n",
    );
    let p12_hv = row(&out, "P12", "HV");
    assert!(matches!(&p12_hv.external, Outcome::NotDerived { missing, .. } if missing == &["Board(altitude_m=)"]));
    // No verdict carries a clearance (§37.18): KiCad's DRC holds it by the rules Sync writes. The limits compile
    // derives for each rail, and why any is not derived, are `clearance_limits`'.
    assert!(out.verdicts.iter().all(|v| v.property != Property::Clearance));
    for net in ["P12", "HV"] {
        let (evidence, missing) = pcbc_compile::clearance_limits(net, &out.compiled);
        assert!(missing.as_deref().is_some_and(|m| m.contains("Board(altitude_m=)")), "{missing:?}");
        let ext = evidence.iter().find(|m| m.name.contains("external"));
        match net {
            "P12" => assert!(ext.expect("the derived rows stay as evidence").name.contains("of those derived")),
            _ => assert!(ext.is_none(), "{evidence:#?}"),
        }
        assert!(evidence.iter().any(|m| m.name.contains("internal")), "inner copper is derived: {evidence:#?}");
    }
    let (_, v3) = pcbc_compile::clearance_limits("3V3", &out.compiled);
    assert!(v3.is_some(), "3V3 to HV is above 30 V too");
    let f = out.facts.iter().find(|f| f.code == "clearance.not_derived").expect("a fact");
    assert!(f.message.contains("Board(altitude_m=)"), "{}", f.message);
    assert_eq!(f.severity, Severity::Error, "a clearance compile cannot derive stops the build");
    assert!(f.items.iter().any(|i| i.contains("[P12]") && i.contains("[HV]") && i.starts_with("external")), "{:?}", f.items);
    assert!(f.items.iter().all(|i| !i.starts_with("internal")), "inner copper needs no altitude: {:?}", f.items);
    let low = compile("jlcpcb_4l_1oz", &[], "");
    assert!(low.facts.iter().all(|f| f.code != "clearance.not_derived"));
    let (evidence, missing) = pcbc_compile::clearance_limits("VIN", &low.compiled);
    assert!(missing.is_none(), "{missing:?}");
    assert!(!evidence.is_empty() && evidence.iter().all(|m| !m.name.contains("of those derived")));
}

/// `a_parts_own_pins_are_judged_by_the_component_lead_columns`: a second LDO on 48 V (+5 %: 50.4 V) has VIN's pad 0.4
/// mm from GND's: A7 asks 0.5 mm at sea level, A8 1.0 over 3050 m, A6 0.13 coated; with no altitude the pair is not
/// judged. The 5 V LDO's pins pass at A7's 0.13 mm.
#[test]
fn a_parts_own_pins_are_judged_by_the_component_lead_columns() {
    let hv = "Rail(\"HV\", nominal = 48, tol_pct = 5, source = \"x\")\n";
    let at = |board: &str| compile_board("jlcpcb_2l_1oz", board, &[ldo("U9", "HV", "3V3")], hv);
    let sea = at("Board(fab = jlcpcb_2l_1oz, altitude_m = 100, source = \"x\")");
    let f = sea.facts.iter().find(|f| f.code == "part.pin_spacing").expect("U9's VIN is too close to GND");
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.starts_with("U9 (LDO1)"), "{}", f.message);
    assert!(f.message.contains("VIN (pad 1, HV) and GND (pad 2, GND) are 0.4 mm apart; 50.4 V between them asks 0.5 mm"), "{}", f.message);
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
    assert_eq!(u9.short.len(), 1, "GND's pad 4 is 1.0 mm below pad 1, which A8 still meets: {u9:#?}");
    let coated = at("Board(fab = jlcpcb_2l_1oz, coated = True, source = \"x\")");
    assert!(coated.facts.iter().all(|f| f.code != "part.pin_spacing"), "A6 asks 0.13: {:#?}", coated.facts);
    let unknown = compile("jlcpcb_2l_1oz", &[ldo("U9", "HV", "3V3")], hv);
    assert!(unknown.facts.iter().all(|f| f.code != "part.pin_spacing"));
    let u9 = unknown.compiled.pin_spacing.iter().find(|p| p.reference == "U9").unwrap();
    assert!(u9.not_judged.iter().any(|w| w.contains("U9.VIN (pad 1)") && w.contains("A7 up to 3050 m")), "{u9:#?}");
}

/// `a_width_not_derived_names_its_missing_input_in_the_record`: no temperature rise, no width, naming
/// `Path(temp_rise_c=)`; no current and no impedance ask for none.
#[test]
fn a_width_not_derived_names_its_missing_input_in_the_record() {
    let out = compile("jlcpcb_2l_1oz", &[], "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 2, source = \"load\")\n");
    let lw = &out.compiled.paths[0].links[0].layers[0];
    for o in [lw.current.as_ref(), lw.width.as_ref()] {
        let Some(Outcome::NotDerived { missing, .. }) = o else { panic!("{lw:#?}") };
        assert_eq!(missing, &["Path(temp_rise_c=)"]);
    }
    let none = compile("jlcpcb_2l_1oz", &[], "Path(\"3V3\", \"U1.VOUT\", \"C1.1\", length_mm = 20, source = \"x\")\n");
    let lw = &none.compiled.paths[0].links[0].layers[0];
    assert!(lw.current.is_none() && lw.width.is_none(), "no current and no impedance ask for a width: {lw:#?}");
}

/// `a_capacitance_budget_compile_does_not_derive_says_so`: pf_max= is not derived at compile, and never said to be
/// KiCad's.
#[test]
fn a_capacitance_budget_compile_does_not_derive_says_so() {
    let out = compile(
        "jlcpcb_2l_1oz",
        &[res("R1", "4k7", "R", "C3", "3V3", "SDA")],
        "Net(\"SDA\", kind = \"signal\", pf_max = 400, source = \"UM10204 rev 7 Table 10\")\n",
    );
    let v = out.verdicts.iter().find(|v| v.property == Property::Capacitance).expect("a capacitance verdict");
    assert_eq!(v.stage, Stage::Compile, "{v:#?}");
    assert!(v.reason.starts_with("not derived:") && !v.reason.contains("DRC"), "{}", v.reason);
}

/// `an_impedance_runs_only_where_pcbc_derives_it_unless_opted_into_openems`: with GND poured on B.Cu, F.Cu alone has a
/// closed form: no layers= runs on F.Cu (a note names B.Cu); layers= naming B.Cu is `impedance.no_form`; em_layers=
/// opts B.Cu in for openEMS.
#[test]
fn an_impedance_runs_only_where_pcbc_derives_it_unless_opted_into_openems() {
    let path = |extra: &str| {
        compile(
            "jlcpcb_2l_1oz",
            &s_net(),
            &format!("Plane(\"GND\", \"B.Cu\")\nNet(\"S\", kind = \"signal\")\nPath(\"S\", \"R1.1\", \"R2.1\", amps = 0.1, temp_rise_c = 10, z_se_ohm = 50, z_tol_pct = 10{extra}, source = \"x\")\n"),
        )
    };
    let out = path("");
    let lws = &out.compiled.paths[0].links[0].layers;
    assert_eq!(lws.iter().map(|l| l.layer.as_str()).collect::<Vec<_>>(), ["F.Cu"], "{lws:#?}");
    let n = out.facts.iter().find(|f| f.code == "impedance.layers_narrowed").expect("a note");
    assert_eq!((n.severity, n.items.clone()), (Severity::Note, vec!["B.Cu".to_string()]));
    for p in [Property::Current, Property::Impedance] {
        let v = out.verdicts.iter().find(|v| v.property == p).unwrap();
        assert_eq!(v.stage, Stage::Verify, "{v:#?}");
        assert!(v.evidence.iter().any(|m| m.name.contains("F.Cu")), "{:#?}", v.evidence);
    }
    let named = path(", layers = [\"F.Cu\", \"B.Cu\"]");
    let f = named.facts.iter().find(|f| f.code == "impedance.no_form").expect("B.Cu refused");
    assert_eq!((f.severity, f.items.clone()), (Severity::Error, vec!["B.Cu".to_string()]));
    let em = path(", em_layers = [\"B.Cu\"]");
    assert!(em.facts.iter().all(|f| !f.code.starts_with("impedance.")), "{:#?}", em.facts);
    let b = em.compiled.lines.iter().find(|l| l.layer == "B.Cu").unwrap();
    assert!(b.em_check && b.width.derived().is_none(), "{b:#?}");
    let v = em.verdicts.iter().find(|v| v.property == Property::Impedance).unwrap();
    assert_eq!(v.stage, Stage::Verify, "{v:#?}");
    assert!(v.reason.contains("openEMS must judge it on B.Cu"), "{}", v.reason);
}

/// 24 V ± 10 % into the converter U5 (`part`): C_VH on VH, and its EN, BOOT and SWN nets, stated (`nets` their
/// statement).
fn vh(part: &str, more: &[P], nets: &str) -> (Vec<P>, String) {
    let mut parts = vec![cap("C_VH", "1uF", "X", "C2", "VH", "GND"), buck("U5", part, "VH", "EN", "BOOT", "SWN")];
    parts.extend(more.iter().cloned());
    (parts, format!("Rail(\"VH\", nominal = 24, tol_pct = 10, source = \"x\")\n{nets}"))
}

const EN_BOOT_SWN: &str = "Net(\"EN\", \"BOOT\", \"SWN\", kind = \"signal\")\n";

/// `a_bootstrap_node_and_a_switch_node_are_not_derived`: BOOT sits on SW plus the boot capacitor's charge and SW is a
/// switch node: neither derived, BOOT's clearance naming `Net("BOOT", volts=)`; with their peaks written, BOOT at
/// 33.4 V needs the board's altitude.
#[test]
fn a_bootstrap_node_and_a_switch_node_are_not_derived() {
    let more = [two("L1", "IND", "L", "inductor", "SWN", "3V3"), cap("C_BOOT", "100nF", "Y", "C4", "BOOT", "SWN"), res("R_EN", "100k", "R", "C3", "VH", "EN")];
    let (parts, x) = vh(IC_PART, &more, EN_BOOT_SWN);
    let out = compile("jlcpcb_2l_1oz", &parts, &x);
    let boot = net(&out, "BOOT");
    assert_eq!(boot.basis, pcbc_model::compiled::VoltageBasis::Unknown, "{boot:#?}");
    assert!(boot.how.contains("C_BOOT couples BOOT to SWN"), "{}", boot.how);
    let sw = net(&out, "SWN");
    assert_eq!(sw.basis, pcbc_model::compiled::VoltageBasis::Unknown);
    assert!(sw.how.contains("L1 is an inductor on SWN") && sw.how.contains("U5.SW"), "{}", sw.how);
    let f = out.facts.iter().find(|f| f.code == "net.volts_not_derived").expect("a fact");
    assert!(f.items.contains(&"BOOT".to_string()) && f.items.contains(&"SWN".to_string()), "{:?}", f.items);
    let boot = out.compiled.clearances.iter().find(|c| c.a.contains(&"BOOT".to_string()) || c.b.contains(&"BOOT".to_string())).unwrap();
    assert!(matches!(&boot.volts, Outcome::NotDerived { missing, .. } if missing.contains(&"Net(\"BOOT\", volts=)".to_string())), "{boot:#?}");
    let (parts, x) = vh(IC_PART, &more, "Net(\"EN\", kind = \"signal\")\nNet(\"SWN\", kind = \"signal\", volts = 26.4, source = \"x\")\nNet(\"BOOT\", kind = \"signal\", volts = 33.4, source = \"x\")\n");
    let written = compile("jlcpcb_2l_1oz", &parts, &x);
    let boot_gnd = row(&written, "BOOT", "GND");
    assert!(matches!(&boot_gnd.external, Outcome::NotDerived { missing, .. } if missing == &["Board(altitude_m=)"]), "{boot_gnd:#?}");
}

/// `a_connector_net_is_not_derived_whatever_pulls_it`: CC, a connector pin and a pull-down: what drives it is off the
/// board, so not derived; a device="other" part derives nothing either.
#[test]
fn a_connector_net_is_not_derived_whatever_pulls_it() {
    let out = compile(
        "jlcpcb_2l_1oz",
        &[two("J9", "CONN", "J", "connector", "CC", "GND"), res("R_CC", "5.1k", "R", "C3", "CC", "GND")],
        "Net(\"CC\", kind = \"signal\")\n",
    );
    let cc = net(&out, "CC");
    assert_eq!(cc.basis, pcbc_model::compiled::VoltageBasis::Unknown, "{cc:#?}");
    assert!(cc.how.contains("J9") && cc.how.contains("off the board"), "{}", cc.how);
    let other = compile(
        "jlcpcb_2l_1oz",
        &[two("Z1", "OTH", "Z", "other", "X", "GND"), res("R_X", "5.1k", "R", "C3", "X", "3V3")],
        "Net(\"X\", kind = \"signal\")\n",
    );
    assert!(net(&other, "X").how.contains("device=\"other\""), "{}", net(&other, "X").how);
}

/// `a_pins_rating_is_judged_on_what_the_circuit_applies_and_a_divider_is_solved`: R_EN pulls EN to VH (26.4 V) over
/// its 7 V; the 100k/10k divider is only bounded (not_checked) until the resistors' tolerances are their entries', then
/// solved at its corners, 26.4 × 10.1 / 109.1 = 2.444 V, and passed.
#[test]
fn a_pins_rating_is_judged_on_what_the_circuit_applies_and_a_divider_is_solved() {
    let pull = |tol: &str| rated("R_EN", "100k", "R", "C3", "VH", "EN", tol);
    let bot = |tol: &str| rated("R_BOT", "10k", "R2", "C9", "EN", "GND", tol);
    let (parts, x) = vh(IC_PART, &[pull("")], EN_BOOT_SWN);
    let up = compile("jlcpcb_2l_1oz", &parts, &x);
    let en = rating(&up, "U5", "pin_volts_max[EN]");
    assert_eq!(en.status, Status::Fail, "{en:#?}");
    assert!((value(&en.value) - 26.4).abs() < 1e-9);
    assert!(up.facts.iter().any(|f| f.code == "part.rating_volts"));
    let (parts, x) = vh(IC_PART, &[pull(""), bot("")], EN_BOOT_SWN);
    let div = compile("jlcpcb_2l_1oz", &parts, &x);
    let en = rating(&div, "U5", "pin_volts_max[EN]");
    assert_eq!(en.status, Status::NotChecked, "a divider without tolerances is only bounded: {en:#?}");
    assert!(div.facts.iter().all(|f| f.code != "part.rating_volts"), "no false failure");
    let f = div.facts.iter().find(|f| f.code == "part.rating_not_checked").expect("an unchecked rating is a fact");
    assert!(f.items.iter().any(|i| i.starts_with("U5 pin_volts_max[EN]")), "{:?}", f.items);
    let tol = ", tol_pct = 1, ratings_source = \"x\"";
    let (parts, x) = vh(IC_PART, &[pull(tol), bot(tol)], EN_BOOT_SWN);
    let solved = compile("jlcpcb_2l_1oz", &parts, &x);
    let en = rating(&solved, "U5", "pin_volts_max[EN]");
    assert_eq!(en.status, Status::Pass, "{en:#?}");
    assert!((value(&en.value) - 26.4 * 10.1 / 109.1).abs() < 1e-5, "{en:#?}");
    let v = net(&solved, "EN");
    assert!(v.hi.unwrap() > 13.0, "EN's own bound still counts U5's untyped pin, at VH: {v:#?}");
}

/// `a_pins_declared_role_lets_its_net_be_derived`: with EN declared an input, the divider is the whole of EN, solved
/// at 2.444 V and certain; without the roles `part.pin_roles` names the untyped pins; a role on a pin the symbol does
/// not have is `part.pin_role`.
#[test]
fn a_pins_declared_role_lets_its_net_be_derived() {
    let tol = ", tol_pct = 1, ratings_source = \"x\"";
    let divider = [rated("R_EN", "100k", "R", "C3", "VH", "EN", tol), rated("R_BOT", "10k", "R2", "C9", "EN", "GND", tol)];
    let with = |part: &str| {
        let (parts, x) = vh(part, &divider, EN_BOOT_SWN);
        compile("jlcpcb_2l_1oz", &parts, &x)
    };
    let untyped = with(IC_PART);
    let note = untyped.check.iter().find(|f| f.code == "part.pin_roles").expect("the untyped pins are named");
    assert_eq!(note.severity, Severity::Note);
    assert_eq!(note.items, ["EN", "BOOT", "SW"]);
    let roled = IC_PART.replace(
        "ratings_source = \"datasheet 5.1\")",
        "ratings_source = \"datasheet 5.1\", pin_roles = {\"EN\": \"input\", \"BOOT\": \"driver\", \"SW\": \"driver\"}, pin_roles_source = \"datasheet 4.1\")",
    );
    let out = with(&roled);
    assert!(out.check.iter().all(|f| f.code != "part.pin_roles" && f.code != "part.no_source"), "{:#?}", out.check);
    let en = net(&out, "EN");
    assert!((en.hi.unwrap() - 26.4 * 10.1 / 109.1).abs() < 1e-5, "{en:#?}");
    assert!(en.certain.is_some_and(|(_, hi)| hi > 2.0), "a solved divider surely reaches its corners: {en:#?}");
    assert!(!en.how.contains("U5.EN"), "U5's input is not a source: {}", en.how);
    let bad = with(&IC_PART.replace("ratings_source = \"datasheet 5.1\")", "ratings_source = \"x\", pin_roles = {\"ENX\": \"input\"}, pin_roles_source = \"x\")"));
    assert!(bad.check.iter().any(|f| f.code == "part.pin_role" && f.message.contains("ENX")), "{:#?}", bad.check);
}

/// `a_dividers_resistors_are_not_charged_their_sources_whole_range`: a 10k/10k divider off VIN (5.25 V) with
/// watts_max 2 mW: without tolerances only bounded; with them solved, 5.25 × 10.1 / 20 = 2.651 V, V² / (10k × 0.99) =
/// 0.71 mW, a pass.
#[test]
fn a_dividers_resistors_are_not_charged_their_sources_whole_range() {
    let div = |tol: &str| {
        let r = format!(", watts_max = 0.002, ratings_source = \"x\"{tol}");
        compile("jlcpcb_2l_1oz", &[rated("R1", "10k", "R", "C3", "VIN", "MID", &r), rated("R2", "10k", "R", "C3", "MID", "GND", &r)], "Net(\"MID\", kind = \"signal\")\n")
    };
    let plain = div("");
    let w = rating(&plain, "R1", "watts_max");
    assert_eq!(w.status, Status::NotChecked, "{w:#?}");
    assert!(plain.facts.iter().all(|f| f.code != "part.rating_watts"), "{:#?}", plain.facts);
    let solved = div(", tol_pct = 1");
    let w = rating(&solved, "R1", "watts_max");
    assert_eq!(w.status, Status::Pass, "{w:#?}");
    let v = 5.25 * 10.1 / 20.0;
    assert!((value(&w.value) - v * v / 9900.0).abs() < 1e-8, "{w:#?}");
    let mid = net(&solved, "MID");
    assert!((mid.hi.unwrap() - v).abs() < 1e-6 && mid.certain.is_some(), "{mid:#?}");
}

/// `untied_grounds_have_no_voltage_between_them`: GND and ISO_GND, nothing tying them: their clearance is not
/// derived, naming `Bridge("GND", "ISO_GND")`; a 0 R between them makes one domain.
#[test]
fn untied_grounds_have_no_voltage_between_them() {
    let iso = cap("C_ISO", "1uF", "X", "C2", "ISO_V", "ISO_GND");
    let x = "Ground(\"ISO_GND\")\nRail(\"ISO_V\", nominal = 3.3, tol_pct = 5, source = \"x\")\n";
    let out = compile("jlcpcb_2l_1oz", std::slice::from_ref(&iso), x);
    let tie = row(&out, "GND", "ISO_GND");
    assert!(matches!(&tie.volts, Outcome::NotDerived { missing, .. } if missing == &["Bridge(\"GND\", \"ISO_GND\")"]), "{tie:#?}");
    assert_eq!(net(&out, "ISO_V").ground.as_deref(), Some("ISO_GND"));
    let f = out.facts.iter().find(|f| f.code == "clearance.not_derived").expect("a fact");
    assert!(f.message.contains("Bridge(\"GND\", \"ISO_GND\")"), "{}", f.message);
    let tied = compile("jlcpcb_2l_1oz", &[iso, res("R_TIE", "0R", "R0", "C5", "GND", "ISO_GND")], x);
    assert!(tied.compiled.nets.iter().all(|n| n.ground.is_none()), "one domain: no ground named");
    assert!(tied.compiled.clearances.iter().all(|c| c.volts.derived().is_some()), "{:#?}", tied.compiled.clearances);
}

/// `a_pairs_gap_is_judged_by_the_boards_own_clearance_column`: at 48 V coated B5 asks 0.13 mm, so 0.12 is under it;
/// coated at 3.3 V the fab's 0.1 governs; bare at 3.3 V B2 asks 0.1; above 30 V bare with no altitude it is not
/// judged, a warning says so.
#[test]
fn a_pairs_gap_is_judged_by_the_boards_own_clearance_column() {
    let pair = |v: f64| {
        format!("Net(\"D_P\", \"D_N\", kind = \"signal\", volts = {v}, source = \"x\")\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, gap_mm = 0.12, skew_ps = 10, uncoupled_mm = 1, layers = [\"F.Cu\"], source = \"x\")\nPlane(\"GND\", \"B.Cu\")\n")
    };
    let coated = |v: f64| compile_board("jlcpcb_2l_1oz", "Board(fab = jlcpcb_2l_1oz, coated = True, source = \"x\")", &dp_dn(), &pair(v));
    let c = coated(48.0);
    let f = c.facts.iter().find(|f| f.code == "pair.gap_under_clearance").expect("under B5");
    assert!(f.message.contains("0.13 mm") && f.message.contains("B5"), "{}", f.message);
    let low = coated(3.3);
    assert!(low.facts.iter().all(|f| f.code != "pair.gap_under_clearance"), "{:#?}", low.facts);
    let bare = compile("jlcpcb_2l_1oz", &dp_dn(), &pair(3.3));
    assert!(bare.facts.iter().all(|f| f.code != "pair.gap_under_clearance"), "B2 asks 0.1: {:#?}", bare.facts);
    let high = compile("jlcpcb_2l_1oz", &dp_dn(), &pair(48.0));
    let f = high.facts.iter().find(|f| f.code == "pair.gap_not_judged").expect("above 30 V with no altitude");
    assert!(f.message.contains("Board(altitude_m=)"), "{}", f.message);
}

/// `a_bus_skew_length_holds_only_for_members_of_one_velocity`: a Bus's budget, 13.9779 mm, holds only for members of
/// one velocity, and the record and the verdict say so.
#[test]
fn a_bus_skew_length_holds_only_for_members_of_one_velocity() {
    let out = compile(
        "jlcpcb_4l_1oz",
        &[res("R1", "1k", "R", "C3", "A", "GND"), res("R2", "1k", "R", "C3", "B", "GND")],
        "Net(\"A\", \"B\", kind = \"signal\")\nBus(\"A\", \"B\", skew_ps = 100, source = \"x\")\nPlane(\"GND\", \"In1.Cu\")\n",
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

/// `an_ipc2221_extrapolation_is_stated`: 30 A at 20 °C on In2.Cu is past IPC-2221B's charts (wider than 10.16 mm, on
/// 0.0152 mm copper); 1 A on F.Cu is not.
#[test]
fn an_ipc2221_extrapolation_is_stated() {
    let out = compile(
        "jlcpcb_4l_1oz",
        &[],
        "Plane(\"GND\", \"In1.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 30, temp_rise_c = 20, layers = [\"In2.Cu\"], source = \"load\")\n",
    );
    let lw = &out.compiled.paths[0].links[0].layers[0];
    let Some(Outcome::Derived(c)) = &lw.current else { panic!("{lw:#?}") };
    let note = c.notes.iter().find(|n| n.contains("IPC-2221B eq. 6-2 extrapolates")).expect("a note");
    assert!(note.contains("wider than its 10.16 mm") && note.contains("0.0152 mm copper"), "{note}");
    let small = compile("jlcpcb_2l_1oz", &[], "Plane(\"GND\", \"B.Cu\")\nPath(\"3V3\", \"U1.VOUT\", \"C1.1\", amps = 1, temp_rise_c = 10, layers = [\"F.Cu\"], source = \"x\")\n");
    let Some(Outcome::Derived(c)) = &small.compiled.paths[0].links[0].layers[0].current else { panic!() };
    assert!(c.notes.iter().all(|n| !n.contains("IPC-2221B eq. 6-2 extrapolates")), "{:?}", c.notes);
}

/// `a_board_names_its_width_standard_over_the_profiles`: a Board naming IPC-2221 sizes B.Cu's 2 A at 10 °C at 0.782
/// mm, where the profile's "max" takes IPC-2152's 1.090.
#[test]
fn a_board_names_its_width_standard_over_the_profiles() {
    let own = compile_board("jlcpcb_2l_1oz", "Board(fab = jlcpcb_2l_1oz, width_standard = \"ipc2221\", source = \"owner, 2026-10-28\")", &[], PATH_2A);
    assert_eq!(own.compiled.width_standard, pcbc_model::WidthStandard::Ipc2221);
    let req = "Path(3V3:U1.VOUT>C1.1)";
    assert_eq!(width(&own, req, 0, "B.Cu"), 0.782);
    assert!((width(&compile("jlcpcb_2l_1oz", &[], PATH_2A), req, 0, "B.Cu") - 1.090).abs() < 0.002);
}

/// `a_pair_takes_the_profiles_row_only_over_the_geometry_it_was_solved_for`: JLC04161H-7628's 90 ohm row holds on F.Cu
/// over In1.Cu (0.2332 mm); referenced to In2.Cu it does not: `pair.row_geometry`, no width credited.
#[test]
fn a_pair_takes_the_profiles_row_only_over_the_geometry_it_was_solved_for() {
    let pair = |planes: &str| {
        compile(
            "jlcpcb_4l_1oz",
            &dp_dn(),
            &format!("Net(\"D_P\", \"D_N\", kind = \"signal\")\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 10, skew_ps = 10, uncoupled_mm = 1, reference = \"GND\", layers = [\"F.Cu\"], source = \"x\")\n{planes}"),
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
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.contains("solved over 0.2104 mm"), "{}", f.message);
}

/// `pins_too_close_on_superset_copper_stop_the_build`: the 48 V LDO's VIN pad, a chamfered rounded rectangle, is 0.4
/// mm (at least) from GND where A7 asks 0.5 mm: `part.pin_spacing_bound`, an error.
#[test]
fn pins_too_close_on_superset_copper_stop_the_build() {
    let chamfered = LDO_MOD.replace(
        "(pad \"1\" smd rect (at -1 0) (size 0.6 1))",
        "(pad \"1\" smd roundrect (at -1 0) (size 0.6 1) (roundrect_rratio 0.25) (chamfer_ratio 0.2) (chamfer top_left))",
    );
    assert_ne!(chamfered, LDO_MOD);
    let part = LDO_PART.replace("LDO1", "LDO2");
    let u9 = own("U9", "Acme/LDO2", &part, LDO_SYM, &chamfered, &[("1", "HV"), ("2", "GND"), ("4", "GND"), ("3", "3V3")]);
    let out = compile_board("jlcpcb_2l_1oz", "Board(fab = jlcpcb_2l_1oz, altitude_m = 100, source = \"x\")", &[u9], "Rail(\"HV\", nominal = 48, tol_pct = 5, source = \"x\")\n");
    let f = out.facts.iter().find(|f| f.code == "part.pin_spacing_bound").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert_eq!(f.severity, Severity::Error);
    assert!(f.message.contains("the build stops"), "{}", f.message);
}

/// `a_rails_loop_budget_is_its_transient_over_its_step`: 3V3's 30 mV over 0.1 A in 100 ns is 30 nH; VIN's is its 50 mV
/// transient's, never its ripple's; a rail giving only its ripple (VX, a capacitor on it) is not derived.
#[test]
fn a_rails_loop_budget_is_its_transient_over_its_step() {
    let out = compile("jlcpcb_2l_1oz", &[cap("C_VX", "1uF", "X", "C2", "VX", "GND")], "Rail(\"VX\", nominal = 1.8, tol_pct = 3, ripple_mv = 20, source = \"x\")\n");
    let rail = |net: &str| out.compiled.rails.iter().find(|r| r.net == net).unwrap();
    let d = rail("3V3").loop_max_nh.derived().expect("derived");
    assert!((d.value - 30.0).abs() < 1e-12, "{d:?}");
    assert_eq!(d.inputs.len(), 3);
    assert!((value(&rail("VIN").loop_max_nh) - 50.0).abs() < 1e-12);
    match &rail("VX").loop_max_nh {
        Outcome::NotDerived { missing, .. } => assert_eq!(missing, &["Rail(transient_mv=)", "Rail(step_a=)", "Rail(step_ns=)"]),
        o => panic!("{o:?}"),
    }
}

/// `a_width_outside_its_forms_validity_is_not_derived`: a pair at gap 0.1 mm over 1.53 mm is s/h 0.065, under
/// Kirschning-Jansen's 0.1; a 1 ohm microstrip needs w/h past Hammerstad-Jensen's 100: neither width is derived.
#[test]
fn a_width_outside_its_forms_validity_is_not_derived() {
    let mut parts = dp_dn();
    parts.extend([res("R2", "1k", "R", "C3", "S", "GND"), res("R3", "1k", "R", "C3", "S", "GND")]);
    let out = compile(
        "jlcpcb_2l_1oz",
        &parts,
        "Plane(\"GND\", \"B.Cu\")\nNet(\"D_P\", \"D_N\", \"S\", kind = \"signal\")\nPair(\"D_P\", \"D_N\", z_diff_ohm = 90, z_tol_pct = 15, gap_mm = 0.1, skew_ps = 10, uncoupled_mm = 1, layers = [\"F.Cu\"], source = \"x\")\nPath(\"S\", \"R2.1\", \"R3.1\", z_se_ohm = 1, z_tol_pct = 10, layers = [\"F.Cu\"], source = \"x\")\n",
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

/// The facts check and compile give a corpus physics file on a recorded export (`tests/fixtures/circuit/corpus/`).
fn corpus_facts(physics: &std::path::Path, export: &str) -> Vec<Fact> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join(format!("tests/fixtures/circuit/corpus/{export}.net"))).unwrap();
    let circuit = pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap());
    let loaded = pcbc_lang::load_physics(physics);
    let library = pcbc_lang::load_library(physics.parent().unwrap());
    let (design, report) = pcbc_check::check_project(&circuit, &loaded, &library);
    let mut facts = report.facts.clone();
    facts.extend(pcbc_compile::compile(&design, &report.verdicts, &report.unresolved).map(|o| o.facts).unwrap_or_default());
    facts
}

fn on_j1<'a>(facts: &'a [Fact], code: &str) -> Option<&'a Fact> {
    facts.iter().find(|f| f.code == code && f.message.starts_with("J1 "))
}

/// `pad_gap_j1_hro_type_c_31_m_12`: the gaps of SPEC-c3_usb's J1 land by the independent parser (A1B12–A4B9 0.100179,
/// B1A12–B4A9 0.099976, B4A9–B5 0.149848, A6–A7 0.200000 mm), on the gate-h2h-land physics file and kicad-r1's sheet:
/// A7 fails on both GND–VBUS gaps (the first by a superset's bound); the h2h profile's 0.10 mm dam only B1A12–B4A9, the
/// Rust profile's 0.13 mm both; JLC's 0.15 mm SMD pad-to-pad all three but A6–A7; the gate's file on `given/c3_usb`
/// (KiCad's own HRO land, 0.20 mm gaps) none of the three.
#[test]
fn pad_gap_j1_hro_type_c_31_m_12() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11");
    let h2h = corpus_facts(&corpus.join("c3_usb.gate-h2h-land.physics.star"), "c3_usb-kicad-r1");
    let a7 = on_j1(&h2h, "part.pin_spacing").expect("A7");
    assert!(a7.message.contains("0.099976"), "{}", a7.message);
    let bound = on_j1(&h2h, "part.pin_spacing_bound").expect("A7 on a bound");
    assert!(bound.message.contains("0.100179"), "{}", bound.message);
    let dam = on_j1(&h2h, "part.mask_bridge").expect("the dam");
    assert!(dam.message.contains("dam 0.099976") && !dam.message.contains("0.100179"), "{}", dam.message);
    let fab = on_j1(&h2h, "part.pad_gap_fab").expect("JLC's pad-to-pad");
    assert!(fab.severity == Severity::Warning);
    for g in ["0.100179", "0.099976", "0.149848"] {
        assert!(fab.message.contains(g), "{g}: {}", fab.message);
    }
    assert!(!fab.message.contains("pad A6) /"), "{}", fab.message);
    // The Rust profile: the same physics with `Board(fab = jlcpcb_2l_1oz)`, in a copy beside the corpus's library.
    let dir = std::env::temp_dir().join(format!("pcbc-compile-j1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["c3_usb.gate-h2h-land.physics.star", "h2h_2026_11.star"] {
        std::fs::copy(corpus.join(f), dir.join(f)).unwrap();
    }
    let reqs = std::fs::read_to_string(corpus.join("c3_usb_reqs.star")).unwrap();
    assert!(reqs.contains("Board(fab = h2h_2026_11)"));
    std::fs::write(dir.join("c3_usb_reqs.star"), format!("load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\n{}", reqs.replace("Board(fab = h2h_2026_11)", "Board(fab = jlcpcb_2l_1oz)"))).unwrap();
    std::os::unix::fs::symlink(corpus.join("components"), dir.join("components")).unwrap();
    let rust = corpus_facts(&dir.join("c3_usb.gate-h2h-land.physics.star"), "c3_usb-kicad-r1");
    let _ = std::fs::remove_dir_all(&dir);
    let dam = on_j1(&rust, "part.mask_bridge").expect("the Rust profile's dam");
    assert!(dam.message.contains("dam 0.099976") && dam.message.contains("dam 0.100179"), "{}", dam.message);
    let gate = corpus_facts(&corpus.join("c3_usb.gate.physics.star"), "given-c3_usb");
    for code in ["part.pin_spacing", "part.mask_bridge", "part.pad_gap_fab"] {
        assert!(on_j1(&gate, code).is_none(), "the gate's J1: {:?}", on_j1(&gate, code));
    }
}
