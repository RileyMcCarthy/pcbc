//! The place engine on boards written as Starlark: each test states one rule of docs/rust-architecture.md §18 and
//! fails when the code that holds it is reverted.

use crate::{place, FiducialLand, Input, Output};
use pcbc_model::layout::{nm, LayoutCore};
use pcbc_model::{Design, FabProfile};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);

pub(crate) const IC_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "IC" (symbol "IC_1_1"
    (pin power_in line (at 0 0 0) (name "VDD") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin input line (at 0 0 0) (name "IN") (number "3"))
    (pin output line (at 0 0 0) (name "OUT") (number "4")))))"#;

/// A 4-pad IC, 3 x 3 mm courtyard.
pub(crate) const IC_MOD: &str = r#"(footprint "IC4" (property "LCSC Part" "C1")
  (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -1 -0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at -1 0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask"))
  (pad "3" smd rect (at 1 -0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask"))
  (pad "4" smd rect (at 1 0.5) (size 0.6 0.4) (layers "F.Cu" "F.Mask")))"#;

pub(crate) const IC_PART: &str = r#"part = Component(name = "IC4", prefix = "U", device = "ic", mpn = "IC4", manufacturer = "Acme", lcsc = "C1")"#;

pub(crate) const CONN_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "J" (symbol "J_1_1"
    (pin passive line (at 0 0 0) (name "P1") (number "1"))
    (pin passive line (at 0 0 0) (name "P2") (number "2")))))"#;

/// A two-pin connector whose courtyard reaches 2.75 mm past its pads toward -y (and 2.5 mm either way along them, 4 mm
/// from their centre): it faces top in its own frame, which only its pads' extent shows.
pub(crate) const CONN_MOD: &str = r#"(footprint "CONN2" (property "LCSC Part" "C9")
  (fp_rect (start -4 -3.5) (end 4 1) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at -1 0) (size 1 1.5) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 1 0) (size 1 1.5) (layers "F.Cu" "F.Mask")))"#;

pub(crate) const CONN_PART: &str = r#"part = Component(name = "CONN2", prefix = "J", device = "connector", mpn = "CONN2", manufacturer = "Acme", lcsc = "C9")"#;

/// A board: the IC, its decap, a resistor on its input, a connector; the 4-layer profile with a GND plane.
pub(crate) fn board(extra: &str, rail: &str) -> String {
    format!(
        r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_4l_1oz")
V3 = Power("3V3")
GND = Ground("GND")
SIG = Net("SIG")
OUT = Net("OUT")
IC = part("parts/ic")
IC("U1", VDD = V3, GND = GND, IN = SIG, OUT = OUT)
CONN = part("parts/conn")
CONN("J1", P1 = SIG, P2 = GND)
Capacitor("C1", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Resistor("R1", "10k", package = "0402", mpn = "Y", lcsc = "C3", p1 = OUT, p2 = GND)
Board(fab = jlcpcb_4l_1oz)
Plane("GND", "In1.Cu")
{rail}
{extra}
"#
    )
}

pub(crate) const RAIL: &str = r#"Rail("3V3", nominal = 3.3, tol_pct = 3, source = "x")"#;

/// The board written to a fresh directory, loaded, checked and compiled, with its layout core.
pub(crate) fn load(board_text: &str, core: &str) -> (Design, Option<pcbc_model::compiled::Compiled>, Vec<pcbc_model::Verdict>, LayoutCore, Vec<pcbc_model::Fact>) {
    load_with(board_text, core, &[])
}

/// `load`, with more files beside the board (a part of a test's own), written after the standard ones.
#[allow(clippy::type_complexity)]
pub(crate) fn load_with(
    board_text: &str,
    core: &str,
    more: &[(&str, &str)],
) -> (Design, Option<pcbc_model::compiled::Compiled>, Vec<pcbc_model::Verdict>, LayoutCore, Vec<pcbc_model::Fact>) {
    let dir = std::env::temp_dir().join(format!("pcbc-place-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    for (name, text) in [
        ("board.star", board_text),
        ("layout.core.star", core),
        ("parts/ic/part.star", IC_PART),
        ("parts/ic/ic.kicad_sym", IC_SYM),
        ("parts/ic/ic.kicad_mod", IC_MOD),
        ("parts/conn/part.star", CONN_PART),
        ("parts/conn/conn.kicad_sym", CONN_SYM),
        ("parts/conn/conn.kicad_mod", CONN_MOD),
    ]
    .into_iter()
    .chain(more.iter().copied())
    {
        let path: PathBuf = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
    }
    let design = pcbc_lang::load_board(&dir.join("board.star"));
    let layout = pcbc_lang::load_layout(&dir.join("board.star"));
    let _ = std::fs::remove_dir_all(&dir);
    let r = pcbc_check::check(&design);
    let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved);
    let (compiled, verdicts) = match c {
        Some(o) => (Some(o.compiled), o.verdicts),
        None => (None, r.verdicts.clone()),
    };
    (design, compiled, verdicts, layout.core, layout.facts)
}

pub(crate) fn land() -> FiducialLand {
    let file = pcbc_lang::fiducial_land(1.0, 2.0).unwrap();
    FiducialLand { text: pcbc_lang::stdlib_footprint(&file).unwrap().to_string(), file }
}

/// Place a board and its core.
pub(crate) fn run(board_text: &str, core: &str) -> (Output, Vec<pcbc_model::Fact>) {
    run_with(board_text, core, &[])
}

/// `run`, with more files beside the board.
pub(crate) fn run_with(board_text: &str, core: &str, more: &[(&str, &str)]) -> (Output, Vec<pcbc_model::Fact>) {
    let (design, compiled, verdicts, core, lfacts) = load_with(board_text, core, more);
    let out = place(&Input {
        design: &design,
        compiled: compiled.as_ref(),
        verdicts: &verdicts,
        core: &core,
        title: "t",
        fiducial_land: Some(land()),
        net_names: None,
        objective: None,
    });
    (out, lfacts)
}

/// The 4-layer JLC profile, for unit tests that need a fab.
pub(crate) fn fab_for_tests() -> FabProfile {
    let (design, ..) = load(&board("", RAIL), "");
    design.board.unwrap().fab
}

pub(crate) fn pose(out: &Output, r: &str) -> pcbc_model::layout::Pose {
    out.poses.get(r).copied().flatten().unwrap_or_else(|| panic!("{r} not placed: {:#?}", out.facts))
}

#[test]
fn every_part_of_a_small_board_is_placed_on_the_grid_and_legal() {
    let (out, lf) = run(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    assert!(lf.is_empty(), "{lf:?}");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    for r in ["U1", "C1", "R1", "J1"] {
        let p = pose(&out, r);
        assert!(pcbc_model::layout::on_grid(p.at.0) && pcbc_model::layout::on_grid(p.at.1), "{r} {p:?}");
    }
    assert_eq!(pose(&out, "U1").at, (nm(10.0), nm(10.0)));
    // No two courtyards share area.
    let rects: Vec<_> = ["U1", "C1", "R1", "J1"].iter().map(|r| pose(&out, r).place_rect(&out.keeps[*r])).collect();
    for i in 0..rects.len() {
        for j in i + 1..rects.len() {
            assert!(!rects[i].overlaps(&rects[j]), "{i} {j} {:?} {:?}", rects[i], rects[j]);
        }
    }
    assert!(!out.board.is_empty());
}

pub(crate) fn decision_lines(gen: &str) -> Vec<String> {
    gen.lines()
        .filter(|l| ["Place(", "Outline(", "Fiducial(", "Keepout(", "Ref(", "SilkCircle(", "SilkPoly("].iter().any(|p| l.starts_with(p)))
        .map(|l| l.split("  #").next().unwrap().to_string())
        .collect()
}

/// What a run decided: the poses, the outline, and the silk (each reference field, each library drawing left out, each
/// mark drawn).
pub(crate) fn poses_text(out: &Output) -> String {
    let mut v: Vec<String> = out.poses.iter().map(|(r, p)| format!("{r} {p:?}")).collect();
    v.push(format!("outline {:?}", out.outline));
    for p in &out.prims {
        match p {
            pcbc_model::layout::BoardPrim::Footprint(f) => {
                v.push(format!("{} ref {:?} omit {:?} cut {:?}", f.reference, f.ref_text, f.omit, f.cut))
            }
            pcbc_model::layout::BoardPrim::Circle(c) => v.push(format!("circle {:?} {}", c.center, c.radius)),
            pcbc_model::layout::BoardPrim::Poly(g) => v.push(format!("poly {:?}", g.pts)),
            _ => {}
        }
    }
    v.sort();
    v.join("\n")
}

/// The four-part board with an edge connector, a relation and two drafts.
fn rich_core() -> &'static str {
    "Place(\"U1\", left=10, top=10)\nPlace(\"J1\", edge=\"bottom\")\nPlace(\"R1\", to=\"U1.OUT\")\n"
}

/// Rule F (docs/rust-architecture.md §18.3): every gen decision line pasted into the core places the board the same,
/// all together, each alone, and in subsets; so does the derived outline pasted alone (it becomes declared). Fails when
/// the candidates are generated against every lock instead of the earlier items (`engine::place_by_candidates`), or
/// when a score counts later items.
#[test]
fn gen_lines_pasted_into_the_core_are_a_fixed_point() {
    let b = board("", RAIL);
    let (first, _) = run(&b, rich_core());
    assert!(crate::ok(&first.facts), "{:#?}", first.facts);
    let lines = decision_lines(&first.gen);
    assert!(lines.iter().any(|l| l.starts_with("Outline(")) && lines.iter().any(|l| l.contains("C1")), "{}", first.gen);
    assert!(lines.iter().any(|l| l.starts_with("Ref(")) && lines.iter().any(|l| l.starts_with("SilkCircle(")), "{}", first.gen);
    let want = poses_text(&first);
    let check = |extra: &[String], what: &str| {
        let core: Vec<String> = rich_core().lines().map(str::to_string).collect();
        let mut keys: Vec<String> = Vec::new();
        for l in extra {
            if let Some(k) = l.strip_prefix("Place(\"").and_then(|r| r.split('"').next()) {
                keys.push(k.to_string());
            }
        }
        let mut text: Vec<String> = core.into_iter().filter(|l| !keys.iter().any(|k| l.starts_with(&format!("Place(\"{k}\"")))).collect();
        text.extend(extra.iter().cloned());
        let (again, lf) = run(&b, &(text.join("\n") + "\n"));
        assert!(lf.is_empty(), "{what}: {lf:?}");
        assert_eq!(poses_text(&again), want, "{what}:\n{}", text.join("\n"));
    };
    check(&lines, "every line");
    for l in &lines {
        check(std::slice::from_ref(l), l);
    }
    let mut seed: u64 = 7;
    for k in 0..12 {
        let subset: Vec<String> = lines
            .iter()
            .filter(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) & 1 == 0
            })
            .cloned()
            .collect();
        check(&subset, &format!("subset {k}"));
    }
}

/// The same board gives the same gen and the same board text.
#[test]
fn a_board_places_the_same_every_time() {
    let b = board("", RAIL);
    let (a, _) = run(&b, rich_core());
    let (c, _) = run(&b, rich_core());
    assert_eq!(a.gen, c.gen);
    assert_eq!(a.board, c.board);
}

/// Box terms resolve onto the grid away from the written side (direction §5d): left=10.03 puts the courtyard's left
/// edge at or right of 10.03, under a grid step from it; right= the other way. Fails when the resolution rounds to the
/// nearest line.
#[test]
fn box_terms_resolve_onto_the_grid_away_from_the_written_side() {
    // Values the nearest grid line would round the wrong way: U1's courtyard is +-1.5, so left=10.01 asks an origin of
    // 11.51 (nearest 11.5, which puts the edge at 10.0), and J1's right edge +4 asks 36.04 for right=40.04.
    let (out, _) = run(&board("", RAIL), "Place(\"U1\", left=10.01, top=7.01)\nPlace(\"J1\", right=40.04, bottom=30.03)\n");
    let u = pose(&out, "U1").place_rect(&out.keeps["U1"]);
    let c = Rect::new(-1_500_000, -1_500_000, 1_500_000, 1_500_000).moved(pose(&out, "U1").at);
    let _ = u;
    assert!(c.x0 >= nm(10.01) && c.x0 - nm(10.01) < 50_000, "{c:?}");
    assert!(c.y0 >= nm(7.01) && c.y0 - nm(7.01) < 50_000, "{c:?}");
    let j = pose(&out, "J1");
    // J1's courtyard is (-4, -3.5)-(4, 1): its right edge at or left of 40.02, its bottom at or above 30.04.
    assert!(j.at.0 + 4_000_000 <= nm(40.04) && nm(40.04) - (j.at.0 + 4_000_000) < 50_000, "{j:?}");
    assert!(j.at.1 + 1_000_000 <= nm(30.03) && nm(30.03) - (j.at.1 + 1_000_000) < 50_000, "{j:?}");
}

use pcbc_model::layout::Rect;

/// An edge part faces out (its courtyard's reach past its pads goes to the edge) and docks past every earlier item
/// and every lock, and its line fixes that side of the derived outline. Fails when the face is read from the
/// courtyard alone, or when the docking start leaves a later lock out.
#[test]
fn an_edge_part_faces_out_and_docks_past_every_lock() {
    let (out, _) = run(&board("", RAIL), "Place(\"J1\", edge=\"bottom\")\nPlace(\"R1\", at=(10, 30))\nPlace(\"U1\", at=(10, 10))\n");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let j = pose(&out, "J1");
    // CONN2 faces top in its own frame: turned 180 it faces bottom.
    assert_eq!(j.turn, pcbc_model::layout::Turn::R180);
    let jk = j.place_rect(&out.keeps["J1"]);
    let rk = pose(&out, "R1").place_rect(&out.keeps["R1"]);
    assert!(jk.y0 >= rk.y1, "J1 {jk:?} docks below the lock R1 {rk:?}");
    let o = out.outline.unwrap();
    assert_eq!(out.record.outline.as_ref().unwrap().sides["bottom"], "edge J1");
    // The outline's bottom is J1's courtyard face rounded out to the grid.
    let jc = j.place_rect(&Rect::new(-4_000_000, -3_500_000, 4_000_000, 1_000_000));
    assert!(o.y1 >= jc.y1 && o.y1 - jc.y1 < 50_000, "{o:?} {jc:?}");
}

/// A part whose courtyard reaches equally far past its pads on two sides states no mating side: place.edge_face,
/// unless rotate= states it.
#[test]
fn a_symmetric_edge_part_states_no_face_unless_rotated() {
    let (out, _) = run(&board("", RAIL), "Place(\"U1\", edge=\"left\")\n");
    assert!(out.facts.iter().any(|f| f.code == "place.edge_face"), "{:#?}", out.facts);
    let (out, _) = run(&board("", RAIL), "Place(\"U1\", edge=\"left\", rotate=90)\n");
    assert!(!out.facts.iter().any(|f| f.code == "place.edge_face"));
}

/// A to= part stands with its pad by the pin it names, on the side= it names; its keep shares no area with the
/// target's. Fails when side= is ignored.
#[test]
fn a_relation_stands_beside_its_pin_on_its_side() {
    for (side, check) in [("top", 0), ("bottom", 1)] {
        let core = format!("Place(\"U1\", at=(10, 10))\nPlace(\"R1\", to=\"U1.OUT\", side=\"{side}\")\n");
        let (out, _) = run(&board("", RAIL), &core);
        let u = pose(&out, "U1").place_rect(&out.keeps["U1"]);
        let r = pose(&out, "R1").place_rect(&out.keeps["R1"]);
        assert!(!u.overlaps(&r));
        if check == 0 {
            assert!(r.y1 <= u.y0, "{side}: {r:?} {u:?}");
        } else {
            assert!(r.y0 >= u.y1, "{side}: {r:?} {u:?}");
        }
    }
}

/// A decap is drafted where its loop to the load is smallest among the candidates the engine considers (the loop tier
/// before airwire), and the record names the load and the model. Fails when the score leaves the loop out or ranks
/// airwire first.
#[test]
fn a_decap_drafts_where_its_loop_is_smallest() {
    let (design, compiled, verdicts, core, _) = load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    let out = place(&Input { design: &design, compiled: compiled.as_ref(), verdicts: &verdicts, core: &core, title: "t", fiducial_land: None, net_names: None, objective: None });
    let rec = out.record.loops.iter().find(|l| l.name == "decap C1").expect("C1's loop");
    let nh = rec.nh.expect("estimated");
    assert_eq!(rec.stations[0], "U1.VDD");
    assert!(rec.checker.contains("Hoer-Love"));
    // The scene as C1's turn found it: U1 alone (C1 is its first two-pad part by reference... the schedule's order).
    let (feet, _) = crate::foot::feet(&design);
    let mut scene = crate::scene::Scene::new(feet, Vec::new(), None, nm(0.2));
    let (dec, _) = crate::engine::bind(&core, &scene);
    let decoupling = crate::decoupling::Decoupling::of(&design, compiled.as_ref(), &scene);
    let (slots, rank) = crate::engine::schedule(&scene, &dec, scene.feet.len(), &decoupling);
    let obj = crate::objective::Physics::new(&design, &scene, &rank, decoupling);
    let c = scene.feet.iter().position(|f| f.reference == "C1").unwrap();
    for s in &slots {
        let crate::engine::Slot::One(i) = s else { continue };
        if *i == c {
            break;
        }
        scene.commit(*i, out.poses[&scene.feet[*i].reference].unwrap());
    }
    let kind = |n: &str| design.nets.iter().find(|x| x.name == n).map(|x| x.kind);
    let (own, targets) = crate::engine::anchors(&scene, c, &kind);
    let f = scene.feet[c].clone();
    let world = scene.world().unwrap().grown(50_000_000);
    let cands = crate::attach::candidates(&f, &own, &targets, None, &pcbc_model::layout::Turn::ALL, &world, &|p| scene.hit(c, p, false));
    let legal: Vec<_> = cands.into_iter().filter(|p| scene.blocked(c, p).is_empty()).collect();
    assert!(legal.len() > 4);
    let loop_at = |p: &pcbc_model::layout::Pose| obj.decap_loop(&scene, c, p).best.unwrap().0;
    let best = legal.iter().map(loop_at).fold(f64::INFINITY, f64::min);
    assert!((nh - best).abs() < 1e-9, "the draft's {nh} nH against the least candidate {best} nH");
    // Every candidate's score carries its loop (no budget here: the unbudgeted tier), and the tiers rank a smaller loop
    // above any airwire.
    use crate::objective::PhysicsScore;
    for p in &legal {
        assert!((obj.measure(&scene, c, p, None).loop_nh - loop_at(p)).abs() < 1e-12, "{p:?}");
    }
    let near = PhysicsScore { loop_nh: 1.0, airwire_mm: 100.0, ..PhysicsScore::default() };
    let far = PhysicsScore { loop_nh: 2.0, airwire_mm: 0.0, ..PhysicsScore::default() };
    assert_eq!(near.order(&far), std::cmp::Ordering::Less);
}

/// A rail's budget (L <= dV dt / dI) judges the decap's loop: a budget the draft cannot meet is a warning with both
/// numbers; a generous one says nothing. Fails when the budget is not read from the compiled rail.
#[test]
fn a_rails_budget_judges_the_decap_loop() {
    let tight = r#"Rail("3V3", nominal = 3.3, tol_pct = 3, transient_mv = 1, step_a = 1, step_ns = 0.5, source = "x")"#;
    let (out, _) = run(&board("", tight), "Place(\"U1\", at=(10, 10))\n");
    let f = out.facts.iter().find(|f| f.code == "place.loop_over_budget").unwrap_or_else(|| panic!("{:#?}", out.record.loops));
    assert!(f.numbers.contains_key("limit") && f.numbers.contains_key("measured"));
    assert!((f.numbers["limit"].value - 0.0005).abs() < 1e-12);
    // Judged without the capacitor's ESL, which its part does not state: a fact, never a silent zero.
    assert!(out.facts.iter().any(|f| f.code == "place.esl" && f.message.contains("C1")), "{:#?}", out.facts);
    let loose = r#"Rail("3V3", nominal = 3.3, tol_pct = 3, transient_mv = 100, step_a = 0.1, step_ns = 100, source = "x")"#;
    let (out, _) = run(&board("", loose), "Place(\"U1\", at=(10, 10))\n");
    assert!(!out.facts.iter().any(|f| f.code == "place.loop_over_budget"));
    let c1 = out.record.loops.iter().find(|l| l.name == "decap C1").unwrap();
    assert_eq!(c1.limit_nh, Some(100.0));
    // A loop under its budget on the model is still pulled in (the model leaves the ESL out): the draft is the one with
    // no budget at all, and the score of a candidate under its budget carries its loop.
    let (none, _) = run(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    assert_eq!(c1.nh, none.record.loops.iter().find(|l| l.name == "decap C1").unwrap().nh);
    let (design, compiled, _, core, _) = load(&board("", loose), "Place(\"U1\", at=(10, 10))\n");
    let (feet, _) = crate::foot::feet(&design);
    let mut scene = crate::scene::Scene::new(feet, core.keepouts.clone(), None, nm(0.2));
    let u = scene.feet.iter().position(|f| f.reference == "U1").unwrap();
    scene.commit(u, pose(&out, "U1"));
    let rank: Vec<usize> = (0..scene.feet.len()).collect();
    let obj = crate::objective::Physics::new(&design, &scene, &rank, crate::decoupling::Decoupling::of(&design, compiled.as_ref(), &scene));
    let c = scene.feet.iter().position(|f| f.reference == "C1").unwrap();
    let sc = obj.measure(&scene, c, &pose(&out, "C1"), None);
    assert!(sc.loop_fails == 0 && (sc.loop_nh - c1.nh.unwrap()).abs() < 1e-9, "{sc:?} {c1:?}");
}

/// A length budget no route can meet (the stations are farther apart along the shortest 0/45/90 path) fails at place,
/// with the bound as evidence; a budget the bound meets stays not_checked for route. Fails when the bound is Euclidean
/// or the verdict is not refined.
#[test]
fn a_length_no_route_can_meet_fails_at_place() {
    let extra = r#"Path("SIG", "U1.IN", "J1.P1", length_mm = 1, source = "x")"#;
    let (out, _) = run(&board(extra, RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"J1\", at=(30, 20))\n");
    assert!(out.facts.iter().any(|f| f.code == "place.length_bound"), "{:#?}", out.facts);
    let v = out.verdicts.iter().find(|v| v.property == pcbc_model::Property::Length).unwrap();
    assert_eq!(v.status, pcbc_model::Status::Fail);
    assert_eq!(v.stage, pcbc_model::Stage::Place);
    let b = out.record.lengths[0].bound_mm.unwrap();
    // U1.IN is at (11, 9.5), J1.P1 at (29, 20): 18 + (sqrt 2 - 1) 10.5 along 0/45/90 (the straight line is 20.84).
    assert!((b - (18.0 + (2f64.sqrt() - 1.0) * 10.5)).abs() < 1e-9, "{b}");
    let extra = r#"Path("SIG", "U1.IN", "J1.P1", length_mm = 500, source = "x")"#;
    let (out, _) = run(&board(extra, RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"J1\", at=(30, 20))\n");
    let v = out.verdicts.iter().find(|v| v.property == pcbc_model::Property::Length).unwrap();
    assert_eq!(v.status, pcbc_model::Status::NotChecked);
    assert!(v.evidence.iter().any(|m| m.name.contains("octile")));
}

/// A keepout naming pads keeps every drafted part's pads out of it (its courtyard may stand over it); with edge= it
/// fixes that side of the derived outline at its face. The keepout here lies below U1, where its decap would stand
/// (left of pin 1 is the room U1's mark keeps); the test fails when the keepout's words are not read.
#[test]
fn a_keepout_keeps_pads_out_and_fixes_its_side() {
    let core = "Place(\"U1\", at=(10, 10))\nKeepout(\"K\", box=(0, 11.55, 30, 30), no=[\"pads\", \"tracks\"], layers=\"all\", edge=\"bottom\")\n";
    let (design, compiled, verdicts, lcore, _) = load(&board("", RAIL), core);
    let out = place(&Input { design: &design, compiled: compiled.as_ref(), verdicts: &verdicts, core: &lcore, title: "t", fiducial_land: Some(land()), net_names: None, objective: None });
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let k = Rect::of_mm(0.0, 11.55, 30.0, 30.0);
    let (feet, _) = crate::foot::feet(&design);
    for f in &feet {
        let pose = out.poses[&f.reference].unwrap();
        for p in &f.pads {
            assert!(!k.overlaps(&p.world_copper(&pose)), "{} pad {} in the keepout at {pose:?}", f.reference, p.number);
        }
    }
    assert_eq!(out.record.outline.as_ref().unwrap().sides["bottom"], "keepout K");
    assert_eq!(out.outline.unwrap().y1, nm(30.0));
}

/// A Keepout(edge=) is the board's edge from the start: no draft stands past its face, so the side never turns free
/// (refutation round 4: two decaps drafted past the antenna keep-out's face, and the outline then grew 7.5 mm past the
/// antenna). Without edge= the keepout fixes no side. Fails when the face is not a line for placement, or the
/// implicit rule comes back.
#[test]
fn a_keepout_at_the_edge_keeps_every_part_inside_its_face() {
    // A tracks-only keep-out whose left face, x = 7.5, runs through where C1 drafts left of U1's VDD pin (9, 9.5)
    // (its courtyard from x = 6.4 with the keep-out written without edge=).
    let k = "Keepout(\"K\", box=(7.5, 0, 8.5, 30), no=[\"tracks\"], layers=\"all\"";
    let (free, _) = run(&board("", RAIL), &format!("Place(\"U1\", at=(10, 10))\n{k})\n"));
    assert_eq!(free.record.outline.as_ref().unwrap().sides["left"], "free (provisional)");
    assert!(free.record.parts.iter().any(|p| p.courtyard.unwrap().0 < 7.5), "the case needs a draft past the face");
    let (out, _) = run(&board("", RAIL), &format!("Place(\"U1\", at=(10, 10))\n{k}, edge=\"left\")\n"));
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    assert_eq!(out.record.outline.as_ref().unwrap().sides["left"], "keepout K");
    assert_eq!(out.outline.unwrap().x0, nm(7.5));
    let (design, ..) = load(&board("", RAIL), "");
    let (feet, _) = crate::foot::feet(&design);
    for f in &feet {
        let e = f.world_edge_box(&pose(&out, &f.reference));
        assert!(e.x0 >= nm(7.5), "{} {e:?} past the keepout's face", f.reference);
    }
    // A declared outline that does not reach the face is refused at the keepout's line.
    let (out, _) = run(&board("", RAIL), &format!("Outline(at=(5, 0), width=30, height=30)\nPlace(\"U1\", at=(15, 10))\n{k}, edge=\"left\")\n"));
    let f = out.facts.iter().find(|f| f.code == "place.keepout_edge").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert!(f.at.is_some() && f.message.contains("7.5"), "{f:?}");
}

/// Fiducials: the profile's count, each centre on the grid at least the rule's edge distance plus half its mask
/// opening from every edge of the outline. Fails when the inset leaves out the mask opening.
#[test]
fn fiducials_stand_the_cited_inset_from_the_edge() {
    let (out, _) = run(&board("", RAIL), rich_core());
    assert_eq!(out.record.fiducials.len(), 3, "{:#?}", out.facts);
    let o = out.outline.unwrap();
    let ins = nm(3.35 + 1.0);
    for f in &out.record.fiducials {
        let (x, y) = f.at.unwrap();
        let (x, y) = (nm(x), nm(y));
        assert!(pcbc_model::layout::on_grid(x) && pcbc_model::layout::on_grid(y));
        assert!(x - o.x0 >= ins && o.x1 - x >= ins && y - o.y0 >= ins && o.y1 - y >= ins, "{f:?} in {o:?}");
    }
}

/// The move engine: the named part moves (as a lock), the parts hung on it by to= follow, generated items are
/// reported as knock-on; a move onto another part's lock is refused unless that lock is accepted.
#[test]
fn the_move_engine_moves_hung_parts_and_asks_before_moving_a_lock() {
    let (design, compiled, verdicts, core, _) = load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"R1\", to=\"U1.OUT\")\nPlace(\"J1\", at=(30, 10))\n");
    let input = Input { design: &design, compiled: compiled.as_ref(), verdicts: &verdicts, core: &core, title: "t", fiducial_land: Some(land()), net_names: None, objective: None };
    let to = pcbc_model::layout::Pose { at: (nm(15.0), nm(10.0)), turn: pcbc_model::layout::Turn::R0 };
    let m = crate::moves::move_part(&input, "U1", to, &[]).expect("a free move");
    let kind = |r: &str| m.changes.iter().find(|c| c.reference == r).map(|c| c.kind.clone());
    assert_eq!(kind("U1").as_deref(), Some("moved"));
    assert_eq!(kind("R1").as_deref(), Some("hung"));
    assert!(m.changes.iter().any(|c| c.kind == "knock_on"), "{:#?}", m.changes);
    assert!(kind("J1").is_none(), "a lock not in the way stays");
    let onto = pcbc_model::layout::Pose { at: (nm(30.0), nm(11.0)), turn: pcbc_model::layout::Turn::R0 };
    let e = crate::moves::move_part(&input, "U1", onto, &[]).err().expect("refused");
    assert_eq!(e[0].code, "move.needs_accept");
    assert!(e[0].message.contains("J1"));
    let m = crate::moves::move_part(&input, "U1", onto, &["J1".to_string()]).expect("accepted");
    assert_eq!(kind_of(&m, "J1").as_deref(), Some("accepted"));
}

fn kind_of(m: &crate::moves::Moved, r: &str) -> Option<String> {
    m.changes.iter().find(|c| c.reference == r).map(|c| c.kind.clone())
}

/// A lock over another lock, or past a declared outline, is a fact at its line; a line naming no part is refused.
#[test]
fn a_lock_over_a_lock_or_past_the_outline_is_a_fact_at_its_line() {
    let core = "Outline(at=(0, 0), width=20, height=20)\nPlace(\"U1\", at=(10, 10))\nPlace(\"R1\", at=(10, 10))\nPlace(\"J1\", at=(19, 19))\nPlace(\"X9\", at=(5, 5))\n";
    let (out, _) = run(&board("", RAIL), core);
    let codes: Vec<&str> = out.facts.iter().map(|f| f.code.as_str()).collect();
    assert!(codes.contains(&"place.overlap") && codes.contains(&"place.outside") && codes.contains(&"place.unknown"), "{codes:?}");
    // Every fact about a core line names the line (the silk pass's facts are about parts, and name them).
    let of_lines = ["place.overlap", "place.outside", "place.unknown", "place.grid", "place.anchors"];
    assert!(out.facts.iter().filter(|f| of_lines.contains(&f.code.as_str())).all(|f| f.at.is_some()));
}

/// A lock later in the schedule still keeps every earlier part off it: R1 (locked) stands where C1, scheduled before
/// it, would draft (below U1, at (9.5, 12); a 0402 resistor's courtyard is 0.02 mm wider than the capacitor's: U1's pin-1 mark keeps the room left of pin 1). Fails when legality counts
/// only the earlier items.
#[test]
fn a_later_lock_keeps_an_earlier_draft_off_it() {
    let (out, _) = run(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"R1\", at=(9.5, 12.05))\n");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let c = pose(&out, "C1").place_rect(&out.keeps["C1"]);
    let r = pose(&out, "R1").place_rect(&out.keeps["R1"]);
    assert!(!c.overlaps(&r), "C1 {c:?} over the lock R1 {r:?}");
}


/// An IC symbol whose VDD is typed unspecified (as every fetched EasyEDA symbol types it), and a regulator whose output
/// is power_out.
const IC_UNTYPED_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "IC" (symbol "IC_1_1"
    (pin unspecified line (at 0 0 0) (name "VDD") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin input line (at 0 0 0) (name "IN") (number "3"))
    (pin output line (at 0 0 0) (name "OUT") (number "4")))))"#;

const REG_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "REG" (symbol "REG_1_1"
    (pin power_in line (at 0 0 0) (name "VIN") (number "1"))
    (pin power_in line (at 0 0 0) (name "GND") (number "2"))
    (pin input line (at 0 0 0) (name "EN") (number "3"))
    (pin power_out line (at 0 0 0) (name "VOUT") (number "4")))))"#;

const REG_PART: &str = r#"part = Component(name = "REG4", prefix = "U", device = "ic", mpn = "REG4", manufacturer = "Acme", lcsc = "C1")"#;

/// A load is a pin whose role is power_in: a regulator's power_out is a source, never a load, and an IC pin on a rail
/// whose role nothing states is a fact (place.load_role), never a load (refutation round 4: decaps served EN and CSB
/// tie-offs and the LDO's output, and the module's 3V3 pin got none). Fails when an unstated or a power_out pin is
/// taken as a load.
#[test]
fn a_load_is_a_power_in_pin_and_an_unstated_role_is_a_fact() {
    let reg = r#"REG = part("parts/reg")
V5 = Power("VIN")
REG("U2", VIN = V5, GND = GND, EN = V5, VOUT = V3)
Rail("VIN", nominal = 5, tol_pct = 5, source = "x")"#;
    let files = [("parts/reg/part.star", REG_PART), ("parts/reg/reg.kicad_sym", REG_SYM), ("parts/reg/reg.kicad_mod", IC_MOD)];
    let (design, compiled, _, core, _) = load_with(&board(reg, RAIL), "Place(\"U1\", at=(10, 10))\n", &files);
    let (feet, _) = crate::foot::feet(&design);
    let scene = crate::scene::Scene::new(feet, core.keepouts.clone(), None, nm(0.2));
    let rank: Vec<usize> = (0..scene.feet.len()).collect();
    let obj = crate::objective::Physics::new(&design, &scene, &rank, crate::decoupling::Decoupling::of(&design, compiled.as_ref(), &scene));
    let name = |l: &(usize, usize)| format!("{}.{}", scene.feet[l.0].reference, scene.feet[l.0].pads[l.1].pin.clone().unwrap());
    let loads: Vec<String> = obj.loads.get("3V3").unwrap().iter().map(name).collect();
    assert_eq!(loads, ["U1.VDD"], "U2.VOUT is the rail's source");
    let vin: Vec<String> = obj.loads.get("VIN").unwrap().iter().map(name).collect();
    assert_eq!(vin, ["U2.VIN"], "EN is an input, not a load");
    // The same board with U1's VDD untyped: a fact, and no load on 3V3, so C1's loop is measured to nothing.
    let more = [("parts/ic/ic.kicad_sym", IC_UNTYPED_SYM)];
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &more);
    let f = out.facts.iter().find(|f| f.code == "place.load_role").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert!(f.message.starts_with("U1") && f.message.contains("VDD"), "{f:?}");
    let c1 = out.record.loops.iter().find(|l| l.name == "decap C1").unwrap();
    assert!(c1.nh.is_none() && out.record.loads.is_empty(), "{c1:?}");
}

/// Every load gets a decap of its own before any load gets a second: two ICs on 3V3 with a decap each end with one
/// decap serving each, and the score ranks a candidate that serves an unserved load above any smaller loop. Fails when
/// the unserved tier is dropped.
#[test]
fn every_load_gets_its_own_decap_first() {
    let b = r#"load("@pcbc//fab/jlcpcb.star", "jlcpcb_4l_1oz")
V3 = Power("3V3")
GND = Ground("GND")
B = Net("B")
C = Net("C")
D = Net("D")
IC = part("parts/ic")
IC("U1", VDD = V3, GND = GND, IN = D, OUT = B)
IC("U3", VDD = V3, GND = GND, IN = C, OUT = D)
Resistor("R1", "10k", package = "0402", mpn = "Y", lcsc = "C3", p1 = B, p2 = C)
Capacitor("C1", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Capacitor("C2", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Board(fab = jlcpcb_4l_1oz)
Plane("GND", "In1.Cu")
Rail("3V3", nominal = 3.3, tol_pct = 3, source = "x")
"#;
    // U3's left side, where its VDD pin faces, is kept free of footprints: its decap stands farther than U1's second
    // best spot would.
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"U3\", at=(30, 10))\nPlace(\"R1\", at=(20, 20))\nKeepout(\"K\", box=(24, 5, 27.8, 15), no=[\"footprints\"], layers=\"all\")\n";
    let (out, _) = run(b, core);
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let served: Vec<(String, usize)> = out.record.loads.iter().map(|l| (l.pin.clone(), l.decaps.len())).collect();
    assert_eq!(served, [("U1.VDD".to_string(), 1), ("U3.VDD".to_string(), 1)], "{:#?}", out.record.loads);
    use crate::objective::PhysicsScore;
    let opens = PhysicsScore { unserved: 0, loop_nh: 9.0, ..PhysicsScore::default() };
    let crowds = PhysicsScore { unserved: 1, loop_nh: 1.0, ..PhysicsScore::default() };
    assert_eq!(opens.order(&crowds), std::cmp::Ordering::Less);
}

/// A net's span (NetReq(span_mm=)) is measured at place: the farthest two pad centres, pass or fail at stage place with
/// the measure, and a span the placement breaks is a fact with both numbers (refutation round 4: buck's SW node was
/// placed 8.25 mm across against 6 and the verdict stayed not_checked). Fails when place leaves the span unmeasured.
#[test]
fn a_nets_span_is_judged_at_place() {
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"J1\", at=(30, 20))\n";
    let (out, _) = run(&board(r#"NetReq("SIG", span_mm = 1, source = "x")"#, RAIL), core);
    let f = out.facts.iter().find(|f| f.code == "place.span").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert!(f.numbers.contains_key("measured") && f.numbers.contains_key("limit"));
    let v = out.verdicts.iter().find(|v| v.property == pcbc_model::Property::Span).unwrap();
    assert_eq!((v.status, v.stage), (pcbc_model::Status::Fail, pcbc_model::Stage::Place));
    // U1.IN at (11, 9.5), J1.P1 at (29, 20): 20.84 mm.
    let m = v.evidence[0].measured.unwrap().value;
    assert!((m - 18f64.hypot(10.5)).abs() < 1e-9, "{m}");
    let (out, _) = run(&board(r#"NetReq("SIG", span_mm = 100, source = "x")"#, RAIL), core);
    let v = out.verdicts.iter().find(|v| v.property == pcbc_model::Property::Span).unwrap();
    assert_eq!((v.status, v.stage), (pcbc_model::Status::Pass, pcbc_model::Stage::Place));
    assert!(!out.facts.iter().any(|f| f.code == "place.span"));
}

/// A connector whose pin P1 lands two pads, the first in file order the farther one.
const DUAL_SYM: &str = r#"(kicad_symbol_lib (version 20251024)
  (symbol "J" (symbol "J_1_1"
    (pin passive line (at 0 0 0) (name "P1") (number "1"))
    (pin passive line (at 0 0 0) (name "P2") (number "2")))))"#;

const DUAL_MOD: &str = r#"(footprint "DUAL" (property "LCSC Part" "C9")
  (fp_rect (start -6 -1) (end 6 3) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
  (pad "1" smd rect (at 5 0) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "1" smd rect (at -5 0) (size 1 1) (layers "F.Cu" "F.Mask"))
  (pad "2" smd rect (at 0 2) (size 1 1) (layers "F.Cu" "F.Mask")))"#;

const DUAL_PART: &str = r#"part = Component(name = "DUAL", prefix = "J", device = "connector", mpn = "DUAL", manufacturer = "Acme", lcsc = "C9")"#;

fn dual_files() -> [(&'static str, &'static str); 3] {
    [("parts/dual/part.star", DUAL_PART), ("parts/dual/dual.kicad_sym", DUAL_SYM), ("parts/dual/dual.kicad_mod", DUAL_MOD)]
}

/// A length's lower bound runs between the nearest pads of each station's pin (a route may land on any of them): J2.P1's
/// first pad is 15 mm from U1.IN, its second 5 mm, so a 10 mm budget holds (refutation round 4: the first pad gave a
/// false 'no route can meet it'). Fails when a station is its first pad.
#[test]
fn a_length_bound_runs_between_the_nearest_pads_of_each_station() {
    let extra = r#"DUAL = part("parts/dual")
DUAL("J2", P1 = SIG, P2 = GND)
Path("SIG", "U1.IN", "J2.P1", length_mm = 10, source = "x")"#;
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"J2\", at=(21, 9.5))\nPlace(\"J1\", at=(10, 30))\n";
    let (out, _) = run_with(&board(extra, RAIL), core, &dual_files());
    assert!(!out.facts.iter().any(|f| f.code == "place.length_bound"), "{:#?}", out.facts);
    let b = out.record.lengths[0].bound_mm.unwrap();
    assert!((b - 5.0).abs() < 1e-9, "{b}");
}

/// A Bus's (or a Pair's) length budget holds each member: a member of more than two pads by its one Path's stations,
/// with a verdict of its own (refutation round 4: such members were dropped and a Pair's length had no verdict).
/// Fails when a member of more than two pads is skipped.
#[test]
fn a_bus_members_length_is_bounded_through_its_path() {
    let extra = r#"DUAL = part("parts/dual")
DUAL("J2", P1 = SIG, P2 = GND)
Path("SIG", "U1.IN", "J2.P1")
Bus("SIG", "OUT", length_mm = 1, source = "x")"#;
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"J2\", at=(21, 9.5))\nPlace(\"J1\", at=(10, 30))\n";
    let (out, _) = run_with(&board(extra, RAIL), core, &dual_files());
    let f = out.facts.iter().find(|f| f.code == "place.length_bound").unwrap_or_else(|| panic!("{:#?} {:#?}", out.facts, out.record.lengths));
    assert!(f.message.starts_with("Bus("), "{f:?}");
    let v = out.verdicts.iter().find(|v| v.property == pcbc_model::Property::Length && v.req.starts_with("Bus(")).expect("a Bus length verdict");
    assert_eq!((v.status, v.stage), (pcbc_model::Status::Fail, pcbc_model::Stage::Place));
}

/// A fiducial whose corner spot is blocked walks inward only as far as the inset from the far side: a keep-out across
/// the whole top row would let the top-right spot walk past the left inset (refutation round 4: blinky's FID3 walked to
/// 1.85 mm from the far edge). Every fiducial stands the inset in and none is under it. Fails when the walk has no
/// inset wall.
#[test]
fn a_blocked_fiducial_never_walks_past_the_far_inset() {
    let core = "Outline(at=(0, 0), width=20, height=20)\nPlace(\"U1\", at=(10, 13))\nKeepout(\"K\", box=(3, 0, 20, 6), no=[\"footprints\"], layers=\"all\")\n";
    let (out, _) = run(&board("", RAIL), core);
    assert!(!out.facts.iter().any(|f| f.code == "place.fiducial_edge"), "{:#?}", out.facts);
    let ins = nm(3.35 + 1.0);
    for f in &out.record.fiducials {
        let (x, y) = f.at.unwrap();
        let (x, y) = (nm(x), nm(y));
        assert!(x >= ins && nm(20.0) - x >= ins && y >= ins && nm(20.0) - y >= ins, "{f:?}");
    }
}

// ------------------------------------------------------------------------------------------- Refutation round 5

/// A declared outline with no lock: every draft stands inside it (round 5's blocker: the first unanchored draft stood
/// centred on the outline's corner, every later one walked only right of or below what was placed, and every part got
/// `place.no_spot`). With an edge part docked first, the drafts still find the free room inside. Fails when an
/// unanchored draft is placed beside the placement alone.
#[test]
fn a_declared_outline_drafts_its_unanchored_parts_inside_it() {
    for core in [
        "Outline(at=(0, 0), width=30, height=30)\n",
        "Outline(at=(0, 0), width=40, height=40)\nPlace(\"J1\", edge=\"left\")\n",
    ] {
        let (out, _) = run(&board("", RAIL), core);
        assert!(crate::ok(&out.facts), "{core}: {:#?}", out.facts);
        let o = out.outline.unwrap();
        for (r, p) in &out.poses {
            let p = p.unwrap_or_else(|| panic!("{core}: {r} not placed"));
            assert!(o.contains(&p.place_rect(&out.keeps[r])), "{core}: {r} at {p:?} outside {o:?}");
        }
    }
}

/// A part that finds no spot names what blocked the candidates it tried, by how many (§7b, §18.3): an outline too
/// small for the board leaves parts out, and each `place.no_spot` counts its blockers. Fails when a fact is written with
/// no counts.
#[test]
fn a_part_with_no_spot_names_what_blocks_it() {
    // 5 mm: the first parts stand and the later find no room beside them; 2 mm: nothing fits, not even the first.
    for side in [5, 2] {
        let (out, _) = run(&board("", RAIL), &format!("Outline(at=(0, 0), width={side}, height={side})\n"));
        let spots: Vec<&pcbc_model::Fact> = out.facts.iter().filter(|f| f.code == "place.no_spot").collect();
        assert!(!spots.is_empty(), "{:#?}", out.facts);
        for f in spots {
            assert!(f.message.contains("of the candidates tried, ") && f.message.contains(" by "), "{side} mm: {f:?}");
        }
    }
}

/// An objective that drafts every part as far east as it can stand, counting its full scores; with `bound`, its lower
/// bound is its score.
struct East(std::rc::Rc<std::cell::Cell<usize>>, bool);

impl crate::objective::Objective for East {
    fn name(&self) -> String {
        "east".into()
    }
    fn tiers(&self) -> Vec<String> {
        vec!["-x mm".into()]
    }
    fn score(&self, _: &crate::scene::Scene, _: usize, pose: &pcbc_model::layout::Pose, _: Option<&crate::objective::Relation>) -> crate::objective::Score {
        self.0.set(self.0.get() + 1);
        crate::objective::Score(vec![-pcbc_model::layout::mm(pose.at.0)])
    }
    fn bound(&self, _: &crate::scene::Scene, _: usize, pose: &pcbc_model::layout::Pose, _: Option<&crate::objective::Relation>) -> Option<crate::objective::Score> {
        self.1.then(|| crate::objective::Score(vec![-pcbc_model::layout::mm(pose.at.0)]))
    }
}

impl crate::objective::MakeObjective for East {
    fn make<'p>(&self, _cx: &crate::objective::Context<'p, '_>) -> Box<dyn crate::objective::Objective + 'p> {
        Box::new(East(self.0.clone(), self.1))
    }
}

/// The objective is the seam step 5's router plugs into (§18.4): a placement given another objective drafts by it (the
/// decap stands east of its IC instead of by its supply pin), names it and its tiers in the record, and still measures
/// the decap's loop by physics; a lower bound no better than the best so far skips the full score and changes nothing.
/// Fails when `place` ignores `Input::objective`, or the engine ignores `bound`.
#[test]
fn another_objective_drafts_the_board_and_physics_still_measures_it() {
    let (design, compiled, verdicts, core, _) = load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    let run_by = |o: Option<&dyn crate::objective::MakeObjective>| {
        place(&Input { design: &design, compiled: compiled.as_ref(), verdicts: &verdicts, core: &core, title: "t", fiducial_land: None, net_names: None, objective: o })
    };
    let physics = run_by(None);
    let (plain, bounded) = (East(Default::default(), false), East(Default::default(), true));
    let east = run_by(Some(&plain));
    let east_b = run_by(Some(&bounded));
    let x = |o: &Output, r: &str| o.poses[r].unwrap().at.0;
    assert!(x(&physics, "C1") < x(&physics, "U1"), "physics: the decap by U1's VDD pin, on its west side");
    assert!(x(&east, "C1") > x(&east, "U1"), "east: the decap east of U1");
    assert_eq!(east.record.objective, "east");
    assert_eq!(east.record.tiers, "-x mm");
    let c1 = east.record.loops.iter().find(|l| l.name == "decap C1").unwrap();
    assert!(c1.nh.is_some() && c1.checker.contains("Hoer-Love"), "{c1:?}");
    assert_eq!(east.poses, east_b.poses, "a bound changes nothing");
    assert!(bounded.0.get() < plain.0.get(), "the bound skipped full scores: {} against {}", bounded.0.get(), plain.0.get());
}

/// A board of six resistors hung on one IC pin: the drafts leave each reference a spot (the references' room, after
/// every physics tier), where packing keep against keep left most hidden (round 5: node printed 8 of 31). Fails when
/// the room is left out of the score.
#[test]
fn drafts_leave_their_references_room() {
    let mut b = board("", RAIL);
    for k in 2..8 {
        b.push_str(&format!("Resistor(\"R{k}\", \"10k\", package = \"0402\", mpn = \"Y\", lcsc = \"C3\", p1 = OUT, p2 = GND)\n"));
    }
    let (out, _) = run(&b, "Place(\"U1\", at=(10, 10))\n");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    let hidden: Vec<&str> = out.record.refs.iter().filter(|r| r.at.is_none()).map(|r| r.reference.as_str()).collect();
    assert!(hidden.is_empty(), "hidden: {hidden:?}\n{:#?}", out.record.refs);
    use crate::objective::PhysicsScore;
    let roomy = PhysicsScore { ref_room: 0.0, airwire_mm: 100.0, ..PhysicsScore::default() };
    let tight = PhysicsScore { ref_room: 1.0, airwire_mm: 0.0, ..PhysicsScore::default() };
    let near = PhysicsScore { loop_nh: 1.0, ref_room: 1.0, ..PhysicsScore::default() };
    assert_eq!(roomy.order(&tight), std::cmp::Ordering::Less);
    assert_eq!(near.order(&PhysicsScore { loop_nh: 2.0, ..PhysicsScore::default() }), std::cmp::Ordering::Less, "physics first");
}

/// An easyeda2kicad symbol (it records an `LCSC Part`) types every EasyEDA power pin `power_in`, a converter's output
/// too: such a pin states no direction, so it is no load and the fact says why (round 5: the waist board's TPS63001
/// VOUT took nine decaps silently). Fails when the symbol's `power_in` is read as a load.
#[test]
fn an_easyeda_power_pin_is_no_load_until_its_role_is_stated() {
    let sym = IC_SYM.replace("(symbol \"IC\" ", "(symbol \"IC\" (property \"LCSC Part\" \"C1\") ");
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[("parts/ic/ic.kicad_sym", &sym)]);
    let f = out.facts.iter().find(|f| f.code == "place.load_role").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert!(f.message.contains("easyeda2kicad") && f.message.contains("VDD"), "{f:?}");
    assert!(out.record.loads.is_empty(), "{:#?}", out.record.loads);
    // The datasheet's role in part.star settles it.
    let part = format!("{IC_PART}\n").replace(", lcsc = \"C1\")", ", lcsc = \"C1\", pin_roles = {\"VDD\": \"power_in\"}, pin_roles_source = \"x\")");
    let (out, _) = run_with(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n", &[("parts/ic/ic.kicad_sym", &sym), ("parts/ic/part.star", &part)]);
    assert_eq!(out.record.loads.iter().map(|l| l.pin.as_str()).collect::<Vec<_>>(), ["U1.VDD"], "{:#?}", out.facts);
}

/// The facts the round-4 fixes added, each raised where it applies (round 5 found each could be removed with every test
/// passing): a pinned fiducial nearer the edge than the fab's inset; a load no decap serves; a Pair member of more
/// than two pads with no Path; a fab profile with no copper; a reference the font table does not hold.
#[test]
fn each_new_fact_is_raised_where_it_applies() {
    let core = "Outline(at=(0, 0), width=30, height=30)\nPlace(\"U1\", at=(15, 15))\nFiducial(\"FID1\", at=(2, 2))\n";
    let (out, _) = run(&board("", RAIL), core);
    let f = out.facts.iter().find(|f| f.code == "place.fiducial_edge").unwrap_or_else(|| panic!("{:#?}", out.facts));
    assert!(f.message.starts_with("FID1 at (2, 2)") && f.is_error(), "{f:?}");
    let two = r#"IC("U3", VDD = V3, GND = GND, IN = OUT, OUT = SIG)"#;
    let (out, _) = run(&board(two, RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"U3\", at=(30, 10))\n");
    assert!(out.facts.iter().any(|f| f.code == "place.load_undecoupled"), "{:#?}", out.record.loads);
    let pair = r#"DUAL = part("parts/dual")
DUAL("J2", P1 = SIG, P2 = GND)
Pair("SIG", "OUT", length_mm = 50, source = "x")"#;
    let (out, _) = run_with(&board(pair, RAIL), "Place(\"U1\", at=(10, 10))\n", &dual_files());
    assert!(out.facts.iter().any(|f| f.code == "place.length_member" && f.message.contains("SIG")), "{:#?}", out.facts);
    let (mut design, compiled, verdicts, core, _) = load(&board("", RAIL), "");
    design.board.as_mut().unwrap().fab.stack.retain(|s| !matches!(s, pcbc_model::StackItem::Copper { .. }));
    let out = place(&Input { design: &design, compiled: compiled.as_ref(), verdicts: &verdicts, core: &core, title: "t", fiducial_land: None, net_names: None, objective: None });
    assert!(out.facts.iter().any(|f| f.code == "place.no_copper") && out.poses.is_empty(), "{:#?}", out.facts);
    let odd = board("", RAIL).replace("Resistor(\"R1\"", "Resistor(\"R\u{e9}1\"");
    let (out, _) = run(&odd, "Place(\"U1\", at=(10, 10))\n");
    assert!(out.facts.iter().any(|f| f.code == "place.font" && f.message.contains('\u{e9}')), "{:#?}", out.facts);
}

/// A declared `Loop(max_nh=)` is measured at place on its own stations and judged without its parts' ESL, which is
/// stated (`place.esl`); an estimate over the budget is `place.loop_over_budget`. Fails when the stated loop is not
/// measured, or the ESL is not stated.
#[test]
fn a_declared_loop_is_measured_and_its_missing_esl_stated() {
    let lp = r#"Loop("C1.1", "U1.VDD", "U1.GND", "C1.2", max_nh = 0.01, source = "x")"#;
    let (out, _) = run(&board(lp, RAIL), "Place(\"U1\", at=(10, 10))\n");
    let rec = out.record.loops.iter().find(|l| l.name.starts_with("Loop(")).unwrap_or_else(|| panic!("{:#?}", out.record.loops));
    assert!(rec.nh.is_some_and(|v| v > 0.01) && rec.limit_nh == Some(0.01), "{rec:?}");
    assert!(out.facts.iter().any(|f| f.code == "place.loop_over_budget" && f.message.starts_with("Loop(")), "{:#?}", out.facts);
    assert!(out.facts.iter().any(|f| f.code == "place.esl" && f.message.starts_with("Loop(")), "{:#?}", out.facts);
}

/// The plane's copper bounds the loop model as it bounds a routed board's (`loop_measure::close`): a keepout that bars
/// the pour under the decap's loop withholds its number with the fact (round 5: placement assumed image return over
/// any declared plane). Fails when the placement's loop skips the plane's screen.
#[test]
fn a_keepout_that_bars_the_pour_under_a_loop_withholds_its_number() {
    let core = "Place(\"U1\", at=(10, 10))\nPlace(\"C1\", at=(7, 9.5), rotate=90)\nKeepout(\"NOPOUR\", box=(0, 0, 30, 30), no=[\"copperpour\"], layers=\"all\")\n";
    let (out, _) = run(&board("", RAIL), core);
    let c1 = out.record.loops.iter().find(|l| l.name == "decap C1").unwrap();
    assert!(c1.nh.is_none() && c1.notes.iter().any(|n| n.contains("has no copper")), "{c1:?}");
    let (out, _) = run(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"C1\", at=(7, 9.5), rotate=90)\n");
    assert!(out.record.loops.iter().find(|l| l.name == "decap C1").unwrap().nh.is_some());
}

/// The move engine reports what a move shifts: the parts hung on the moved one, and the generated items (the derived
/// outline, the fiducials) as knock-ons; an accepted lock with room moves, and the search for its room has no bound of
/// its own. Fails when a knock-on goes unreported.
#[test]
fn a_move_reports_every_knock_on() {
    let (design, compiled, verdicts, core, _) = load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"J1\", at=(30, 10))\n");
    let input = Input { design: &design, compiled: compiled.as_ref(), verdicts: &verdicts, core: &core, title: "t", fiducial_land: Some(land()), net_names: None, objective: None };
    let to = pcbc_model::layout::Pose { at: (nm(60.0), nm(40.0)), turn: pcbc_model::layout::Turn::R0 };
    let m = crate::moves::move_part(&input, "U1", to, &[]).expect("a free move");
    assert!(m.outline.is_some(), "the derived outline grew");
    assert!(m.changes.iter().any(|c| c.reference.starts_with("FID") && c.kind == "knock_on"), "{:#?}", m.changes);
    let onto = pcbc_model::layout::Pose { at: (nm(30.0), nm(10.0)), turn: pcbc_model::layout::Turn::R0 };
    let m = crate::moves::move_part(&input, "U1", onto, &["J1".to_string()]).expect("accepted");
    assert_eq!(kind_of(&m, "J1").as_deref(), Some("accepted"));
}

/// A draft whose signal nets have no earlier pad is anchored by its supplies, not left unanchored (round 5: buck's
/// converter stood beside the placement because its signal nets were placed after it). Fails when a part with
/// signal nets is anchored by them alone.
#[test]
fn a_draft_with_no_earlier_signal_is_anchored_by_its_supply() {
    let extra = r#"X = Net("X")
Y = Net("Y")
IC("U0", VDD = V3, GND = GND, IN = X, OUT = Y)"#;
    let (out, _) = run(&board(extra, RAIL), "Place(\"U0\", at=(10, 10))\n");
    assert!(crate::ok(&out.facts), "{:#?}", out.facts);
    assert!(!out.facts.iter().any(|f| f.code == "place.unanchored" && f.items.contains(&"U1".to_string())), "{:#?}", out.facts);
    let (u0, u1) = (out.poses["U0"].unwrap(), out.poses["U1"].unwrap());
    assert!(crate::loops::octile(u0.at, u1.at) < 6.0, "U1 by U0's supply pin: {u0:?} {u1:?}");
}

/// The record reads each plane against the final outline: `Physics::set_outline` re-measures every loop (and empties
/// the cache), so an outline that leaves the decap's loop with no plane copper under it withholds the number. Fails
/// when the outline is not read again.
#[test]
fn the_record_reads_the_plane_against_the_final_outline() {
    let (out, _) = run(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    let (design, compiled, _, core, _) = load(&board("", RAIL), "Place(\"U1\", at=(10, 10))\n");
    let (feet, _) = crate::foot::feet(&design);
    let mut scene = crate::scene::Scene::new(feet, core.keepouts.clone(), None, nm(0.2));
    for r in ["U1", "C1"] {
        let i = scene.feet.iter().position(|f| f.reference == r).unwrap();
        scene.commit(i, pose(&out, r));
    }
    let rank: Vec<usize> = (0..scene.feet.len()).collect();
    let mut obj = crate::objective::Physics::new(&design, &scene, &rank, crate::decoupling::Decoupling::of(&design, compiled.as_ref(), &scene));
    let c = scene.feet.iter().position(|f| f.reference == "C1").unwrap();
    let p = pose(&out, "C1");
    assert!(obj.decap_loop(&scene, c, &p).best.is_some());
    obj.set_outline(Some(pcbc_model::layout::Rect::new(nm(40.0), nm(40.0), nm(50.0), nm(50.0))));
    let got = obj.decap_loop(&scene, c, &p);
    assert!(got.best.is_none() && got.refused.iter().any(|r| r.contains("has no copper")), "{got:?}");
}

/// Each decap is drafted straight after a load of its rail (owner, 2026-11-07, docs/rust-architecture.md §23 #31): the
/// decaps are dealt to the loads in base order, each to the load with the fewest so far (a relation decap counting for
/// the load its line names), ties to the load scheduled first; a relation decap keeps its relation's place. Fails when
/// the decaps keep their base places (after U2, which then crowds U1's pin first) or are dealt otherwise.
#[test]
fn each_decap_is_drafted_straight_after_a_load_of_its_rail() {
    let extra = r#"OUT2 = Net("OUT2")
IC("U2", VDD = V3, GND = GND, IN = SIG, OUT = OUT2)
Capacitor("C2", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Capacitor("C3", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)
Capacitor("C4", "100nF", package = "0402", mpn = "X", lcsc = "C2", p1 = V3, p2 = GND)"#;
    let core = "Place(\"C4\", to=\"U2.VDD\")\n";
    let (design, compiled, _, core, _) = load(&board(extra, RAIL), core);
    let (feet, _) = crate::foot::feet(&design);
    let scene = crate::scene::Scene::new(feet, Vec::new(), None, nm(0.2));
    let (dec, _) = crate::engine::bind(&core, &scene);
    let decoupling = crate::decoupling::Decoupling::of(&design, compiled.as_ref(), &scene);
    let (slots, _) = crate::engine::schedule(&scene, &dec, scene.feet.len(), &decoupling);
    let order: Vec<&str> = slots
        .iter()
        .map(|s| match s {
            crate::engine::Slot::One(i) => scene.feet[*i].reference.as_str(),
            crate::engine::Slot::Group(..) => panic!("no edge part here"),
        })
        .collect();
    assert_eq!(order, ["U1", "C1", "C2", "U2", "C3", "C4", "J1", "R1"]);
    // The draft serves what the deal meant: each load its own decaps, C4 at U2.
    let (out, _) = run(&board(extra, RAIL), "Place(\"U1\", at=(10, 10))\nPlace(\"C4\", to=\"U2.VDD\")\n");
    let served: std::collections::BTreeMap<&str, &Vec<String>> =
        out.record.loads.iter().map(|l| (l.pin.as_str(), &l.decaps)).collect();
    assert_eq!(served["U1.VDD"], &vec!["C1".to_string(), "C2".to_string()], "{served:?}");
    assert_eq!(served["U2.VDD"], &vec!["C3".to_string(), "C4".to_string()], "{served:?}");
}
