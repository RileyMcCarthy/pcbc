//! V4 and V5 on hand-built boards (docs/rust-architecture.md §25.8): each a KiCad board written here, read as a model's
//! board is, judged with its links inferred under one Path of 2 A at a 10 °C rise from C1.1 to C2.1, 20 mm apart. Every
//! answer is computed by hand from the coordinates:
//!
//! - the widths on `jlcpcb_2l_1oz` (35 µm outer copper, a 1.53 mm core, a 1.6 mm board, the Max standard): with no plane
//!   IPC-2152 governs at 1.089579 mm; over a plane 1.53 mm under it IPC-2221B governs at 0.781437 mm
//!   (`(2 / (0.048 · 10^0.44))^(1/0.725)` mil² over 1.378 mil of copper);
//! - a 0.4 mm via with 18 µm plating carries `0.024 · 10^0.44 · (π · 0.018 · 0.382 / 0.0254²)^0.725` = 0.842761 A at
//!   10 °C: two carry 1.685522 A, short of 2 A, and three 2.528283 A.

use pcbc_judge::Judge;
use pcbc_kicad::KicadBoard;
use pcbc_model::{Fact, Property, Status, Verdict};
use pcbc_verify::verify::{self, Spec};
use pcbc_verify::verdicts::Fill;
use pcbc_verify::width::{self, Inputs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

const REQ: &str = "Path(N:C1.A>C2.A)";
const BARE: f64 = 1.089579;
const PLANE: f64 = 0.781437;

/// A capacitor: pin A on pad 1, pin B on pad 2.
const C_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "C" (symbol "C_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1"))
    (pin passive line (at 0 0 0) (name "B") (number "2")))))"#;
const C_MOD: &str = r#"(footprint "C" (property "LCSC Part" "C21")
  (fp_rect (start -1 -3) (end 1 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0 -2) (size 1 1) (layers "F.Cu" "F.Mask")))"#;
const C_PART: &str = r#"part = Component(name = "C", prefix = "C", device = "other", mpn = "C", manufacturer = "Acme", lcsc = "C21")"#;

/// The circuit: C1 and C2 with A on N and B on GND, stated (`testkit`), and the physics file of the one Path, loaded,
/// checked and compiled once.
fn spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        use pcbc_kicad::circuit::testkit::{Part, Sheet};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("pcbc-width-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, text) in [("components/Acme/C/part.star", C_PART), ("components/Acme/C/c.kicad_sym", C_SYM), ("components/Acme/C/c.kicad_mod", C_MOD)] {
            let path: PathBuf = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
        let library = pcbc_lang::load_library(&dir);
        let symbol = library.parts.iter().find(|p| p.name == "C").and_then(|p| p.symbol.clone()).expect("the part C");
        let c = |r: &str| Part::new(r, &symbol).footprint("lib:C").mpn("C");
        let circuit = Sheet::new().part(c("C1")).part(c("C2")).net("N", &["C1.1", "C2.1"]).net("GND", &["C1.2", "C2.2"]).build();
        let physics = r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
Board(fab = jlcpcb_2l_1oz)
Ground("GND")
Rail("N", nominal = 5, tol_pct = 5, source = "t")
Path("N", "C1.A", "C2.A", amps = 2, temp_rise_c = 10)
"#;
        let record = pcbc_check::record::text(&pcbc_check::record::of(&circuit));
        std::fs::write(dir.join("board.physics.star"), format!("{physics}\n{record}")).unwrap();
        let s = verify::load(&circuit, &dir.join("board.physics.star"));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!s.design.stopped && s.compiled.is_some(), "{:#?}", s.facts);
        s
    })
}

/// C1 at (10, 20) and C2 at (30, 20): pad 1 (N) a `size` mm square, SMD on F.Cu, or plated through with a 0.8 mm drill
/// when `through`; pad 2 (GND) 1 mm square 2 mm above it.
fn caps(size: f64, through: bool) -> String {
    ["C1", "C2"]
        .iter()
        .zip([10.0, 30.0])
        .map(|(r, x)| {
            let one = if through {
                format!("(pad \"1\" thru_hole circle (at 0 0) (size {size} {size}) (drill 0.8) (layers \"*.Cu\") (net \"N\") (uuid \"{r}-1\"))")
            } else {
                format!("(pad \"1\" smd rect (at 0 0) (size {size} {size}) (layers \"F.Cu\") (net \"N\") (uuid \"{r}-1\"))")
            };
            format!(
                "(footprint \"C\" (layer \"F.Cu\") (uuid \"fp-{r}\") (at {x} 20) (property \"Reference\" \"{r}\")
  {one}
  (pad \"2\" smd rect (at 0 -2) (size 1 1) (layers \"F.Cu\") (net \"GND\") (uuid \"{r}-2\")))"
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn seg(id: &str, a: (f64, f64), b: (f64, f64), width: f64, layer: &str) -> String {
    format!("(segment (start {} {}) (end {} {}) (width {width}) (layer \"{layer}\") (net \"N\") (uuid \"{id}\"))", a.0, a.1, b.0, b.1)
}

/// A via of net N, 0.8 mm across with a 0.4 mm drill.
fn via(id: &str, at: (f64, f64)) -> String {
    format!("(via (at {} {}) (size 0.8) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") (net \"N\") (uuid \"{id}\"))", at.0, at.1)
}

/// A GND fill on B.Cu, the rectangle (x0, y0)–(x1, y1).
fn plane((x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> String {
    format!(
        "(zone (net \"GND\") (layer \"B.Cu\") (uuid \"plane\") (hatch edge 0.5) (connect_pads yes (clearance 0.2)) (min_thickness 0.25)
  (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
  (polygon (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1})))
  (filled_polygon (layer \"B.Cu\") (pts (xy {x0} {y0}) (xy {x1} {y0}) (xy {x1} {y1}) (xy {x0} {y1}))))"
    )
}

fn read(body: &str) -> KicadBoard {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
{body}
(gr_rect (start 0 0) (end 50 40) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"edge\"))
)"
    );
    let k = pcbc_kicad::pcb::read(&text, "t.kicad_pcb").unwrap_or_else(|f| panic!("{f}"));
    assert!(k.facts.is_empty(), "{:#?}", k.facts);
    k
}

/// The board judged: the Path's current verdict and the facts judging it found.
fn current(body: &str) -> (Verdict, Vec<Fact>) {
    let s = spec();
    let k = read(body);
    let (j, _) = verify::judged(&s.numbers, &k);
    let (v, f) = pcbc_verify::verdicts::judge(&s.design, &s.verdicts, &j, &k, &Default::default(), &Fill::Saved);
    let c = v.into_iter().find(|x| x.req == REQ && x.property == Property::Current).unwrap();
    (c, f)
}

/// The one hop, measured.
fn hop(body: &str) -> width::HopWidth {
    let s = spec();
    let k = read(body);
    let (j, _): (Judge, _) = verify::judged(&s.numbers, &k);
    let fab = &s.design.board.as_ref().unwrap().fab;
    let (layers, board_mm) = width::layers(fab);
    let inp = Inputs { j: &j, layers: &layers, board_mm, standard: fab.width_standard, amps: 2.0, rise: 10.0, plating_mm: fab.limits.via_plating.value, reference: ["GND".to_string()].into() };
    let h = width::hops(&j.numbers, 0);
    assert_eq!(h.len(), 1);
    width::hop_width(&inp, "N", &h[0])
}

fn codes<'a>(f: &'a [Fact], code: &str) -> Vec<&'a Fact> {
    f.iter().filter(|x| x.code == code).collect()
}

fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

/// A 1.2 mm track with no plane under it: its core (swept by 0.6 − 0.544790 mm) joins the stations, so the exact
/// method passes it against IPC-2152's bare 1.089579 mm, which governs; the record names both IPC widths.
#[test]
fn a_track_wide_enough_without_a_plane_passes_by_its_cores() {
    let body = [caps(1.5, false), seg("t", (10.0, 20.0), (30.0, 20.0), 1.2, "F.Cu")].join("\n");
    let h = hop(&body);
    assert_eq!((h.exact, h.raster.is_none(), h.narrowest, h.vias.is_none()), (pcbc_verify::decide::Call::Pass, true, Some(1_200_000), true));
    assert_eq!(h.narrowest_at.as_deref(), Some("t leg 1"));
    assert_eq!(h.need_of.iter().map(|(n, w)| (n.as_str(), round6(*w))).collect::<Vec<_>>(), [("t leg 1", BARE)]);
    assert_eq!(h.needs.len(), 1);
    assert_eq!((round6(h.needs[0].need.mm), round6(h.needs[0].need.ipc2152), round6(h.needs[0].need.ipc2221), h.needs[0].plane_mm), (BARE, BARE, PLANE, None));
    let (v, _) = current(&body);
    assert_eq!(v.status, Status::Pass, "{}", v.reason);
    assert!(v.evidence.iter().any(|m| m.name.contains("no plane under it") && m.name.contains("IPC-2152 governs")), "{:#?}", v.evidence);
    assert!(v.checker.as_deref().unwrap().ends_with("the plane on the saved fill"), "{:?}", v.checker);
}

/// A 1.0 mm track with no plane: narrower than 1.089579 mm, not a neck (it runs 19.25 mm past each pad), and its
/// midpoint (20, 20) is 9.25 mm from the pads, the net's only other copper: the isolated narrow cut fails it, with
/// `judge.width` naming the leg, its 20 mm length and the clear point.
#[test]
fn an_isolated_narrow_leg_fails_by_the_cut() {
    let body = [caps(1.5, false), seg("t", (10.0, 20.0), (30.0, 20.0), 1.0, "F.Cu")].join("\n");
    let (v, f) = current(&body);
    assert_eq!(v.status, Status::Fail, "{}", v.reason);
    let w = codes(&f, "judge.width");
    assert_eq!(w.len(), 1, "{f:#?}");
    let n = |k: &str| w[0].numbers.get(k).map(|q| q.value);
    assert_eq!((n("measured"), n("required"), n("length")), (Some(1.0), Some(BARE), Some(20.0)));
    assert!(w[0].message.contains("(20.000, 20.000)"), "{}", w[0].message);
}

/// The same 1.0 mm track over a GND fill that holds it whole (5–35 × 15–25 mm on B.Cu, 1.53 mm under it): the plane
/// credit lowers the requirement to IPC-2221B's 0.781437 mm, and the core (swept by 0.5 − 0.390719 mm) passes.
#[test]
fn a_plane_under_the_whole_leg_earns_its_credit() {
    let body = [caps(1.5, false), seg("t", (10.0, 20.0), (30.0, 20.0), 1.0, "F.Cu"), plane((5.0, 15.0), (35.0, 25.0))].join("\n");
    let h = hop(&body);
    assert_eq!(h.exact, pcbc_verify::decide::Call::Pass);
    assert_eq!((round6(h.needs[0].need.mm), h.needs[0].plane_mm), (PLANE, Some(1.53)));
    assert_eq!(h.need_of.iter().map(|(n, w)| (n.as_str(), round6(*w))).collect::<Vec<_>>(), [("t leg 1", PLANE)]);
    let (v, _) = current(&body);
    assert_eq!(v.status, Status::Pass, "{}", v.reason);
    assert!(v.evidence.iter().any(|m| m.name.contains("a plane 1.53 mm under it") && m.name.contains("IPC-2221B governs")), "{:#?}", v.evidence);
}

/// Reference copper elsewhere on the neighbouring layer earns nothing: a 1 mm GND square at (40–41, 30–31) holds no
/// part of the track, so the 1.0 mm track is judged against the bare 1.089579 mm and fails.
#[test]
fn a_plane_elsewhere_earns_no_credit() {
    let body = [caps(1.5, false), seg("t", (10.0, 20.0), (30.0, 20.0), 1.0, "F.Cu"), plane((40.0, 30.0), (41.0, 31.0))].join("\n");
    assert_eq!(hop(&body).needs.iter().map(|n| n.plane_mm).collect::<Vec<_>>(), [None]);
    assert_eq!(current(&body).0.status, Status::Fail);
}

/// Copper with nothing left to judge earns no credit. Two through-hole pads 1.5 mm across, 2 mm apart (C1.1 at
/// (10, 20), C2.1 moved to (12, 20)), joined by a 1.0 mm track: every point of its centre line lies within the neck's
/// 1 mm of a pad that has copper on B.Cu, so no part of it is judged against the plane, and a GND fill elsewhere on
/// B.Cu earns it nothing. Judged bare it is narrower than 1.089579 mm and than the pads across (no neck), and the pads
/// lie within the requirement of every point of it (no isolated cut): the raster reads the 1.0 mm strip, ±0.01 mm, and
/// fails it.
#[test]
fn copper_with_nothing_judged_earns_no_plane_credit() {
    let body = [
        caps(1.5, true).replace("(at 30 20)", "(at 12 20)"),
        seg("t", (10.0, 20.0), (12.0, 20.0), 1.0, "F.Cu"),
        plane((40.0, 30.0), (41.0, 31.0)),
    ]
    .join("\n");
    let h = hop(&body);
    assert_eq!(h.needs.iter().map(|n| (round6(n.need.mm), n.plane_mm)).collect::<Vec<_>>(), [(BARE, None)]);
    assert_eq!((h.exact, h.raster.map(|r| r.0)), (pcbc_verify::decide::Call::Undecided, Some(pcbc_verify::decide::Call::Fail)));
    assert_eq!(current(&body).0.status, Status::Fail);
}

/// Copper within the neck's reach of a through-hole station pad takes the plane of the copper it adjoins past that
/// reach, however the track is cut into legs (the gate SPEC: "the copper within the neck's 1 mm of such a pad earns the
/// credit when the pour lies under the path's copper just past that 1 mm"). C1.1 and C2.1 are 1.5 mm through-hole pads
/// at (10, 20) and (30, 20), the reach 0.75 + 1 mm from each centre; a GND pour on B.Cu from x = 11.3 to 28.7 holds a
/// 0.8 mm track's copper wherever its centre line is 1.75 mm or more from both pads. Drawn as one leg, its judged part
/// lies over the pour: 0.781437 mm, and 0.8 mm passes. Drawn as three legs, (10, 20)-(11, 20)-(11.5, 20)-(30, 20), the
/// first two lie wholly within the reach of C1.1 and the third over the pour past it: the same 0.781437 mm, and a pass.
#[test]
fn copper_near_a_through_hole_pad_takes_the_plane_past_it() {
    let pour = plane((11.3, 15.0), (28.7, 25.0));
    for legs in [vec![((10.0, 20.0), (30.0, 20.0))], vec![((10.0, 20.0), (11.0, 20.0)), ((11.0, 20.0), (11.5, 20.0)), ((11.5, 20.0), (30.0, 20.0))]] {
        let segs: Vec<String> = legs.iter().enumerate().map(|(k, (a, b))| seg(&format!("t{k}"), *a, *b, 0.8, "F.Cu")).collect();
        let body = [caps(1.5, true), segs.join("\n"), pour.clone()].join("\n");
        let h = hop(&body);
        assert_eq!(h.needs.iter().map(|n| (round6(n.need.mm), n.plane_mm)).collect::<Vec<_>>(), [(PLANE, Some(1.53))], "{} legs: {:?}", legs.len(), h.need_of);
        assert_eq!(h.exact, pcbc_verify::decide::Call::Pass, "{} legs", legs.len());
        assert_eq!(current(&body).0.status, Status::Pass, "{} legs", legs.len());
    }
}

/// A neck: C1.1 a 0.6 mm square, left by a 0.6 mm leg to (10.8, 20), 0.5 mm past the pad and no narrower than it
/// across, then 1.2 mm to C2.1. The neck passes as its centre line (`judge.neck`, a note), the rest by its core.
#[test]
fn a_neck_passes_as_its_centre_line() {
    let body = [
        caps(1.5, false).replacen("(size 1.5 1.5)", "(size 0.6 0.6)", 1),
        seg("n", (10.0, 20.0), (10.8, 20.0), 0.6, "F.Cu"),
        seg("t", (10.8, 20.0), (30.0, 20.0), 1.2, "F.Cu"),
    ]
    .join("\n");
    let (v, f) = current(&body);
    assert_eq!(v.status, Status::Pass, "{}", v.reason);
    let n = codes(&f, "judge.neck");
    assert_eq!(n.len(), 1, "{f:#?}");
    assert!(n[0].message.contains("0.500 mm past C1.1, at least its 0.600 mm across"), "{}", n[0].message);
    // The same leg 0.1 mm narrower than the pad is no neck: it is a narrow leg on every route, and fails.
    let narrower = body.replace("(width 0.6)", "(width 0.5)");
    assert_eq!(current(&narrower).0.status, Status::Fail);
}

/// A narrow branch: the 1.2 mm track carries the current at full width, and a 0.3 mm loop below it (10, 20) → (10, 23)
/// → (30, 23) → (30, 20) is another route of the link, narrower than required: the hop passes, and each of the loop's
/// three legs is `verify.narrow_branch` (a note).
#[test]
fn a_narrow_branch_off_the_full_width_route_is_noted() {
    let body = [
        caps(1.5, false),
        seg("t", (10.0, 20.0), (30.0, 20.0), 1.2, "F.Cu"),
        seg("b1", (10.0, 20.0), (10.0, 23.0), 0.3, "F.Cu"),
        seg("b2", (10.0, 23.0), (30.0, 23.0), 0.3, "F.Cu"),
        seg("b3", (30.0, 23.0), (30.0, 20.0), 0.3, "F.Cu"),
    ]
    .join("\n");
    let (v, f) = current(&body);
    assert_eq!(v.status, Status::Pass, "{}", v.reason);
    assert_eq!(codes(&f, "verify.narrow_branch").len(), 3, "{f:#?}");
}

/// Two 0.6 mm tracks side by side, centre lines 0.6 mm apart, are one 1.2 mm strip: neither has a core at
/// 1.089579 mm and neither is isolated (the other lies within the requirement of every point), so the exact method
/// cannot decide; the raster reads 1.2 mm ±0.01 and passes. Two 0.5 mm tracks make a 1.0 mm strip, and the raster fails it.
#[test]
fn the_raster_decides_what_the_cores_cannot() {
    let pair = |w: f64| {
        let d = w / 2.0;
        [caps(1.5, false), seg("a", (10.0, 20.0 - d), (30.0, 20.0 - d), w, "F.Cu"), seg("b", (10.0, 20.0 + d), (30.0, 20.0 + d), w, "F.Cu")].join("\n")
    };
    let h = hop(&pair(0.6));
    let (c, w) = h.raster.unwrap();
    assert_eq!((h.exact, c), (pcbc_verify::decide::Call::Undecided, pcbc_verify::decide::Call::Pass));
    assert!((w.unwrap() / 1e6 - 1.2).abs() <= 0.01 + 1e-9, "{w:?}");
    assert_eq!(current(&pair(0.6)).0.status, Status::Pass);
    let h = hop(&pair(0.5));
    assert_eq!((h.exact, h.raster.map(|r| r.0)), (pcbc_verify::decide::Call::Undecided, Some(pcbc_verify::decide::Call::Fail)));
    assert_eq!(current(&pair(0.5)).0.status, Status::Fail);
}

/// V5: a via standing in each station pad, and 1.2 mm of B.Cu between them. The current changes layer through one
/// barrel at each end: the cut is 1 by both methods (the exact pieces, the raster's labelling), 0.842761 A against
/// 2 A, so the hop fails though its copper is wide enough everywhere, with `verify.via_current` naming the via.
#[test]
fn a_via_in_a_station_pad_is_a_barrel_of_the_cut() {
    let body = [caps(1.5, false), via("v1", (10.0, 20.0)), seg("t", (10.0, 20.0), (30.0, 20.0), 1.2, "B.Cu"), via("v2", (30.0, 20.0))].join("\n");
    let h = hop(&body);
    let c = h.vias.unwrap();
    assert_eq!((c.cut, c.raster_cut, c.drill, round6(c.amps_each), c.call), (1, Some(1), 400_000, 0.842761, pcbc_verify::decide::Call::Fail));
    assert_eq!(c.barrels, ["v1"]);
    let (v, f) = current(&body);
    assert_eq!(v.status, Status::Fail, "{}", v.reason);
    assert_eq!(codes(&f, "verify.via_current").len(), 1, "{f:#?}");
}

/// V5 is a condition of its own, not a method of the width: F.Cu from C1.1 to x = 15, B.Cu from 15 to 25 and F.Cu again
/// to C2.1, all 1.2 mm, with `n` vias at each change. Three in parallel carry 2.528283 A and the hop passes; two carry
/// 1.685522 A and the hop fails, though the exact width method passes its copper: a fail, never a disagreement.
#[test]
fn barrels_in_parallel_add_and_a_short_cut_fails_wide_copper() {
    let body = |n: usize| {
        let ys = [20.0, 19.2, 20.8];
        let mut out = vec![
            caps(1.5, false),
            seg("f1", (10.0, 20.0), (15.0, 20.0), 1.2, "F.Cu"),
            seg("b", (15.0, 20.0), (25.0, 20.0), 1.2, "B.Cu"),
            seg("f2", (25.0, 20.0), (30.0, 20.0), 1.2, "F.Cu"),
        ];
        for (k, y) in ys.iter().take(n).enumerate() {
            out.push(via(&format!("a{k}"), (15.0, *y)));
            out.push(via(&format!("z{k}"), (25.0, *y)));
        }
        out.join("\n")
    };
    let three = hop(&body(3));
    let c = three.vias.unwrap();
    assert_eq!((c.cut, c.raster_cut, c.call), (3, Some(3), pcbc_verify::decide::Call::Pass));
    assert_eq!(round6(c.cut as f64 * c.amps_each), 2.528283);
    assert_eq!(current(&body(3)).0.status, Status::Pass);
    let two = hop(&body(2));
    let c = two.vias.unwrap();
    assert_eq!((two.exact, c.cut, c.raster_cut, round6(c.cut as f64 * c.amps_each), c.call), (pcbc_verify::decide::Call::Pass, 2, Some(2), 1.685522, pcbc_verify::decide::Call::Fail));
    let (v, f) = current(&body(2));
    assert_eq!(v.status, Status::Fail, "{}", v.reason);
    assert!(codes(&f, "verify.methods_disagree").is_empty(), "{f:#?}");
    assert_eq!(codes(&f, "verify.via_current").len(), 1);
}

/// Vias at one centre are one hole, so one barrel: the two-via board of the test above with every via written twice
/// at its centre still has a cut of 2 by both methods, 1.685522 A against 2 A (fail), and the cut names both copies.
#[test]
fn vias_at_one_centre_are_one_barrel() {
    let mut out = vec![
        caps(1.5, false),
        seg("f1", (10.0, 20.0), (15.0, 20.0), 1.2, "F.Cu"),
        seg("b", (15.0, 20.0), (25.0, 20.0), 1.2, "B.Cu"),
        seg("f2", (25.0, 20.0), (30.0, 20.0), 1.2, "F.Cu"),
    ];
    for (k, y) in [20.0, 19.2].iter().enumerate() {
        for copy in ["", "b"] {
            out.push(via(&format!("a{k}{copy}"), (15.0, *y)));
            out.push(via(&format!("z{k}{copy}"), (25.0, *y)));
        }
    }
    let h = hop(&out.join("\n"));
    let c = h.vias.expect("the hop changes layer");
    assert_eq!((c.cut, c.raster_cut, round6(c.cut as f64 * c.amps_each), c.call), (2, Some(2), 1.685522, pcbc_verify::decide::Call::Fail), "{:?}", c.barrels);
    assert_eq!(c.barrels.len(), 4, "{:?}", c.barrels);
}
