//! The h2h-2026-11 corpus under its physics files (docs/rust-architecture.md §25.14.1, §32.11.2): parity of each board
//! against its sheet, KiCad's own parity held to pcbc's (§32.7), V2 on each bound part's land, and the verdicts of
//! §25.8 against the known answers others measured (`tests/corpus/h2h-2026-11/known.json`).

mod common;

use pcbc_kicad::circuit::Circuit;
use pcbc_kicad::KicadBoard;
use pcbc_model::{Design, Fact};
use pcbc_verify::parity;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const ARMS: [&str; 6] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"];
/// The arms whose sheets name their nets by global labels and whose symbols carry their MPN and Footprint.
const GLOBAL: [&str; 4] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

/// The pinned KiCad's recorded export of a corpus sheet: an arm's (`buck/kicad-r1`) or a given one (`given/buck`).
fn circuit(sheet: &str) -> Circuit {
    let text = std::fs::read_to_string(common::root().join(format!("tests/fixtures/circuit/corpus/{}.net", sheet.replace('/', "-")))).unwrap();
    pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap())
}

/// A corpus physics file loaded on a sheet's circuit, checked and compiled, once.
fn loaded(physics: &str, sheet: &str) -> &'static Spec {
    static CACHE: OnceLock<std::sync::Mutex<BTreeMap<(String, String), &'static Spec>>> = OnceLock::new();
    let mut m = CACHE.get_or_init(Default::default).lock().unwrap();
    m.entry((physics.to_string(), sheet.to_string())).or_insert_with(|| Box::leak(Box::new(verify::load(&circuit(sheet), &root().join(physics)))))
}

fn design(physics: &str, sheet: &str) -> &'static Design {
    &loaded(physics, sheet).design
}

fn board(b: &str, arm: &str) -> KicadBoard {
    let text = std::fs::read_to_string(root().join(format!("{b}/{arm}/{b}.kicad_pcb"))).unwrap();
    pcbc_kicad::pcb::read(&text, &format!("{b}/{arm}/{b}.kicad_pcb")).unwrap()
}

/// The board of `b`/`arm` held to the sheet `sheet` under a physics file: parity and V2 on its land.
fn parity_on(physics: &str, sheet: &str, k: &KicadBoard) -> Vec<Fact> {
    let s = loaded(physics, sheet);
    let c = circuit(sheet);
    let bound = parity::bound(&c, &s.library);
    let mut f = parity::parity(&s.design, &c, &bound, k);
    f.extend(parity::land(&s.design, s.compiled.as_ref(), &bound, k));
    f
}

/// A corpus board held to its own sheet under a physics file.
fn parity_of(physics: &str, b: &str, arm: &str) -> Vec<Fact> {
    parity_on(physics, &format!("{b}/{arm}"), &board(b, arm))
}

fn codes(facts: &[Fact]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for f in facts {
        *m.entry(f.code.clone()).or_default() += 1;
    }
    m
}

/// The base physics file of a circuit, and the gate's on the h2h sheet.
fn base(b: &str) -> &'static str {
    if b == "buck" { "buck.physics.star" } else { "c3_usb.physics.star" }
}

/// V2 on the board's own land (`parity::land`): every c3_usb board's J1 is the h2h land; held to `given/c3_usb`'s sheet,
/// whose J1 is KiCad's land (the gate's physics, §32.12's gate-J1 pairing), its pads are not its entry's, so they are
/// held to what compile holds the proven land to. The three gaps under 0.15 mm are `tests/independent/padgap.py`'s
/// (its own reader, §28.2): 0.099976 mm (under the h2h profile's 0.10 mm mask dam, an error), 0.100179 mm and
/// 0.149848 mm; each pair names both pads. Held to its own sheet, J1 binds the h2h land, equal to the board's, and
/// nothing is judged again.
#[test]
fn land_gaps_h2h_j1() {
    for arm in ARMS {
        let s = loaded("c3_usb.gate.physics.star", "given/c3_usb");
        let c = circuit("given/c3_usb");
        let f = parity::land(&s.design, s.compiled.as_ref(), &parity::bound(&c, &s.library), &board("c3_usb", arm));
        let mut gaps: Vec<(f64, bool)> = f.iter().map(|x| (x.numbers["gap"].value, x.is_error())).collect();
        gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(gaps.len(), 3, "{arm}: {f:#?}");
        for ((g, _), want) in gaps.iter().zip([0.099976, 0.100179, 0.149848]) {
            assert!((g - want).abs() <= 1e-6, "{arm}: {gaps:?}");
        }
        assert!(gaps[0].1, "{arm}: under the dam is an error");
        assert!(f.iter().all(|x| x.code == "parity.pad_gap" && x.items.len() == 2 && x.places.len() == 2), "{arm}");
        if GLOBAL.contains(&arm) {
            let own = loaded("c3_usb.gate-h2h-land.physics.star", &format!("c3_usb/{arm}"));
            let c = circuit(&format!("c3_usb/{arm}"));
            assert!(parity::land(&own.design, own.compiled.as_ref(), &parity::bound(&c, &own.library), &board("c3_usb", arm)).is_empty(), "{arm}");
        }
    }
}

/// The land's mask dam is the gap less each pad's mask opening past its copper on the board, in KiCad's order (the
/// pad's own margin, else its footprint's, else the board's `pad_to_mask_clearance`): on c3_usb kicad-r1 held to
/// `given/c3_usb`, the J1 pair 0.149848 mm apart (a warning with no expansion) has a 0.149848 − 2 × 0.03 = 0.089848 mm
/// dam with the board's 0.03 mm, under the profile's 0.10 mm, an error; J1's own `(solder_mask_margin 0)` takes it back
/// to a warning.
#[test]
fn land_dam_reads_the_boards_mask_expansion() {
    let s = loaded("c3_usb.gate.physics.star", "given/c3_usb");
    let bound = parity::bound(&circuit("given/c3_usb"), &s.library);
    let text = std::fs::read_to_string(root().join("c3_usb/kicad-r1/c3_usb.kicad_pcb")).unwrap();
    let pair = |text: &str| -> Fact {
        let k = pcbc_kicad::pcb::read(text, "c3_usb.kicad_pcb").unwrap();
        let f = parity::land(&s.design, s.compiled.as_ref(), &bound, &k);
        f.into_iter().find(|x| (x.numbers["gap"].value - 0.149848).abs() <= 1e-6).unwrap()
    };
    let plain = pair(&text);
    assert_eq!(plain.severity, pcbc_model::Severity::Warning, "{plain:#?}");
    let board = text.replacen("(pad_to_mask_clearance 0)", "(pad_to_mask_clearance 0.03)", 1);
    assert_ne!(board, text);
    let wide = pair(&board);
    assert!(wide.is_error() && wide.message.contains("its mask dam 0.089848 mm (mask openings 0.03 and 0.03 mm past the copper on this board) is under the fab's 0.1 mm"), "{wide:#?}");
    let k = pcbc_kicad::pcb::read(&board, "c3_usb.kicad_pcb").unwrap();
    let j1 = k.footprints.iter().find(|f| f.reference == "J1").unwrap();
    let end = j1.loc.bytes.end - 1;
    assert_eq!(&board[end..=end], ")");
    let own = format!("{}\t(solder_mask_margin 0)\n\t{}", &board[..end], &board[end..]);
    let back = pair(&own);
    assert_eq!(back.severity, pcbc_model::Severity::Warning, "{back:#?}");
    // A pad's own margin comes before its footprint's: 0.03 mm on both pads of the pair, under J1's 0, is the error again.
    let k = pcbc_kicad::pcb::read(&own, "c3_usb.kicad_pcb").unwrap();
    let j1 = k.footprints.iter().find(|f| f.reference == "J1").unwrap();
    let mut ends: Vec<usize> = j1.pads.iter().filter(|p| back.items.contains(&format!("J1.{}", p.geom.number))).map(|p| p.loc.bytes.end - 1).collect();
    assert_eq!(ends.len(), 2, "{:?}", back.items);
    ends.sort_unstable();
    let mut padded = own.clone();
    for end in ends.into_iter().rev() {
        assert_eq!(&padded[end..=end], ")");
        padded.insert_str(end, " (solder_mask_margin 0.03)");
    }
    let mine = pair(&padded);
    assert!(mine.is_error() && mine.message.contains("its mask dam 0.089848 mm"), "{mine:#?}");
}

/// A pair section's impedance keeps the Pair's band, not only its target: on every global-label c3_usb board under the
/// gate's physics the impedance verdict's section measures keep 90 ohm ±15 % (76.5–103.5 ohm), so a section that moves
/// inside the band is no regression (§25.10).
#[test]
fn pair_sections_keep_their_band() {
    let mut sections = 0;
    for arm in GLOBAL {
        let copy = common::project_copy("c3_usb", arm);
        let v = pcbc_verify::verify(copy.path(), Some(&root().join("c3_usb.gate-h2h-land.physics.star")), common::no_kicad(), &common::cached_opts("c3_usb", arm));
        let z = v.verdicts.iter().find(|x| x.req == "Pair(USB_DP/USB_DN)" && x.property == pcbc_model::Property::Impedance).unwrap();
        for m in z.evidence.iter().filter(|m| m.name.starts_with("section ")) {
            let Some(pcbc_model::Keep::Within { lo, hi }) = m.keep else { panic!("{arm}: {m:?}") };
            assert!((lo - 76.5).abs() < 1e-9 && (hi - 103.5).abs() < 1e-9 && m.limit.unwrap().value == 90.0, "{arm}: {m:?}");
            sections += 1;
        }
    }
    assert!(sections >= 4, "{sections}");
}

/// The gate's physics holds no error of its own (§25.20 question 26, §32.17): on the circuit it is recorded against
/// (`given/`), verify's `ok` on a gate board is the board's to reach, so arms (iii) and (v) can finish. The h2h
/// variants keep the fault of the circuit or the land they reproduce, and nothing else: buck's EN pulled to 12 V
/// through R_EN alone, and the h2h J1's 0.099976 mm GND-VBUS gap.
#[test]
fn the_gate_physics_holds_no_error_of_its_own() {
    for (physics, sheet, want) in [
        ("buck.gate.physics.star", "given/buck", &[][..]),
        ("c3_usb.gate.physics.star", "given/c3_usb", &[][..]),
        ("buck.gate-h2h.physics.star", "buck/kicad-r1", &["part.rating_volts"][..]),
        ("c3_usb.gate-h2h-land.physics.star", "c3_usb/kicad-r1", &["part.mask_bridge", "part.pin_spacing", "part.pin_spacing_bound"][..]),
    ] {
        let s = loaded(physics, sheet);
        let errors: BTreeSet<&str> = s.facts.iter().filter(|f| f.is_error()).map(|f| f.code.as_str()).collect();
        assert_eq!(errors, want.iter().copied().collect::<BTreeSet<_>>(), "{physics}: {:#?}", s.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    }
}

/// The gate's c3_usb statements resolve on both J1 lands (§32.A.4): J1.A6, J1.A7 and J1.VBUS name pins of the h2h
/// land's symbol and of KiCad's, so the same statements give no resolution fact on the h2h sheet and on
/// `given/c3_usb`.
#[test]
fn c3_gate_requirements_resolve_on_both_j1_lands() {
    let resolution = ["spec.unknown_net", "spec.unknown_pad", "spec.unknown_part", "spec.ambiguous_pin", "spec.pad_net", "spec.auto_net", "spec.not_fitted"];
    for (physics, sheet) in [("c3_usb.gate-h2h-land.physics.star", "c3_usb/kicad-r1"), ("c3_usb.gate.physics.star", "given/c3_usb")] {
        let s = loaded(physics, sheet);
        let bad: Vec<&Fact> = s.facts.iter().filter(|f| resolution.contains(&f.code.as_str())).collect();
        assert!(bad.is_empty(), "{sheet}: {bad:#?}");
        let ids: BTreeSet<&str> = s.design.spec.iter().map(|r| r.id.as_str()).collect();
        assert!(ids.contains("Path(USB_DP:J1.A6>U3.I/O1>U1.27)") && ids.contains("Path(VBUS:J1.VBUS>U2.VIN)"), "{sheet}: {ids:?}");
        let j1 = s.design.instances.iter().find(|i| i.reference == "J1").unwrap();
        assert!(!j1.part.is_empty(), "{sheet}: J1 binds an entry");
    }
}

/// A Pair's sizing facts stop compile, not verify (§25.10): c3_usb's Pair writes no gap and no Plane() stands beside
/// either layer, so check and compile refuse to size it (`pair.no_gap`, `impedance.no_layer`, errors), and verify carries
/// both as warnings while V8 judges the pair's copper laid.
#[test]
fn a_pairs_sizing_facts_are_warnings_in_verify() {
    let physics = root().join("c3_usb.gate.physics.star");
    let c = circuit("given/c3_usb");
    let library = pcbc_lang::load_library(&root());
    let (d, checked) = pcbc_check::check_project(&c, &pcbc_lang::load_physics(&physics), &library);
    let compiled = pcbc_compile::compile(&d, &checked.verdicts, &checked.unresolved).unwrap();
    let at_compile: Vec<&Fact> = checked.facts.iter().chain(&compiled.facts).filter(|f| ["pair.no_gap", "impedance.no_layer"].contains(&f.code.as_str())).collect();
    assert!(at_compile.len() == 2 && at_compile.iter().all(|f| f.is_error()), "{at_compile:#?}");
    let s = loaded("c3_usb.gate.physics.star", "given/c3_usb");
    let in_verify: Vec<&Fact> = s.facts.iter().filter(|f| ["pair.no_gap", "impedance.no_layer"].contains(&f.code.as_str())).collect();
    assert!(in_verify.len() == 2 && in_verify.iter().all(|f| f.severity == pcbc_model::Severity::Warning), "{in_verify:#?}");
    let copy = common::project_copy("c3_usb", "limits-r2");
    let v = pcbc_verify::verify(copy.path(), Some(&root().join("c3_usb.gate-h2h-land.physics.star")), common::no_kicad(), &common::cached_opts("c3_usb", "limits-r2"));
    let z = v.verdicts.iter().find(|x| x.req == "Pair(USB_DP/USB_DN)" && x.property == pcbc_model::Property::Impedance).unwrap();
    assert_eq!(z.status, pcbc_model::Status::Fail, "{z:?}");
}

/// The six physics files load on the circuits they are recorded against with no error of their loading but the
/// `spec.gap`s the SPEC-as-written files state (each a value the SPEC leaves owed): every statement the SPEC writes is
/// one pcbc reads.
#[test]
fn the_corpus_physics_files_load() {
    for (physics, sheet) in [
        ("buck.physics.star", "buck/kicad-r1"),
        ("buck.gate-h2h.physics.star", "buck/kicad-r1"),
        ("buck.gate.physics.star", "given/buck"),
        ("c3_usb.physics.star", "c3_usb/kicad-r1"),
        ("c3_usb.gate-h2h-land.physics.star", "c3_usb/kicad-r1"),
        ("c3_usb.gate.physics.star", "given/c3_usb"),
    ] {
        let s = loaded(physics, sheet);
        assert!(!s.design.stopped && s.loaded.facts.iter().all(|f| !f.is_error() || f.code == "spec.gap"), "{physics}: {:#?}", s.loaded.facts);
    }
}

/// Every board equals its sheet (§32.7): on the 8 global-label boards no parity fact KiCad's parity also reports, so
/// none but the footprint-only ones (no footprint's path off its symbol either: KiCad's update wrote them); on the 4
/// pcbc arms, whose sheets carry no Footprint field and whose boards no path, KiCad's counts by kind (the recordings'
/// `sch_pcb`): the 12 and 19 Footprint fields, buck's 10 and c3_usb's 53 pad nets (25 `/NAME` against `NAME`, 28 pads
/// with no net KiCad's lone-pin nets name), the extra footprints (3, 2 on r1; 2, 1 on r2), and a path off its symbol on
/// every footprint of a part.
#[test]
fn h2h_boards_equal_their_sheets() {
    let sheet_codes = ["parity.part_missing", "parity.part_extra", "parity.board_only_attr", "parity.pad_net", "parity.pin_without_pad", "parity.footprint_field", "parity.value", "parity.attributes", "parity.field", "parity.duplicate_reference", "parity.footprint_path"];
    for b in common::BOARDS {
        for arm in ARMS {
            let f = codes(&parity_of(base(b), b, arm).into_iter().filter(|x| sheet_codes.contains(&x.code.as_str())).collect::<Vec<_>>());
            if GLOBAL.contains(&arm) {
                assert!(f.is_empty(), "{b}/{arm}: {f:?}");
                continue;
            }
            let parts = if b == "buck" { 12 } else { 19 };
            let extra = match (b, arm) {
                ("buck", "pcbc-r1") => 3,
                ("buck", _) => 2,
                ("c3_usb", "pcbc-r1") => 2,
                _ => 1,
            };
            let want: BTreeMap<String, usize> = [
                ("parity.footprint_field", parts),
                ("parity.footprint_path", parts),
                ("parity.pad_net", if b == "buck" { 10 } else { 53 }),
                ("parity.board_only_attr", extra),
            ]
            .into_iter()
            .map(|(k, n)| (k.to_string(), n))
            .collect();
            assert_eq!(f, want, "{b}/{arm}");
        }
    }
}

/// Every footprint of a bound part equals its entry's proven land, pad for pad, exactly: on the 8 global-label boards,
/// 12 parts on each buck board and 19 on each c3_usb board, 124 of 124 (§25.4, §32.3.3). The pcbc arms' parts bind no
/// entry, so no land is held there.
#[test]
fn h2h_footprints_equal_their_proven_parts() {
    let mut compared = 0;
    for b in common::BOARDS {
        for arm in ARMS {
            let s = loaded(base(b), &format!("{b}/{arm}"));
            let bound = parity::bound(&circuit(&format!("{b}/{arm}")), &s.library);
            compared += bound.len();
            assert_eq!(bound.len(), if arm.starts_with("pcbc") { 0 } else if b == "buck" { 12 } else { 19 }, "{b}/{arm}");
            let f = parity_of(base(b), b, arm);
            assert!(f.iter().all(|x| x.code != "parity.footprint"), "{b}/{arm}: {:#?}", f.iter().filter(|x| x.code == "parity.footprint").collect::<Vec<_>>());
        }
    }
    assert_eq!(compared, 124);
}

/// A board may set a pad's or a footprint's zone connection: listed, never judged. The corpus sets it on 42 pads and
/// 3 footprints (a census of `(zone_connect` inside footprints, §25.4).
#[test]
fn zone_connect_overrides_are_reported() {
    let (mut pads, mut fps) = (0, 0);
    for b in common::BOARDS {
        for arm in ARMS {
            for f in parity_of(base(b), b, arm).iter().filter(|f| f.code == "parity.pad_override" && f.items.iter().any(|i| i.starts_with("zone_connect "))) {
                assert_eq!(f.severity, pcbc_model::Severity::Note);
                if f.items[0].contains('.') {
                    pads += 1;
                } else {
                    fps += 1;
                }
            }
        }
    }
    assert_eq!((pads, fps), (42, 3));
}

/// The design of a sheet under the base physics with its Board's fab profile replaced by `jlcpcb_2l_1oz` (Dk 4.5),
/// loaded from pcbc's standard library.
fn under_jlcpcb(b: &str, arm: &str) -> Design {
    static JLC: OnceLock<pcbc_model::FabProfile> = OnceLock::new();
    let fab = JLC.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("pcbc-corpus-jlc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f.physics.star"), "load(\"@pcbc//fab/jlcpcb.star\", \"jlcpcb_2l_1oz\")\nBoard(fab = jlcpcb_2l_1oz)\n").unwrap();
        let p = pcbc_lang::load_physics(&dir.join("f.physics.star"));
        let _ = std::fs::remove_dir_all(&dir);
        p.board.expect("the profile").fab
    });
    let mut d = design(base(b), &format!("{b}/{arm}")).clone();
    d.board.as_mut().unwrap().fab = fab.clone();
    d
}

/// The nine boards with a stackup carry the SPEC's (Cu 0.035, core 1.53 at Dk 4.6): equal to the frozen profile, and
/// against `jlcpcb_2l_1oz` (Dk 4.5) a difference on each. buck kicad-r1, c3_usb kicad-r2 and limits-r1 write none.
#[test]
fn stackups_match_or_are_absent() {
    let absent = [("buck", "kicad-r1"), ("c3_usb", "kicad-r2"), ("c3_usb", "limits-r1")];
    let mut matched = 0;
    for b in common::BOARDS {
        for arm in ARMS {
            let k = board(b, arm);
            let sheet = format!("{b}/{arm}");
            let f = codes(&parity_on(base(b), &sheet, &k));
            let c = circuit(&sheet);
            let jlc = codes(&parity::parity(&under_jlcpcb(b, arm), &c, &BTreeMap::new(), &k));
            if absent.contains(&(b, arm)) {
                assert_eq!((f.get("parity.no_stackup"), f.get("parity.stackup")), (Some(&1), None), "{b}/{arm}");
            } else {
                assert_eq!((f.get("parity.no_stackup"), f.get("parity.stackup")), (None, None), "{b}/{arm}");
                assert_eq!(jlc.get("parity.stackup"), Some(&1), "{b}/{arm}: Dk 4.6 against 4.5");
                matched += 1;
            }
        }
    }
    assert_eq!(matched, 9);
}

/// buck limits-r1's script wrote the two solder masks' `epsilon_r` (3.8) with no material; KiCad writes `epsilon_r` only
/// for a layer with a material, so the pin's save of the board (`tests/fixtures/kicad11/buck-limits-r1.kicad_pcb`,
/// `record.py`) has none there. Parity compares the fab profile's stack, copper and dielectrics, with no solder mask in
/// it, so the mask's `epsilon_r` is no input: the board read with the two values and the pin's save of it, without
/// them, give the same parity facts against both profiles (§34.11.1 row N, item 4).
#[test]
fn a_solder_masks_epsilon_r_is_no_parity_input() {
    let name = "buck/limits-r1/buck.kicad_pcb";
    let text = std::fs::read_to_string(root().join(name)).unwrap();
    let saved = std::fs::read_to_string(root().join("../../fixtures/kicad11/buck-limits-r1.kicad_pcb")).unwrap();
    let (a, b) = (pcbc_kicad::pcb::read(&text, name).unwrap(), pcbc_kicad::pcb::read(&saved, name).unwrap());
    assert_eq!((a.version, b.version), (20260206, 20261031));
    let masks = |k: &KicadBoard| -> Vec<Option<String>> {
        k.stackup.as_ref().unwrap().layers.iter().filter(|l| l.kind.contains("Solder Mask")).map(|l| l.epsilon_r.map(|e| e.to_string())).collect()
    };
    assert_eq!((masks(&a), masks(&b)), (vec![Some("3.8".into()); 2], vec![None; 2]));
    let c = circuit("buck/limits-r1");
    for design in [design("buck.physics.star", "buck/limits-r1").clone(), under_jlcpcb("buck", "limits-r1")] {
        // The facts but for their lines, which the save moves.
        let said = |k: &KicadBoard| -> Vec<(String, String, Vec<String>)> {
            parity::parity(&design, &c, &BTreeMap::new(), k).into_iter().map(|f| (f.code, f.message, f.items)).collect()
        };
        let (x, y) = (said(&a), said(&b));
        assert!(!x.is_empty() && x == y, "{}", design.board.as_ref().unwrap().fab.name);
    }
}

/// The gate's buck circuit (`given/buck`) is the h2h circuit but for its EN divider (§32.5's measurement): against the
/// h2h record, EN gains R_EN_BOT.1, GND gains R_EN_BOT.2, R_EN_BOT is new, R_EN is 511k (0402WGF5113TCE) where the h2h
/// has 100k, and the connectors' Value is their MPN; nothing else differs.
#[test]
fn buck_gate_record_differs_from_h2h_by_r_en_bot() {
    let (h2h, given) = (pcbc_check::record::of(&circuit("buck/kicad-r1")), pcbc_check::record::of(&circuit("given/buck")));
    let nets: Vec<&String> = h2h.nets.keys().chain(given.nets.keys()).collect::<BTreeSet<_>>().into_iter().filter(|n| h2h.nets.get(*n) != given.nets.get(*n)).collect();
    assert_eq!(nets, ["EN", "GND"]);
    assert_eq!(given.nets["EN"].iter().filter(|p| !h2h.nets["EN"].contains(p)).collect::<Vec<_>>(), ["R_EN_BOT.1"]);
    assert_eq!(given.nets["GND"].iter().filter(|p| !h2h.nets["GND"].contains(p)).collect::<Vec<_>>(), ["R_EN_BOT.2"]);
    let parts: Vec<&String> = h2h.parts.keys().chain(given.parts.keys()).collect::<BTreeSet<_>>().into_iter().filter(|p| h2h.parts.get(*p) != given.parts.get(*p)).collect();
    assert_eq!(parts, ["J_IN", "J_OUT", "R_EN", "R_EN_BOT"]);
    assert!(!h2h.parts.contains_key("R_EN_BOT"));
    assert_eq!((given.parts["R_EN"].value.as_str(), given.parts["R_EN"].mpn.as_str()), ("511k", "0402WGF5113TCE"));
    assert_eq!(given.parts["J_IN"].value, given.parts["J_IN"].mpn, "the connector's Value is its MPN");
}

/// The c3_usb example's sheet (emitted at S0 with global labels) records the h2h circuit: its record equals the h2h
/// sheet's, net for net and part for part (§25.14.1).
#[test]
fn c3_usb_example_record_equals_h2h_record() {
    let text = std::fs::read_to_string(common::root().join("tests/fixtures/circuit/examples/c3_usb.net")).unwrap();
    let example = pcbc_check::record::of(&pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap()));
    let h2h = pcbc_check::record::of(&circuit("c3_usb/kicad-r1"));
    assert_eq!(h2h.parts.len(), 19);
    assert_eq!(example.nets, h2h.nets);
    assert_eq!(example.parts, h2h.parts);
}

/// `gate_physics_reproduces_the_corpus_expected_verdicts` (§32.11.2 item 10): on the 8 global-label boards the gate's
/// statements on the h2h sheet give the verdicts board.star's gate files gave (S0's before-fixture,
/// `tests/fixtures/before-physics/corpus.verify.fast.json`), status for status, but for `NetReq(X)`, which is `Rail(X)`
/// for the SPECs' power nets (VIN, 5V; VBUS, 3V3, stated here, never read from the files under test) and `Net(X)`
/// otherwise, and the Rails' tolerance verdicts, new and not checked (IR drop is not judged, §32.19 question 10). What
/// KiCad's DRC holds has no verdict now (§37.18): the fixture's clearances, separations and a Pair's or Bus's length
/// and a Bus's skew are left out of it, and a requirement left with none ends in its statement verdict instead.
#[test]
fn gate_physics_reproduces_the_corpus_expected_verdicts() {
    let drcs = |req: &str, property: &str| {
        matches!(property, "clearance" | "separation" | "creepage")
            || (property == "length" && (req.starts_with("Pair(") || req.starts_with("Bus(")))
            || (property == "skew" && req.starts_with("Bus("))
    };
    let before: Value = serde_json::from_str(&std::fs::read_to_string(common::root().join("tests/fixtures/before-physics/corpus.verify.fast.json")).unwrap()).unwrap();
    let rails = |b: &str| if b == "buck" { ["VIN", "5V"] } else { ["VBUS", "3V3"] };
    for (b, star, physics) in [("buck", "buck.gate-h2h.star", "buck.gate-h2h.physics.star"), ("c3_usb", "c3_usb.gate-h2h-land.star", "c3_usb.gate-h2h-land.physics.star")] {
        for arm in GLOBAL {
            let all: BTreeMap<(String, String), String> = before[format!("{b}/{arm}")][star]["verdicts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    let req = v[0].as_str().unwrap();
                    let req = match req.strip_prefix("NetReq(").and_then(|r| r.strip_suffix(')')) {
                        Some(net) if rails(b).contains(&net) => format!("Rail({net})"),
                        Some(net) => format!("Net({net})"),
                        None => req.to_string(),
                    };
                    ((req, v[1].as_str().unwrap().to_string()), v[2].as_str().unwrap().to_string())
                })
                .collect();
            let then: BTreeMap<(String, String), String> = all.iter().filter(|((r, p), _)| !drcs(r, p)).map(|(k, s)| (k.clone(), s.clone())).collect();
            let emptied: BTreeSet<&String> = all.keys().map(|(r, _)| r).filter(|r| !then.keys().any(|(t, _)| t == *r)).collect();
            let now: BTreeMap<(String, String), String> = answer_without_kicad(physics, b, arm)["verdicts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| ((v[0].as_str().unwrap().to_string(), v[1].as_str().unwrap().to_string()), v[2].as_str().unwrap().to_string()))
                .filter(|((r, p), s)| !(r.starts_with("Rail(") && p == "tolerance" && s == "not_checked"))
                .filter(|((r, p), s)| !(emptied.contains(r) && p == "statement" && s == "not_checked"))
                .collect();
            assert_eq!(now, then, "{b}/{arm}");
        }
    }
}

/// A footprint no symbol of the sheet draws, on no net and without board_only: the pcbc arms' fiducials on buck and
/// c3_usb (four boards); buck kicad-r1's sheet draws FID1–3 and H1–H4, and the limits boards set the attribute.
#[test]
fn a_board_only_footprint_without_symbol_or_attribute_is_an_error() {
    for b in common::BOARDS {
        for arm in ARMS {
            let f = parity_of(base(b), b, arm);
            let flagged: BTreeSet<&str> = f.iter().filter(|x| x.code == "parity.board_only_attr").map(|x| x.items[0].as_str()).collect();
            let only: BTreeSet<&str> = f.iter().filter(|x| x.code == "parity.board_only").map(|x| x.items[0].as_str()).collect();
            if arm.starts_with("pcbc") {
                assert!(!flagged.is_empty() && flagged == only, "{b}/{arm}: {flagged:?} of {only:?}");
                assert!(flagged.iter().all(|r| r.starts_with("FID")), "{flagged:?}");
            } else {
                assert!(flagged.is_empty(), "{b}/{arm}: {flagged:?}");
            }
        }
    }
}

// ---- The verdicts of §25.8 on the corpus, against the known answers others measured. ----

use pcbc_judge::Judge;
use pcbc_model::{Property, Status, Verdict};
use pcbc_verify::verify::{self, Spec};
use pcbc_verify::width::{self, Inputs};
use serde_json::Value;

/// A corpus physics file on the h2h sheet (kicad-r1's), the circuit every arm's board was drawn to: the measures below
/// are of the copper, held to known answers others measured on all twelve boards.
fn spec(name: &str) -> &'static Spec {
    let b = if name.starts_with("buck") { "buck" } else { "c3_usb" };
    loaded(name, &format!("{b}/kicad-r1"))
}

/// A board as the measures read it: a pcbc arm's sheet names its nets by root labels (`/SW`), so its board's nets are
/// read under the h2h sheet's names, the copper unchanged.
fn measured_board(b: &str, arm: &str) -> KicadBoard {
    let text = std::fs::read_to_string(root().join(format!("{b}/{arm}/{b}.kicad_pcb"))).unwrap();
    let text = if arm.starts_with("pcbc") { text.replace("(net \"/", "(net \"") } else { text };
    pcbc_kicad::pcb::read(&text, &format!("{b}/{arm}/{b}.kicad_pcb")).unwrap()
}

/// A board judged with its links inferred under a physics file, and its verdicts on the saved fills.
fn verdicts(spec_name: &str, b: &str, arm: &str) -> (Judge, KicadBoard, Vec<Verdict>, Vec<Fact>) {
    let s = spec(spec_name);
    let k = measured_board(b, arm);
    let (j, _) = verify::judged(&s.numbers, &k);
    let (v, f) = pcbc_verify::verdicts::judge(&s.design, &s.verdicts, &j, &k, &Default::default(), &pcbc_verify::verdicts::Fill::Saved);
    (j, k, v, f)
}

fn known() -> Vec<Value> {
    let text = std::fs::read_to_string(root().join("known.json")).unwrap();
    let doc: Value = serde_json::from_str(&text).unwrap();
    doc["entries"].as_array().unwrap().clone()
}

fn entries(prefix: &str) -> Vec<Value> {
    known().into_iter().filter(|e| e["quantity"].as_str().unwrap().starts_with(prefix)).collect()
}

/// Every known answer quotes its source: the JSON pointer names a string of verify-measures.json that holds the
/// quote, and the quote holds the value as printed (a transcription check).
#[test]
fn known_answers_quote_their_source() {
    let vm: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/h2h-2026-11/verify-measures.json")).unwrap()).unwrap();
    for e in known() {
        let src = vm.pointer(e["source"].as_str().unwrap()).and_then(Value::as_str).unwrap_or_else(|| panic!("{e}"));
        let quote = e["quote"].as_str().unwrap();
        assert!(src.contains(quote), "{e}");
    }
}

fn hop_of(j: &Judge, net: &str, name: &str) -> width::Hop {
    let hops: Vec<width::Hop> = j.numbers.paths.iter().enumerate().filter(|(_, p)| p.net == net).flat_map(|(i, _)| width::hops(&j.numbers, i)).collect();
    hops.into_iter().find(|h| h.name() == name).unwrap_or_else(|| panic!("no hop {name} on {net}"))
}

fn inputs<'a>(s: &'a Spec, j: &'a Judge, amps: f64, rise: f64, layers: &'a [width::Layer], board_mm: f64) -> Inputs<'a> {
    let fab = &s.design.board.as_ref().unwrap().fab;
    Inputs { j, layers, board_mm, standard: fab.width_standard, amps, rise, plating_mm: fab.limits.via_plating.value, reference: ["GND".to_string()].into() }
}

/// V3 (`span_h2h_buck_pad_centres`): the farthest two SW pad centres to 1 µm and the copper's extent, against the
/// re-measure; 6 mm passes the kicad and limits boards and fails the pcbc boards.
#[test]
fn span_h2h_buck_pad_centres() {
    for e in entries("V3 SW span") {
        let arm = e["arm"].as_str().unwrap();
        let (_, _, v, _) = verdicts("buck.gate-h2h.physics.star", "buck", arm);
        let span = v.iter().find(|x| x.property == Property::Span).unwrap();
        let got = span.evidence[0].measured.as_ref().unwrap().value;
        assert!((got - e["value"].as_f64().unwrap()).abs() <= e["tolerance"].as_f64().unwrap(), "{arm}: {got}");
        let want = if arm.starts_with("pcbc") { Status::Fail } else { Status::Pass };
        assert_eq!(span.status, want, "{arm}");
        let extent = known().into_iter().find(|x| x["arm"] == arm && x["quantity"].as_str().unwrap().starts_with("V3 SW copper extent")).unwrap();
        let got = span.evidence[1].measured.as_ref().unwrap().value;
        assert!((got - extent["value"].as_f64().unwrap()).abs() <= extent["tolerance"].as_f64().unwrap(), "{arm} extent {got}");
    }
}

/// V4 (`width_h2h_buck_bottleneck`): each hop's narrowest track on its widest route equals the re-measure's "trk"
/// exactly, and the raster reads the re-measure's own raster to ±0.02 mm.
#[test]
fn width_h2h_buck_bottleneck() {
    let s = spec("buck.gate-h2h.physics.star");
    let (layers, board_mm) = width::layers(&s.design.board.as_ref().unwrap().fab);
    for e in entries("V4 ") {
        let (arm, net, hop) = (e["arm"].as_str().unwrap(), e["net"].as_str().unwrap(), e["hop"].as_str().unwrap());
        let (j, _, _, _) = verdicts("buck.gate-h2h.physics.star", "buck", arm);
        let h = hop_of(&j, net, hop);
        let amps = if net == "VIN" { 1.36 } else { 2.0 };
        let inp = inputs(s, &j, amps, 10.0, &layers, board_mm);
        let want = e["value"].as_f64().unwrap();
        if e["quantity"].as_str().unwrap().contains("raster") {
            let u: Vec<usize> = j.scene.by_net[net].iter().copied().filter(|i| j.scene.item(*i).is_some_and(|x| x.links.iter().any(|l| h.links.contains(l)) && !matches!(x.what, pcbc_judge::scene::What::Pad(_)))).collect();
            let ids = |pads: &[String]| -> Vec<usize> { pads.iter().flat_map(|p| j.scene.pad_item[p].clone()).collect() };
            let (r, ends) = width::paint(&inp, &u, &ids(&h.from), &ids(&h.to));
            let w: Vec<Vec<f64>> = (0..layers.len()).map(|l| r.widths(l)).collect();
            let got = r.widest(&w, &ends).unwrap() / 1e6;
            assert!((got - want).abs() <= e["tolerance"].as_f64().unwrap(), "{arm} {hop} raster {got} against {want}");
        } else {
            let got = width::hop_width(&inp, net, &h).narrowest.map(|w| w as f64 / 1e6);
            assert_eq!(got, Some(want), "{arm} {hop}");
        }
    }
}

/// The IPC widths of §25.8's table, to 0.1 µm: IPC-2221B eq. 6-2 (k 0.048, 35 µm, external), IPC-2152 (the Hunter
/// fit × the board modifier at 1.6 mm × the plane modifier at 1.53 mm, and with no plane), and which governs under
/// Max (the larger).
#[test]
fn ipc_width_vectors() {
    let s = spec("buck.gate-h2h.physics.star");
    let (layers, board_mm) = width::layers(&s.design.board.as_ref().unwrap().fab);
    assert_eq!(layers.len(), 2);
    assert!((board_mm - 1.6).abs() < 1e-12, "{board_mm}");
    let rows = [
        (2.0, 10.0, 0.7814, 0.6462, 1.0896),
        (2.0, 20.0, 0.5131, 0.3589, 0.6051),
        (1.36, 10.0, 0.4591, 0.3207, 0.5408),
        (1.36, 20.0, 0.3014, 0.1814, 0.3059),
        (0.5, 10.0, 0.1155, 0.0521, 0.0878),
    ];
    for (a, rise, w2221, plane, bare) in rows {
        let with = width::need(pcbc_model::WidthStandard::Max, a, rise, &layers[0], board_mm, Some(1.53));
        let without = width::need(pcbc_model::WidthStandard::Max, a, rise, &layers[0], board_mm, None);
        for (got, want) in [(with.ipc2221, w2221), (with.ipc2152, plane), (without.ipc2152, bare)] {
            assert!((got - want).abs() <= 0.5e-4, "{a} A {rise} °C: {got} against {want}");
        }
        assert_eq!(with.mm, with.ipc2221.max(with.ipc2152));
    }
}

/// A rounding never favours the design (§25.20 question 5): buck pcbc-r2's 0.781 mm tracks fail the unrounded
/// 0.781437 mm by 0.437 µm, and compile publishes its widths rounded up to the micrometre (the spec declares no plane,
/// so compile's F.Cu width is IPC-2152's bare 1.089579 mm, published as 1.09).
#[test]
fn width_rounding_is_never_in_the_designs_favour() {
    let (_, _, v, _) = verdicts("buck.gate-h2h.physics.star", "buck", "pcbc-r2");
    let five = v.iter().find(|x| x.req == "Path(5V:L1.2>C_OUT1.1>J_OUT.1)" && x.property == Property::Current).unwrap();
    assert_eq!(five.status, Status::Fail, "{five:#?}");
    let s = spec("buck.gate-h2h.physics.star");
    let c = s.compiled.as_ref().unwrap();
    // Every current width compile derived, by its formula: each is the unrounded width rounded up to the micrometre.
    fn widths(v: &Value, out: &mut Vec<f64>) {
        match v {
            Value::Object(m) => {
                if m.get("formula").and_then(Value::as_str).is_some_and(|f| f.contains("IPC-2221B eq. 6-2 and IPC-2152")) {
                    out.push(m["value"].as_f64().unwrap());
                }
                m.values().for_each(|x| widths(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| widths(x, out)),
            _ => {}
        }
    }
    let mut got = Vec::new();
    widths(&serde_json::to_value(c).unwrap(), &mut got);
    assert!(got.contains(&1.09), "{got:?}");
    assert!(got.iter().all(|w| (w * 1e3).fract().abs() < 1e-9), "{got:?}");
}

/// V5 (`vias_h2h_kicad_r2_sw_two_per_change`): buck kicad-r2's SW goes F→B→F through two 0.3 mm vias at each change,
/// so its cut is 2: 1.353 A at 10 °C and 1.835 A at 20 °C, both short of 2 A. No other board's current must change layer.
#[test]
fn vias_h2h_kicad_r2_sw_two_per_change() {
    let s = spec("buck.gate-h2h.physics.star");
    let (layers, board_mm) = width::layers(&s.design.board.as_ref().unwrap().fab);
    for arm in ARMS {
        let (j, _, _, _) = verdicts("buck.gate-h2h.physics.star", "buck", arm);
        for (net, hop) in [("SW", "U1.2->L1.1"), ("5V", "L1.2->C_OUT1.1"), ("5V", "C_OUT1.1->J_OUT.1"), ("VIN", "J_IN.1->C_IN2.1"), ("VIN", "C_IN2.1->C_IN1.1"), ("VIN", "C_IN1.1->U1.3")] {
            let h = hop_of(&j, net, hop);
            for rise in [10.0, 20.0] {
                let amps = if net == "VIN" { 1.36 } else { 2.0 };
                let got = width::hop_width(&inputs(s, &j, amps, rise, &layers, board_mm), net, &h).vias;
                if arm == "kicad-r2" && net == "SW" {
                    let c = got.unwrap_or_else(|| panic!("{arm} {hop}"));
                    assert_eq!((c.cut, c.raster_cut, c.drill, c.call), (2, Some(2), 300_000, pcbc_verify::decide::Call::Fail));
                    let total = c.cut as f64 * c.amps_each;
                    let want = if rise == 10.0 { 1.353 } else { 1.835 };
                    assert!((total - want).abs() < 1e-3, "{total}");
                } else {
                    assert!(got.is_none(), "{arm} {hop}: {got:?}");
                }
            }
        }
    }
}

/// V6 (`order_h2h_buck_bypasses`): each bypass the raster's order check found, on the same net and past the same
/// pad, stated on the Path's topology verdict with how far it reaches past the pad (to ±0.02 mm), and none elsewhere.
/// The raster cuts the station pad out and reads the width of the strip of copper still joining the stations; that
/// strip is the copper lying beyond the pad's edge, so its width across the edge is how far the copper reaches past
/// the pad, which is the inference's depth.
#[test]
fn order_h2h_buck_bypasses() {
    let bypasses = entries("V6 ");
    for arm in ARMS {
        let (_, _, v, _) = verdicts("buck.gate-h2h.physics.star", "buck", arm);
        let mut got: Vec<(String, String, f64)> = Vec::new();
        for x in v.iter().filter(|x| x.property == Property::Topology) {
            let net = x.req.trim_start_matches("Path(").split(':').next().unwrap().to_string();
            for m in x.evidence.iter().filter(|m| m.name.starts_with("a bypass past ")) {
                let pad = m.name.trim_start_matches("a bypass past ").split(':').next().unwrap().to_string();
                got.push((net.clone(), pad, m.measured.as_ref().unwrap().value));
            }
        }
        got.sort_by(|a, b| a.partial_cmp(b).unwrap());
        got.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        let want: Vec<&Value> = bypasses.iter().filter(|e| e["arm"] == arm && e["pad"].is_string()).collect();
        assert_eq!(got.len(), want.len(), "{arm}: {got:?}");
        for e in want {
            let g = got.iter().find(|g| g.0 == e["net"].as_str().unwrap() && g.1 == e["pad"].as_str().unwrap()).unwrap_or_else(|| panic!("{arm}: {e}"));
            assert!((g.2 - e["value"].as_f64().unwrap()).abs() <= e["tolerance"].as_f64().unwrap(), "{arm}: {g:?} against {e}");
        }
    }
}

/// V6 (`kelvin_h2h_buck`): the feedback divider's top leaves 5V inside C_OUT1.1's pad on all six boards.
#[test]
fn kelvin_h2h_buck() {
    for arm in ARMS {
        let (_, _, v, _) = verdicts("buck.gate-h2h.physics.star", "buck", arm);
        let k = v.iter().find(|x| x.req == "Path(5V:C_OUT1.1>R_FB_TOP.1)").unwrap();
        assert_eq!(k.status, Status::Pass, "{arm}: {}", k.reason);
    }
}

/// V6 (`feed_order_h2h_c3`): on every c3_usb board each USB member reaches U3 before the module: no copper of either
/// member's links bypasses U3's station pad, and no station is out of order.
#[test]
fn feed_order_h2h_c3() {
    for arm in ARMS {
        let (j, _, _, _) = verdicts("c3_usb.physics.star", "c3_usb", arm);
        for net in ["USB_DP", "USB_DN"] {
            let r = &j.nets[net];
            assert!(r.shared.iter().all(|s| s.bypass.is_none()), "{arm} {net}: {:?}", r.shared);
            assert!(r.facts.iter().all(|f| f.code != "judge.order" && f.code != "judge.open"), "{arm} {net}");
        }
    }
}

/// V6 on c3_usb under the base spec: the topology verdict is one property, so it fails on any rule its links break,
/// not on station order alone (order holds on all six, `feed_order_h2h_c3`):
/// - USB_DP fails on kicad-r1, kicad-r2 and limits-r1, and USB_DN on kicad-r1, limits-r2, pcbc-r1 and pcbc-r2, each by
///   a stub to the B-row contact (J1.B6, J1.B7) leaving the J1.A6 or J1.A7 link outside its station pad: the SPEC
///   names J1.A6 and J1.A7 only, so the B-row pad is the "third pad" its own comment calls a stub, off-path copper
///   meeting the link (§25.6 D);
/// - VBUS fails by its tee where §25.6 measures one past the 4.8 mm span (kicad-r1 6.293 mm, kicad-r2 5.973 mm,
///   limits-r1 4.943 mm) or none (pcbc-r2), and on limits-r2, whose tee point holds, by C_VBUS_HF.1 met off its pads
///   (the rule (d) row of §25.8.1); it passes on pcbc-r1;
/// - 3V3 fails on the four kicad and limits boards by a decoupling capacitor's pad met off the link's pads (the rule
///   (d) row), and passes on the pcbc boards.
#[test]
fn topology_h2h_c3() {
    use pcbc_judge::scene::What;
    let want: [(&str, [bool; 6], &[&str]); 4] = [
        ("Path(USB_DP:J1.A6>U3.1>U1.27)", [false, false, false, true, true, true], &[]),
        ("Path(USB_DN:J1.A7>U3.3>U1.26)", [false, true, true, false, false, false], &[]),
        ("Path(VBUS:J1.VBUS>U2.VIN)", [false, false, false, false, true, false], &["6.293361 mm from J1.B4A9", "5.973181 mm from J1.B4A9", "4.942914 mm from J1.B4A9", "meets C_VBUS_HF.1 (copper of no link)", "", "no tee point of J1.VBUS"]),
        ("Path(3V3:U2.VOUT>U1.3V3)", [false, false, false, false, true, true], &["meets C_3V3_HF.1 (copper of no link)", "meets C_MCU.1 (copper of no link)", "meets C_3V3_HF.1 (copper of no link)", "C_MCU_HF.1 (copper of no link) meets"]),
    ];
    for (k, arm) in ARMS.iter().enumerate() {
        let (j, _, v, _) = verdicts("c3_usb.physics.star", "c3_usb", arm);
        for (req, pass, reason) in &want {
            let t = v.iter().find(|x| x.req == *req && x.property == Property::Topology).unwrap();
            assert_eq!(t.status, if pass[k] { Status::Pass } else { Status::Fail }, "{arm} {req}: {}", t.reason);
            if pass[k] {
                continue;
            }
            if let Some(r) = reason.get(k) {
                assert!(t.reason.contains(r), "{arm} {req}: {}", t.reason);
                continue;
            }
            // A USB member: the copper of no link the reason names is a stub reaching the member's B-row contact.
            let (net, b_row) = if req.contains("USB_DP") { ("USB_DP", "J1.B6") } else { ("USB_DN", "J1.B7") };
            let ids = &j.scene.by_net[net];
            let named = t.reason.split(" (copper of no link)").next().unwrap().rsplit(" meets ").next().unwrap();
            let start = *ids.iter().find(|i| j.scene.name(**i) == named).unwrap_or_else(|| panic!("{arm} {req}: {named}"));
            let free = |i: usize| j.scene.item(i).is_some_and(|x| x.links.is_empty() && x.is_copper_decision());
            let mut stub = vec![start];
            let mut reaches = false;
            let mut k2 = 0;
            while k2 < stub.len() {
                let a = j.scene.item(stub[k2]).unwrap();
                k2 += 1;
                for &o in ids {
                    let b = j.scene.item(o).unwrap();
                    if a.layers & b.layers == 0 || !a.touches(b) {
                        continue;
                    }
                    if matches!(b.what, What::Pad(_)) && j.scene.name(o) == b_row {
                        reaches = true;
                    } else if free(o) && !stub.contains(&o) {
                        stub.push(o);
                    }
                }
            }
            assert!(reaches, "{arm} {req}: {named} reaches no {b_row}");
        }
    }
}

/// What verify without KiCad says of a board under a spec, as the expected file holds it: each verdict's (requirement,
/// property, status), and each fact code with its count.
fn answer_without_kicad(physics: &str, b: &str, arm: &str) -> Value {
    let copy = common::project_copy(b, arm);
    let v = pcbc_verify::verify(copy.path(), Some(&root().join(physics)), common::no_kicad(), &common::cached_opts(b, arm));
    let verdicts: Vec<Value> = v.verdicts.iter().map(|x| serde_json::json!([x.req, x.property, x.status])).collect();
    serde_json::json!({ "verdicts": verdicts, "facts": codes(&v.facts) })
}

/// `expected_verdicts_without_kicad`: each corpus board's verdicts and fact counts without KiCad under each of its
/// circuit's three physics files equal its `expected.verify.json`, keyed by physics file and reviewed as a diff
/// (§32.11.2). `PCBC_EXPECT=1` writes the files (the explicit update switch).
#[test]
fn expected_verdicts_without_kicad() {
    let specs: [(&str, &[&str]); 2] = [
        ("buck", &["buck.physics.star", "buck.gate.physics.star", "buck.gate-h2h.physics.star"]),
        ("c3_usb", &["c3_usb.physics.star", "c3_usb.gate.physics.star", "c3_usb.gate-h2h-land.physics.star"]),
    ];
    for (b, names) in specs {
        for arm in ARMS {
            let got: serde_json::Map<String, Value> = names.iter().map(|s| (s.to_string(), answer_without_kicad(s, b, arm))).collect();
            let got = Value::Object(got);
            let path = root().join(format!("{b}/{arm}/expected.verify.json"));
            if std::env::var("PCBC_EXPECT").as_deref() == Ok("1") {
                std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
                continue;
            }
            let want: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(got, want, "{b}/{arm}");
        }
    }
}

fn hot_loop(arm: &str) -> pcbc_physics::loop_measure::LoopMeasure {
    let s = spec("buck.gate-h2h.physics.star");
    let k = measured_board("buck", arm);
    let (j, _) = verify::judged(&s.numbers, &k);
    let req = s.design.spec.iter().find(|r| r.id.starts_with("Loop")).unwrap();
    let pcbc_model::Subject::Loop { pads } = &req.subject else { unreachable!("a Loop") };
    pcbc_verify::loops::measure(&s.design, &j, &k, &req.id, pads).unwrap()
}

/// V7 (`loop_h2h_buck_area_and_rank`): the input hot loop on the six buck boards. Where both legs run straight between
/// the four pad centres (buck kicad-r1, limits-r1, limits-r2) the area is the re-measure's 4-pad-centre quad to 0.01 mm²,
/// an independent computation of the same definition; elsewhere the re-measure's geodesic area is another definition
/// and is the agreement table of §27. The nH rank equals the area rank; the pcbc boards' loops are at least 1.5x each
/// kicad and limits board's, in area and in nH; buck kicad-r2's number is withheld by the 5 % screen (its SW island on
/// B.Cu slots the GND plane under the loop), its area still reported.
#[test]
fn loop_h2h_buck_area_and_rank() {
    let m: BTreeMap<&str, _> = ARMS.iter().map(|a| (*a, hot_loop(a))).collect();
    for e in entries("V7 input hot loop: 4-pad-centre quad") {
        let a = m[e["arm"].as_str().unwrap()].area_mm2.unwrap();
        assert!((a - e["value"].as_f64().unwrap()).abs() <= e["tolerance"].as_f64().unwrap(), "{e}: {a}");
    }
    let r2 = &m["kicad-r2"];
    assert!(r2.nh.is_none() && r2.displaced.is_some_and(|d| d > pcbc_physics::loop_measure::DISPLACED_MAX) && r2.area_mm2.is_some(), "{r2:?}");
    let mut by_nh: Vec<(&str, f64, f64)> = m.iter().filter_map(|(a, x)| x.nh.map(|n| (*a, n, x.area_mm2.unwrap()))).collect();
    assert_eq!(by_nh.len(), 5);
    by_nh.sort_by(|x, y| x.1.total_cmp(&y.1));
    assert!(by_nh.windows(2).all(|w| w[0].2 < w[1].2), "the nH rank is the area rank: {by_nh:?}");
    for p in ["pcbc-r1", "pcbc-r2"] {
        for o in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"] {
            assert!(m[p].area_mm2.unwrap() >= 1.5 * m[o].area_mm2.unwrap(), "{p} against {o}");
            if let Some(n) = m[o].nh {
                assert!(m[p].nh.unwrap() >= 1.5 * n, "{p} against {o}");
            }
        }
    }
}

/// `tests/independent/under.py` on each buck board (U1, half extents 1.45 x 0.8 mm, nets SW and GND): the SW centre line
/// under the body less U1's pads, and the GND centre line under it, which on the pcbc boards is the hot loop's return
/// (its route), mm. buck kicad-r2's 0.254 mm GND stub under the body is not on the loop.
const KNOWN_UNDER: [(&str, f64, f64); 6] = [
    ("kicad-r1", 1.814000, 0.0),
    ("kicad-r2", 0.0, 0.0),
    ("limits-r1", 1.829685, 0.0),
    ("limits-r2", 1.888264, 0.0),
    ("pcbc-r1", 0.0, 2.967553),
    ("pcbc-r2", 0.0, 2.926132),
];

/// V9 (`under_h2h_buck`): TI's rule under the TPS54202 on the six buck boards, against the independent parser to 1 µm.
/// The SW centre line under U1's body less its pads, and the input hot loop's route under it; the rule fails where
/// either is more than none: F P F F F F (§25.8.1).
#[test]
fn under_h2h_buck() {
    let s = spec("buck.gate-h2h.physics.star");
    let req = s.design.spec.iter().find(|r| r.id.starts_with("Under")).unwrap();
    for (arm, sw, route) in KNOWN_UNDER {
        let k = measured_board("buck", arm);
        let (j, _) = verify::judged(&s.numbers, &k);
        let loops = pcbc_verify::loops::Loops::new(&s.design, &j, &k);
        let m = pcbc_verify::under::measure(&s.design, &j, &k, &loops, "U1", &req.body);
        let got_sw: f64 = m.tracks.iter().filter(|t| t.0 == "SW").map(|t| t.2 / 1e6).sum();
        assert!((got_sw - sw).abs() <= 1e-6, "{arm} SW: {got_sw}");
        assert_eq!(m.routes.len(), 1, "{arm}");
        assert!((m.routes[0].1 / 1e6 - route).abs() <= 1e-6, "{arm} route: {}", m.routes[0].1);
        assert!(m.vias.is_empty() && m.fills.is_empty() && m.missing.is_empty(), "{arm}: {m:?}");
        assert_eq!(m.clear(), arm == "kicad-r2", "{arm}");
    }
}

/// V9 on the antenna area with no `nets=`: copper of any net, or of none, under it fails the rule. c3_usb kicad-r1 is
/// clear (§25.8.1: P). Move R_EN onto (112.5, 82.7), inside the area (U1 stands at (112.5, 91) unturned, the area
/// y = 80 to 85.4 and x = 105.9 to 119.1 on the board), and both its pads lie under it; a track on no net across the
/// area, (108, 83.5) to (110, 83.5) on B.Cu, runs 2 mm under it. Mutations: a part's pads not measured; copper on no
/// net skipped.
#[test]
fn under_sees_every_copper_in_the_antenna_area() {
    let s = spec("c3_usb.gate-h2h-land.physics.star");
    let req = s.design.spec.iter().find(|r| r.id.starts_with("Under")).unwrap();
    let measure = |k: &KicadBoard| {
        let (j, _) = verify::judged(&s.numbers, k);
        let loops = pcbc_verify::loops::Loops::new(&s.design, &j, k);
        pcbc_verify::under::measure(&s.design, &j, k, &loops, "U1", &req.body)
    };
    assert!(measure(&measured_board("c3_usb", "kicad-r1")).clear());
    let path = "c3_usb/kicad-r1/c3_usb.kicad_pcb";
    let text = std::fs::read_to_string(root().join(path)).unwrap();
    assert_eq!(text.matches("(at 104.9 92.6)").count(), 1, "R_EN's placement, once");
    let mut k = pcbc_kicad::pcb::read(&text.replace("(at 104.9 92.6)", "(at 112.5 82.7)"), path).unwrap();
    let mut t = k.tracks[0].clone();
    (t.start, t.end, t.mid, t.layer, t.net) = ((108_000_000, 83_500_000), (110_000_000, 83_500_000), None, "B.Cu".into(), None);
    k.tracks.push(t);
    let m = measure(&k);
    let pads: Vec<&str> = m.copper.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(pads, ["R_EN.1", "R_EN.2"], "{m:?}");
    assert_eq!(m.tracks.len(), 1, "{m:?}");
    assert_eq!((m.tracks[0].0.as_str(), m.tracks[0].1.as_str()), ("no net", "B.Cu"));
    assert!((m.tracks[0].2 - 2e6).abs() < 1.0, "{m:?}");
    assert!(!m.clear());
}

/// V8's impedance without `uncoupled_mm=`: the length not surely in the band has no budget, so the verdict is not
/// checked on check's `pair.no_uncoupled`, never failed against 0 mm (c3_usb kicad-r1 under the gate, its budget
/// taken away).
#[test]
fn a_pairs_impedance_without_an_uncoupled_budget_is_not_checked() {
    let s = spec("c3_usb.gate-h2h-land.physics.star");
    let mut design = s.design.clone();
    let pair = design.spec.iter_mut().find(|r| r.id == "Pair(USB_DP/USB_DN)").unwrap();
    let pcbc_model::ReqBody::Pair { uncoupled_mm, .. } = &mut pair.body else { unreachable!("a Pair") };
    *uncoupled_mm = None;
    let k = measured_board("c3_usb", "kicad-r1");
    let (j, _) = verify::judged(&s.numbers, &k);
    let (v, _) = pcbc_verify::verdicts::judge(&design, &s.verdicts, &j, &k, &Default::default(), &pcbc_verify::verdicts::Fill::Saved);
    let x = v.iter().find(|x| x.req == "Pair(USB_DP/USB_DN)" && x.property == Property::Impedance).unwrap();
    assert_eq!(x.status, Status::NotChecked, "{}", x.reason);
    assert!(x.reason.starts_with("not judged: [pair.no_uncoupled]"), "{}", x.reason);
}

/// V10 (`hygiene_h2h`): the corpus's hygiene against §25.8.1's rows (the prototype's independent parser, `hyg.py`):
/// footprints off the 0.05 mm grid; fiducials, their count and the least centre-to-edge distance (to 0.005 mm, printed
/// to two decimals). Under the strict reading of §25.20 question 13 every board fails the fiducial rule: none has three
/// whose mask opening's edge stands 3.35 mm in.
#[test]
fn hygiene_h2h() {
    type Row = (&'static str, &'static str, usize, usize, Option<f64>);
    let rows: [Row; 12] = [
        ("buck", "kicad-r1", 3, 3, Some(3.5)),
        ("buck", "kicad-r2", 4, 0, None),
        ("buck", "limits-r1", 2, 3, Some(3.35)),
        ("buck", "limits-r2", 5, 3, Some(3.4)),
        ("buck", "pcbc-r1", 0, 3, Some(4.0)),
        ("buck", "pcbc-r2", 0, 2, None),
        ("c3_usb", "kicad-r1", 11, 0, None),
        ("c3_usb", "kicad-r2", 8, 0, None),
        ("c3_usb", "limits-r1", 6, 2, None),
        ("c3_usb", "limits-r2", 4, 3, Some(3.5)),
        ("c3_usb", "pcbc-r1", 0, 2, None),
        ("c3_usb", "pcbc-r2", 0, 1, None),
    ];
    for (b, arm, grid, fids, least) in rows {
        let s = spec(if b == "buck" { "buck.gate-h2h.physics.star" } else { "c3_usb.gate-h2h-land.physics.star" });
        let k = measured_board(b, arm);
        let (j, _) = verify::judged(&s.numbers, &k);
        let facts = pcbc_verify::hygiene::facts(&s.design, &j, &k);
        assert_eq!(facts.iter().filter(|f| f.code == "hygiene.grid").count(), grid, "{b} {arm}: {facts:#?}");
        let found: Vec<_> = k.footprints.iter().filter(|f| pcbc_verify::hygiene::is_fiducial(f)).collect();
        assert_eq!(found.len(), fids, "{b} {arm}");
        if let Some(l) = least {
            let d = found.iter().filter_map(|f| pcbc_verify::hygiene::edge_distance(&j, f.pads[0].board_at)).fold(f64::INFINITY, f64::min);
            assert!((d - l).abs() <= 0.005, "{b} {arm}: {d}");
        }
        assert!(facts.iter().any(|f| f.code == "hygiene.fiducial"), "{b} {arm}");
    }
}

/// V8 (`pair_h2h`): the USB pair on the six c3_usb boards under the gate on the h2h land.
/// - Every board runs more than its 2 mm outside any section (its breakouts at J1, U3 and U1, its turns, its stubs to
///   the B-row contacts and the copper between each ESD station's two pads), so the impedance and uncoupled verdicts
///   fail on all six. The larger member's copper outside every section, stubs counted, is this code's own, pinned as a
///   regression: 8.226, 7.893, 8.496, 7.641, 8.563 and 8.466 mm.
/// - Legs surely apart are no section. kicad-r2's two runs at 0.3/0.3 mm 1.6 mm apart with nothing beside them are
///   sections whose coupling is not known (a third, between the pads of each ESD station, is the stations' own copper
///   and no Path's): by hand from the formulas (verify-design's zz.py, t = 0) Zo/Z0 is about
///   0.85 there, so × 1.05 it is not surely within 15 % and × 0.95 not surely past it. limits-r1's legs 12.01 mm apart
///   are of unequal widths (0.4/0.2), whose coupling no formula here states: not known either, never coupled.
/// - limits-r2's longest derived run (4.1 mm at 0.37/0.13 mm with side ground at 0.2 mm; its 6.9 mm run has 16.7 %
///   of its return off the plane and is not derived) is in the band by coupled CPWG ([87.6, 99.5]
///   ohm against 76.5-103.5); kicad-r2's 4.06 mm run at 0.3/0.15 mm, its side ground between 0.2 and 0.35 mm,
///   straddles it ([97.8, 110.9]); the pcbc boards' 0.127/0.155 mm runs, ground beside them past the rows' widest, are
///   refused (no row holds a 0.127 mm strip beside side ground).
#[test]
fn pair_h2h() {
    let s = spec("c3_usb.gate-h2h-land.physics.star");
    let outside = [8.226, 7.893, 8.496, 7.641, 8.563, 8.466];
    for (arm, want) in ARMS.into_iter().zip(outside) {
        let k = measured_board("c3_usb", arm);
        let (j, _) = verify::judged(&s.numbers, &k);
        let refs = pcbc_verify::pair::reference_nets(&s.design, None);
        let m = pcbc_verify::pair::measure(&s.design, &j, "USB_DP", "USB_DN", &refs, Some(0.15));
        let (lo, hi) = m.uncoupled_mm;
        assert!((lo - want).abs() <= 1e-3 && hi >= lo, "{arm}: {lo} {hi}");
        let coupled = |x: &pcbc_verify::pair::Section| x.coupling == pcbc_verify::pair::Coupling::Coupled;
        let main = m.sections.iter().filter(|x| !x.z.is_empty()).max_by(|a, b| a.length_mm.total_cmp(&b.length_mm));
        match arm {
            "limits-r2" | "kicad-r2" => {
                let z = &main.unwrap().z[0];
                let (lo, hi) = (z.1, z.2);
                let inside = 76.5 <= lo && hi <= 103.5;
                assert_eq!(inside, arm == "limits-r2", "{arm}: {lo}-{hi}");
            }
            "pcbc-r1" | "pcbc-r2" => assert!(m.sections.iter().filter(|x| x.w_p == 0.127 && (x.gap_mm - 0.155).abs() < 1e-6).all(|x| x.z.is_empty()), "{arm}"),
            _ => {}
        }
        if arm == "kicad-r2" {
            let wide: Vec<_> = m.sections.iter().filter(|x| (x.gap_mm - 1.6).abs() < 1e-6).collect();
            assert_eq!(wide.len(), 2, "{arm}");
            assert!(wide.iter().all(|x| !coupled(x)), "{arm}");
        }
        if arm == "limits-r1" {
            assert!(m.sections.iter().filter(|x| x.gap_mm > 12.0).all(|x| x.w_p != x.w_n && !coupled(x)), "{arm}");
        }
        let (_, _, v, _) = verdicts("c3_usb.gate-h2h-land.physics.star", "c3_usb", arm);
        for p in [Property::Impedance, Property::Uncoupled] {
            let x = v.iter().find(|x| x.req == "Pair(USB_DP/USB_DN)" && x.property == p).unwrap();
            assert_eq!(x.status, Status::Fail, "{arm} {p:?}: {}", x.reason);
        }
    }
}

/// The physics file's `Angles(extra=)` reaches the judge: buck's base physics file with `Angles(extra = [(4, 2)])`
/// gives verify's numbers the direction (2, 1), reduced; without it they hold none (the judge on such numbers:
/// `pcbc-judge`'s `sheet_tests::a_leg_off_45_degrees_is_refused_unless_declared`).
#[test]
fn the_physics_files_angles_reach_the_judge() {
    let corpus = common::root().join("tests/corpus/h2h-2026-11");
    let dir = std::env::temp_dir().join(format!("pcbc-verify-angles-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["buck.physics.star", "buck_reqs.star", "h2h_2026_11.star"] {
        std::fs::copy(corpus.join(f), dir.join(f)).unwrap();
    }
    std::os::unix::fs::symlink(corpus.join("components"), dir.join("components")).unwrap();
    let text = std::fs::read_to_string(dir.join("buck.physics.star")).unwrap();
    std::fs::write(dir.join("angles.physics.star"), format!("{text}\nAngles(extra = [(4, 2)], source = \"a part at 26.6 degrees\")\n")).unwrap();
    let c = common::circuit("buck", "kicad-r1");
    let with = pcbc_verify::load(&c, &dir.join("angles.physics.star"));
    let without = pcbc_verify::load(&c, &dir.join("buck.physics.star"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(with.numbers.directions, [(2, 1)]);
    assert!(without.numbers.directions.is_empty());
}
