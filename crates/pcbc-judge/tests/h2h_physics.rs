//! The link inference on the twelve h2h boards on the new path (docs/rust-architecture.md §32.17 M4, the twin of
//! `h2h.rs`): each board read as a model left it (`pcbc_judge::read`) and judged with its links inferred, the numbers
//! compiled from the corpus physics file (`tests/corpus/h2h-2026-11/<board>.physics.star`, SPEC-buck's and
//! SPEC-c3_usb's Paths with the same stations) on the circuit KiCad exported from kicad-r1's sheet
//! (`tests/fixtures/circuit/corpus/`), whose net names are the global labels every board carries. The profile is the
//! h2h's (`h2h_2026_11.star`), whose clearance floor (0.127 mm) is the tee disc's c here, where `h2h.rs` compiles on
//! `jlcpcb_2l_1oz` (0.10 mm).
//!
//! The known answers are `h2h.rs`'s, measured by others: the independent raster's order check (`docs/h2h-2026-11/
//! verify-measures.json`, `buck-raw-remeasure`, quantised ±0.02 mm), KiCad's own count of unconnected items (none on
//! every board), and the Python pipeline's link groups on the pcbc arm.

use pcbc_judge::judge::CELL;
use pcbc_judge::links::Graph;
use pcbc_judge::numbers::Numbers;
use pcbc_judge::read::{self, Read};
use pcbc_judge::Judge;
use pcbc_kicad::KicadBoard;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const ARMS: [&str; 6] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The compiled numbers of a circuit, once: its base physics file on kicad-r1's exported circuit.
fn numbers(board: &str) -> Numbers {
    static BUCK: OnceLock<Numbers> = OnceLock::new();
    static C3: OnceLock<Numbers> = OnceLock::new();
    let cell = if board == "buck" { &BUCK } else { &C3 };
    cell.get_or_init(|| {
        let text = std::fs::read_to_string(root().join(format!("tests/fixtures/circuit/corpus/{board}-kicad-r1.net"))).unwrap();
        let circuit = pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap());
        let physics = root().join(format!("tests/corpus/h2h-2026-11/{board}.physics.star"));
        let loaded = pcbc_lang::load_physics(&physics);
        let library = pcbc_lang::load_library(physics.parent().unwrap());
        let (design, r) = pcbc_check::check_project(&circuit, &loaded, &library);
        let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved).expect("the corpus physics compiles");
        Numbers::of(&design, Some(&c.compiled), &[])
    })
    .clone()
}

fn kicad(board: &str, arm: &str) -> KicadBoard {
    let path = root().join(format!("tests/corpus/h2h-2026-11/{board}/{arm}/{board}.kicad_pcb"));
    let text = std::fs::read_to_string(&path).unwrap();
    pcbc_kicad::pcb::read(&text, &format!("{board}/{arm}/{board}.kicad_pcb")).unwrap()
}

fn judged_board(board: &str, k: &KicadBoard) -> (Judge, Read) {
    let n = numbers(board);
    let r = read::read(k, &n.copper);
    assert!(r.facts.is_empty(), "{:#?}", r.facts);
    (Judge::inferred(n, &r.board, r.copper.clone(), CELL), r)
}

fn judged(board: &str, arm: &str) -> (Judge, Read) {
    judged_board(board, &kicad(board, arm))
}

/// Where the raster found a way past a station: (net, the station's pad, the width of the copper past it, mm).
/// `buck-raw-remeasure`, "Order check": kicad-r2 VIN passes C_IN2.1 by a 0.5 strip and C_IN1.1 by a 0.1 sliver;
/// limits-r1 5V passes C_OUT1.1 by a 0.4 strip, limits-r2 by a 0.1 sliver; kicad-r1, pcbc-r1, pcbc-r2 none.
type Bypasses = &'static [(&'static str, &'static str, f64)];

const RASTER: [(&str, Bypasses); 6] = [
    ("kicad-r1", &[]),
    ("kicad-r2", &[("VIN", "C_IN1.1", 0.1), ("VIN", "C_IN2.1", 0.5)]),
    ("limits-r1", &[("5V", "C_OUT1.1", 0.4)]),
    ("limits-r2", &[("5V", "C_OUT1.1", 0.1)]),
    ("pcbc-r1", &[]),
    ("pcbc-r2", &[]),
];

/// Station order is a property of the copper: the inference finds the raster's bypasses, on the same nets and pads,
/// each reaching as far past its pad as the raster's strip is wide (to its ±0.02 mm), and no other.
#[test]
fn h2h_station_order_matches_the_independent_raster() {
    for (arm, want) in RASTER {
        let (j, _) = judged("buck", arm);
        let mut got: BTreeMap<(String, String), f64> = BTreeMap::new();
        for (net, r) in &j.nets {
            for s in &r.shared {
                let (pad, depth) = s.bypass.clone().unwrap_or_else(|| panic!("{arm} {net}: shared copper away from every station pad: {s:?}"));
                let d = got.entry((net.clone(), pad)).or_insert(0.0);
                *d = d.max(depth / 1e6);
            }
        }
        let keys: Vec<(String, String)> = got.keys().cloned().collect();
        assert_eq!(keys, want.iter().map(|(n, p, _)| (n.to_string(), p.to_string())).collect::<Vec<_>>(), "{arm}");
        for (net, pad, width) in want {
            let d = got[&(net.to_string(), pad.to_string())];
            assert!((d - width).abs() <= 0.02, "{arm} {net} {pad}: {d} mm against the raster's {width}");
        }
        assert!(j.facts().iter().all(|f| f.code != "judge.order"), "{arm}");
    }
}

/// The tee of J1.VBUS on the six c3_usb boards: a point on five (where each lead and the trunk are apart), none on
/// pcbc-r2, whose lead J1.A4B9 reaches the trunk through via 96d5fe38 0.62 mm from the Python pipeline's tee point
/// (12.238, 26.97), outside its disc. The points the models chose on kicad-r1, kicad-r2 and limits-r1 stand past the
/// station's 4.8 mm span from J1.B4A9 (owner, 2026-10-18).
#[test]
fn h2h_tees() {
    let want: [(&str, Option<(f64, f64)>); 6] = [
        ("kicad-r1", Some((116.925, 103.55))),
        ("kicad-r2", Some((110.9, 77.3))),
        ("limits-r1", Some((124.7, 92.55))),
        ("limits-r2", Some((108.0, 127.25))),
        ("pcbc-r1", Some((25.572, 34.446))),
        ("pcbc-r2", None),
    ];
    for (arm, point) in want {
        let (j, _) = judged("c3_usb", arm);
        let got = j.nets["VBUS"].tees[&0].as_ref().map(|t| (t.at.0 as f64 / 1e6, t.at.1 as f64 / 1e6));
        assert_eq!(got, point, "{arm}");
        let tee: Vec<_> = j.facts().into_iter().filter(|f| f.code == "judge.tee").collect();
        match arm {
            "pcbc-r2" => {
                assert_eq!(tee.len(), 1, "{tee:#?}");
                assert!(tee[0].message.contains("best candidate (12.238, 26.97)"), "{}", tee[0].message);
                assert!(tee[0].items.contains(&"96d5fe38-7df5-5419-9e02-606e2e7d36ec".to_string()), "{:?}", tee[0].items);
            }
            "kicad-r1" | "kicad-r2" | "limits-r1" => {
                assert_eq!(tee.len(), 1, "{arm}: {tee:#?}");
                assert_eq!(tee[0].items, ["J1.VBUS", "J1.B4A9"], "{arm}");
            }
            _ => assert!(tee.is_empty(), "{arm}: {tee:#?}"),
        }
    }
}

/// The Python pipeline grouped each link's copper on the pcbc arm (`pcbc:route:<from>~<to>`): every member a group
/// names carries the link the inference gives it, except on c3_usb pcbc-r1 lead J1.A4B9's last 0.254 mm stub
/// (4e39b731), which ends on the tee point and touches nothing outside the disc: the tee's own copper, of no link.
#[test]
fn h2h_pcbc_groups_agree() {
    type Groups = &'static [(&'static str, &'static str, usize)];
    let cases: [(&str, &str, Groups); 3] = [
        ("buck", "pcbc-r2", &[("pcbc:route:U1.2~L1.1", "U1.SW->L1.1", 3)]),
        (
            "c3_usb",
            "pcbc-r1",
            &[
                ("pcbc:route:U2.5~U1.3", "U2.VOUT->U1.3V3", 9),
                ("pcbc:route:J1.A4B9~U2.1", "J1.VBUS->U2.VIN", 7),
                ("pcbc:route:J1.B4A9~J1.VBUS", "J1.B4A9->tee(J1.VBUS)", 5),
                ("pcbc:route:J1.A4B9~J1.VBUS", "J1.A4B9->tee(J1.VBUS)", 4),
            ],
        ),
        ("c3_usb", "pcbc-r2", &[("pcbc:route:U2.5~U1.3", "U2.VOUT->U1.3V3", 8)]),
    ];
    for (board, arm, groups) in cases {
        let (j, r) = judged(board, arm);
        for (name, key, agree) in groups {
            let g = r.groups.iter().find(|g| g.name == *name).unwrap_or_else(|| panic!("{arm}: no group {name}"));
            let l = j.numbers.links.iter().position(|l| l.key.to_string() == *key).unwrap_or_else(|| panic!("no link {key}"));
            let carries = |m: &str| -> Vec<BTreeSet<usize>> {
                let ids: Vec<usize> = match r.legs.get(m) {
                    Some(ls) => ls.iter().map(|(id, k)| j.scene.by_id[id][*k]).collect(),
                    None => j.scene.by_id[m].clone(),
                };
                ids.iter().map(|i| j.scene.item(*i).unwrap().links.clone()).collect()
            };
            let (with, without): (Vec<&String>, Vec<&String>) = g.members.iter().partition(|m| carries(m).iter().all(|ls| ls.contains(&l) && ls.len() == 1));
            assert_eq!(with.len(), *agree, "{arm} {name}: {without:?}");
            if *name == "pcbc:route:J1.A4B9~J1.VBUS" {
                assert_eq!(without, ["4e39b731-6ade-5d56-a924-e89f7d798e20"]);
                assert!(carries(without[0]).iter().all(BTreeSet::is_empty));
            } else {
                assert!(without.is_empty(), "{arm} {name}: {without:?}");
            }
        }
    }
}

/// Every net of every board is one piece (KiCad's DRC counts no unconnected item on any of the twelve).
#[test]
fn every_h2h_net_is_one_piece() {
    for board in ["buck", "c3_usb"] {
        for arm in ARMS {
            let (j, _) = judged(board, arm);
            for net in j.scene.by_net.keys() {
                let pieces = Graph::of(&j, net).pieces();
                assert_eq!(pieces.len(), 1, "{board}/{arm} {net}: {} pieces", pieces.len());
            }
        }
    }
}

/// What the inference says of a board, by names that do not depend on the file's order: each piece's links, each
/// tee's point, every fact with the items it names.
type Snapshot = (BTreeMap<String, BTreeSet<String>>, Vec<String>, Vec<(String, String, Vec<String>)>);

fn snapshot(j: &Judge) -> Snapshot {
    let links = j
        .scene
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| it.as_ref().map(|x| (j.scene.name(i), x.links.iter().map(|l| j.numbers.links[*l].key.to_string()).collect())))
        .collect();
    let tees = j.nets.values().flat_map(|r| r.tees.values().map(|t| format!("{t:?}"))).collect();
    let mut facts: Vec<(String, String, Vec<String>)> = j.facts().into_iter().map(|f| (f.code, f.message, f.items)).collect();
    facts.sort();
    (links, tees, facts)
}

/// A fixed sequence of shuffles (xorshift64, seeded): the property test's permutations, the same on every run.
fn shuffle<T>(v: &mut [T], state: &mut u64) {
    for i in (1..v.len()).rev() {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        v.swap(i, (*state % (i as u64 + 1)) as usize);
    }
}

/// The attribution does not depend on the order the file lists its objects: footprints, tracks, vias, zones and
/// groups shuffled eight ways on four boards (two with shared copper, one with a tee, one without) give the same
/// links, tees and facts.
#[test]
fn attribution_is_independent_of_item_order() {
    for (board, arm) in [("buck", "kicad-r2"), ("buck", "limits-r1"), ("c3_usb", "pcbc-r1"), ("c3_usb", "pcbc-r2")] {
        let k = kicad(board, arm);
        let want = snapshot(&judged_board(board, &k).0);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for _ in 0..8 {
            let mut p = k.clone();
            shuffle(&mut p.footprints, &mut state);
            shuffle(&mut p.tracks, &mut state);
            shuffle(&mut p.vias, &mut state);
            shuffle(&mut p.zones, &mut state);
            shuffle(&mut p.groups, &mut state);
            assert!(snapshot(&judged_board(board, &p).0) == want, "{board}/{arm}");
        }
    }
}

/// τ (0.005 mm, §25.20 question 1) lies in a gap of the corpus: of every contact between two pieces of copper at a
/// station pad both touch, on the nets the Paths name, the shallowest two reach outside their pads by
/// - 0.00124689 mm: buck kicad-r1's VIN at C_IN2.1 (1.45 × 1 mm, corners rounded 0.25 mm, centre (112.55, 109.3)),
///   where a 1 mm track arriving along y and one leaving along +y overlap in a 0.5 mm square whose corner
///   (112.05, 109.8) lies √(0.025² + 0.25²) − 0.25 mm outside the rounded corner about (112.075, 109.55); a false
///   bypass only at τ = 0;
/// - 0.02 mm: c3_usb kicad-r1's 3V3 at C_3V3_HF.1 (0.62 × 0.56 mm about (104.6, 104.95)), where two collinear 0.6 mm
///   tracks end at its centre and their common 0.3 mm end disc passes its 0.28 mm half-height by 0.02 mm;
///
/// so any τ between gives the same answers.
#[test]
fn tau_lies_in_a_gap_of_the_corpus() {
    let mut depths: Vec<(String, f64)> = Vec::new();
    for board in ["buck", "c3_usb"] {
        for arm in ARMS {
            let (j, _) = judged(board, arm);
            for net in j.numbers.paths.iter().map(|p| p.net.clone()).collect::<BTreeSet<_>>() {
                for t in Graph::of(&j, &net).touches {
                    let Some((pad, d)) = t.at_pad else { continue };
                    let touches = |i: usize| j.scene.pad_item[&pad].iter().any(|p| j.scene.item(*p).unwrap().touches(j.scene.item(i).unwrap()));
                    if touches(t.a) && touches(t.b) && d > 0.0 {
                        depths.push((format!("{board}/{arm} {net} {pad}"), d));
                    }
                }
            }
        }
    }
    depths.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(depths[0].0, "buck/kicad-r1 VIN C_IN2.1");
    let corner = 25_000f64.hypot(250_000.0) - 250_000.0;
    assert!((depths[0].1 - corner).abs() < 0.5, "{} against {corner}", depths[0].1);
    assert_eq!(depths[1], ("c3_usb/kicad-r1 3V3 C_3V3_HF.1".to_string(), 300_000.0 - 280_000.0));
}

/// The pads of their net that the links pass (rule (d), or a lead's or the trunk's foreign pad), board by board, as
/// §25.8.1's matrices state them: on buck the 5V link passes C_OUT2.1 on the kicad and limits boards and a VIN link
/// R_EN.1 on limits-r2; on c3_usb the VBUS and 3V3 links pass decoupling capacitors (and R_EN.1 on the limits boards,
/// U2.3 and U3.5 on kicad-r1). The USB paths pass U3.4, U3.6 and J1.B6/B7 without a finding (§25.6), and neither
/// pcbc arm passes a pad.
#[test]
fn h2h_pads_passed() {
    let want: [(&str, &str, &[&str]); 12] = [
        ("buck", "kicad-r1", &["C_OUT2.1"]),
        ("buck", "kicad-r2", &["C_OUT2.1"]),
        ("buck", "limits-r1", &["C_OUT2.1"]),
        ("buck", "limits-r2", &["C_OUT2.1", "R_EN.1"]),
        ("buck", "pcbc-r1", &[]),
        ("buck", "pcbc-r2", &[]),
        ("c3_usb", "kicad-r1", &["C_3V3.1", "C_3V3_HF.1", "C_MCU.1", "C_MCU_HF.1", "C_VBUS.1", "C_VBUS_HF.1", "U2.3", "U3.5"]),
        ("c3_usb", "kicad-r2", &["C_3V3.1", "C_3V3_HF.1", "C_MCU.1", "C_MCU_HF.1", "C_VBUS.1", "C_VBUS_HF.1"]),
        ("c3_usb", "limits-r1", &["C_3V3.1", "C_3V3_HF.1", "C_MCU.1", "C_MCU_HF.1", "C_VBUS.1", "R_EN.1"]),
        ("c3_usb", "limits-r2", &["C_MCU.1", "C_MCU_HF.1", "C_VBUS_HF.1", "R_EN.1"]),
        ("c3_usb", "pcbc-r1", &[]),
        ("c3_usb", "pcbc-r2", &[]),
    ];
    for (board, arm, pads) in want {
        let (j, _) = judged(board, arm);
        let got: BTreeSet<String> = j
            .facts()
            .into_iter()
            .filter(|f| f.code == "judge.junction" && f.items.len() == 2)
            .flat_map(|f| f.items)
            .filter(|i| j.scene.pad_item.contains_key(i))
            .collect();
        assert_eq!(got, pads.iter().map(|p| p.to_string()).collect::<BTreeSet<_>>(), "{board}/{arm}");
    }
}
