//! The place engine on the four examples (copied, with their converted layout.core.star): every part placed with no
//! placement error, every origin on the grid, no two keeps sharing area, the board decompiling to gen, and gen's
//! decision lines a fixed point when pasted into the core (all, each alone, random subsets).

use pcbc_model::layout::on_grid;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Loaded {
    design: pcbc_model::Design,
    compiled: Option<pcbc_model::compiled::Compiled>,
    verdicts: Vec<pcbc_model::Verdict>,
    dir: PathBuf,
}

fn load(name: &str) -> Loaded {
    let dir = root().join("examples").join(name);
    let board = dir.join(format!("{name}.star"));
    let design = pcbc_lang::load_board(&board);
    let r = pcbc_check::check(&design);
    let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved).expect("a board");
    Loaded { design, compiled: Some(c.compiled), verdicts: c.verdicts, dir }
}

fn land() -> pcbc_place::FiducialLand {
    let file = pcbc_lang::fiducial_land(1.0, 2.0).unwrap();
    pcbc_place::FiducialLand { text: pcbc_lang::stdlib_footprint(&file).unwrap().to_string(), file }
}

fn place(l: &Loaded, core_text: &str) -> pcbc_place::Output {
    let load = pcbc_lang::layout_from_text(&l.dir, core_text);
    assert!(load.facts.is_empty(), "{:?}", load.facts);
    pcbc_place::place(&pcbc_place::Input {
        design: &l.design,
        compiled: l.compiled.as_ref(),
        verdicts: &l.verdicts,
        core: &load.core,
        title: "t",
        fiducial_land: Some(land()),
        net_names: None,
        objective: None,
    })
}

/// What a run decided: every pose, the outline, and the silk (each reference field, each library drawing left out,
/// each mark drawn).
fn poses(out: &pcbc_place::Output) -> String {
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

fn decision_lines(gen: &str) -> Vec<String> {
    gen.lines()
        .filter(|l| ["Place(", "Outline(", "Fiducial(", "Keepout(", "Ref(", "SilkCircle(", "SilkPoly("].iter().any(|p| l.starts_with(p)))
        .map(|l| l.split("  #").next().unwrap().to_string())
        .collect()
}

/// The core with `extra` lines replacing the lines of the same key.
fn with(core: &str, extra: &[String]) -> String {
    let key = |l: &str| -> Option<String> {
        for p in ["Place(\"", "Fiducial(\"", "Keepout(\"", "Ref(\""] {
            if let Some(r) = l.strip_prefix(p) {
                return Some(format!("{p}{}\"", r.split('"').next().unwrap()));
            }
        }
        if l.starts_with("SilkCircle(") || l.starts_with("SilkPoly(") {
            return Some(l.to_string());
        }
        l.starts_with("Outline(").then(|| "Outline(".to_string())
    };
    let keys: Vec<String> = extra.iter().filter_map(|l| key(l)).collect();
    let mut out: Vec<String> =
        core.lines().filter(|l| key(l).is_none_or(|k| !keys.contains(&k))).map(str::to_string).collect();
    out.extend(extra.iter().cloned());
    out.join("\n") + "\n"
}

#[test]
#[ignore = "slow tier (every gen line of four examples pasted, each alone and in subsets): cargo test -- --ignored"]
fn every_example_places_clean_and_its_gen_lines_are_a_fixed_point() {
    for name in ["blinky", "buck", "c3_usb", "node"] {
        let l = load(name);
        let core = std::fs::read_to_string(l.dir.join("layout.core.star")).unwrap();
        let out = place(&l, &core);
        let errors: Vec<String> =
            out.facts.iter().filter(|f| f.is_error() && f.code.starts_with("place.")).map(|f| format!("[{}] {}", f.code, f.message)).collect();
        assert!(errors.is_empty(), "{name}: {errors:#?}");
        let mut keeps = Vec::new();
        for (r, p) in &out.poses {
            let p = p.unwrap_or_else(|| panic!("{name}: {r} not placed"));
            assert!(on_grid(p.at.0) && on_grid(p.at.1), "{name}: {r} {p:?}");
            keeps.push((r.clone(), p.place_rect(&out.keeps[r])));
        }
        for i in 0..keeps.len() {
            for j in i + 1..keeps.len() {
                assert!(!keeps[i].1.overlaps(&keeps[j].1), "{name}: {} and {}", keeps[i].0, keeps[j].0);
            }
        }
        // Pads of two parts keep the fab's pad-to-pad clearance (an EasyEDA courtyard is the body: its pads stand
        // outside it, so courtyards alone do not hold this).
        let clearance = pcbc_model::layout::nm(l.design.board.as_ref().unwrap().fab.limits.smd_pad_clearance.value);
        let (feet, _) = pcbc_place::foot::feet(&l.design);
        let pads: Vec<(String, pcbc_model::layout::Rect)> = feet
            .iter()
            .flat_map(|f| {
                let p = out.poses[&f.reference].unwrap();
                f.pads.iter().map(move |pad| (f.reference.clone(), pad.world_copper(&p)))
            })
            .collect();
        for i in 0..pads.len() {
            for j in i + 1..pads.len() {
                if pads[i].0 != pads[j].0 {
                    assert!(pads[i].1.gap(&pads[j].1) >= clearance, "{name}: pads of {} and {} closer than {clearance} nm", pads[i].0, pads[j].0);
                }
            }
        }
        let want = poses(&out);
        let lines = decision_lines(&out.gen);
        let check = |extra: &[String], what: &str| {
            let again = place(&l, &with(&core, extra));
            assert_eq!(poses(&again), want, "{name}, {what}");
        };
        check(&lines, "every line");
        for line in &lines {
            check(std::slice::from_ref(line), line);
        }
        let mut seed: u64 = 11;
        for k in 0..8 {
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
}

/// The examples as cut to intent, against what refutation round 4 found on them: every fiducial centre stands the
/// cited inset (JLC's 3.35 mm plus half the 2 mm mask opening) inside the outline it ends up in (blinky's FID3 stood
/// 1.85 mm from the edge); the antenna's keep-out is the board's west edge and no part stands past it (c3_usb's decaps
/// had pushed it 7.5 mm out); every edge part's mating face is on the outline's side to the grid (they stood 0.35 to
/// 1.45 mm in); every decap serves a power_in pin and every load on a rail with decaps is served (decaps served EN, CSB
/// and the LDO's output, the module's 3V3 none); buck's SW span is judged at place.
#[test]
fn the_examples_hold_what_refutation_round_4_found() {
    for name in ["blinky", "buck", "c3_usb", "node"] {
        let l = load(name);
        let core = std::fs::read_to_string(l.dir.join("layout.core.star")).unwrap();
        let out = place(&l, &core);
        let o = out.outline.unwrap();
        let ins = pcbc_model::layout::nm(3.35 + 1.0);
        assert!(out.record.fiducials.len() >= 3, "{name}: {:#?}", out.facts);
        for f in &out.record.fiducials {
            let (x, y) = f.at.unwrap();
            let (x, y) = (pcbc_model::layout::nm(x), pcbc_model::layout::nm(y));
            assert!(x - o.x0 >= ins && o.x1 - x >= ins && y - o.y0 >= ins && o.y1 - y >= ins, "{name}: {f:?} in {o:?}");
        }
        for p in out.record.parts.iter().filter(|p| p.how == "edge") {
            let c = p.courtyard.unwrap();
            let gaps = [c.0 - pcbc_model::layout::mm(o.x0), c.1 - pcbc_model::layout::mm(o.y0), pcbc_model::layout::mm(o.x1) - c.2, pcbc_model::layout::mm(o.y1) - c.3];
            let least = gaps.iter().copied().fold(f64::INFINITY, f64::min);
            assert!((-1e-9..0.05).contains(&least), "{name}: {} stands {least} mm in", p.reference);
        }
        if ["c3_usb", "node"].contains(&name) {
            assert_eq!(out.record.outline.as_ref().unwrap().sides["left"], "keepout ANTENNA", "{name}");
            assert_eq!(o.x0, 0, "{name}");
            for p in &out.record.parts {
                assert!(p.courtyard.unwrap().0 >= 0.0, "{name}: {} past the antenna's edge", p.reference);
            }
            let pins: Vec<&str> = out.record.loads.iter().map(|l| l.pin.as_str()).collect();
            assert!(pins.contains(&"U1.3V3") && pins.contains(&"U2.VIN"), "{name}: {pins:?}");
            assert!(!pins.iter().any(|p| ["U2.EN", "U2.VOUT", "U4.CSB"].contains(p)), "{name}: {pins:?}");
            for ld in &out.record.loads {
                assert!(!ld.decaps.is_empty(), "{name}: {} has no decap", ld.pin);
            }
            for lp in out.record.loops.iter().filter(|lp| lp.name.starts_with("decap ")) {
                assert!(pins.contains(&lp.stations[0].as_str()), "{name}: {} serves {}", lp.name, lp.stations[0]);
            }
        }
        // Every library drawing as the board prints it (whole, cut or left out) keeps the fab's 0.15 mm from every mask
        // opening, its own part's included, and from the library drawings of every other part (§4c "silkscreen to mask,
        // all of it"; refutation round 4: KiCad's passives print 0.10 mm from their own pads).
        let (feet, _) = pcbc_place::foot::feet(&l.design);
        let fps: std::collections::BTreeMap<String, pcbc_model::layout::BoardFootprint> = out
            .prims
            .iter()
            .filter_map(|p| match p {
                pcbc_model::layout::BoardPrim::Footprint(f) => Some((f.reference.clone(), f.clone())),
                _ => None,
            })
            .collect();
        let world = |p: &pcbc_model::layout::Pose, c: &pcbc_model::geom::Convex| {
            pcbc_model::geom::Convex::new(
                c.pts.iter().map(|q| {
                    let (x, y) = p.turn.apply_mm(*q);
                    (x + pcbc_model::layout::mm(p.at.0), y + pcbc_model::layout::mm(p.at.1))
                }).collect(),
                c.r,
            )
        };
        let mut ink: Vec<(String, Vec<pcbc_model::geom::Convex>)> = Vec::new();
        let mut masks: Vec<Vec<pcbc_model::geom::Convex>> = Vec::new();
        for f in &feet {
            let p = out.poses[&f.reference].unwrap();
            let bf = &fps[&f.reference];
            for pad in &f.pads {
                masks.push(pad.mask.iter().map(|c| world(&p, c)).collect());
            }
            for d in f.ink.iter().filter(|d| !bf.omit.contains(&d.index)) {
                let printed: Vec<pcbc_model::geom::Convex> = match bf.cut.iter().find(|c| c.index == d.index) {
                    Some(c) => c
                        .pieces
                        .iter()
                        .map(|(a, b)| {
                            let (wa, wb) = (p.place(*a), p.place(*b));
                            let m = pcbc_model::layout::mm;
                            pcbc_model::geom::Convex::new(vec![(m(wa.0), m(wa.1)), (m(wb.0), m(wb.1))], m(c.width) / 2.0)
                        })
                        .collect(),
                    None => d.ink.iter().map(|c| world(&p, c)).collect(),
                };
                ink.push((f.reference.clone(), printed));
            }
        }
        for (i, (r, a)) in ink.iter().enumerate() {
            for m in &masks {
                let g = pcbc_model::geom::gap_between(a, m);
                assert!(g >= 0.15 - 1e-6, "{name}: {r}'s silk {g} mm from a mask opening");
            }
            for (r2, b) in &ink[i + 1..] {
                if r2 != r {
                    let g = pcbc_model::geom::gap_between(a, b);
                    assert!(g >= 0.15 - 1e-6, "{name}: {r}'s silk {g} mm from {r2}'s");
                }
            }
        }
        if name == "buck" {
            let v = out.verdicts.iter().find(|v| v.property == pcbc_model::Property::Span).unwrap();
            assert_eq!(v.stage, pcbc_model::Stage::Place, "{v:?}");
            assert_eq!(v.status, pcbc_model::Status::Pass, "{v:?}");
        }
    }
}
