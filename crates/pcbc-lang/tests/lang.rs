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
const PART: &str =
    r#"part = Component(name = "D", prefix = "D", device = "diode", mpn = "D", manufacturer = "A", lcsc = "C1")"#;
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
    assert_eq!(rise["absent"]["severity"], "warning", "a Thermal sizes nothing: its limit only judges");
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
    assert_eq!(two["value"]["limits"]["track_min"]["value"], 0.1, "JLC's published 2-layer 1 oz minimum");
    let cite = two["value"]["limits"]["track_min"]["source"]["cite"].as_str().unwrap();
    assert!(cite.contains("jlcpcb.com/capabilities/pcb-capabilities") && cite.contains("2026-10-27"), "{cite}");
    assert_eq!(two["value"]["width_standard"], "max");
    assert!(two["value"]["width_standard_source"]["cite"].as_str().unwrap().contains("§0.4b"));
}

/// Every number of every JLC profile names where it came from: a JLC page with the date it was read, the docs that
/// derive it, or the owner question it waits on (direction §0.7).
#[test]
fn every_jlc_number_is_cited() {
    let exports = pcbc_lang::stdlib_exports();
    let jlc = exports.iter().find(|f| f["path"] == "@pcbc//fab/jlcpcb.star").unwrap();
    for e in jlc["exports"].as_array().unwrap() {
        let fab: pcbc_model::FabProfile = serde_json::from_value(e["value"].clone()).unwrap();
        for (name, n) in fab.numbers() {
            let pcbc_model::Source::Fab { cite, .. } = &n.source else {
                panic!("{}: {name} is not a fab number", fab.name)
            };
            let ok = ["read 2026-", "docs/", "owner", "awaiting the owner"].iter().any(|k| cite.contains(k));
            assert!(ok, "{} {name}: {cite}", fab.name);
        }
    }
}

/// A part.star's ratings and a footprint's LCSC Part and 3D models are read with the part.
#[test]
fn a_part_carries_its_ratings_its_lcsc_footprint_and_its_3d_model() {
    let part = r#"part = Component(name = "D", prefix = "D", device = "diode", mpn = "D", manufacturer = "A", lcsc = "C1", volts_max = 30, pin_volts_max = {"A": 5}, ratings_source = "datasheet table 1")"#;
    let fp = r#"(footprint "D" (property "LCSC Part" "C1") (pad "1" smd rect (at -1 0) (size 0.6 1)) (pad "2" smd rect (at 1 0) (size 0.6 1)) (model "d.step"))"#;
    let d = dir(&[
        ("board.star", BOARD),
        ("parts/d/part.star", part),
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", fp),
    ]);
    let design = pcbc_lang::load_board(&d.join("board.star"));
    let p = &design.library[0];
    assert_eq!(p.ratings.volts_max.as_ref().unwrap().value, 30.0);
    assert_eq!(p.ratings.pin_volts_max[0].0, "A");
    assert_eq!(p.ratings.cite.as_deref(), Some("datasheet table 1"));
    assert_eq!(p.footprint_lcsc.as_deref(), Some("C1"));
    assert_eq!(p.models_3d[0].found, None, "named and absent");
    std::fs::write(d.join("parts/d/d.step"), "solid").unwrap();
    let again = pcbc_lang::load_board(&d.join("board.star"));
    assert_eq!(again.library[0].models_3d[0].found.as_deref(), Some("parts/d/d.step"));
    assert_ne!(design.reads, again.reads, "a model appearing changes the stamp");
    let _ = std::fs::remove_dir_all(&d);
}

/// JLC's footprint for the part's LCSC number, beside a board footprint that is not it, is read with its symbol's
/// cathode.
#[test]
fn jlcs_own_land_is_found_by_its_lcsc_part() {
    let jlc_fp = r#"(footprint "J" (property "LCSC Part" "C1") (pad "1" smd rect (at 0 -1) (size 1 0.6)) (pad "2" smd rect (at 0 1) (size 1 0.6)))"#;
    let jlc_sym = r#"(kicad_symbol_lib (symbol "J" (property "LCSC Part" "C1") (symbol "J_1_1" (pin passive line (at 0 0 0) (name "-") (number "1")) (pin passive line (at 0 0 0) (name "+") (number "2")))))"#;
    let part = r#"part = Component(name = "D", prefix = "D", device = "diode", mpn = "D", manufacturer = "A", lcsc = "C1", symbol = "d.kicad_sym", footprint = "d.kicad_mod")"#;
    let d = dir(&[
        ("board.star", BOARD),
        ("parts/d/part.star", part),
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", MOD),
        ("parts/d/jlc.kicad_mod", jlc_fp),
        ("parts/d/jlc.kicad_sym", jlc_sym),
    ]);
    let design = pcbc_lang::load_board(&d.join("board.star"));
    let land = design.library[0].jlc_land.as_ref().expect("JLC's land");
    assert_eq!(land.file, "parts/d/jlc.kicad_mod");
    assert_eq!(land.cathode_pad.as_deref(), Some("1"));
    assert_eq!(land.plus_pad.as_deref(), Some("2"));
    let _ = std::fs::remove_dir_all(&d);
    // Not in the part's directory: the search goes on through the board's components/ (owner, 2026-10-31), where
    // `pcbc fetch C… --into components` writes JLC's pair, and the listing is recorded.
    let d = dir(&[
        ("board.star", BOARD),
        ("parts/d/part.star", part),
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", MOD),
        ("components/ACME/other/x.kicad_mod", MOD),
        ("components/JLC/C1/jlc.kicad_mod", jlc_fp),
        ("components/JLC/C1/jlc.kicad_sym", jlc_sym),
    ]);
    let design = pcbc_lang::load_board(&d.join("board.star"));
    let land = design.library[0].jlc_land.as_ref().expect("JLC's land under components/");
    assert_eq!(land.file, "components/JLC/C1/jlc.kicad_mod");
    assert_eq!(land.cathode_pad.as_deref(), Some("1"));
    assert!(design.reads.keys().any(|k| k.starts_with("components/JLC/C1/*.kicad_mod")), "{:?}", design.reads);
    let _ = std::fs::remove_dir_all(&d);
}

/// A sheet statement in the board file is refused by name, and a board statement in the sheet's core is too.
#[test]
fn sheet_and_board_statements_stay_in_their_own_files() {
    let in_board = dir(&[
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", MOD),
        ("parts/d/part.star", PART),
        ("board.star", &format!("{BOARD}SchRegion(\"power\", members = [\"D1\"])\n")),
    ]);
    let d = pcbc_lang::load_board(&in_board.join("board.star"));
    assert!(d.load_facts.iter().any(|f| f.code == "lang.schematic_in_board"), "{:?}", d.load_facts);
    let in_core = dir(&[
        ("parts/d/d.kicad_sym", SYM),
        ("parts/d/d.kicad_mod", MOD),
        ("parts/d/part.star", PART),
        ("board.star", BOARD),
        ("schematic.core.star", "X = Net(\"X\")\n"),
    ]);
    let s = pcbc_lang::load_schematic(&in_core.join("board.star"));
    assert!(s.facts.iter().any(|f| f.code == "lang.board_in_schematic"), "{:?}", s.facts);
}

/// Each core line is checked alone: the grid, one anchor, one line per key; a clean core reads with its lines placed.
#[test]
fn the_schematic_core_checks_each_line_alone() {
    let core = |text: &str| {
        let d = dir(&[("board.star", BOARD), ("schematic.core.star", text)]);
        pcbc_lang::load_schematic(&d.join("board.star"))
    };
    let codes = |text: &str| core(text).facts.iter().map(|f| f.code.clone()).collect::<Vec<_>>();
    assert!(codes("SchPlace(\"D1\", at = (1.0, 0))\n").contains(&"sch.grid".to_string()));
    assert!(codes("SchPlace(\"D1\", at = (0, 0), below = \"R1\")\n").contains(&"sch.anchors".to_string()));
    assert!(codes("SchPlace(\"D1\", at = (0, 0))\nSchPlace(\"D1\", at = (2.54, 0))\n")
        .contains(&"sch.duplicate".to_string()));
    assert!(codes("SchLabel(\"A\", pin = \"D1\", side = \"left\")\n").contains(&"sch.pin_ref".to_string()));
    let ok = core("SchSheet(paper = \"A3\")\nSchPlace(\"D1\", at = (2.54, 5.08), rotate = 90)\nSchLabel(\"A\", pin = \"D1.A\", side = \"left\")\n");
    assert!(ok.facts.iter().all(|f| !f.is_error()), "{:?}", ok.facts);
    assert_eq!(ok.core.places.len(), 1);
    assert_eq!(ok.core.labels.len(), 1);
    assert!(ok.core.sheet.is_some() && ok.power.is_some());
    assert!(ok.reads.keys().any(|f| f.ends_with("schematic.core.star")), "the core is in its own read log");
}

/// A turned stub (`turn=`, `run=`) is read whole or refused at its line: both keywords or neither, the turn across the
/// stub's side, the run on the grid, and never beside a label's `at=`.
#[test]
fn a_turned_stub_is_both_keywords_across_its_side_on_the_grid() {
    let core = |text: &str| {
        let d = dir(&[("board.star", BOARD), ("schematic.core.star", text)]);
        pcbc_lang::load_schematic(&d.join("board.star"))
    };
    let codes = |text: &str| core(text).facts.iter().map(|f| f.code.clone()).collect::<Vec<_>>();
    let ok = core("SchLabel(\"A\", pin = \"D1.A\", side = \"left\", stub = 2.54, turn = \"bottom\", run = 3.81)\nSchPower(\"GND\", pin = \"D1.K\", side = \"top\", stub = 0, turn = \"right\", run = 2.54)\n");
    assert!(ok.facts.iter().all(|f| !f.is_error()), "{:?}", ok.facts);
    let turn = pcbc_model::sch::Turn { side: pcbc_model::sch::Side::Bottom, mm: 3.81 };
    assert_eq!(ok.core.labels[0].turn, Some(turn));
    assert_eq!(ok.core.powers[0].turn.map(|t| t.side), Some(pcbc_model::sch::Side::Right));
    for bad in [
        "SchLabel(\"A\", pin = \"D1.A\", side = \"left\", stub = 2.54, turn = \"bottom\")\n",
        "SchLabel(\"A\", pin = \"D1.A\", side = \"left\", stub = 2.54, run = 2.54)\n",
        "SchLabel(\"A\", pin = \"D1.A\", side = \"left\", stub = 2.54, turn = \"right\", run = 2.54)\n",
        "SchLabel(\"A\", pin = \"D1.A\", side = \"left\", at = (0, 0), turn = \"top\", run = 2.54)\n",
        "SchPower(\"GND\", pin = \"D1.K\", side = \"top\", stub = 0, turn = \"bottom\", run = 2.54)\n",
    ] {
        assert!(codes(bad).contains(&"sch.anchors".to_string()), "{bad}: {:?}", codes(bad));
    }
    assert!(codes("SchLabel(\"A\", pin = \"D1.A\", side = \"left\", stub = 2.54, turn = \"top\", run = 2.0)\n")
        .contains(&"sch.grid".to_string()));
}

/// Placement statements live in layout.core.star alone: one in the board file is `lang.layout_in_board`, a board
/// statement in the layout core `lang.board_in_layout`, a sheet statement there `lang.schematic_in_layout`.
#[test]
fn layout_statements_stay_in_their_own_file() {
    let files = |board: &str, core: &str| {
        dir(&[
            ("parts/d/d.kicad_sym", SYM),
            ("parts/d/d.kicad_mod", MOD),
            ("parts/d/part.star", PART),
            ("board.star", board),
            ("layout.core.star", core),
        ])
    };
    let d = files(&format!("{BOARD}Place(\"D1\", at = (1, 1))\n"), "");
    let b = pcbc_lang::load_board(&d.join("board.star"));
    assert!(b.load_facts.iter().any(|f| f.code == "lang.layout_in_board"), "{:?}", b.load_facts);
    let d = files(BOARD, "X = Net(\"X\")\nSchPlace(\"D1\", at = (0, 0))\n");
    let l = pcbc_lang::load_layout(&d.join("board.star"));
    let codes: Vec<&str> = l.facts.iter().map(|f| f.code.as_str()).collect();
    assert!(codes.contains(&"lang.board_in_layout") && codes.contains(&"lang.schematic_in_layout"), "{codes:?}");
}

/// Each layout line is checked alone at its line: a written origin off the 0.05 mm grid names the nearest point on
/// it; one form per Place; one box term per axis; an along term on the edge's own axis; side= only with to=; REF.PIN;
/// a keepout's words KiCad's; one line per key; one Outline. A clean core reads whole, in its own read log.
#[test]
fn the_layout_core_checks_each_line_alone() {
    let core = |text: &str| {
        let d = dir(&[("board.star", BOARD), ("layout.core.star", text)]);
        pcbc_lang::load_layout(&d.join("board.star"))
    };
    let codes = |text: &str| core(text).facts.iter().map(|f| f.code.clone()).collect::<Vec<_>>();
    let grid = core("Place(\"D1\", at = (10.03, 5))\n");
    let f = grid.facts.iter().find(|f| f.code == "place.grid").expect("place.grid");
    assert!(f.message.contains("(10.05, 5)") && f.at.as_ref().is_some_and(|a| a.line == 1), "{f:?}");
    for (text, code) in [
        ("Place(\"D1\", at = (1, 1), to = \"U1.A\")\n", "place.anchors"),
        ("Place(\"D1\", left = 1, right = 3, top = 1)\n", "place.anchors"),
        ("Place(\"D1\", left = 1)\n", "place.anchors"),
        ("Place(\"D1\", edge = \"left\", left = 3)\n", "place.anchors"),
        ("Place(\"D1\", at = (1, 1), side = \"top\")\n", "place.anchors"),
        ("Place(\"D1\")\n", "place.anchors"),
        ("Place(\"D1\", to = \"U1\")\n", "place.pin_ref"),
        ("Place(\"D1\", at = (1, 1))\nPlace(\"D1\", at = (2, 2))\n", "place.duplicate"),
        ("Keepout(\"K\", box = (0, 0, 1, 1), no = [\"copper\"], layers = \"all\")\n", "place.keepout"),
        ("Outline(at = (0, 0), width = 10, height = 10)\nOutline(at = (0, 0), width = 10, height = 10)\n", "place.outline_twice"),
        ("Outline(at = (0, 0), width = 10.02, height = 10)\n", "place.grid"),
        ("Place(\"D1\", at = (1, 1), rotate = 45)\n", "lang.type"),
        ("Place(\"D1\", at = (1, 1), rot = 90)\n", "lang.keyword_elsewhere"),
        ("Keepout(\"K\", box = (0, 0, 1, 1), layers = \"all\")\n", "lang.missing_argument"),
        ("Ref(\"D1\", at = (1, 1))\nRef(\"D1\", at = (2, 2))\n", "place.duplicate"),
        ("Ref(\"D1\", at = (1, 1), rotate = 180)\n", "lang.type"),
        ("SilkCircle(at = (1, 1), diameter = 0.5)\nSilkCircle(at = (1, 1), diameter = 0.5)\n", "place.duplicate"),
        ("SilkPoly(pts = [(0, 0), (1, 0)])\n", "lang.type"),
        ("SilkCircle(at = (1, 1))\n", "lang.missing_argument"),
        ("Region(\"R\", position = \"absolute\")\n", "lang.dropped"),
        ("Text(\"x\", (1, 1))\n", "lang.dropped"),
    ] {
        assert!(codes(text).contains(&code.to_string()), "{text}: {:?}", codes(text));
    }
    let ok = core(
        "Outline(at = (0, 0), width = 40, height = 25)\nPlace(\"D1\", left = 8, top = 12.03, rotate = 90)\nPlace(\"J1\", edge = \"bottom\", left = 12)\nPlace(\"C1\", to = \"D1.A\", side = \"top\")\nKeepout(\"K\", box = (0, 0, 4, 15), no = [\"tracks\", \"vias\"], layers = [\"F.Cu\"])\nFiducial(\"FID1\", at = (5, 5))\nRef(\"D1\", at = (3.01, 4), rotate = 90)\nSilkCircle(at = (7.03, 1), diameter = 0.5)\nSilkPoly(pts = [(0, 0), (1, 0), (1, 0.3)])\n",
    );
    assert!(ok.facts.is_empty(), "{:?}", ok.facts);
    assert_eq!(ok.core.places.len(), 3);
    assert_eq!(ok.core.keepouts[0].layers, ["F.Cu"]);
    assert!(ok.core.outline.is_some() && ok.core.fiducials.len() == 1);
    // Silk lines are drawings, not origins: off the grid is no fact.
    assert_eq!(ok.core.refs.len(), 1);
    assert_eq!(ok.core.refs[0].rotate, 90);
    assert_eq!(ok.core.silk.len(), 2);
    assert!(ok.reads.keys().any(|f| f.ends_with("layout.core.star")), "the core is in its own read log");
}
