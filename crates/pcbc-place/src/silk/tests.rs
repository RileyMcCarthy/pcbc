//! The silk pass on boards written as Starlark (direction §4c re-evaluated, docs/rust-architecture.md §20): each test
//! states one rule and fails when the code that holds it is reverted.

use crate::tests::{board, pose, run_with, IC_MOD, RAIL};
use crate::Output;
use pcbc_model::layout::{mm, BoardPrim, Rect};

const LED_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "LED" (symbol "LED_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1"))
    (pin passive line (at 0 0 0) (name "K") (number "2")))))"#;

/// A 0603 LED: pads 1.5 mm apart, a body box between them.
const LED_MOD: &str = r#"(footprint "LED0603" (property "LCSC Part" "C7")
  (fp_rect (start -0.8 -0.4) (end 0.8 0.4) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -0.75 0) (size 0.8 0.8) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0.75 0) (size 0.8 0.8) (layers "F.Cu" "F.Mask")))"#;

const LED_PART: &str = r#"part = Component(name = "LED0603", prefix = "D", device = "led", mpn = "LED0603", manufacturer = "Acme", lcsc = "C7")"#;

fn led_files() -> Vec<(&'static str, &'static str)> {
    vec![("parts/led/part.star", LED_PART), ("parts/led/led.kicad_sym", LED_SYM), ("parts/led/led.kicad_mod", LED_MOD)]
}

/// The standard test board with an LED from the IC's output to ground.
fn led_board() -> String {
    board("LED = part(\"parts/led\")\nLED(\"D1\", A = OUT, K = GND)", RAIL)
}

/// IC_MOD with one more silk drawing before its pads.
fn ic_with(drawing: &str) -> String {
    IC_MOD.replacen("  (pad \"1\"", &format!("  {drawing}\n  (pad \"1\""), 1)
}

/// Every pad's copper and every part's courtyard in the frame, from the board the run wrote.
struct Placed {
    pads: Vec<(String, String, Rect)>,
    bodies: Vec<(String, Rect)>,
}

fn placed(out: &Output, design_board: &str, more: &[(&str, &str)], core: &str) -> Placed {
    let (design, ..) = crate::tests::load_with(design_board, core, more);
    let (feet, _) = crate::foot::feet(&design);
    let mut pads = Vec::new();
    let mut bodies = Vec::new();
    for f in &feet {
        let p = pose(out, &f.reference);
        for pad in &f.pads {
            pads.push((f.reference.clone(), pad.number.clone(), pad.world_copper(&p)));
        }
        bodies.push((f.reference.clone(), f.world_body(&p)));
    }
    Placed { pads, bodies }
}

/// The box of a generated mark's primitive (a circle or a polygon).
fn marks(out: &Output) -> Vec<Rect> {
    out.prims
        .iter()
        .filter_map(|p| match p {
            BoardPrim::Circle(c) => Some(Rect::new(
                c.center.0 - c.radius,
                c.center.1 - c.radius,
                c.center.0 + c.radius,
                c.center.1 + c.radius,
            )),
            BoardPrim::Poly(g) => {
                let xs = g.pts.iter().map(|q| q.0);
                let ys = g.pts.iter().map(|q| q.1);
                Some(Rect::new(xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?))
            }
            _ => None,
        })
        .collect()
}

/// The Euclidean gap between two boxes, mm.
fn gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (b.x0 - a.x1).max(a.x0 - b.x1).max(0) as f64;
    let dy = (b.y0 - a.y1).max(a.y0 - b.y1).max(0) as f64;
    dx.hypot(dy) / 1e6
}

/// G1-G6 on the generated marks: U1 (an IC whose pads fit turned 180 degrees) gets a dot by pad 1, D1 (an LED) a bar
/// past its cathode. Each mark's pad is within reach (1.0 mm), every other pad on the board 0.2 mm farther, every mask
/// opening at least the fab's 0.15 mm away, and no body under it. Fails when the judge stops reading what a mark names,
/// its clearance, its reach, or the bodies.
#[test]
fn every_part_that_takes_a_mark_gets_one_that_names_its_pin() {
    let core = "Place(\"U1\", at=(10, 10))\n";
    let (out, lf) = run_with(&led_board(), core, &led_files());
    assert!(lf.is_empty(), "{lf:?}");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let by: Vec<(String, String, String, String)> =
        out.record.marks.iter().map(|m| (m.reference.clone(), m.by.clone(), m.shape.clone(), m.pad.clone())).collect();
    assert!(by.contains(&("U1".into(), "generated".into(), "dot".into(), "1".into())), "{by:?}");
    assert!(by.contains(&("D1".into(), "generated".into(), "bar".into(), "2".into())), "{by:?}");
    let pl = placed(&out, &led_board(), &led_files(), core);
    let ms = marks(&out);
    assert!(ms.len() >= 2, "{:#?}", out.prims);
    for (who, num) in [("U1", "1"), ("D1", "2")] {
        let own = pl.pads.iter().find(|(r, n, _)| r == who && n == num).unwrap().2;
        // The mark nearest this part's pad.
        let m = ms.iter().min_by(|a, b| gap(a, &own).total_cmp(&gap(b, &own))).unwrap();
        let d = gap(m, &own);
        // G6 reads a pad under its part's body at the body's edge (direction §4c "Across parts").
        let body = pl.bodies.iter().find(|(r, _)| r == who).unwrap().1;
        let read = if body.contains(&own) { gap(m, &body) } else { d };
        assert!(d <= 1.0 + 1e-9, "{who}: its mark is {d} mm from its pad");
        assert!(d >= 0.15 - 1e-9, "{who}: its mark is {d} mm from its pad, under the fab's 0.15");
        for (r, n, p) in &pl.pads {
            if r == who && n == num {
                continue;
            }
            let g = gap(m, p);
            assert!(g >= 0.15 - 1e-9, "{who}'s mark is {g} mm from {r}.{n}");
            if r != who {
                assert!(g >= read + 0.2 - 1e-6, "{who}'s mark names its part: {r}.{n} at {g} mm is not 0.2 farther than {read}");
            }
        }
        for (r, b) in &pl.bodies {
            assert!(!m.overlaps(b), "{who}'s mark over the body of {r}");
        }
    }
}

/// A cathode bar stands past the cathode pad's outer end, across the part's axis (direction §4c "Which pin").
#[test]
fn a_bar_marks_the_cathode_past_its_outer_end() {
    let (out, _) = run_with(&led_board(), "Place(\"U1\", at=(10, 10))\nPlace(\"D1\", at=(20, 20))\n", &led_files());
    let bar = out
        .prims
        .iter()
        .find_map(|p| match p {
            BoardPrim::Poly(g) => Some(g.pts.clone()),
            _ => None,
        })
        .expect("a bar");
    // D1 at (20, 20), rotate 0: K is pad 2 at x = 20.75, its pad ends at 21.15; the bar is wholly past it and across
    // the axis (taller than wide).
    let x0 = bar.iter().map(|p| p.0).min().unwrap();
    let (y0, y1) = (bar.iter().map(|p| p.1).min().unwrap(), bar.iter().map(|p| p.1).max().unwrap());
    let x1 = bar.iter().map(|p| p.0).max().unwrap();
    assert!(mm(x0) > 21.15, "{bar:?}");
    assert!(y1 - y0 > x1 - x0, "{bar:?}");
}

/// A library dot that names another pin is left out of the board (G6, with its fact) and a mark is generated; a good
/// library dot is kept and nothing is added. Fails when library marks are not read, or are read and kept whatever they
/// name.
#[test]
fn a_library_mark_is_kept_when_it_names_its_pin_and_left_out_when_not() {
    // Beside pad 4 (1, 0.5): names pad 4, not pad 1.
    let wrong = ic_with(
        "(fp_circle (center 2.05 0.5) (end 2.3 0.5) (stroke (width 0) (type solid)) (fill yes) (layer \"F.SilkS\"))",
    );
    let (out, _) = run_with(
        &board("", RAIL),
        "Place(\"U1\", at=(10, 10))\nPlace(\"R1\", at=(30, 30))\nPlace(\"C1\", at=(30, 35))\n",
        &[("parts/ic/ic.kicad_mod", &wrong)],
    );
    let u1 = out.record.marks.iter().find(|m| m.reference == "U1").unwrap();
    assert_eq!(u1.by, "generated");
    assert!(
        out.facts.iter().any(|f| f.code == "place.mark_left_out" && f.message.contains("pad 4")),
        "{:#?}",
        out.facts
    );
    let fp = out.prims.iter().find_map(|p| match p {
        BoardPrim::Footprint(f) if f.reference == "U1" => Some(f.clone()),
        _ => None,
    });
    assert_eq!(fp.unwrap().omit, vec![0]);
    // Left of the body, level with the gap between pads 1 and 2: as near one as the other, it names no pad.
    let between = ic_with("(fp_circle (center -2.05 0) (end -1.8 0) (stroke (width 0) (type solid)) (fill yes) (layer \"F.SilkS\"))");
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"R1\", at=(30, 30))\nPlace(\"C1\", at=(30, 35))\n", &[("parts/ic/ic.kicad_mod", &between)]);
    assert!(out.facts.iter().any(|f| f.code == "place.mark_left_out" && f.message.contains("pads 1 and 2 alike")), "{:#?}", out.facts);
    assert_eq!(out.record.marks.iter().find(|m| m.reference == "U1").unwrap().by, "generated");
    // Left of pad 1 (-1, -0.5), outside the body: a good pin-1 dot.
    let good = ic_with("(fp_circle (center -2.05 -0.5) (end -1.8 -0.5) (stroke (width 0) (type solid)) (fill yes) (layer \"F.SilkS\"))");
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[("parts/ic/ic.kicad_mod", &good)]);
    let u1 = out.record.marks.iter().find(|m| m.reference == "U1").unwrap();
    assert_eq!(u1.by, "library", "{:#?}", out.record.marks);
    assert!(!out.gen.lines().any(|l| l.starts_with("SilkCircle(") && l.contains("U1")), "{}", out.gen);
}

/// A core drawing within reach of a part is that part's mark, measured: one that names another pin fails the build at
/// its line, and one that names its pin is the mark (nothing is generated beside it).
#[test]
fn a_core_mark_is_judged_by_what_it_names() {
    let (out, _) =
        run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nSilkCircle(at=(12.05, 10.5), diameter=0.5)\n", &[]);
    let f = out.facts.iter().find(|f| f.code == "place.mark_core").expect("refused");
    assert!(f.is_error() && f.at.as_ref().map(|s| s.line) == Some(2), "{f:?}");
    // C1 locked away: placement keeps no room for a core drawing (docs/rust-architecture.md §21, open), so a draft must
    // not stand by it for this test of the judge.
    let (out, _) = run_with(
        &board("", RAIL),
        "Place(\"U1\", at=(10, 10))\nPlace(\"C1\", at=(20, 20))\nSilkCircle(at=(7.95, 9.5), diameter=0.5)\n",
        &[],
    );
    assert!(!out.facts.iter().any(|f| f.code == "place.mark_core"), "{:#?}", out.facts);
    let u1 = out.record.marks.iter().find(|m| m.reference == "U1").unwrap();
    assert_eq!(u1.by, "core");
    assert!(!out.gen.lines().any(|l| l.contains("auto: the mark of U1")), "{}", out.gen);
}

/// Each printed reference: outside every body, the fab's clearance from every pad, inside the edge by its tolerance,
/// nearer its own part than any other; a Ref line over a pad is refused at its line. Fails when references are put at
/// the library position, or the nearest-part rule or the clearance is dropped.
#[test]
fn a_reference_prints_by_its_own_part_and_clear_of_the_pads() {
    let core = "Place(\"U1\", at=(10, 10))\n";
    let (out, _) = run_with(&led_board(), core, &led_files());
    let pl = placed(&out, &led_board(), &led_files(), core);
    let rules = super::Rules::of(&crate::tests::load(&board("", RAIL), "").0).unwrap();
    let o = out.outline.unwrap();
    for r in &out.record.refs {
        let (Some(at), Some(rot)) = (r.at, r.rotate) else { continue };
        let bx = super::refs::text_box(
            &rules,
            &r.reference,
            (pcbc_model::layout::nm(at.0), pcbc_model::layout::nm(at.1)),
            rot,
        );
        for (who, n, p) in &pl.pads {
            assert!(gap(&bx, p) >= 0.15 - 1e-9, "{}'s reference {bx:?} {} mm from {who}.{n}", r.reference, gap(&bx, p));
        }
        let own = pl.bodies.iter().find(|(w, _)| *w == r.reference).unwrap().1;
        for (who, b) in &pl.bodies {
            assert!(!bx.overlaps(b), "{}'s reference over {who}", r.reference);
            if *who != r.reference {
                assert!(gap(&bx, b) > gap(&bx, &own), "{}'s reference is nearer {who}", r.reference);
            }
        }
        assert!(
            bx.x0 - o.x0 >= 225_000 && o.x1 - bx.x1 >= 225_000 && bx.y0 - o.y0 >= 225_000 && o.y1 - bx.y1 >= 225_000,
            "{bx:?} in {o:?}"
        );
    }
    assert!(out.record.refs.iter().filter(|r| r.by == "generated").count() >= 4, "{:#?}", out.record.refs);
    // Every reference and every mark keeps the fab's 0.15 mm from every library drawing the board prints, and from each
    // other (silk to silk).
    let (design, ..) = crate::tests::load_with(&led_board(), core, &led_files());
    let (feet, _) = crate::foot::feet(&design);
    let fps: std::collections::BTreeMap<String, pcbc_model::layout::BoardFootprint> = out
        .prims
        .iter()
        .filter_map(|p| match p {
            BoardPrim::Footprint(f) => Some((f.reference.clone(), f.clone())),
            _ => None,
        })
        .collect();
    // What the board prints of each library drawing: as drawn, its cut pieces at their width, or nothing.
    let mut printed: Vec<(String, Vec<pcbc_model::geom::Convex>)> = Vec::new();
    for f in &feet {
        let p = pose(&out, &f.reference);
        let bf = &fps[&f.reference];
        for d in f.ink.iter().filter(|d| !bf.omit.contains(&d.index)) {
            let ink = match bf.cut.iter().find(|c| c.index == d.index) {
                Some(c) => c
                    .pieces
                    .iter()
                    .map(|(a, b)| {
                        let (wa, wb) = (p.place(*a), p.place(*b));
                        pcbc_model::geom::Convex::new(vec![(mm(wa.0), mm(wa.1)), (mm(wb.0), mm(wb.1))], mm(c.width) / 2.0)
                    })
                    .collect(),
                None => d.ink.iter().map(|c| super::field::world(&p, c)).collect(),
            };
            printed.push((format!("{} #{}", f.reference, d.index), ink));
        }
    }
    let mut ours: Vec<(String, Vec<pcbc_model::geom::Convex>)> = Vec::new();
    for r in &out.record.refs {
        let (Some(at), Some(rot)) = (r.at, r.rotate) else { continue };
        let bx = super::refs::text_box(&rules, &r.reference, (pcbc_model::layout::nm(at.0), pcbc_model::layout::nm(at.1)), rot);
        ours.push((format!("{}'s reference", r.reference), vec![super::field::convex_mm(&bx)]));
    }
    for p in &out.prims {
        match p {
            BoardPrim::Circle(c) => {
                ours.push((format!("mark at {:?}", c.center), vec![pcbc_model::geom::Convex::new(vec![(mm(c.center.0), mm(c.center.1))], mm(c.radius))]))
            }
            BoardPrim::Poly(g) => ours.push((
                format!("bar at {:?}", g.pts[0]),
                vec![pcbc_model::geom::Convex::new(g.pts.iter().map(|q| (mm(q.0), mm(q.1))).collect(), 0.0)],
            )),
            _ => {}
        }
    }
    for (i, (a, ia)) in ours.iter().enumerate() {
        for (b, ib) in printed.iter().chain(ours[i + 1..].iter()) {
            let g = pcbc_model::geom::gap_between(ia, ib);
            assert!(g >= 0.15 - 1e-6, "{a} is {g} mm from {b}");
        }
    }
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nRef(\"U1\", at=(9, 9.5))\n", &[]);
    let f = out.facts.iter().find(|f| f.code == "place.ref").expect("refused");
    assert_eq!(f.at.as_ref().map(|s| s.line), Some(2));
}

/// A part that must take a mark keeps its room: its keep holds the mark it would generate on its own, so a draft
/// cannot stand on it. Fails when the reservation is dropped.
#[test]
fn a_part_reserves_room_for_its_mark() {
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[]);
    let p = pose(&out, "U1");
    let keep = p.place_rect(&out.keeps["U1"]);
    // U1's mark, by gen's line for it.
    let line = out.gen.lines().find(|l| l.ends_with("the mark of U1 pad 1")).unwrap_or_else(|| panic!("{}", out.gen));
    let (x, y) = line["SilkCircle(at=(".len()..].split(')').next().unwrap().split_once(", ").unwrap();
    let c = (pcbc_model::layout::nm(x.parse().unwrap()), pcbc_model::layout::nm(y.parse().unwrap()));
    let m = marks(&out).into_iter().find(|r| (r.x0 + r.x1) / 2 == c.0 && (r.y0 + r.y1) / 2 == c.1).expect("U1's mark");
    assert!(keep.contains(&m), "U1's keep {keep:?} holds its mark {m:?}");
}

/// The rules the silk pass is judged by: silk over unprinted layers is no finding, silk to silk and to a pad keep the
/// fab's distance (a footprint's own drawing against its own pad included: the silk pass prints the library's silk
/// within it, so KiCad judges all of it), silk to the edge its routing tolerance; a non-plated hole keeps the fab's NPTH
/// distance, after the PTH rule so it wins. Fails when the library's own silk is exempted again, or the NPTH rule goes.
#[test]
fn the_silk_rules_judge_what_is_printed() {
    let (design, ..) = crate::tests::load(&board("", RAIL), "");
    let rules = crate::placement_rules(&design);
    let get = |n: &str| rules.iter().position(|r| r.name == n).unwrap_or_else(|| panic!("{n}"));
    assert_eq!(rules[get("silk_unprinted")].constraint, "silk_clearance (min -1mm)");
    assert_eq!(rules[get("silk_to_edge")].constraint, "silk_clearance (min 0.2mm)");
    assert_eq!(rules[get("silk_to_mask")].constraint, "silk_clearance (min 0.15mm)");
    assert_eq!(rules[get("silk_to_silk")].constraint, "silk_clearance (min 0.15mm)");
    assert!(!rules.iter().any(|r| r.constraint.contains("(min -") && r.condition.contains("Pad")), "{rules:#?}");
    let npth = get("npth_hole_clearance");
    assert!(npth > get("pth_hole_clearance") && rules[npth].condition.contains("NPTH, mechanical"));
    assert_eq!(rules[npth].constraint, "hole_clearance (min 0.2mm)");
    assert!(rules[npth].source.contains("NPTH to Track"));
}

/// A library line nearer a pad than the fab's 0.15 mm is printed cut clear of it, and a line thinner than the fab's
/// 0.15 mm is printed widened: every printed piece keeps 0.15 mm (with half its new width) from every mask opening.
/// A circle that breaks the distance is left out whole. Fails when the trim or the widening is dropped.
#[test]
fn the_library_silk_prints_within_the_fabs_limits() {
    // A 0.1 mm line across U1's top, 0.15 mm above pads 1 and 3 (their copper to y = -0.7), and a circle whose ink comes
    // 0.05 mm from pad 2.
    let line = "(fp_line (start -1.4 -0.85) (end 1.4 -0.85) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\"))";
    let circle = "(fp_circle (center -1.55 0.5) (end -1.4 0.5) (stroke (width 0.1) (type solid)) (fill no) (layer \"F.SilkS\"))";
    let ic = IC_MOD.replacen("  (pad \"1\"", &format!("  {line}\n  {circle}\n  (pad \"1\""), 1);
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[("parts/ic/ic.kicad_mod", &ic)]);
    let u1 = out
        .prims
        .iter()
        .find_map(|p| match p {
            BoardPrim::Footprint(f) if f.reference == "U1" => Some(f.clone()),
            _ => None,
        })
        .unwrap();
    let cut = u1.cut.iter().find(|c| c.index == 0).unwrap_or_else(|| panic!("{u1:#?}"));
    assert_eq!(cut.width, 150_000, "widened to the fab's line");
    let long: f64 = cut.pieces.iter().map(|(a, b)| mm(b.0 - a.0).hypot(mm(b.1 - a.1))).sum();
    assert!(!cut.pieces.is_empty() && long < 2.8 - 0.5, "cut round the pads: {cut:?}");
    assert!(u1.omit.contains(&1), "the circle 0.1 mm from pad 2 is left out: {u1:?}");
    // Every piece, in U1's frame, keeps 0.15 mm plus half its 0.15 mm stroke from every pad's copper (no mask margin).
    let pads = [(-1.0, -0.5), (-1.0, 0.5), (1.0, -0.5), (1.0, 0.5)];
    for (a, b) in &cut.pieces {
        let seg = pcbc_model::geom::Convex::new(vec![(mm(a.0), mm(a.1)), (mm(b.0), mm(b.1))], 0.075);
        for (x, y) in pads {
            let pad = pcbc_model::geom::Convex::new(vec![(x - 0.3, y - 0.2), (x + 0.3, y - 0.2), (x + 0.3, y + 0.2), (x - 0.3, y + 0.2)], 0.0);
            let g = pcbc_model::geom::gap_between(std::slice::from_ref(&seg), &[pad]);
            assert!(g >= 0.15 - 1e-6, "piece {a:?}-{b:?} {g} mm from the pad at ({x}, {y})");
        }
    }
    assert!(out.facts.iter().any(|f| f.code == "place.library_silk" && f.message.starts_with("U1")), "{:#?}", out.facts);
}

/// The judge alone, on one placed IC: a dot past the reach (G5) is refused, and so is one inside the edge's tolerance;
/// a reference reading up is its box turned. Fails when the reach, the edge or the turn is dropped.
#[test]
fn the_judge_holds_the_reach_and_the_edge_and_a_turned_reference_is_turned() {
    let (design, ..) = crate::tests::load(&board("", RAIL), "");
    let rules = super::Rules::of(&design).unwrap();
    let (feet, _) = crate::foot::feet(&design);
    let u1 = feet.iter().find(|f| f.reference == "U1").unwrap().clone();
    let mut scene = crate::scene::Scene::new(vec![u1], Vec::new(), None, 0);
    scene.commit(0, pcbc_model::layout::Pose { at: (0, 0), turn: pcbc_model::layout::Turn::R0 });
    let dot = |x: f64, y: f64| vec![pcbc_model::geom::Convex::new(vec![(x, y)], 0.25)];
    let none = |_: &super::field::Owner| false;
    // U1's pad 1 at (-1, -0.5); its body (the courtyard) to x = -1.5. Just outside the body: good.
    let f = super::field::Field::new(&scene, &rules, None);
    assert!(f.judge(&dot(-1.8, -0.5), 0, "1", false, 0.15, &none).is_ok());
    // 1.4 mm out from the body's edge: past the reach.
    assert_eq!(f.judge(&dot(-3.15, -0.5), 0, "1", false, 0.15, &none), Err(super::field::Block::Reach));
    // An outline whose left side (its centre line, where the fab cuts) is 0.19 mm from the dot's ink: inside the 0.2 mm
    // tolerance, refused.
    let o = pcbc_model::layout::Rect::of_mm(-2.24, -5.0, 5.0, 5.0);
    let f = super::field::Field::new(&scene, &rules, Some(o));
    assert_eq!(f.judge(&dot(-1.8, -0.5), 0, "1", false, 0.15, &none), Err(super::field::Block::Edge));
    // Across parts (G6): R1's pad 0.18 mm from the dot is not 0.2 mm farther than U1's body edge (its pad 1 is under
    // the body, read at 0.05 mm), so the dot names no pad.
    let r1 = feet.iter().find(|f| f.reference == "R1").unwrap().clone();
    let u1 = scene.feet[0].clone();
    let mut two = crate::scene::Scene::new(vec![u1, r1], Vec::new(), None, 0);
    two.commit(0, pcbc_model::layout::Pose { at: (0, 0), turn: pcbc_model::layout::Turn::R0 });
    two.commit(1, pcbc_model::layout::Pose { at: (-2_050_000, -1_250_000), turn: pcbc_model::layout::Turn::R0 });
    let f = super::field::Field::new(&two, &rules, None);
    let any_silk = |_: &super::field::Owner| true;
    let got = f.judge(&dot(-1.8, -0.5), 0, "1", false, 0.15, &any_silk);
    assert!(matches!(got, Err(super::field::Block::Names(_))), "{got:?}");
    let across = super::refs::text_box(&rules, "C_MCU_HF", (0, 0), 0);
    let up = super::refs::text_box(&rules, "C_MCU_HF", (0, 0), 90);
    assert!(across.width() > across.height() && up.height() == across.width() && up.width() == across.height(), "{across:?} {up:?}");
}

/// A connector docks flush: its courtyard's mating face on the outline's side (to the grid), whatever its silk does; a
/// silk line past the edge's tolerance is cut there (here wholly, so it is left out). Fails when the edge part docks by
/// its silk again, or the silk past the edge is printed.
#[test]
fn an_edge_part_docks_flush_and_its_silk_past_the_edge_is_cut() {
    let conn = crate::tests::CONN_MOD.replacen(
        "  (pad \"1\"",
        "  (fp_line (start -3 -3.74) (end 3 -3.74) (stroke (width 0.12) (type solid)) (layer \"F.SilkS\"))\n  (pad \"1\"",
        1,
    );
    let (out, _) = run_with(&board("", RAIL), "Place(\"J1\", edge=\"top\")\nPlace(\"U1\", at=(10, 10))\n", &[("parts/conn/conn.kicad_mod", &conn)]);
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let o = out.outline.unwrap();
    let c = pose(&out, "J1").place_rect(&Rect::of_mm(-4.0, -3.5, 4.0, 1.0));
    assert!(c.y0 - o.y0 >= 0 && c.y0 - o.y0 < pcbc_model::layout::GRID_NM, "J1's face {} mm inside the top edge", mm(c.y0 - o.y0));
    let j1 = out.prims.iter().find_map(|p| match p {
        BoardPrim::Footprint(f) if f.reference == "J1" => Some(f.clone()),
        _ => None,
    });
    assert!(j1.unwrap().omit.contains(&0), "the line past the edge is printed");
}

/// An LED land with its silk outline round the cathode end. A pad that stands out of its body is read by its opening
/// (G5), so the bar fits past the outline's single line and nothing yields; past a double line it does not, and the
/// outline yields to the required mark. Fails when a pad counts as under its body by its centre, or when the outline
/// never yields.
#[test]
fn a_pad_out_of_its_body_is_read_by_its_opening_and_the_outline_yields_only_when_it_must() {
    let line = |x: f64| format!("(fp_line (start {x} -0.7) (end {x} 0.7) (stroke (width 0.25) (type solid)) (layer \"F.SilkS\"))");
    let with = |lines: &[f64]| {
        let d: Vec<String> = lines.iter().map(|x| line(*x)).collect();
        LED_MOD.replacen("  (pad \"1\"", &format!("  {}\n  (pad \"1\"", d.join("\n  ")), 1)
    };
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"D1\", at=(25, 20))\n";
    let files = |m: &str| -> Vec<(&'static str, String)> {
        vec![("parts/led/part.star", LED_PART.into()), ("parts/led/led.kicad_sym", LED_SYM.into()), ("parts/led/led.kicad_mod", m.into())]
    };
    let run = |m: &str| {
        let f = files(m);
        let refs: Vec<(&str, &str)> = f.iter().map(|(a, b)| (*a, b.as_str())).collect();
        run_with(&led_board(), core, &refs).0
    };
    let single = run(&with(&[1.75]));
    assert!(crate::ok(&single.facts), "{:#?}", single.facts);
    assert_eq!(single.record.marks.iter().find(|m| m.reference == "D1").unwrap().by, "generated");
    assert!(!single.facts.iter().any(|f| f.code == "place.outline_yield" && f.message.starts_with("D1")), "{:#?}", single.facts);
    let double = run(&with(&[1.75, 2.1]));
    assert!(crate::ok(&double.facts), "{:#?}", double.facts);
    assert_eq!(double.record.marks.iter().find(|m| m.reference == "D1").unwrap().by, "generated");
    assert!(double.facts.iter().any(|f| f.code == "place.outline_yield" && f.message.starts_with("D1")), "{:#?}", double.facts);
}

/// A derived outline's free sides stand the fiducial's reach plus the inset past the parts: every generated fiducial
/// stands clear of the box of every part's edge box. Fails when the free sides do not move out for the fiducials.
#[test]
fn a_derived_outlines_fiducials_stand_outside_the_parts() {
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[]);
    let (design, ..) = crate::tests::load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    let (feet, _) = crate::foot::feet(&design);
    let parts = feet.iter().map(|f| f.world_edge_box(&pose(&out, &f.reference))).reduce(|a, b| a.union(&b)).unwrap();
    assert!(!out.record.fiducials.is_empty());
    for fid in &out.record.fiducials {
        let c = fid.courtyard.unwrap();
        let r = Rect::of_mm(c.0, c.1, c.2, c.3);
        assert!(!r.overlaps(&parts), "{} {r:?} inside the parts {parts:?}", fid.reference);
    }
}
