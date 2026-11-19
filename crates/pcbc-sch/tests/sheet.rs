//! The sheet stage end to end: the examples and a synthetic 250-part board drawn from their boards, the written sheet
//! read back, every gen line a fixed point, and (where kicad-cli is installed) KiCad's netlist and ERC of each sheet.

mod common;

use common::{draw, errors, example, synthetic};
use std::time::Instant;

const EXAMPLES: [&str; 4] = ["blinky", "buck", "c3_usb", "node"];

#[test]
fn every_example_draws_with_no_error_and_no_hard_finding() {
    for name in EXAMPLES {
        let (_s, board) = example(name);
        let out = draw(&board);
        assert_eq!(errors(&out), Vec::<String>::new(), "{name}");
        assert_eq!(out.readability.hard, 0, "{name}: {:?}", out.readability.detail);
        // Every line of the example's core is met: a converted owner decision the sheet does not honour is a fact.
        let unmet: Vec<&str> =
            out.facts.iter().filter(|f| f.code == "sch.lock_unmet").map(|f| f.message.as_str()).collect();
        assert!(unmet.is_empty(), "{name}: {unmet:?}");
    }
}

#[test]
fn the_sheet_is_written_from_gens_primitive_lines_and_reads_back_to_them() {
    let (_s, board) = example("c3_usb");
    let out = draw(&board);
    let from_gen = pcbc_sch::emit::gen_prims(&out.gen).unwrap();
    let (_, _, back) = pcbc_kicad::sheet::decompile(&out.sheet).unwrap();
    let want: Vec<_> = pcbc_kicad::sheet::sorted(&from_gen).into_iter().cloned().collect();
    assert_eq!(back, want);
    let lines: Vec<String> = back.iter().map(pcbc_kicad::sheet::prim_line).collect();
    for l in &lines {
        assert!(out.gen.contains(l.as_str()), "gen lacks {l}");
    }
}

/// Every placed symbol carries its part's BOM fields, spelt `MPN`, `LCSC` and `Manufacturer` (docs/rust-architecture.md
/// §32.3.1): the values are buck.star's and its parts' part.star lines, read by hand.
#[test]
fn emitted_symbols_carry_mpn_and_lcsc() {
    let (_s, board) = example("buck");
    let out = draw(&board);
    let (_, _, prims) = pcbc_kicad::sheet::decompile(&out.sheet).unwrap();
    let mut seen = std::collections::BTreeMap::new();
    for p in &prims {
        let pcbc_model::prim::Prim::Symbol(s) = p else { continue };
        let field = |n: &str| s.fields.iter().find(|f| f.name == n).map(|f| f.value.clone());
        let reference = field("Reference").unwrap();
        if reference.starts_with('#') {
            continue;
        }
        assert!(!s.fields.iter().any(|f| f.name == "LCSC Part"), "{reference}");
        seen.insert(reference, (field("MPN"), field("LCSC"), field("Manufacturer")));
    }
    let want = |m: &str, l: &str, f: &str| (Some(m.to_string()), Some(l.to_string()), Some(f.to_string()));
    for (r, fields) in [
        ("U1", want("TPS54202DDCR", "C191884", "Texas Instruments")),
        ("L1", want("FXL0630-150-M", "C177243", "Changjiang Microelectronics")),
        ("J_IN", want("B2B-XH-A(LF)(SN)", "C158012", "JST")),
        ("C_IN1", want("CL21A226MAQNNNE", "C45783", "Samsung")),
        ("C_BOOT", want("CL05B104KO5NNNC", "C1525", "Samsung")),
        ("R_FB_BOT", want("0402WGF1332TCE", "C25879", "UniOhm")),
        ("R_EN1", want("0402WGF5113TCE", "C64042", "UniOhm")),
    ] {
        assert_eq!(seen.get(r), Some(&fields), "{r}");
    }
    // The 13 parts of buck.star, every one with all three.
    assert_eq!(seen.len(), 13);
    assert!(seen.values().all(|(m, l, f)| m.is_some() && l.is_some() && f.is_some()), "{seen:?}");
}

/// KiCad names every net of an emitted sheet by its label's or power symbol's text alone, with no sheet path: buck's
/// nets as buck.star names them (VIN, 5V, GND, SW, FB, BOOT, EN). kicad-cli 10's own netlist, read raw.
#[test]
#[ignore = "slow tier (kicad-cli): cargo test -- --ignored"]
fn emitted_sheet_names_nets_without_a_sheet_path() {
    let cli = match std::env::var_os("PCBC_KICAD_CLI") {
        Some(p) => std::path::PathBuf::from(p),
        None => match std::env::var_os("PATH")
            .and_then(|path| std::env::split_paths(&path).map(|d| d.join("kicad-cli")).find(|p| p.is_file()))
        {
            Some(p) => p,
            None => panic!("the slow tier needs kicad-cli: none on PATH and no PCBC_KICAD_CLI"),
        },
    };
    let (s, board) = example("buck");
    let out = draw(&board);
    let dir = s.0.join("kicad");
    std::fs::create_dir_all(dir.join("home")).unwrap();
    for (name, text) in [
        ("schematic.kicad_sch", &out.sheet),
        (pcbc_sch::LIBRARY_FILE, &out.library),
        ("sym-lib-table", &out.sym_lib_table),
        ("schematic.kicad_pro", &out.project),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let run = std::process::Command::new(&cli)
        .args(["sch", "export", "netlist", "--format", "kicadsexpr", "-o", "n.net", "schematic.kicad_sch"])
        .current_dir(&dir)
        .env_clear()
        .env("HOME", dir.join("home"))
        .env("KICAD_CONFIG_HOME", dir.join("home"))
        .env("TMPDIR", dir.join("home"))
        .output()
        .unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let netlist = pcbc_kicad::parse(&std::fs::read_to_string(dir.join("n.net")).unwrap()).unwrap();
    let names: std::collections::BTreeSet<String> = netlist
        .child("nets")
        .unwrap()
        .children("net")
        .filter_map(|n| n.child("name")?.arg(0).map(str::to_string))
        .filter(|n| !n.starts_with("unconnected-"))
        .collect();
    let want: std::collections::BTreeSet<String> =
        ["5V", "BOOT", "EN", "FB", "GND", "SW", "VIN"].iter().map(|s| s.to_string()).collect();
    assert_eq!(names, want);
}

#[test]
fn a_board_draws_the_same_sheet_every_time() {
    let (_s, board) = example("node");
    assert_eq!(draw(&board).sheet, draw(&board).sheet);
}

/// The lock lines gen writes (each a valid core line).
fn lock_lines(gen: &str) -> Vec<String> {
    gen.lines().filter(|l| l.starts_with("Sch")).map(str::to_string).collect()
}

/// gen's `# auto:` comments: the relation each pose came from, itself a core line.
fn auto_lines(gen: &str) -> Vec<String> {
    gen.lines()
        .filter_map(|l| l.split_once("# auto: ").map(|(_, r)| r.split(" (named").next().unwrap_or(r).to_string()))
        .collect()
}

/// What makes two core lines one fact: the statement, its key, a field's name, a label's or power symbol's pin.
fn key_of(line: &str) -> String {
    let stmt = line.split('(').next().unwrap_or_default();
    let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    match stmt {
        "SchSheet" => stmt.to_string(),
        "SchText" => format!("{stmt}:{}:{}", quoted.first().unwrap_or(&""), quoted.get(1).unwrap_or(&"")),
        "SchLabel" | "SchPower" => {
            let pin = line.split("pin=\"").nth(1).and_then(|r| r.split('"').next()).unwrap_or_default();
            format!("{stmt}:{pin}")
        }
        _ => format!("{stmt}:{}", quoted.first().unwrap_or(&"")),
    }
}

/// The board's own core with `lines` pasted over it (a line replaces the core's line of the same key; a pose line
/// brings its region line), drawn.
fn with_core(board: &std::path::Path, lines: &[String], all: &[String]) -> pcbc_sch::Output {
    let path = board.with_file_name("schematic.core.star");
    let original = std::fs::read_to_string(&path).ok();
    let mut paste: Vec<String> = Vec::new();
    for l in lines {
        if l.starts_with("SchPlace(") && l.contains(" at=(") {
            let key = l.split('"').nth(1).unwrap_or_default();
            if let Some(r) = all.iter().find(|r| r.starts_with("SchRegion(") && r.contains(&format!("\"{key}\""))) {
                if !paste.contains(r) {
                    paste.push(r.clone());
                }
            }
        }
        if !paste.contains(l) {
            paste.push(l.clone());
        }
    }
    let keys: Vec<String> = paste.iter().map(|l| key_of(l)).collect();
    let mut text = String::new();
    for l in original.as_deref().unwrap_or_default().lines() {
        if l.starts_with("Sch") && keys.contains(&key_of(l)) {
            continue;
        }
        text.push_str(l);
        text.push('\n');
    }
    for l in &paste {
        text.push_str(l);
        text.push('\n');
    }
    std::fs::write(&path, text).unwrap();
    let out = draw(board);
    match original {
        Some(o) => std::fs::write(&path, o).unwrap(),
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    out
}

#[test]
#[ignore = "slow tier (every gen line pasted, each alone: minutes unoptimised): cargo test -- --ignored"]
fn every_gen_line_pasted_into_the_core_alone_or_all_together_is_a_fixed_point() {
    for name in ["blinky", "buck", "c3_usb", "node"] {
        let (_s, board) = example(name);
        let base = draw(&board);
        let all = lock_lines(&base.gen);
        let together = with_core(&board, &all, &all);
        assert!(errors(&together).is_empty(), "{name}: {:?}", errors(&together));
        assert_eq!(together.sheet, base.sheet, "{name}: every line together");
        let mut singles = all.clone();
        singles.extend(auto_lines(&base.gen));
        for l in &singles {
            let one = with_core(&board, std::slice::from_ref(l), &all);
            assert!(errors(&one).is_empty(), "{name}: {l}: {:?}", errors(&one));
            assert!(one.sheet == base.sheet, "{name}: {l} changed the sheet");
        }
    }
}

#[test]
fn a_lock_that_differs_moves_its_object_and_the_line_is_named() {
    let (_s, board) = example("blinky");
    let base = draw(&board);
    let all = lock_lines(&base.gen);
    let region = all.iter().find(|l| l.starts_with("SchRegion(")).unwrap().clone();
    let moved = with_core(&board, &[region, "SchPlace(\"D1\", at=(25.4, 25.4), rotate=0, mirror=None)".into()], &all);
    assert_ne!(moved.sheet, base.sheet);
    assert!(
        moved.gen.contains("SchPlace(\"D1\", at=(25.4, 25.4), rotate=0, mirror=None)  # locked: schematic.core.star:2"),
        "{}",
        moved.gen
    );
}

#[test]
fn a_synthetic_board_of_252_parts_lays_out_clean_in_seconds() {
    let (s, board) = synthetic(12);
    // PCBC_SYNTHETIC_KEEP=<dir> keeps a copy of the board, to run `pcbc sch` (and KiCad) on it.
    if let Some(dir) = std::env::var_os("PCBC_SYNTHETIC_KEEP") {
        common::copy_dir(&s.0, std::path::Path::new(&dir));
    }
    let design = pcbc_lang::load_board(&board);
    assert_eq!(design.instances.len(), 252);
    let circuit: Vec<String> =
        pcbc_check::circuit_facts(&design).iter().filter(|f| f.is_error()).map(|f| f.message.clone()).collect();
    assert!(circuit.is_empty(), "{circuit:?}");
    let t = Instant::now();
    let out = draw(&board);
    let secs = t.elapsed().as_secs_f64();
    eprintln!("synthetic 252 parts: {secs:.2} s (this build), {:?}", out.readability.line());
    assert_eq!(errors(&out), Vec::<String>::new());
    assert_eq!(out.readability.hard, 0, "{:?}", out.readability.detail);
    assert!(secs < 60.0, "{secs} s");
}

/// A core line the circuit refutes is a fact at its line, and the sheet is drawn without it.
#[test]
fn a_core_line_the_circuit_refutes_is_a_fact_at_its_line() {
    let (s, board) = example("blinky");
    let cases = [
        ("SchPlace(\"R9\", at = (0, 0))", "sch.unknown"),
        ("SchNet(\"NOPE\", wire_mm = 10.16)", "sch.unknown"),
        ("SchLabel(\"LED\", pin = \"R1.1\", side = \"left\")", "sch.relation"),
        ("SchPlace(\"D1\", to = \"D1.A\", pin = \"K\")", "sch.relation"),
        ("SchRegion(\"a\", members = [\"R1\"])\nSchRegion(\"b\", members = [\"R1\"])", "sch.duplicate"),
    ];
    for (line, code) in cases {
        std::fs::write(s.0.join("schematic.core.star"), format!("{line}\n")).unwrap();
        let out = draw(&board);
        let f =
            out.facts.iter().find(|f| f.code == code).unwrap_or_else(|| panic!("{line}: no {code} in {:?}", out.facts));
        assert!(f.at.as_ref().is_some_and(|a| a.file.ends_with("schematic.core.star")), "{line}: {f:?}");
        assert_eq!(out.readability.hard, 0, "{line}: the sheet is still drawn clean");
    }
}

/// How the layout's time grows with the board: 6 to 48 channels (126 to 1008 parts). `cargo test --release -- --ignored
/// scaling --nocapture` prints the table; it fails when doubling the board more than triples the time.
#[test]
#[ignore]
fn scaling() {
    let mut last: Option<f64> = None;
    for blocks in [6, 12, 24, 48] {
        let (_s, board) = synthetic(blocks);
        let t = Instant::now();
        let out = draw(&board);
        let secs = t.elapsed().as_secs_f64();
        eprintln!(
            "{:5} parts: {secs:.3} s, {} errors, hard {}, paper {}",
            blocks * 21,
            errors(&out).len(),
            out.readability.hard,
            out.readability.paper
        );
        let mut codes: Vec<String> = out.facts.iter().filter(|f| f.is_error()).map(|f| f.code.clone()).collect();
        codes.dedup();
        eprintln!("        error codes: {codes:?}");
        if let Some(prev) = last {
            assert!(secs < 3.0 * prev.max(0.05), "{secs} s after {prev} s");
        }
        last = Some(secs);
    }
}

/// An RC filter chain off every signal pin of one side of a module (the waist board's tail-connector pattern): every
/// net is named and every part placed, whatever the depth; a part with no clean place near its node is drawn apart,
/// named at both ends, and says so (`sch.drawn_apart`), never left out or unnamed.
#[test]
fn an_rc_filter_off_every_pin_names_every_net_and_places_every_part() {
    for stages in [1, 2, 4] {
        let (_s, board) = common::rc_board(stages);
        let out = draw(&board);
        assert_eq!(errors(&out), Vec::<String>::new(), "x{stages}");
        assert_eq!(out.readability.hard, 0, "x{stages}: {:?}", out.readability.detail);
        // Every part on the sheet (power symbols and flags carry a `#` reference).
        let placed = out
            .prims
            .iter()
            .filter(|p| {
                matches!(p, pcbc_model::prim::Prim::Symbol(s)
                    if s.fields.iter().any(|f| f.name == "Reference" && !f.value.starts_with('#')))
            })
            .count();
        assert_eq!(placed, 1 + 32 * stages, "x{stages}");
    }
    // A 40-pin header with two stages off each pin: parts that find no clean place near their node go under the
    // region's drawing, row by row, and stay named.
    let (_s, board) = common::header_rc_board(2);
    let out = draw(&board);
    assert_eq!(errors(&out), Vec::<String>::new());
    assert_eq!(out.readability.hard, 0, "{:?}", out.readability.detail);
}

/// A small deterministic generator for the random subsets (no dependency for one test).
fn lcg(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    *seed >> 33
}

/// The fixed point where the layout is busiest: on the RC board (parts drawn apart, nodes drawn twice when their
/// hangers box in their name), every gen line together, random subsets, and each line of a part drawn apart alone,
/// redraw the same sheet. Names and fields are applied after the layout and poses at the layout's own turn (never
/// inside a pass that is drawn again), so a line copied from gen meets the decision it was copied from.
#[test]
#[ignore = "slow tier (every gen line pasted, each alone: minutes unoptimised): cargo test -- --ignored"]
fn gen_lines_on_a_crowded_board_are_a_fixed_point() {
    for (name, (_s, board)) in [("rc x2", common::rc_board(2)), ("header x2", common::header_rc_board(2))] {
        fixed_point_on(name, &board);
    }
}

fn fixed_point_on(name: &str, board: &std::path::Path) {
    let board = board.to_path_buf();
    let base = draw(&board);
    assert!(base.facts.iter().any(|f| f.code == "sch.drawn_apart"), "{name}: the board is crowded enough to test");
    let all = lock_lines(&base.gen);
    let together = with_core(&board, &all, &all);
    assert!(errors(&together).is_empty(), "{name}: {:?}", errors(&together));
    assert!(together.sheet == base.sheet, "{name}: every line together changed the sheet");
    let mut seed = 7u64;
    for k in 0..12 {
        let pick: Vec<String> = all.iter().filter(|_| matches!(lcg(&mut seed) % 3, 0)).cloned().collect();
        let out = with_core(&board, &pick, &all);
        assert!(errors(&out).is_empty(), "{name}: subset {k}: {:?}", errors(&out));
        assert!(out.sheet == base.sheet, "{name}: subset {k} ({} lines) changed the sheet", pick.len());
    }
    let apart: Vec<String> = base
        .gen
        .lines()
        .filter(|l| l.starts_with("SchPlace(") && l.contains("(named at both ends)"))
        .map(|l| l.split("  #").next().unwrap_or(l).to_string())
        .collect();
    assert!(!apart.is_empty());
    for l in &apart {
        let one = with_core(&board, std::slice::from_ref(l), &all);
        assert!(one.sheet == base.sheet, "{name}: {l} changed the sheet");
    }
}

/// A lock that is not clean where it says is drawn without it, with a fact at its line: a label whose stub would run
/// back through its own part, and a second part posed on the first, never short two nets or overlap two bodies.
#[test]
fn a_dirty_lock_is_unmet_at_its_line_and_the_sheet_stays_clean() {
    let (_s, board) = example("blinky");
    let base = draw(&board);
    let gen = &base.gen;
    let region = gen.lines().find(|l| l.starts_with("SchRegion(")).unwrap().split("  #").next().unwrap().to_string();
    // R1's pin 2 and the side its body lies on, from gen's pose of R1.
    let pose = gen.lines().find(|l| l.starts_with("SchPlace(\"R1\"")).unwrap();
    let rot: u32 = pose.split("rotate=").nth(1).unwrap().split(',').next().unwrap().trim().parse().unwrap();
    // Pin 2 of the library resistor points down at rotation 0; its body lies toward pin 1, up.
    let back = match rot {
        0 => "top",
        90 => "left",
        180 => "bottom",
        _ => "right",
    };
    let label = format!("SchLabel(\"LED\", pin=\"R1.2\", side=\"{back}\", stub=5.08)");
    let out = with_core(&board, std::slice::from_ref(&label), &[]);
    let f =
        out.facts.iter().find(|f| f.code == "sch.lock_unmet").unwrap_or_else(|| panic!("{label}: {:#?}", out.facts));
    assert!(f.at.as_ref().is_some_and(|a| a.file.ends_with("schematic.core.star")), "{f:?}");
    assert_eq!(out.readability.hard, 0, "{:?}", out.readability.detail);
    assert!(out.sheet == base.sheet, "the layout's own name stands");
    let posed = with_core(
        &board,
        &[
            region.clone(),
            "SchPlace(\"R1\", at=(0, 0), rotate=0, mirror=None)".into(),
            "SchPlace(\"D1\", at=(0, 0), rotate=0, mirror=None)".into(),
        ],
        &[],
    );
    assert_eq!(posed.readability.hard, 0, "{:?}", posed.readability.detail);
    let unmet: Vec<_> = posed.facts.iter().filter(|f| f.code == "sch.lock_unmet").collect();
    assert_eq!(unmet.len(), 1, "{unmet:#?}");
    assert!(unmet[0].message.starts_with("D1") || unmet[0].message.starts_with("R1"), "{}", unmet[0].message);
    assert!(unmet[0].at.is_some());
}

/// A relation whose side the node's wire does not offer hangs on the wire anyway, and the side is a fact at its line
/// (the Python cores' `along=…, side="bottom"` off a pin whose wire runs sideways).
#[test]
fn a_side_the_node_does_not_offer_is_unmet_and_the_part_still_hangs_on_the_wire() {
    let (_s, board) = example("c3_usb");
    let line = "SchPlace(\"C_MCU_HF\", along=\"C_MCU.1\", side=\"bottom\")".to_string();
    let out = with_core(&board, &[line], &[]);
    let f = out.facts.iter().find(|f| f.code == "sch.lock_unmet").expect("the side is unmet");
    assert!(f.message.contains("side=\"bottom\"") && f.message.contains("without the side"), "{}", f.message);
    assert!(out.facts.iter().all(|f| f.code != "sch.drawn_apart"), "{:#?}", out.facts);
    // Drawn as the example's own line without the side draws it: on U1.3V3's wire.
    let (_s2, plain) = example("c3_usb");
    assert!(out.sheet == draw(&plain).sheet);
}

/// `SchRegion(at=)` is where the region's lead anchor stands, as `pcbc lang` documents it (not its box's corner):
/// the lead's origin lands on the point the line names, and its frame is drawn around the drawing.
#[test]
fn a_regions_at_is_where_its_lead_anchor_stands() {
    let doc = pcbc_lang::table::statement("SchRegion").named.iter().find(|f| f.name == "at").unwrap().doc;
    assert!(doc.contains("lead anchor") && doc.contains("not its box"), "{doc}");
    let (_s, board) = example("blinky");
    let base = draw(&board);
    let region = base.gen.lines().find(|l| l.starts_with("SchRegion(")).unwrap().split("  #").next().unwrap();
    let lead = base.gen.lines().find(|l| l.contains("# region anchor")).unwrap().split('"').nth(1).unwrap().to_string();
    let i = region.find(", at=(").unwrap();
    let j = i + region[i..].find(')').unwrap() + 1;
    let moved = format!("{}, at=(101.6, 76.2){}", &region[..i], &region[j..]);
    let out = with_core(&board, &[moved], &[]);
    let at = out.prims.iter().find_map(|p| match p {
        pcbc_model::prim::Prim::Symbol(s) if s.fields.iter().any(|f| f.name == "Reference" && f.value == lead) => {
            Some(s.at)
        }
        _ => None,
    });
    assert_eq!(at, Some((101.6, 76.2)), "{lead}");
}

/// A board of 24 channels (504 parts) fits one A0 sheet: each channel's decoupling caps stay in its own sensor's
/// region (with the IC on their rail the board declares last before them; they all piled into U0's region, which
/// then overflowed A0).
#[test]
fn a_board_of_many_channels_keeps_each_channels_caps_and_fits_its_paper() {
    let (_s, board) = synthetic(24);
    let out = draw(&board);
    assert_eq!(errors(&out), Vec::<String>::new());
    assert_eq!(out.readability.paper, "A0");
    let region = |key: &str| {
        out.gen
            .lines()
            .find(|l| l.starts_with("SchRegion(") && l.contains(&format!("\"{key}\"")))
            .and_then(|l| l.split('"').nth(1))
            .unwrap_or_default()
            .to_string()
    };
    for k in [0, 5, 23] {
        // The op-amp U_A{k} is the channel's IC on 3V3 declared last before its caps.
        assert_eq!(region(&format!("C_D0_{k}")), region(&format!("U_A{k}")), "channel {k}");
    }
}

/// A pin whose straight name room is taken (`common::boxed_pin_board`: the ground symbol of the pin 1.27 mm above
/// takes its label's band, and a stub across meets the neighbours) is named at the end of a turned stub: out along its
/// row, then across to free room on the grid, its text still reading out. The line gen writes for it is a fixed point,
/// and a turned line that is not clean is unmet at its line with the layout's name standing.
#[test]
fn a_pin_whose_straight_name_room_is_taken_is_named_at_the_end_of_a_turned_stub() {
    let (_s, board) = common::boxed_pin_board();
    let out = draw(&board);
    assert_eq!(errors(&out), Vec::<String>::new());
    assert_eq!(out.readability.hard, 0, "{:?}", out.readability.detail);
    let line = "SchLabel(\"VREFP\", pin=\"J1.P2\", side=\"left\", stub=2.54, turn=\"bottom\", run=2.54)";
    assert!(out.gen.lines().any(|l| l == line), "{}", out.gen);
    // Its two legs: down 2.54 mm to the label from a corner that a wire 2.54 mm long along the pin's row reaches.
    let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    let mut wires = Vec::new();
    let mut labels = Vec::new();
    for p in &out.prims {
        match p {
            pcbc_model::prim::Prim::Wire(w) => wires.push((w.a, w.b)),
            pcbc_model::prim::Prim::Label(l) if l.text == "VREFP" => labels.push(l.at),
            _ => {}
        }
    }
    let leg = |from: (f64, f64), to: (f64, f64)| {
        wires.iter().any(|&(a, b)| (close(a, from) && close(b, to)) || (close(b, from) && close(a, to)))
    };
    let turned = labels.iter().any(|&at| {
        let corner = (at.0, at.1 - 2.54);
        leg(at, corner) && leg(corner, (corner.0 + 2.54, corner.1))
    });
    assert!(turned, "no label at the end of a 2.54 mm leg and a 2.54 mm leg down: {labels:?} {wires:?}");
    let all = lock_lines(&out.gen);
    let together = with_core(&board, &all, &all);
    assert!(errors(&together).is_empty(), "{:?}", errors(&together));
    assert!(together.sheet == out.sheet, "every line together changed the sheet");
    let alone = with_core(&board, &[line.to_string()], &all);
    assert!(alone.sheet == out.sheet, "the turned line alone changed the sheet");
    assert!(alone.gen.contains(&format!("{line}  # locked: schematic.core.star:1")), "{}", alone.gen);
    // Up from the first grid pitch out, the turn runs into P1's ground and its stub.
    let dirty = "SchLabel(\"VREFP\", pin=\"J1.P2\", side=\"left\", stub=2.54, turn=\"top\", run=2.54)".to_string();
    let d = with_core(&board, std::slice::from_ref(&dirty), &all);
    let f = d.facts.iter().find(|f| f.code == "sch.lock_unmet").unwrap_or_else(|| panic!("{:#?}", d.facts));
    assert!(f.at.as_ref().is_some_and(|a| a.file.ends_with("schematic.core.star")), "{f:?}");
    assert_eq!(d.readability.hard, 0, "{:?}", d.readability.detail);
    assert!(d.sheet == out.sheet, "the layout's own name stands");
}

/// Pins of one net stacked on one point of a symbol (KiCad's USB-C receptacle) are one connection, as KiCad reads
/// coincident ends: the sheet names each stack once and leaves no group unnamed. Fails when each pin of a stack is
/// named alone (no room for the hidden one's name: `sch.unnamed`).
#[test]
fn a_symbols_stacked_pins_are_named_once() {
    let (_s, board) = common::stacked_pin_board();
    let out = draw(&board);
    assert_eq!(errors(&out), Vec::<String>::new());
    assert_eq!(out.readability.hard, 0, "{:?}", out.readability.detail);
    let names = |head: &str, net: &str| out.gen.lines().filter(|l| l.starts_with(&format!("{head}(\"{net}\", pin=\"J1."))).count();
    assert_eq!((names("SchLabel", "VBUS"), names("SchPower", "GND")), (1, 1), "{}", out.gen);
}

/// Pins a symbol stacks on one point are one net in KiCad's reading, so a board that binds them to different nets is
/// refused (`sch.stacked_nets`), naming the part, the pins and their nets: the sheet would join VBUS and GND.
#[test]
fn pins_a_symbol_stacks_on_different_nets_are_an_error() {
    let (_s, board) = common::stacked_split_board();
    let out = draw(&board);
    let stacked: Vec<&str> =
        out.facts.iter().filter(|f| f.code == "sch.stacked_nets" && f.is_error()).map(|f| f.message.as_str()).collect();
    assert_eq!(stacked, ["J1: its symbol stacks pins 1 on VBUS, 2 on GND on one point, which KiCad joins into one net"]);
    let (_s, board) = common::stacked_pin_board();
    assert!(!draw(&board).facts.iter().any(|f| f.code == "sch.stacked_nets"), "one net stacked is one connection");
}

/// A library symbol that draws its own pin texts over one another (JLC's EasyEDA LMV321 in the node example: GND, V+
/// and OUT) is accepted as the part supplies it (the owner, 2026-11-01): a warning naming the library symbol and its
/// parts, never an error, and the sheet is still drawn clean.
#[test]
fn a_library_symbol_that_overprints_its_own_pin_texts_is_a_warning() {
    let (_s, board) = example("node");
    let out = draw(&board);
    let f = out
        .facts
        .iter()
        .find(|f| f.code == "sch.symbol_text" && f.message.contains("LMV321"))
        .unwrap_or_else(|| panic!("{:#?}", out.facts.iter().map(|f| &f.code).collect::<Vec<_>>()));
    assert_eq!(f.severity, pcbc_model::Severity::Warning, "{f:?}");
    assert!(out.facts.iter().filter(|f| f.code == "sch.symbol_text").all(|f| !f.is_error()));
    assert_eq!(errors(&out), Vec::<String>::new());
}

/// An L is a rescue, never a preference: on crowded boards whose every group a straight stub names (an RC filter off
/// each of 16 pins, a 40-pin header with one stage off each), no stub turns, so the bends change no sheet that was
/// already named. Tried inside a candidate (a series part's far node, a part apart), they would let candidates in that
/// were refused before and reshape such sheets (both boards drew turned stubs that way).
#[test]
fn a_turned_stub_names_only_what_no_straight_stub_can() {
    for (name, (_s, board)) in [("rc x1", common::rc_board(1)), ("header x1", common::header_rc_board(1))] {
        let out = draw(&board);
        assert_eq!(errors(&out), Vec::<String>::new(), "{name}");
        let turned: Vec<&str> = out.gen.lines().filter(|l| l.contains("turn=")).collect();
        assert!(turned.is_empty(), "{name}: {turned:?}");
    }
}
