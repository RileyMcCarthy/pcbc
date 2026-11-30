//! The loop measure's known answers, ported from the Python tree's `tests/test_loop_measure.py` (its ten board tests;
//! the eleventh measures the routed examples and waits for step 5's router). The boards are built from parts: a
//! 4-layer stack (JLC04161H-7628, GND poured on In1.Cu 0.2104 mm under F.Cu), an IC U1 with its 3V3 pad at (0, 0) and
//! its GND pad at (0, -1), a capacitor C1 4 mm away, a GND via beside each GND pad. Each test's answer is the same
//! loop built by hand from the conductor model and summed by `loop_inductance`; each names the mutation it fails under.

use super::*;
use crate::inductance::loop_inductance;

const H: f64 = 0.2104 + 0.035 / 2.0;
const T: f64 = 0.035;
const R_VIA: f64 = 0.2 / 2.0 + 0.018 / 2.0;
const PAD_W: f64 = 0.5;
const PAD_H: f64 = 0.6;

fn stack() -> Stack {
    let c = |n: &str, t: f64| Layer::Copper { name: n.into(), t };
    let d = |t: f64| Layer::Dielectric { t };
    Stack { items: vec![c("F.Cu", 0.035), d(0.2104), c("In1.Cu", 0.0152), d(1.065), c("In2.Cu", 0.0152), d(0.2104), c("B.Cu", 0.035)], via_plating: 0.018 }
}

fn pad(r: &str, num: &str, net: &str, at: (f64, f64), layers: &[&str]) -> PadGeom {
    PadGeom {
        reference: r.into(),
        number: num.into(),
        net: net.into(),
        at,
        copper: vec![Shape::rect(at.0, at.1, PAD_W, PAD_H)],
        hole: None,
        layers: layers.iter().map(|s| s.to_string()).collect(),
    }
}

fn seg(net: &str, a: (f64, f64), b: (f64, f64)) -> Copper {
    seg_on(net, a, b, "F.Cu")
}

fn seg_on(net: &str, a: (f64, f64), b: (f64, f64), layer: &str) -> Copper {
    Copper::Seg { net: net.into(), layer: layer.into(), a, b, width: 0.2 }
}

fn via(net: &str, at: (f64, f64)) -> Copper {
    Copper::Via { net: net.into(), at, size: 0.45, drill: 0.2, from: "F.Cu".into(), to: "B.Cu".into() }
}

fn pads() -> Vec<PadGeom> {
    vec![
        pad("U1", "1", "3V3", (0.0, 0.0), &["F.Cu"]),
        pad("U1", "2", "GND", (0.0, -1.0), &["F.Cu"]),
        pad("U1", "3", "SIG", (0.0, 1.0), &["F.Cu"]),
        pad("C1", "1", "3V3", (4.0, 0.0), &["F.Cu"]),
        pad("C1", "2", "GND", (4.0, -1.0), &["F.Cu"]),
    ]
}

fn gnd() -> Vec<Copper> {
    vec![seg("GND", (4.0, -1.0), (4.8, -1.0)), via("GND", (4.8, -1.0)), seg("GND", (0.0, -1.0), (-0.8, -1.0)), via("GND", (-0.8, -1.0))]
}

fn square() -> Vec<(f64, f64)> {
    vec![(-20.0, -20.0), (20.0, -20.0), (20.0, 20.0), (-20.0, 20.0)]
}

fn board_with(supply: Vec<Copper>, plane: Vec<(f64, f64)>, pads: Vec<PadGeom>) -> Board {
    let mut copper = supply;
    copper.extend(gnd());
    Board::new(stack(), copper, pads, vec![Zone { net: "GND".into(), layer: "In1.Cu".into(), polys: vec![plane] }], 0.3)
}

fn board(supply: Vec<Copper>) -> Board {
    board_with(supply, square(), pads())
}

fn bar(a: (f64, f64), b: (f64, f64), w: f64) -> Conductor {
    Conductor::bar([a.0, a.1, H], [b.0, b.1, H], w, T, "").unwrap()
}

fn tube(at: (f64, f64), z0: f64, z1: f64) -> Conductor {
    Conductor::tube([at.0, at.1, z0], [at.0, at.1, z1], R_VIA, "").unwrap()
}

/// The decap loop built by hand: the 3V3 route, C1's body (as wide as its pads across it), the GND stub, the via to
/// the plane, the plane, the other via, the stub, U1's body.
fn expected(supply: &[(f64, f64)]) -> f64 {
    let mut bars: Vec<Conductor> = supply.windows(2).map(|w| bar(w[0], w[1], 0.2)).collect();
    bars.extend([
        bar((4.0, 0.0), (4.0, -1.0), PAD_W),
        bar((4.0, -1.0), (4.8, -1.0), 0.2),
        tube((4.8, -1.0), H, 0.0),
        tube((-0.8, -1.0), 0.0, H),
        bar((-0.8, -1.0), (0.0, -1.0), 0.2),
        bar((0.0, -1.0), (0.0, 0.0), PAD_W),
    ]);
    loop_inductance(&bars, true).unwrap().nh
}

fn decap(b: &Board) -> LoopMeasure {
    let st: Vec<String> = ["U1.1", "C1.1", "C1.2", "U1.2"].iter().map(|s| s.to_string()).collect();
    let steps = vec![StepKind::Net("3V3".into()), StepKind::Part("C1".into()), StepKind::Net("GND".into()), StepKind::Part("U1".into())];
    measure(b, "decap C1", &st, &steps, None)
}

fn close_to(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// The measured loop is the hand-built one to the last digit: the shortest 3V3 route, C1, the GND via down, the plane,
/// the other GND via up, U1; one route per net, no parallel copper. Mutations: the via-to-plane edge not added (a
/// fact, no number); the route ignoring its banned edges (every net step reports parallel copper).
#[test]
fn a_decap_loop_is_its_route_the_parts_and_the_plane() {
    let got = decap(&board(vec![seg("3V3", (0.0, 0.0), (4.0, 0.0))]));
    assert_eq!(got.stations, ["U1.1", "C1.1", "C1.2", "U1.2"]);
    assert_eq!(got.fact, "", "{got:?}");
    let nh = got.nh.unwrap();
    assert!(close_to(nh, expected(&[(0.0, 0.0), (4.0, 0.0)]), 1e-12), "{nh}");
    assert_eq!((got.vias, got.conductors, got.parallel.len(), got.displaced), (2, 7, 0, Some(0.0)), "{got:?}");
    assert_eq!(got.reference, "GND plane on In1.Cu, 0.2279 mm under F.Cu's centre");
    let names: Vec<&str> = got.by_step.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(names, ["net 3V3", "part C1", "net GND", "part U1"]);
    assert!(close_to(got.by_step.iter().map(|(_, v)| v).sum::<f64>(), nh, 1e-12));
    assert!(1.0 < nh && nh < 3.0 && got.text().starts_with("decap C1: U1.1 -> C1.1 -> C1.2 -> U1.2: at most "), "{}", got.text());
}

/// A 45-degree jog of 0.028 mm, shorter than the track's half width: its two ends touch, and the contact between them
/// is copper of the jog's length, so the route keeps the jog. Mutation: a contact's length set to 0 (the route skips
/// the jog and the chain opens: a fact).
#[test]
fn a_short_jog_is_copper_not_a_free_hop() {
    let pts = [(0.0, 0.0), (2.0, 0.0), (2.02, 0.02), (4.0, 0.02), (4.0, 0.0)];
    let supply = pts.windows(2).map(|w| seg("3V3", w[0], w[1])).collect();
    let got = decap(&board(supply));
    assert_eq!(got.fact, "", "{got:?}");
    assert!(close_to(got.nh.unwrap(), expected(&pts), 1e-9), "{got:?}");
}

/// A second 3V3 route (round through y = 0.5): the shortest route is measured, and the step is named as having
/// parallel copper (parallel routes only lower the true inductance). Mutation: the second search not run.
#[test]
fn parallel_copper_is_named_and_the_number_stays_an_upper_bound() {
    let mut supply = vec![seg("3V3", (0.0, 0.0), (4.0, 0.0))];
    supply.extend([((0.0, 0.0), (0.0, 0.5)), ((0.0, 0.5), (4.0, 0.5)), ((4.0, 0.5), (4.0, 0.0))].map(|(a, b)| seg("3V3", a, b)));
    let mut ps: Vec<PadGeom> = pads().into_iter().filter(|p| p.id() != "U1.3").collect();
    ps.push(pad("U1", "3", "SIG", (-1.0, 2.0), &["F.Cu"]));
    let got = decap(&board_with(supply, square(), ps));
    assert_eq!(got.parallel, ["3V3"], "{got:?}");
    assert!(close_to(got.nh.unwrap(), expected(&[(0.0, 0.0), (4.0, 0.0)]), 1e-12));
}

/// The GND pour only from x = 2 rightwards: about half the ideal return current under the loop has no copper, past
/// `DISPLACED_MAX`, so the number is withheld and the fact says how much. Mutation: the displaced check removed.
#[test]
fn a_plane_that_does_not_reach_under_the_loop_withholds_the_number() {
    let half = vec![(2.0, -20.0), (20.0, -20.0), (20.0, 20.0), (2.0, 20.0)];
    let got = decap(&board_with(vec![seg("3V3", (0.0, 0.0), (4.0, 0.0))], half, pads()));
    assert!(got.nh.is_none() && got.displaced.is_some_and(|d| d > 0.3), "{got:?}");
    assert!(got.fact.contains("falls where the GND plane on In1.Cu has no copper (the image model holds to 5%)"), "{}", got.fact);
}

/// 3V3 joined only through B.Cu (under the GND plane): no route on the loop's side of its plane, a fact. Mutation:
/// every copper layer allowed (the route crosses the mirror).
#[test]
fn a_route_through_another_layer_is_outside_the_model() {
    let supply = vec![
        via("3V3", (0.5, 0.0)),
        seg_on("3V3", (0.5, 0.0), (3.5, 0.0), "B.Cu"),
        via("3V3", (3.5, 0.0)),
        seg("3V3", (0.0, 0.0), (0.5, 0.0)),
        seg("3V3", (3.5, 0.0), (4.0, 0.0)),
    ];
    let got = decap(&board(supply));
    assert!(got.nh.is_none() && got.fact.starts_with("no copper of 3V3 joins U1.1 to C1.1 on F.Cu"), "{}", got.fact);
}

/// `measure_all` measures each declared loop by its own stations and steps and skips the decap loop of a capacitor a
/// declared loop names. Mutation: the named parts not collected (C1's loop measured a second time).
#[test]
fn a_declared_loop_names_its_parts_out_of_the_decap_loops() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let declared = LoopSpec {
        name: "Loop line 7".into(),
        stations: s(&["C1.1", "U1.1", "U1.2", "C1.2"]),
        steps: vec![StepKind::Net("3V3".into()), StepKind::Part("U1".into()), StepKind::Net("GND".into()), StepKind::Part("C1".into())],
        parts: s(&["C1", "U1"]),
        line: Some(7),
    };
    let dec = LoopSpec {
        name: "decap C1".into(),
        stations: s(&["U1.1", "C1.1", "C1.2", "U1.2"]),
        steps: vec![StepKind::Net("3V3".into()), StepKind::Part("C1".into()), StepKind::Net("GND".into()), StepKind::Part("U1".into())],
        parts: s(&["C1", "U1"]),
        line: None,
    };
    let b = board(vec![seg("3V3", (0.0, 0.0), (4.0, 0.0))]);
    let rows = measure_all(&b, &[declared], &[dec]);
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Loop line 7"]);
    assert!(close_to(rows[0].nh.unwrap(), expected(&[(0.0, 0.0), (4.0, 0.0)]), 1e-12) && rows[0].line == Some(7), "{:?}", rows[0]);
}

/// C1 on B.Cu (referenced to In2.Cu, the other side of the board's planes): one image plane cannot hold both.
/// Mutation: the side check removed (the route search then finds no pad node and says so instead).
#[test]
fn a_station_on_the_far_side_of_the_plane_is_a_fact() {
    let mut ps: Vec<PadGeom> = pads().into_iter().filter(|p| p.reference != "C1").collect();
    ps.push(pad("C1", "1", "3V3", (4.0, 0.0), &["B.Cu"]));
    ps.push(pad("C1", "2", "GND", (4.0, -1.0), &["B.Cu"]));
    let got = decap(&board_with(vec![seg("3V3", (0.0, 0.0), (4.0, 0.0))], square(), ps));
    assert!(got.nh.is_none() && got.fact.contains("the other side of GND plane on In1.Cu"), "{}", got.fact);
}

/// A 3V3 track from (-1, 0) to (5, 0) whose ends are outside both pads: it joins each pad where it passes nearest the
/// centre, and the route is the 4 mm between them. Mutation: the pass-through cut removed (no copper joins the pads).
#[test]
fn a_track_that_runs_through_both_pads_joins_them() {
    let got = decap(&board(vec![seg("3V3", (-1.0, 0.0), (5.0, 0.0))]));
    assert_eq!(got.fact, "", "{got:?}");
    assert!(close_to(got.nh.unwrap(), expected(&[(0.0, 0.0), (4.0, 0.0)]), 1e-12));
}

/// SQUARE with a square hole of half-side `half` round each point, joined to the outline by a zero-width seam (the
/// way KiCad writes a filled zone): the antipads the GND plane has where the 3V3 vias pass through it.
fn keyhole(holes: &[(f64, f64)], half: f64) -> Vec<(f64, f64)> {
    let mut pts = square();
    let mut hs = holes.to_vec();
    hs.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
    for (x, y) in hs {
        pts.extend([
            (-20.0, y),
            (x - half, y),
            (x - half, y + half),
            (x + half, y + half),
            (x + half, y - half),
            (x - half, y - half),
            (x - half, y),
            (-20.0, y),
        ]);
    }
    pts
}

/// The 4-layer board with 3V3 poured on In2.Cu and no 3V3 track between the pads: each 3V3 pad drops a via to the 3V3
/// plane, through an antipad in the GND plane.
fn cavity_board(plane2: Vec<(f64, f64)>) -> Board {
    let mut copper =
        vec![seg("3V3", (0.0, 0.0), (0.0, 0.6)), via("3V3", (0.0, 0.6)), seg("3V3", (4.0, 0.0), (4.0, 0.6)), via("3V3", (4.0, 0.6))];
    copper.extend(gnd());
    let zones = vec![
        Zone { net: "GND".into(), layer: "In1.Cu".into(), polys: vec![keyhole(&[(0.0, 0.6), (4.0, 0.6)], 0.35)] },
        Zone { net: "3V3".into(), layer: "In2.Cu".into(), polys: vec![plane2] },
    ];
    Board::new(stack(), copper, pads(), zones, 0.3)
}

/// 3V3 reaches C1 only through the 3V3 plane on In2.Cu, 1.065 mm under the GND plane: the loop is its part above In1.Cu
/// by images plus the two 3V3 vias across the In1-In2 plate pair (`cavity_pair`, 4 mm apart); the GND plane's antipads
/// round the 3V3 vias count as copper. Mutations: the plate-pair term left out; antipads not counted (the holes then
/// read as a gap in the plates and the number is withheld).
#[test]
fn a_route_through_its_own_plane_beyond_the_reference_adds_the_plate_pair() {
    let got = decap(&cavity_board(square()));
    let above = vec![
        bar((0.0, 0.0), (0.0, 0.6), 0.2),
        tube((0.0, 0.6), H, 0.0),
        tube((4.0, 0.6), 0.0, H),
        bar((4.0, 0.6), (4.0, 0.0), 0.2),
        bar((4.0, 0.0), (4.0, -1.0), PAD_W),
        bar((4.0, -1.0), (4.8, -1.0), 0.2),
        tube((4.8, -1.0), H, 0.0),
        tube((-0.8, -1.0), 0.0, H),
        bar((-0.8, -1.0), (0.0, -1.0), 0.2),
        bar((0.0, -1.0), (0.0, 0.0), PAD_W),
    ];
    let want = loop_inductance(&above, true).unwrap().nh + cavity_pair(4.0, R_VIA, R_VIA, 1.065).unwrap();
    assert_eq!(got.fact, "", "{got:?}");
    assert!(close_to(got.nh.unwrap(), want, 1e-12), "{got:?} {want}");
    assert!(got.vias == 4 && got.reference.contains("3V3 plane on In2.Cu 1.065 mm beyond it (plate pair"), "{got:?}");
}

/// The 3V3 plane on In2.Cu only round the first via: the plates do not carry the current between the vias, so no
/// number, and the fact names the vias. Mutation: the plate coverage check removed.
#[test]
fn a_plate_pair_that_does_not_reach_between_the_vias_withholds_the_number() {
    let island = vec![(-1.0, -0.4), (1.0, -0.4), (1.0, 1.6), (-1.0, 1.6)];
    let got = decap(&cavity_board(island));
    assert!(got.nh.is_none() && got.fact.contains("of the field between the 3V3 vias at (0,0.6) and (4,0.6) lies where"), "{}", got.fact);
}

/// `close` on a placement-style chain: the screen reads only the cover it is given, so a cover with no copper under
/// the loop withholds the number and one with copper everywhere gives the image model's sum (the place stage's
/// loops close through this one function). Mutation: `close` skipping the screen.
#[test]
fn close_screens_against_the_cover_it_is_given() {
    struct All(bool);
    impl Cover for All {
        fn plane(&self, _x: f64, _y: f64) -> bool {
            self.0
        }
        fn beyond(&self, _net: &str, _x: f64, _y: f64) -> bool {
            self.0
        }
    }
    let side = Side::of(&stack(), &[("GND".into(), "In1.Cu".into())], "F.Cu");
    let mut ch = Chain::default();
    for (c, s) in [
        (bar((0.0, 0.0), (4.0, 0.0), 0.2), "net 3V3"),
        (bar((4.0, 0.0), (4.0, -1.0), PAD_W), "part C1"),
        (tube((4.0, -1.0), H, 0.0), "net GND"),
        (tube((0.0, -1.0), 0.0, H), "net GND"),
        (bar((0.0, -1.0), (0.0, 0.0), PAD_W), "part U1"),
    ] {
        ch.add(c, s);
    }
    let ok = close(&ch, &side, &All(true)).unwrap();
    assert!(close_to(ok.nh, loop_inductance(&ch.bars, true).unwrap().nh, 1e-12));
    let w = close(&ch, &side, &All(false)).unwrap_err();
    assert_eq!(w.displaced, Some(1.0));
    // Two collinear bars of one step and section merge into one conductor.
    let mut m = Chain::default();
    m.add(bar((0.0, 0.0), (1.0, 0.0), 0.2), "net A");
    m.add(bar((1.0, 0.0), (3.0, 0.0), 0.2), "net A");
    m.add(bar((3.0, 0.0), (4.0, 0.0), 0.2), "net B");
    assert_eq!(m.bars.len(), 2);
    assert_eq!(g(0.2279), "0.2279");
    assert_eq!(g(1.065), "1.065");
    assert_eq!(g(4.0), "4");
    assert_eq!(g(0.0), "0");
}

/// `chain_area` is the shoelace area of the chain's ends in order, closed back to the first: the hand-built decap loop
/// (4 mm out on 3V3, 1 mm through C1, back 4 mm through the plane between its two vias, 1 mm through U1) encloses 4 mm²;
/// an L-shaped loop of six bars 3 + 1 + 1 + 1 + 2 + 2 mm encloses 3·2 − 1·1 = 5 mm²; a via (a point) and a chain run the
/// other way change nothing. Mutations: the closing edge left out; a signed sum; a bar's end counted twice.
#[test]
fn a_chains_area_is_its_shoelace_closed_back_to_the_first() {
    let hand = [
        bar((0.0, 0.0), (4.0, 0.0), 0.2),
        bar((4.0, 0.0), (4.0, -1.0), PAD_W),
        tube((4.0, -1.0), H, 0.0),
        tube((0.0, -1.0), 0.0, H),
        bar((0.0, -1.0), (0.0, 0.0), PAD_W),
    ];
    assert!((chain_area(&hand) - 4.0).abs() < 1e-12);
    let l = [
        bar((0.0, 0.0), (3.0, 0.0), 0.2),
        bar((3.0, 0.0), (3.0, 1.0), 0.2),
        bar((3.0, 1.0), (2.0, 1.0), 0.2),
        bar((2.0, 1.0), (2.0, 2.0), 0.2),
        bar((2.0, 2.0), (0.0, 2.0), 0.2),
    ];
    assert!((chain_area(&l) - 5.0).abs() < 1e-12, "{}", chain_area(&l));
    let back: Vec<Conductor> = l.iter().rev().map(|c| bar((c.b[0], c.b[1]), (c.a[0], c.a[1]), 0.2)).collect();
    assert!((chain_area(&back) - 5.0).abs() < 1e-12);
    let m = decap(&board(vec![seg("3V3", (0.0, 0.0), (4.0, 0.0))]));
    assert!(m.area_mm2.is_some_and(|a| a > 0.0), "a measured loop reports its area: {m:?}");
}
