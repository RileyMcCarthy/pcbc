//! A Pair's nets named for KiCad (direction §0.7, docs/rust-architecture.md §25): c3_usb's USB pair renamed DPLUS and
//! DMINUS (names KiCad does not read as a pair) prints DP and DN on the sheet, the board carries DP and DN, the sheet's
//! netlist and the board's schematic parity stay clean, and KiCad's findings name the design's nets again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (p, name) = (e.path(), e.file_name());
        if name == "layout" || name == "golden" {
            continue;
        }
        if p.is_dir() {
            copy(&p, &to.join(&name));
        } else {
            std::fs::copy(&p, to.join(&name)).unwrap();
        }
    }
}

/// c3_usb with its pair's nets renamed (every `.star` of the board's directory).
fn renamed(p: &str, n: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/c3_usb");
    let dir =
        std::env::temp_dir().join(format!("pcbc-pairs-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&root, &dir);
    for f in std::fs::read_dir(&dir).unwrap().flatten() {
        if f.path().extension().is_some_and(|e| e == "star") {
            let t = std::fs::read_to_string(f.path()).unwrap();
            std::fs::write(f.path(), t.replace("USB_DP", p).replace("USB_DN", n)).unwrap();
        }
    }
    dir.join("c3_usb.star")
}

fn sheet(board: &Path) -> (pcbc_stage::place::Loaded, pcbc_sch::Output) {
    let l = pcbc_stage::place::load(board);
    let p = l.sch.power.as_ref().unwrap();
    let out = pcbc_sch::draw(&pcbc_sch::Inputs {
        design: &l.design,
        core: &l.sch.core,
        power: [&p.ground, &p.supply, &p.flag],
        title: &l.title,
    });
    (l, out)
}

fn labels(out: &pcbc_sch::Output) -> std::collections::BTreeSet<String> {
    out.prims
        .iter()
        .filter_map(|p| if let pcbc_model::prim::Prim::Label(l) = p { Some(l.text.clone()) } else { None })
        .collect()
}

/// Names KiCad does not read as a pair print as ones it does, the board's names follow the sheet's, and names it
/// already reads as one are kept. Fails when the labels or the board's names keep the design's unpaired names.
#[test]
fn a_pairs_nets_print_kicad_pair_names() {
    let (l, out) = sheet(&renamed("DPLUS", "DMINUS"));
    let printed = labels(&out);
    assert!(printed.contains("DP") && printed.contains("DN") && !printed.contains("DPLUS"), "{printed:?}");
    let names = pcbc_sch::kicad_net_names(&out.prims, &l.design);
    assert_eq!((names["DPLUS"].as_str(), names["DMINUS"].as_str()), ("DP", "DN"));
    let (l, out) = sheet(&renamed("USB_DP", "USB_DN"));
    assert!(labels(&out).contains("USB_DP"));
    assert_eq!(pcbc_sch::kicad_net_names(&out.prims, &l.design)["USB_DP"], "USB_DP");
}

/// With KiCad: the sheet's netlist is the board's, the placed board's parity is clean with the KiCad names, and the
/// route stage's unconnected items name DPLUS, not DP.
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kicad_reads_the_pair_names_and_the_reports_name_the_design() {
    pcbc_ext::KicadCli::find_pinned().unwrap_or_else(|f| panic!("the slow tier needs the pinned kicad-cli: [{}] {}", f.code, f.message));
    let board = renamed("DPLUS", "DMINUS");
    let s = pcbc_stage::sch::run(&board, &pcbc_stage::sch::Options { kicad: true }, "0", "pairs");
    assert_eq!(
        s.kicad.netlist.as_deref(),
        Some("equal"),
        "{:#?}",
        s.facts.iter().filter(|f| f.code == "sch.netlist").collect::<Vec<_>>()
    );
    let p = pcbc_stage::place::run(&board, &pcbc_stage::place::Options { kicad: true }, "0", "pairs");
    assert_eq!(
        p.kicad.parity,
        Some(0),
        "{:#?}",
        p.facts.iter().filter(|f| f.code == "place.parity").collect::<Vec<_>>()
    );
    let pcb = std::fs::read_to_string(board.parent().unwrap().join("layout/c3_usb/placed/layout.kicad_pcb")).unwrap();
    assert!(pcb.contains("\"DP\"") && pcb.contains("\"DN\"") && !pcb.contains("DPLUS"));
    let r = pcbc_stage::copper::run(&board, &pcbc_stage::copper::Options { kicad: true }, "0", "pairs");
    let un: Vec<&pcbc_model::Fact> = r.facts.iter().filter(|f| f.code == "route.unconnected").collect();
    assert!(un.iter().any(|f| f.message.contains("[DPLUS]")), "{un:#?}");
    assert!(!un.iter().any(|f| f.message.contains("[DP]")), "{un:#?}");
}
