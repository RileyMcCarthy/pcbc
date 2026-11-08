//! The place stage's engine (docs/rust-architecture.md §18): `layout.core.star`'s decisions bound to the circuit, every
//! part placed in one pass (locks, edge parts docked with their `to=` trees, relations, the generator's first draft by
//! the physics objective), the outline declared or derived, the fab's fiducials, and the placement written as
//! `layout.gen.star` and the board primitives. Pure: no process, no environment, no file I/O; `pcbc-stage::place` reads
//! and writes.

pub mod attach;
pub mod decoupling;
pub mod engine;
pub mod emit;
pub mod font;
pub mod foot;
pub mod index;
pub mod loops;
pub mod moves;
pub mod objective;
pub mod outline;
pub mod placed;
pub mod room;
pub mod scene;
pub mod silk;

use crate::engine::{How, Slot};
use crate::objective::{Context, MakeObjective, Objective, Physics};
use crate::scene::Scene;
use pcbc_kicad::dru::Rule;
use pcbc_model::compiled::Compiled;
use pcbc_model::layout::{mm, mm_text, nm, BoardHeader, BoardPrim, LayoutCore, Pose, Rect, BOARD_VERSION};
use pcbc_model::num::Quantity;
use pcbc_model::verdict::Measure;
use pcbc_model::{Design, Fact, Property, Stage, Status, Unit, Verdict};
use serde::Serialize;
use std::collections::BTreeMap;

/// The fab profile's fiducial land, from pcbc's standard library: its file name and text.
#[derive(Clone, Debug)]
pub struct FiducialLand {
    pub file: String,
    pub text: String,
}

/// What placing a board takes.
pub struct Input<'a> {
    pub design: &'a Design,
    /// The compiled record (rail budgets): None when compile did not run.
    pub compiled: Option<&'a Compiled>,
    /// The verdicts so far (check's, refined by compile), which place refines where it measured.
    pub verdicts: &'a [Verdict],
    pub core: &'a LayoutCore,
    /// The board's title (its file stem): every uuid is named from it, as the sheet's are.
    pub title: &'a str,
    pub fiducial_land: Option<FiducialLand>,
    /// The name KiCad's netlist of the sheet gives each net (`/LED`, `GND`): the board's pads carry these, so KiCad's
    /// schematic parity reads the sheet and the board as one project. A net it does not name keeps its own.
    pub net_names: Option<BTreeMap<String, String>>,
    /// The objective the draft is made by (step 5's router plugs in here); None: `Physics`. The record and the
    /// verdicts are measured by `Physics` either way.
    pub objective: Option<&'a dyn MakeObjective>,
}

/// One part's place, as the record states it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Placed {
    pub reference: String,
    /// `lock`, `edge`, `relation`, `draft` or `fiducial`.
    pub how: String,
    /// mm, the origin; None when it found no legal pose.
    pub at: Option<(f64, f64)>,
    pub rotate: Option<u32>,
    pub courtyard: Option<(f64, f64, f64, f64)>,
}

/// A loop measured on the placement model.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoopRecord {
    /// `decap C1` or the `Loop()` requirement's id.
    pub name: String,
    pub stations: Vec<String>,
    pub nh: Option<f64>,
    /// The budget, nH, and the requirement it comes from.
    pub limit_nh: Option<f64>,
    pub req: Option<String>,
    pub checker: String,
    pub notes: Vec<String>,
}

/// A load's decoupling: the decaps that serve it and its least loop.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoadRecord {
    /// `REF.PIN`.
    pub pin: String,
    pub rail: String,
    pub decaps: Vec<String>,
    pub nh: Option<f64>,
    pub limit_nh: Option<f64>,
}

/// A net's span as placed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpanRecord {
    pub req: String,
    pub net: String,
    /// None when a pad's part is not placed.
    pub span_mm: Option<f64>,
    pub limit_mm: f64,
}

/// A length's octile lower bound.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LengthRecord {
    pub req: String,
    pub stations: Vec<String>,
    pub bound_mm: Option<f64>,
    pub limit_mm: f64,
}

/// The outline as the record states it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OutlineRecord {
    /// `declared` or `derived`.
    pub kind: String,
    /// mm: x0, y0, x1, y1.
    pub rect: (f64, f64, f64, f64),
    pub width_mm: f64,
    pub height_mm: f64,
    /// Each side and why it stands there.
    pub sides: BTreeMap<String, String>,
}

/// The placement as data: what `pcbc place --json` prints under `placement`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Record {
    pub parts: Vec<Placed>,
    pub outline: Option<OutlineRecord>,
    pub fiducials: Vec<Placed>,
    pub airwire_mm: f64,
    /// Says what airwire is.
    pub airwire: String,
    pub objective: String,
    pub loops: Vec<LoopRecord>,
    pub loads: Vec<LoadRecord>,
    pub spans: Vec<SpanRecord>,
    pub lengths: Vec<LengthRecord>,
    /// The objective's tiers, in the order they decide.
    pub tiers: String,
    /// How many parts each way: lock, edge, relation, draft.
    pub counts: BTreeMap<String, usize>,
    /// Every part that takes an orientation mark, and how it is marked.
    pub marks: Vec<silk::MarkRecord>,
    /// Every reference designator's place.
    pub refs: Vec<silk::RefRecord>,
    /// Every number the silk pass enforces, with its kind and source.
    pub silk_numbers: Vec<silk::NumberRecord>,
}

/// What placing a board gives.
pub struct Output {
    pub record: Record,
    pub prims: Vec<BoardPrim>,
    pub gen: String,
    /// The placed board, written from gen's primitive lines read back.
    pub board: String,
    pub dru: String,
    pub project: String,
    pub facts: Vec<Fact>,
    pub verdicts: Vec<Verdict>,
    /// The core as placed (the move engine edits it).
    pub core: LayoutCore,
    /// Every part's final pose by reference.
    pub poses: BTreeMap<String, Option<Pose>>,
    /// The outline (mm box in nm), when there is one.
    pub outline: Option<Rect>,
    /// Every part's keep box (its courtyard and its pads with half the pad clearance) in its own frame, by reference.
    pub keeps: BTreeMap<String, Rect>,
    /// Every footprint's library text by its source (what the board's bodies are copied from).
    pub library: BTreeMap<String, String>,
    /// The placed board as the copper judge reads it (docs/rust-architecture.md §24.1).
    pub placed: pcbc_model::placed::PlacedBoard,
}

/// No error among the facts.
pub fn ok(facts: &[Fact]) -> bool {
    !facts.iter().any(Fact::is_error)
}

/// Every net's placed pads joined by the shortest tree (octile, Prim's algorithm): the total airwire, mm.
fn airwire(scene: &Scene) -> f64 {
    let mut total = 0.0;
    for pads in scene.by_net.values() {
        let pts: Vec<(i64, i64)> =
            pads.iter().filter_map(|&(i, k)| Some(scene.feet[i].pads[k].world(&scene.poses[i]?))).collect();
        if pts.len() < 2 {
            continue;
        }
        let mut inside = vec![false; pts.len()];
        let mut best = vec![f64::INFINITY; pts.len()];
        best[0] = 0.0;
        for _ in 0..pts.len() {
            let Some(u) = (0..pts.len()).filter(|i| !inside[*i]).min_by(|a, b| best[*a].total_cmp(&best[*b])) else { break };
            inside[u] = true;
            total += best[u];
            for v in 0..pts.len() {
                if !inside[v] {
                    let d = loops::octile(pts[u], pts[v]);
                    if d < best[v] {
                        best[v] = d;
                    }
                }
            }
        }
    }
    total
}

/// A placed part with a pad on `net`, and its pose (what `Physics::span` measures the placed net with).
fn net_pads_placed(scene: &Scene, net: &str) -> Option<(usize, Pose)> {
    let pads = scene.by_net.get(net)?;
    let all = scene.feet.iter().enumerate().all(|(i, f)| !f.pads.iter().any(|p| p.net.as_deref() == Some(net)) || scene.placed[i]);
    let (i, _) = pads.first()?;
    all.then(|| (*i, scene.poses[*i].expect("placed")))
}

fn pin_name(scene: &Scene, (i, k): (usize, usize)) -> String {
    let f = &scene.feet[i];
    format!("{}.{}", f.reference, f.pads[k].pin.clone().unwrap_or_else(|| f.pads[k].number.clone()))
}

/// The rules placement owns, from the fab profile, each with its citation (docs/rust-architecture.md §18.7).
pub fn placement_rules(design: &Design) -> Vec<Rule> {
    let Some(b) = &design.board else { return Vec::new() };
    let l = &b.fab.limits;
    let cite = |n: &pcbc_model::Num| match &n.source {
        pcbc_model::Source::Fab { profile, cite } => format!("{profile}: {cite}"),
        pcbc_model::Source::Owner { cite } => format!("owner: {cite}"),
        pcbc_model::Source::Written { cite } => cite.clone().unwrap_or_default(),
    };
    let rule = |name: &str, constraint: &str, n: f64, condition: &str, source: String| Rule {
        name: name.into(),
        constraint: constraint.into(),
        min_mm: n,
        condition: condition.into(),
        source,
    };
    vec![
        rule("edge_clearance", "edge_clearance", l.edge_clearance.value, "", cite(&l.edge_clearance)),
        // KiCad reads silk against every layer (its manual: "the clearance between objects on silkscreen layers and
        // other objects"); F.Fab and F.CrtYd are never printed, so a silk drawing over them is no defect ("To allow
        // silkscreen objects to overlap (collide) with other objects, create a silk_clearance constraint with the min
        // value less than zero"). The printed pairs follow, each with its own number; the last matching rule wins.
        rule(
            "silk_unprinted",
            "silk_clearance",
            -1.0,
            "",
            "KiCad 9 manual, Custom design rules, silk_clearance: F.Fab and F.CrtYd are not printed (https://docs.kicad.org/9.0/en/pcbnew/pcbnew.html, read 2026-11-01)".into(),
        ),
        rule(
            "silk_to_silk",
            "silk_clearance",
            l.silk_clearance.value,
            "A.Layer == 'F.Silkscreen' && B.Layer == 'F.Silkscreen'",
            format!(
                "direction §4c G3: a mark keeps 0.20 mm, else the fab's {} mm, from other silk; the fab's number is the floor ({})",
                l.silk_clearance.value,
                cite(&l.silk_clearance)
            ),
        ),
        rule(
            "silk_to_edge",
            "silk_clearance",
            l.outline_tolerance.value,
            "A.Layer == 'Edge.Cuts' || B.Layer == 'Edge.Cuts'",
            format!("ink nearer a routed edge than its tolerance may be cut off: {}", cite(&l.outline_tolerance)),
        ),
        rule(
            "silk_to_mask",
            "silk_clearance",
            l.silk_clearance.value,
            "A.Type == 'Pad' || B.Type == 'Pad'",
            cite(&l.silk_clearance),
        ),
        rule(
            "courtyards",
            "courtyard_clearance",
            0.0,
            "",
            "courtyards may not overlap (KiCad's courtyard rule; docs/rust-architecture.md §18.10 question 1)".into(),
        ),
        rule("pth_hole_clearance", "hole_clearance", l.pth_hole_clearance.value, "", cite(&l.pth_hole_clearance)),
        // A non-plated hole (a connector's peg, a mounting hole) keeps the fab's NPTH number, not the PTH one: the last
        // matching rule wins (KiCad's custom rules), so this one follows the PTH rule.
        rule(
            "npth_hole_clearance",
            "hole_clearance",
            l.npth_hole_clearance.value,
            "A.Pad_Type == 'NPTH, mechanical' || B.Pad_Type == 'NPTH, mechanical'",
            cite(&l.npth_hole_clearance),
        ),
        rule("pad_hole_to_hole", "hole_to_hole", l.pad_hole_to_hole.value, "", cite(&l.pad_hole_to_hole)),
        rule(
            "pads_of_two_parts",
            "clearance",
            l.smd_pad_clearance.value,
            "A.Type == 'Pad' && B.Type == 'Pad' && A.Reference != B.Reference",
            cite(&l.smd_pad_clearance),
        ),
        rule(
            "pads_of_one_part",
            "clearance",
            0.0,
            "A.Type == 'Pad' && B.Type == 'Pad' && A.Reference == B.Reference",
            "a part's own pins are judged by compile against IPC-2221C's component-lead columns (part.pin_spacing), not by the fab's spacing between parts".into(),
        ),
    ]
}

/// The project file KiCad reads beside the board: the fab profile's minimums as the board's rules and the default net
/// class.
pub fn project_text(design: &Design) -> String {
    let Some(b) = &design.board else { return "{}\n".into() };
    let l = &b.fab.limits;
    let v = serde_json::json!({
        "board": { "design_settings": { "rules": {
            "min_clearance": l.clearance_min.value,
            "min_track_width": l.track_min.value,
            "min_copper_edge_clearance": l.edge_clearance.value,
            "min_silk_clearance": l.silk_clearance.value,
            "min_hole_clearance": l.pth_hole_clearance.value,
            "min_hole_to_hole": l.pad_hole_to_hole.value,
            "min_through_hole_diameter": l.via_drill_min.value,
            "min_via_diameter": l.via_diameter_min.value,
            "min_via_annular_width": l.via_annular_min.value,
            "min_text_height": l.silk_text.value,
            "min_text_thickness": l.silk_line.value
        } } },
        "meta": { "filename": "layout.kicad_pro", "version": 1 },
        "net_settings": { "classes": [ {
            "name": "Default",
            "clearance": l.clearance_min.value,
            "track_width": l.track_min.value,
            "via_diameter": b.fab.via.diameter.value,
            "via_drill": b.fab.via.drill.value
        } ] }
    });
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// Place a board.
pub fn place(input: &Input<'_>) -> Output {
    let design = input.design;
    let mut facts = Vec::new();
    let empty = |facts: Vec<Fact>| Output {
        record: Record {
            parts: Vec::new(),
            outline: None,
            fiducials: Vec::new(),
            airwire_mm: 0.0,
            airwire: String::new(),
            objective: String::new(),
            loops: Vec::new(),
            loads: Vec::new(),
            spans: Vec::new(),
            lengths: Vec::new(),
            tiers: String::new(),
            counts: BTreeMap::new(),
            marks: Vec::new(),
            refs: Vec::new(),
            silk_numbers: Vec::new(),
        },
        prims: Vec::new(),
        gen: String::new(),
        board: String::new(),
        dru: String::new(),
        project: String::new(),
        facts,
        verdicts: input.verdicts.to_vec(),
        core: input.core.clone(),
        poses: BTreeMap::new(),
        outline: None,
        keeps: BTreeMap::new(),
        library: BTreeMap::new(),
        placed: pcbc_model::placed::PlacedBoard::default(),
    };
    let Some(board) = &design.board else {
        facts.push(Fact::error("place.not_placed", "the board has no Board(): nothing is placed without a fab profile"));
        return empty(facts);
    };
    let fab = &board.fab;
    if loops::Model::of(fab).is_none() {
        facts.push(Fact::error(
            "place.no_copper",
            format!("the fab profile {} states no copper layer: nothing is placed, and no copper thickness is assumed", fab.name),
        ));
        return empty(facts);
    }
    let (feet, ffacts) = foot::feet(design);
    facts.extend(ffacts);
    let nparts = feet.len();
    let clearance = nm(fab.limits.edge_clearance.value);
    let mut scene =
        Scene::new(feet, input.core.keepouts.clone(), input.core.outline.as_ref().map(|o| o.rect), clearance);
    // A declared outline must reach the face of every keepout that names its side (`Keepout(edge=)`).
    if let Some(o) = input.core.outline.as_ref().map(|o| o.rect) {
        for k in input.core.keepouts.iter().filter(|k| k.edge.is_some()) {
            let s = k.edge.expect("filtered");
            let (face, side) = (k.rect.side(s), o.side(s));
            let reaches = if matches!(s, pcbc_model::layout::Side::Right | pcbc_model::layout::Side::Bottom) {
                face >= side
            } else {
                face <= side
            };
            if !reaches {
                facts.push(
                    Fact::error(
                        "place.keepout_edge",
                        format!(
                            "Keepout({:?}, edge={:?}): its face is at {} mm and the declared outline's {} side at {} mm, so the board runs past the keepout it says ends there",
                            k.name,
                            s.word(),
                            mm_text(face),
                            s.word(),
                            mm_text(side)
                        ),
                    )
                    .at(Some(k.at.clone())),
                );
            }
        }
    }
    let (decisions, bfacts) = engine::bind(input.core, &scene);
    facts.extend(bfacts);
    let decoupling = decoupling::Decoupling::of(design, input.compiled, &scene);
    let (slots, rank) = engine::schedule(&scene, &decisions, nparts, &decoupling);
    scene.refs = room::RefRoom::of(design, &scene.feet);
    let mut obj = Physics::new(design, &scene, &rank, decoupling);
    let drafter: Box<dyn Objective + '_> = match input.objective {
        Some(m) => m.make(&Context { design, compiled: input.compiled, physics: &obj, scene: &scene, rank: &rank }),
        None => Box::new(&obj),
    };
    let pass = engine::run(design, &mut scene, &decisions, &slots, drafter.as_ref());
    let (drafter_name, drafter_tiers) = (drafter.name(), drafter.tiers().join(", "));
    drop(drafter);
    facts.extend(pass.facts);
    // Fiducials, then the outline.
    let prov = outline::provisional(&scene, &pass.edge_lines);
    let mut fid_feet: Vec<usize> = Vec::new();
    let mut derived_with_fiducials: Option<Rect> = None;
    let mut ins = 0;
    let rule = fab.assembly.as_ref().and_then(|a| a.fiducials.clone());
    match (&rule, &input.fiducial_land, &prov) {
        (None, _, _) => facts.push(Fact::warning(
            "place.no_fiducial_rule",
            format!("the fab profile {} states no fiducials: none are placed", fab.name),
        )),
        (Some(r), None, _) => facts.push(Fact::warning(
            "place.fiducial_land",
            format!(
                "the fab profile's fiducial ({} mm copper in a {} mm mask opening) has no KiCad land pcbc vendors: none are placed",
                r.copper_mm, r.mask_mm
            ),
        )),
        (Some(r), Some(land), Some(p)) => {
            if let Some(lf) = foot::fiducial("FID", &land.file, &land.text, &foot::Clearances::of(design)) {
                ins = outline::inset(r);
                if input.core.outline.is_none() {
                    // A derived outline: each free side moves out by the fiducial's reach plus the inset, and the
                    // fiducials are then placed inside it exactly as a declared outline places them, so the derived
                    // outline pasted into the core, or a fiducial pinned, places them the same.
                    // Grown from the farther of the side and every placed part's keep (a fiducial at the corner then
                    // clears every part's keep, its reserved mark included, and stands the inset inside the edge).
                    let reach = lf.keep.x1.max(lf.keep.y1).max(-lf.keep.x0).max(-lf.keep.y0);
                    let g = pcbc_model::layout::grid_toward(reach + ins, 1);
                    let kb = (0..scene.feet.len())
                        .filter_map(|i| scene.poses[i].filter(|_| scene.placed[i]).map(|ps| scene.feet[i].world_keep(&ps)))
                        .reduce(|a, b| a.union(&b))
                        .unwrap_or(p.0);
                    let mut o = p.0;
                    for (s, why) in &p.1 {
                        if matches!(why, outline::SideWhy::Fit) {
                            match s {
                                pcbc_model::layout::Side::Left => o.x0 = o.x0.min(kb.x0) - g,
                                pcbc_model::layout::Side::Right => o.x1 = o.x1.max(kb.x1) + g,
                                pcbc_model::layout::Side::Top => o.y0 = o.y0.min(kb.y0) - g,
                                pcbc_model::layout::Side::Bottom => o.y1 = o.y1.max(kb.y1) + g,
                            }
                        }
                    }
                    let o = Rect::new(
                        pcbc_model::layout::grid_toward(o.x0, -1),
                        pcbc_model::layout::grid_toward(o.y0, -1),
                        pcbc_model::layout::grid_toward(o.x1, 1),
                        pcbc_model::layout::grid_toward(o.y1, 1),
                    );
                    let o = outline::hold_refs(o, &p.1, scene.ref_reach());
                    let saved = scene.outline;
                    scene.outline = Some(o);
                    let fixed = (o, outline::SIDES.iter().map(|s| (*s, outline::SideWhy::Declared)).collect());
                    let fd = outline::fiducials(&mut scene, r, &lf, &input.core.fiducials, &fixed);
                    scene.outline = saved;
                    facts.extend(fd.facts);
                    fid_feet = fd.feet;
                    derived_with_fiducials = Some(o);
                } else {
                    let fd = outline::fiducials(&mut scene, r, &lf, &input.core.fiducials, p);
                    facts.extend(fd.facts);
                    fid_feet = fd.feet;
                }
            }
        }
        _ => {}
    }
    let final_outline = derived_with_fiducials
        .or_else(|| prov.as_ref().map(|p| outline::hold_refs(outline::grown(p, &scene, &fid_feet, ins), &p.1, scene.ref_reach())));
    // Every fiducial, pinned or generated, measured against the outline it ends up in.
    if let (Some(r), Some(o)) = (&rule, &final_outline) {
        for f in outline::check_fiducials(&scene, &fid_feet, o, r) {
            let line = input.core.fiducials.iter().find(|d| f.items.contains(&d.name)).map(|d| d.at.clone());
            facts.push(f.at(line));
        }
    }
    // Records.
    let mut parts = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let order: Vec<usize> = slots
        .iter()
        .flat_map(|s| match s {
            Slot::One(i) => vec![*i],
            Slot::Group(e, ms) => std::iter::once(*e).chain(ms.iter().copied()).collect(),
        })
        .collect();
    let how_word = |h: &How| match h {
        How::Lock => "lock",
        How::Edge { .. } => "edge",
        How::Relation { .. } => "relation",
        How::Draft => "draft",
    };
    let placed = |scene: &Scene, i: usize, how: &str| -> Placed {
        let f = &scene.feet[i];
        let pose = scene.poses[i].filter(|_| scene.placed[i]);
        Placed {
            reference: f.reference.clone(),
            how: how.into(),
            at: pose.map(|p| (mm(p.at.0), mm(p.at.1))),
            rotate: pose.map(|p| p.turn.degrees()),
            courtyard: pose.map(|p| {
                let c = f.world_courtyard(&p);
                (mm(c.x0), mm(c.y0), mm(c.x1), mm(c.y1))
            }),
        }
    };
    for &i in &order {
        let w = how_word(&decisions[i].how);
        *counts.entry(w.to_string()).or_default() += 1;
        parts.push(placed(&scene, i, w));
    }
    let fiducials: Vec<Placed> = fid_feet.iter().map(|&i| placed(&scene, i, "fiducial")).collect();
    // Loops, loads, spans and lengths at the final poses, each plane's copper read against the final outline.
    obj.set_outline(final_outline);
    facts.extend(obj.facts.iter().cloned());
    let mut loops_rec = Vec::new();
    for (&c, d) in &obj.decaps {
        let Some(pose) = scene.poses[c].filter(|_| scene.placed[c]) else { continue };
        let objective::DecapLoop { best, refused } = obj.decap_loop(&scene, c, &pose);
        let f = &scene.feet[c];
        let mut notes = vec![format!(
            "{}'s ESL is not counted: its part states none, so the estimate is the loop's copper alone",
            f.reference
        )];
        if d.plane.is_none() {
            notes.push(format!("{} has no declared Plane under F.Cu: the ground step is a surface path", d.ground));
        }
        notes.extend(refused);
        let (nh, stations) = match best {
            Some((nh, load)) => {
                (Some(nh), vec![pin_name(&scene, load), pin_name(&scene, (c, d.rail_pad)), pin_name(&scene, (c, d.ground_pad))])
            }
            None => {
                notes.push(format!("no load on {} (a pin whose role is power_in) is placed", d.rail));
                (None, vec![pin_name(&scene, (c, d.rail_pad)), pin_name(&scene, (c, d.ground_pad))])
            }
        };
        if d.budget.is_none() {
            // Why this loop is not judged, named (a missing input is a fact, never a default).
            let rail = input.compiled.and_then(|c| c.rails.iter().find(|r| r.net == d.rail));
            notes.push(match rail.map(|r| &r.loop_max_nh) {
                Some(pcbc_model::compiled::Outcome::NotDerived { missing, reason }) => {
                    format!("no budget: {}'s loop budget is not derived ({reason}; missing {})", d.rail, missing.join(", "))
                }
                Some(_) => format!("no budget: {}'s loop budget is not derived", d.rail),
                None => format!("no budget: no Rail({:?}) is declared, so no transient over a load step bounds this loop", d.rail),
            });
        } else if nh.is_some() {
            facts.push(
                Fact::warning(
                    "place.esl",
                    format!(
                        "decap {}: its loop is judged against {}'s budget without its ESL, which its part.star does not state: the estimate is the loop's copper alone",
                        f.reference, d.rail
                    ),
                )
                .items([f.reference.clone()]),
            );
        }
        loops_rec.push(LoopRecord {
            name: format!("decap {}", f.reference),
            stations,
            nh,
            limit_nh: d.budget.as_ref().map(|b| b.0),
            req: d.budget.as_ref().map(|b| b.1.clone()),
            checker: obj.model.text(),
            notes,
        });
    }
    // Every load on a rail that has decaps: the decaps that serve it and its least loop; judged where the rail has a
    // budget.
    let mut loads_rec = Vec::new();
    for (rail, loads) in &obj.loads {
        let decaps: Vec<(&usize, &objective::Decap)> = obj.decaps.iter().filter(|(_, d)| &d.rail == rail).collect();
        if decaps.is_empty() {
            continue;
        }
        let budget = decaps[0].1.budget.clone();
        let covered = obj.coverage(&scene, rail, None);
        for &l in loads {
            if !scene.placed[l.0] {
                continue;
            }
            let got = covered.get(&l);
            let name = pin_name(&scene, l);
            match (got, &budget) {
                (Some((nh, _)), Some((limit, req))) if nh > limit => facts.push(
                    Fact::warning(
                        "place.loop_over_budget",
                        format!("{name}: its least decap loop is {nh:.3} nH on the placement model, over {rail}'s budget of {limit:.3} nH"),
                    )
                    .req(req)
                    .number("measured", Quantity { value: *nh, unit: Unit::NH })
                    .number("limit", Quantity { value: *limit, unit: Unit::NH }),
                ),
                (None, _) => facts.push(
                    Fact::warning(
                        "place.load_undecoupled",
                        format!("{name}: no decap on {rail} serves it (each decap serves the load its loop is least to)"),
                    )
                    .items([name.clone()]),
                ),
                _ => {}
            }
            loads_rec.push(LoadRecord {
                pin: name,
                rail: rail.clone(),
                decaps: got.map(|g| g.1.iter().map(|c| scene.feet[*c].reference.clone()).collect()).unwrap_or_default(),
                nh: got.map(|g| g.0),
                limit_nh: budget.as_ref().map(|b| b.0),
            });
        }
    }
    let mut verdicts = input.verdicts.to_vec();
    for l in &obj.loops {
        let last = l.stations.iter().flatten().map(|s| s.0).max_by_key(|i| rank[*i]).unwrap_or(0);
        let nh = scene.poses[last].and_then(|p| obj.stated_steps(&scene, l, last, &p)).map(|st| loops::estimate(&obj.model, &st, l.plane.as_ref()));
        let (v, note) = match nh {
            Some(Ok(v)) => (Some(v), None),
            Some(Err(e)) => (None, Some(e)),
            None => (None, Some("a station's part is not placed".to_string())),
        };
        if let Some(v) = v {
            if v > l.limit {
                facts.push(
                    Fact::warning(
                        "place.loop_over_budget",
                        format!("{}: {v:.3} nH on the placement model, over its {:.3} nH", l.req, l.limit),
                    )
                    .req(&l.req),
                );
            }
            facts.push(
                Fact::warning(
                    "place.esl",
                    format!(
                        "{}: its loop is judged against {:.3} nH without its parts' own inductance (a capacitor's ESL, a package's), which no part.star states: the estimate is the loop's copper alone",
                        l.req, l.limit
                    ),
                )
                .req(&l.req),
            );
            for vd in verdicts.iter_mut().filter(|vd| vd.req == l.req && vd.property == Property::Inductance) {
                vd.evidence.push(Measure {
                    name: "placement model estimate (verify judges copper)".into(),
                    measured: Some(Quantity { value: v, unit: Unit::NH }),
                    limit: Some(Quantity { value: l.limit, unit: Unit::NH }),
                    at: None,
                });
            }
        }
        loops_rec.push(LoopRecord {
            name: l.req.clone(),
            stations: l.stations.iter().map(|s| pin_name(&scene, s[0])).collect(),
            nh: v,
            limit_nh: Some(l.limit),
            req: Some(l.req.clone()),
            checker: obj.model.text(),
            notes: note.into_iter().collect(),
        });
    }
    // Spans: the placement fixes every pad centre, so a span is measured, not bounded: pass or fail at place.
    let mut spans_rec = Vec::new();
    for sp in &obj.spans {
        let (m, all) = match net_pads_placed(&scene, &sp.net) {
            Some(p) => (obj.span(&scene, sp, p.0, &p.1).0, true),
            None => (None, false),
        };
        let m = m.filter(|_| all);
        if let Some(m) = m {
            let over = m > sp.limit;
            if over {
                facts.push(
                    Fact::error(
                        "place.span",
                        format!("{}: the farthest two pads of {} are {m:.3} mm apart, over its {:.3} mm span", sp.req, sp.net, sp.limit),
                    )
                    .req(&sp.req)
                    .number("measured", Quantity { value: m, unit: Unit::Mm })
                    .number("limit", Quantity { value: sp.limit, unit: Unit::Mm }),
                );
            }
            for vd in verdicts.iter_mut().filter(|vd| vd.req == sp.req && vd.property == Property::Span) {
                vd.evidence.push(Measure {
                    name: "the farthest two pad centres of the node (placement)".into(),
                    measured: Some(Quantity { value: m, unit: Unit::Mm }),
                    limit: Some(Quantity { value: sp.limit, unit: Unit::Mm }),
                    at: None,
                });
                vd.status = if over { Status::Fail } else { Status::Pass };
                vd.stage = Stage::Place;
                vd.checker = Some("pcbc placement: the farthest two pad centres of the node (straight line)".into());
                vd.reason = format!("the farthest two pads of {} are {m:.3} mm apart against {:.3} mm", sp.net, sp.limit);
            }
        } else {
            for vd in verdicts.iter_mut().filter(|vd| vd.req == sp.req && vd.property == Property::Span) {
                vd.reason = format!("a pad of {} is on a part that is not placed", sp.net);
            }
        }
        spans_rec.push(SpanRecord { req: sp.req.clone(), net: sp.net.clone(), span_mm: m, limit_mm: sp.limit });
    }
    let mut lengths_rec = Vec::new();
    for l in &obj.lengths {
        let last = l.stations.iter().flatten().map(|s| s.0).max_by_key(|i| rank[*i]).unwrap_or(0);
        let bound = scene.poses[last].and_then(|p| obj.length_bound(&scene, l, last, &p));
        if let Some(b) = bound {
            let over = b > l.limit;
            if over {
                facts.push(
                    Fact::error(
                        "place.length_bound",
                        format!(
                            "{}: its stations are {b:.3} mm apart along the shortest 0/45/90 path between their nearest pads, over its {:.3} mm budget: no route can meet it",
                            l.req, l.limit
                        ),
                    )
                    .req(&l.req)
                    .number("bound", Quantity { value: b, unit: Unit::Mm })
                    .number("limit", Quantity { value: l.limit, unit: Unit::Mm }),
                );
            }
            for vd in verdicts.iter_mut().filter(|vd| vd.req == l.req && vd.property == Property::Length) {
                vd.evidence.push(Measure {
                    name: "octile lower bound of the route (placement)".into(),
                    measured: Some(Quantity { value: b, unit: Unit::Mm }),
                    limit: Some(Quantity { value: l.limit, unit: Unit::Mm }),
                    at: None,
                });
                if over {
                    vd.status = Status::Fail;
                    vd.stage = Stage::Place;
                    vd.checker = Some("pcbc octile lower bound on 0/45/90 copper (direction §5d)".into());
                    vd.reason = format!("the stations are {b:.3} mm apart along the shortest 0/45/90 path: over the budget for any route");
                }
            }
        }
        lengths_rec.push(LengthRecord {
            req: l.req.clone(),
            stations: l.stations.iter().map(|s| s.iter().map(|p| pin_name(&scene, *p)).collect::<Vec<_>>().join("|")).collect(),
            bound_mm: bound,
            limit_mm: l.limit,
        });
    }
    let wire = airwire(&scene);
    let derived = input.core.outline.is_none();
    let outline_rec = final_outline.map(|o| OutlineRecord {
        kind: if derived { "derived" } else { "declared" }.into(),
        rect: (mm(o.x0), mm(o.y0), mm(o.x1), mm(o.y1)),
        width_mm: mm(o.width()),
        height_mm: mm(o.height()),
        sides: prov.as_ref().map(|p| p.1.iter().map(|(s, w)| (s.word().to_string(), w.text())).collect()).unwrap_or_default(),
    });
    // gen, the board, the rules.
    let copper: Vec<String> = fab.copper_layers().into_iter().map(str::to_string).collect();
    let pinned: Vec<String> = input.core.fiducials.iter().map(|f| f.name.clone()).collect();
    let kicad_net = |n: &str| -> String {
        input.net_names.as_ref().and_then(|m| m.get(n).cloned()).unwrap_or_else(|| n.to_string())
    };
    let silk = silk::pass(design, &scene, final_outline, &input.core.refs, &input.core.silk, &fid_feet);
    facts.extend(silk.facts.iter().cloned());
    let prims = emit::prims(
        &scene,
        &decisions,
        &fid_feet,
        &pinned,
        final_outline.as_ref(),
        &copper,
        input.title,
        &kicad_net,
        &silk,
    );
    let fid_lines: Vec<(String, Pose, bool)> = fid_feet
        .iter()
        .filter_map(|&i| Some((scene.feet[i].reference.clone(), scene.poses[i]?, pinned.contains(&scene.feet[i].reference))))
        .collect();
    let head = emit::Head {
        title: input.title,
        airwire_mm: wire,
        objective: &drafter_name,
        outline_why: prov.as_ref().map(|p| &p.1),
        derived,
    };
    let gen = emit::gen_text(&head, &scene, &decisions, &order, &fid_lines, final_outline.as_ref(), &prims, &silk);
    let libs: BTreeMap<String, String> =
        scene.feet.iter().map(|f| (f.source.clone(), f.text.clone())).collect();
    let by_id: BTreeMap<String, (String, String)> = scene
        .feet
        .iter()
        .map(|f| (pcbc_model::layout::footprint_id(&f.footprint), (f.source.clone(), f.text.clone())))
        .collect();
    let mut nets: Vec<String> = design.nets.iter().map(|n| kicad_net(&n.name)).collect();
    nets.sort();
    let thickness: f64 = fab
        .stack
        .iter()
        .map(|s| match s {
            pcbc_model::StackItem::Copper { thickness, .. } | pcbc_model::StackItem::Dielectric { thickness, .. } => thickness.value,
        })
        .sum();
    let header = BoardHeader {
        version: BOARD_VERSION.into(),
        title: input.title.into(),
        copper: copper.clone(),
        thickness_mm: pcbc_model::num::round_to(thickness, 4),
    };
    let mut board_text = String::new();
    match emit::gen_prims(&gen) {
        Err(e) => facts.push(Fact::error("place.generator", format!("layout.gen.star's primitive lines do not read back: {e}"))),
        Ok(back) => match pcbc_kicad::board::board_text(&header, &nets, &back, &|s| libs.get(s).cloned()) {
            Err(e) => facts.push(Fact::error("place.generator", format!("the board is not written from gen: {e}"))),
            Ok(text) => {
                match pcbc_kicad::board::decompile(&text, &|id| by_id.get(id).cloned()) {
                    Ok((_, _, again)) => {
                        let want: Vec<BoardPrim> = pcbc_kicad::board::sorted(&back).into_iter().cloned().collect();
                        if again != want {
                            let first = want
                                .iter()
                                .zip(again.iter())
                                .find(|(a, b)| a != b)
                                .map(|(a, b)| format!("{} became {}", pcbc_kicad::board::prim_line(a), pcbc_kicad::board::prim_line(b)))
                                .unwrap_or_else(|| format!("{} primitives became {}", want.len(), again.len()));
                            facts.push(Fact::error(
                                "place.generator",
                                format!("the board does not decompile to gen's primitives: {first}"),
                            ));
                        }
                    }
                    Err(e) => facts.push(Fact::error("place.generator", format!("the board does not decompile: {e}"))),
                }
                board_text = text;
            }
        },
    }
    let dru = pcbc_kicad::dru::dru_text(
        &format!(
            "Written by `pcbc place` for {} from the fab profile {}: the rules placement owns. BUILD OUTPUT.",
            input.title, fab.name
        ),
        &placement_rules(design),
    );
    let poses: BTreeMap<String, Option<Pose>> = scene
        .feet
        .iter()
        .enumerate()
        .map(|(i, f)| (f.reference.clone(), scene.poses[i].filter(|_| scene.placed[i])))
        .collect();
    Output {
        record: Record {
            parts,
            outline: outline_rec,
            fiducials,
            airwire_mm: pcbc_model::num::round_to(wire, 3),
            airwire: "the shortest octile tree joining each net's pads, summed: an engine objective (a tie-breaker), never an enforced number".into(),
            objective: drafter_name.clone(),
            loops: loops_rec,
            loads: loads_rec,
            spans: spans_rec,
            lengths: lengths_rec,
            tiers: drafter_tiers,
            counts,
            marks: silk.marks.clone(),
            refs: silk.ref_records.clone(),
            silk_numbers: silk.numbers.clone(),
        },
        prims,
        gen,
        board: board_text,
        dru,
        project: project_text(design),
        facts,
        verdicts,
        core: input.core.clone(),
        poses,
        outline: final_outline,
        keeps: scene.feet.iter().map(|f| (f.reference.clone(), f.keep)).collect(),
        library: libs,
        placed: placed::board(design, &scene, final_outline, &input.net_names.clone().unwrap_or_default()),
    }
}

#[cfg(test)]
pub(crate) mod tests;
