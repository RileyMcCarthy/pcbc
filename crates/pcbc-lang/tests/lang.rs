//! The loader as a whole: what it records, what it hands on, and what the language says about itself.

use pcbc_model::Design;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn dir(files: &[(&str, &str)]) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("pcbc-lang-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    dir
}

const SYM: &str = r#"(kicad_symbol_lib (symbol "D" (symbol "D_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1")) (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;
const MOD: &str =
    r#"(footprint "D" (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)))"#;
const PART: &str = r#"part = Component(name = "D", prefix = "D", mpn = "D", manufacturer = "A", lcsc = "C1")"#;
const BOARD: &str = r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
A = Net("A")
GND = Ground("GND")
D = part("parts/d")
D("D1", A = A, K = GND)
Board(fab = jlcpcb_2l_1oz)
"#;

/// The design written as JSON reads back equal, in a binary that links starlark (which turns on serde_json's
/// arbitrary_precision for every crate): the stage cache reads its outputs back this way.
#[test]
fn a_loaded_design_round_trips_through_json() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for board in ["c3_usb/c3_usb.star", "node/node.star", "buck/buck.star"] {
        let d = pcbc_lang::load_board(&root.join(board));
        assert!(!d.spec.is_empty() && d.board.is_some(), "{board}");
        let text = serde_json::to_string(&d).unwrap();
        let back: Design = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{board}: {e}"));
        if back != d {
            let (a, b) = (format!("{d:?}"), format!("{back:?}"));
            let i = a.chars().zip(b.chars()).position(|(x, y)| x != y).unwrap_or(0);
            panic!(
                "{board}: differs at {}\n{}\n{}",
                i,
                &a[i.saturating_sub(200)..(i + 100).min(a.len())],
                &b[i.saturating_sub(200)..(i + 100).min(b.len())]
            );
        }
    }
}

/// A directory listing that picks a part's only file is a read: a second file changes the stamp's reads.
#[test]
fn the_listing_that_chose_a_file_is_recorded() {
    let d = dir(&[
        ("board.star", BOARD),
        ("parts/d/part.star", PART),
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", MOD),
    ]);
    let one = pcbc_lang::load_board(&d.join("board.star"));
    let key = "parts/d/*.kicad_mod";
    assert!(one.reads.contains_key(key), "{:?}", one.reads.keys());
    std::fs::write(d.join("parts/d/zz_alt.kicad_mod"), MOD).unwrap();
    let two = pcbc_lang::load_board(&d.join("board.star"));
    assert_ne!(one.reads.get(key), two.reads.get(key));
    assert!(two.load_facts.iter().any(|f| f.code == "part.footprint"));
    let _ = std::fs::remove_dir_all(&d);
}

/// A fetched footprint nested past any KiCad file is a fact on the part, never an abort.
#[test]
fn a_deeply_nested_footprint_is_a_fact() {
    let deep = format!("(footprint \"X\" {}{})", "(".repeat(200_000), ")".repeat(200_000));
    let d = dir(&[
        ("board.star", BOARD),
        ("parts/d/part.star", PART),
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", &deep),
    ]);
    let design = pcbc_lang::load_board(&d.join("board.star"));
    let f = design.load_facts.iter().find(|f| f.code == "part.footprint").expect("a fact");
    assert!(f.message.contains("nested deeper"), "{}", f.message);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_language_table_says_which_absence_is_which_fact() {
    let table = pcbc_lang::table::describe();
    let field = |stmt: &str, name: &str| {
        let s = table.as_array().unwrap().iter().find(|s| s["statement"] == stmt).unwrap().clone();
        s["named"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap().clone()
    };
    let rise = field("Thermal", "rise_c");
    assert_eq!(rise["absent"]["fact"], "thermal.no_rise");
    assert_eq!(rise["absent"]["severity"], "error");
    assert_eq!(field("Path", "temp_rise_c")["absent"]["when"], "amps= is given");
    assert_eq!(field("Rail", "tol_pct")["schema"]["max"], 100.0);
    assert_eq!(field("Board", "pollution_degree")["schema"]["max"], 4);
}

#[test]
fn the_standard_library_lists_its_exports_with_their_numbers() {
    let exports = pcbc_lang::stdlib_exports();
    let jlc = exports.iter().find(|f| f["path"] == "@pcbc//fab/jlcpcb.star").unwrap();
    let names: Vec<&str> = jlc["exports"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"jlcpcb_2l_1oz") && names.contains(&"jlcpcb_4l_1oz"), "{names:?}");
    assert!(!names.iter().any(|n| n.starts_with('_')), "private names are not exports");
    let two = jlc["exports"].as_array().unwrap().iter().find(|e| e["name"] == "jlcpcb_2l_1oz").unwrap();
    assert_eq!(two["value"]["limits"]["track_min"]["value"], 0.127);
}
