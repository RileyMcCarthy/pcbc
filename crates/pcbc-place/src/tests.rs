//! The place engine on boards written as Starlark: each test states one rule of docs/rust-architecture.md §18 and
//! fails when the code that holds it is reverted.

use crate::{place, FiducialLand, Input, Output};
use pcbc_model::layout::{nm, LayoutCore};
use pcbc_model::{Design, FabProfile};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

pub(crate) const IC_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "IC" (symbol "IC_1_1"
    (pin power_in line (at 0 0 0) (name "VDD") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin input line (at 0 0 0) (name "IN") (number "3"))
    (pin output line (at 0 0 0) (name "OUT") (number "4")))))"#;

/// A 4-pad IC, 3 x 3 mm courtyard.
pub(crate) const IC_MOD: &str = r#"(footprint "IC4" (property "LCSC Part" "C1")
  (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -1 -0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at -1 0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask"))
  (pad "3" smd rect (at 1 -0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask"))
  (pad "4" smd rect (at 1 0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask")))"#;

pub(crate) const IC_PART: &str = r#"part = Component(name = "IC4", prefix = "U", device = "ic", mpn = "IC4", manufacturer = "Acme", lcsc = "C1")"#;

pub(crate) const CONN_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "J" (symbol "J_1_1"
    (pin passive line (at 0 0 0) (name "P1") (number "1"))
    (pin passive line (at 0 0 0) (name "P2") (number "2")))))"#;

/// A two-pin connector whose courtyard reaches 3 mm past its pads toward -y: it faces top in its own frame.
pub(crate) const CONN_MOD: &str = r#"(footprint "CONN2" (property "LCSC Part" "C9")
  (fp_rect (start -2 -3.5) (end 2 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -1 0) (size 1 1.5) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 1 0) (size 1 1.5) (layers "F.Cu" "F.Mask")))"#;

pub(crate) const CONN_PART: &str = r#"part = Component(name = "CONN2", prefix = "J", device = "connector", mpn = "CONN2", manufacturer = "Acme", lcsc = "C9")"#;

/// A board: the IC, its decap, a resistor on its input, a connector; the 4-layer profile with a GND plane.
pub(crate) fn board(extra: &str, rail: &str) -> String {
    format!(
        r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_4l_1oz")
V3 = Power("3V3")
GND = Ground("GND")
SIG = Net("SIG")
OUT = Net("OUT")
IC = part("parts/ic")
IC("U1", VDD = V3, GND = GND, IN = SIG, OUT = OUT)
CONN = part("parts/conn")
CONN("J1", P1 = SIG, P2 = GND)
Capacitor("C1", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Resistor("R1", "10k", package = "0402", mpn = "Y", lcsc = "C3", p1 = OUT, p2 = GND)
Board(fab = jlcpcb_4l_1oz)
Plane("GND", "In1.Cu")
{rail}
{extra}
"#
    )
}

pub(crate) const RAIL: &str = r#"Rail("3V3", nominal = 3.3, tol_pct = 3, source = "x")"#;

/// The board written to a fresh directory, loaded, checked and compiled, with its layout core.
pub(crate) fn load(board_text: &str, core: &str) -> (Design, Option<pcbc_model::compiled::Compiled>, Vec<pcbc_model::Verdict>, LayoutCore, Vec<pcbc_model::Fact>) {
    let dir = std::env::temp_dir().join(format!("pcbc-place-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in [
        ("board.star", board_text),
        ("layout.core.star", core),
        ("parts/ic/part.star", IC_PART),
        ("parts/ic/ic.kicad_sym", IC_SYM),
        ("parts/ic/ic.kicad_mod", IC_MOD),
        ("parts/conn/part.star", CONN_PART),
        ("parts/conn/conn.kicad_sym", CONN_SYM),
        ("parts/conn/conn.kicad_mod", CONN_MOD),
    ] {
        let path: PathBuf = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let design = pcbc_lang::load_board(&dir.join("board.star"));
    let layout = pcbc_lang::load_layout(&dir.join("board.star"));
    let _ = std::fs::remove_dir_all(&dir);
    let r = pcbc_check::check(&design);
    let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved);
    let (compiled, verdicts) = match c {
        Some(o) => (Some(o.compiled), o.verdicts),
        None => (None, r.verdicts.clone()),
    };
    (design, compiled, verdicts, layout.core, layout.facts)
}

pub(crate) fn land() -> FiducialLand {
    let file = pcbc_lang::fiducial_land(1.0, 2.0).unwrap();
    FiducialLand { text: pcbc_lang::stdlib_footprint(&file).unwrap().to_string(), file }
}

/// Place a board and its core.
pub(crate) fn run(board_text: &str, core: &str) -> (Output, Vec<pcbc_model::Fact>) {
    let (design, compiled, verdicts, core, lfacts) = load(board_text, core);
    let out = place(&Input {
        design: &design,
        compiled: compiled.as_ref(),
        verdicts: &verdicts,
        core: &core,
        title: "t",
        fiducial_land: Some(land()),
        net_names: None,
    });
    (out, lfacts)
}

/// The 4-layer JLC profile, for unit tests that need a fab.
pub(crate) fn fab_for_tests() -> FabProfile {
    let (design, ..) = load(&board("", RAIL), "");
    design.board.unwrap().fab
}

fn pose(out: &Output, r: &str) -> pcbc_model::layout::Pose {
    out.poses.get(r).copied().flatten().unwrap_or_else(|| panic!("{r} not placed: {:#?}", out.facts))
}

#[test]
fn every_part_of_a_small_board_is_placed_on_the_grid_and_legal() {
    let (out, lf) = run(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    assert!(lf.is_empty(), "{lf:?}");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    for r in ["U1", "C1", "R1", "J1"] {
        let p = pose(&out, r);
        assert!(pcbc_model::layout::on_grid(p.at.0) && pcbc_model::layout::on_grid(p.at.1), "{r} {p:?}");
    }
    assert_eq!(pose(&out, "U1").at, (nm(10.0), nm(10.0)));
    // No two courtyards share area.
    let rects: Vec<_> = ["U1", "C1", "R1", "J1"].iter().map(|r| pose(&out, r).place_rect(&out.keeps[*r])).collect();
    for i in 0..rects.len() {
        for j in i + 1..rects.len() {
            assert!(!rects[i].overlaps(&rects[j]), "{i} {j} {:?} {:?}", rects[i], rects[j]);
        }
    }
    assert!(!out.board.is_empty());
}
