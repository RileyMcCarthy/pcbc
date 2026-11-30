//! Link inference known answers (docs/rust-architecture.md §25.15.2): small KiCad boards written by hand, read as a
//! model's board is (`crate::read`), judged with their links inferred. The circuit's Paths give the stations; the
//! board's footprints carry the same references and pad numbers, at the places each test states, so every contact
//! below is computed by hand from the coordinates. Each test fails when the code that holds its rule is reverted.
//!
//! The cases (`links_cases.rs`) run twice with one set of known answers: on the circuit written as board.star (`star`,
//! until M8 deletes it, §32.14) and on the sheet path (`sheet`: the circuit as KiCad's export states it, the Paths as
//! physics-file text, the parts as `components/` entries; §32.17 M4).

use crate::judge::CELL;
use crate::numbers::Numbers;
use crate::read::{self, Read};
use crate::Judge;
use pcbc_model::Fact;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

/// A capacitor: pin A on pad 1 at its origin, pin B on pad 2 2 mm above it (the boards route below y = 10).
const C_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "C" (symbol "C_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1"))
    (pin passive line (at 0 0 0) (name "B") (number "2")))))"#;
const C_MOD: &str = r#"(footprint "C" (property "LCSC Part" "C21")
  (fp_rect (start -1 -3) (end 1 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0 -2) (size 1 1) (layers "F.Cu" "F.Mask")))"#;
const C_PART: &str = r#"part = Component(name = "C", prefix = "C", device = "other", mpn = "C", manufacturer = "Acme", lcsc = "C21")"#;

/// A connector whose pin V lands on two pads, 1 at (-2, 0) and 3 at (2, 0), and pin G on pad 2 at (0, 3): a tee
/// station.
const T_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "T" (symbol "T_1_1"
    (pin passive line (at 0 0 0) (name "V") (number "1"))
    (pin passive line (at 0 0 0) (name "V") (number "3"))
    (pin passive line (at 0 0 0) (name "G") (number "2")))))"#;
const T_MOD: &str = r#"(footprint "T" (property "LCSC Part" "C22")
  (fp_rect (start -3 -1) (end 3 4) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -2 0) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0 3) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "3" smd rect (at 2 0) (size 1 1) (layers "F.Cu" "F.Mask")))"#;
const T_PART: &str = r#"part = Component(name = "T", prefix = "J", device = "connector", mpn = "T", manufacturer = "Acme", lcsc = "C22")"#;

/// The circuit's numbers, written as board.star: C1..C4 and J1's V on N, every B and G on GND, the Paths `extra` writes.
pub(crate) fn numbers(extra: &str) -> Numbers {
    let dir = std::env::temp_dir().join(format!("pcbc-links-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    let board = format!(
        r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
N = Power("N")
GND = Ground("GND")
C = part("parts/c")
T = part("parts/t")
C("C1", A = N, B = GND)
C("C2", A = N, B = GND)
C("C3", A = N, B = GND)
C("C4", A = N, B = GND)
T("J1", V = N, G = GND)
Board(fab = jlcpcb_2l_1oz)
Rail("N", nominal = 5, tol_pct = 5, source = "t")
{extra}
"#
    );
    for (name, text) in [
        ("board.star", board.as_str()),
        ("parts/c/part.star", C_PART),
        ("parts/c/c.kicad_sym", C_SYM),
        ("parts/c/c.kicad_mod", C_MOD),
        ("parts/t/part.star", T_PART),
        ("parts/t/t.kicad_sym", T_SYM),
        ("parts/t/t.kicad_mod", T_MOD),
    ] {
        let path: PathBuf = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let design = pcbc_lang::load_board(&dir.join("board.star"));
    let r = pcbc_check::check(&design);
    let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved).expect("compiles");
    Numbers::of(&design, Some(&c.compiled), &[])
}

/// The circuit's numbers on the sheet path (`crate::sheet_kit`): the same parts as `components/` entries, the circuit
/// as KiCad's export states it, N a Rail and GND a Ground in the physics file with the Paths `extra` writes.
pub(crate) fn numbers_on_the_sheet(extra: &str) -> Numbers {
    let caps = ["C1", "C2", "C3", "C4"].map(|c| (c, "C"));
    crate::sheet_kit::load(
        &[("Acme/C", C_PART, C_SYM, C_MOD), ("Acme/T", T_PART, T_SYM, T_MOD)],
        &[caps[0], caps[1], caps[2], caps[3], ("J1", "T")],
        &[("N", &["C1.1", "C2.1", "C3.1", "C4.1", "J1.1", "J1.3"]), ("GND", &["C1.2", "C2.2", "C3.2", "C4.2", "J1.2"])],
        &format!("load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\nBoard(fab = jlcpcb_2l_1oz)\nGround(\"GND\")\nRail(\"N\", nominal = 5, tol_pct = 5, source = \"t\")\n{extra}\n"),
    )
    .numbers
}

/// A footprint of one capacitor, pad 1 (N) at `at`, pad 2 (GND) 2 mm above it; pad 1 `size` mm square.
pub(crate) fn cap(reference: &str, at: (f64, f64), size: (f64, f64)) -> String {
    format!(
        "(footprint \"C\" (layer \"F.Cu\") (uuid \"fp-{reference}\") (at {} {}) (property \"Reference\" \"{reference}\")
  (pad \"1\" smd rect (at 0 0) (size {} {}) (layers \"F.Cu\") (net \"N\") (uuid \"{reference}-1\"))
  (pad \"2\" smd rect (at 0 -2) (size 1 1) (layers \"F.Cu\") (net \"GND\") (uuid \"{reference}-2\")))",
        at.0, at.1, size.0, size.1
    )
}

/// J1 at `at`: pads 1 and 3 (N) 2 mm either side, pad 2 (GND) 3 mm below.
fn connector(at: (f64, f64)) -> String {
    format!(
        "(footprint \"T\" (layer \"F.Cu\") (uuid \"fp-J1\") (at {} {}) (property \"Reference\" \"J1\")
  (pad \"1\" smd rect (at -2 0) (size 1 1) (layers \"F.Cu\") (net \"N\") (uuid \"J1-1\"))
  (pad \"2\" smd rect (at 0 3) (size 1 1) (layers \"F.Cu\") (net \"GND\") (uuid \"J1-2\"))
  (pad \"3\" smd rect (at 2 0) (size 1 1) (layers \"F.Cu\") (net \"N\") (uuid \"J1-3\")))",
        at.0, at.1
    )
}

/// One segment of net N.
pub(crate) fn seg(id: &str, a: (f64, f64), b: (f64, f64), width: f64, layer: &str) -> String {
    format!("(segment (start {} {}) (end {} {}) (width {width}) (layer \"{layer}\") (net \"N\") (uuid \"{id}\"))", a.0, a.1, b.0, b.1)
}

/// A polyline of net N on F.Cu, one segment per leg, `id1`, `id2`, …
pub(crate) fn poly(id: &str, pts: &[(f64, f64)], width: f64) -> String {
    pts.windows(2).enumerate().map(|(k, w)| seg(&format!("{id}{}", k + 1), w[0], w[1], width, "F.Cu")).collect::<Vec<_>>().join("\n")
}

pub(crate) fn via(id: &str, at: (f64, f64)) -> String {
    format!("(via (at {} {}) (size 0.8) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") (net \"N\") (uuid \"{id}\"))", at.0, at.1)
}

/// The four capacitors in a row: C1.1 (5, 10), C2.1 (15, 10), C3.1 (25, 10), C4.1 (35, 10), with C2.1 `c2` mm.
fn row(c2: (f64, f64)) -> String {
    [cap("C1", (5.0, 10.0), (1.0, 1.0)), cap("C2", (15.0, 10.0), c2), cap("C3", (25.0, 10.0), (1.0, 1.0)), cap("C4", (35.0, 10.0), (1.0, 1.0))].join("\n")
}

/// The board outline most tests use: a 50 × 40 mm rectangle.
pub(crate) const RECT: &str = "(gr_rect (start 0 0) (end 50 40) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"edge\"))";

/// Read a board of `body` inside `outline` and judge it with its links inferred, on the circuit's numbers `n`.
fn judged_with(n: Numbers, body: &str, outline: &str) -> (Judge, Read) {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
{body}
{outline}
)"
    );
    let k = pcbc_kicad::pcb::read(&text, "t.kicad_pcb").unwrap_or_else(|f| panic!("{f}"));
    assert!(k.facts.is_empty(), "{:#?}", k.facts);
    let r = read::read(&k, &n.copper);
    assert!(r.facts.is_empty(), "{:#?}", r.facts);
    (Judge::inferred(n, &r.board, r.copper.clone(), CELL), r)
}

/// Every piece of copper by its name, with the keys of the links it carries.
pub(crate) fn carried(j: &Judge) -> BTreeMap<String, BTreeSet<String>> {
    j.scene
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| it.as_ref().filter(|x| x.is_copper_decision()).map(|x| (j.scene.name(i), x.links.iter().map(|l| j.numbers.links[*l].key.to_string()).collect())))
        .collect()
}

pub(crate) fn keys(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

pub(crate) fn of<'a>(facts: &'a [Fact], code: &str) -> Vec<&'a Fact> {
    facts.iter().filter(|f| f.code == code).collect()
}

/// The touch of two items, by their names in order.
fn touch<'a>(j: &Judge, g: &'a crate::links::Graph, names: [&str; 2]) -> &'a crate::links::Touch {
    g.touches
        .iter()
        .find(|t| {
            let mut n = [j.scene.name(t.a), j.scene.name(t.b)];
            n.sort();
            n == names
        })
        .unwrap_or_else(|| panic!("{names:?} touch"))
}

/// The links found open.
fn open(facts: &[Fact]) -> Vec<&str> {
    facts.iter().filter(|f| f.code == "judge.open" && f.req.is_some()).flat_map(|f| f.items.iter().map(String::as_str)).collect()
}

const L12: &str = "C1.A->C2.A";
const L23: &str = "C2.A->C3.A";

/// The cases on the circuit written as board.star.
mod star {
    use super::*;

    fn judged(paths: &str, body: &str) -> (Judge, Read) {
        judged_in(paths, body, RECT)
    }

    fn judged_in(paths: &str, body: &str, outline: &str) -> (Judge, Read) {
        judged_with(numbers(paths), body, outline)
    }

    include!("links_cases.rs");
}

/// The cases on the sheet path (§32.17 M4), every known answer the same.
pub(crate) mod sheet {
    use super::*;

    fn judged(paths: &str, body: &str) -> (Judge, Read) {
        judged_in(paths, body, RECT)
    }

    /// Read a board of `body` inside `outline` and judge it on the sheet path's circuit with `paths`.
    pub(crate) fn judged_in(paths: &str, body: &str, outline: &str) -> (Judge, Read) {
        judged_with(numbers_on_the_sheet(paths), body, outline)
    }

    include!("links_cases.rs");
}
