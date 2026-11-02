//! The silk pass (direction §4c, re-evaluated; docs/rust-architecture.md §20): after the parts, the outline and the
//! fiducials, every part whose orientation matters gets a mark the fab can read, and every part's reference designator
//! a spot where it prints. Then the board writer puts them on F.SilkS and KiCad's silk DRC judges the result.
//!
//! In order:
//! 1. **Library marks read.** A library silk drawing that reads as a dot (a circle, an arc its stroke closes, a polygon
//!    of eight or more corners on one circle) or a filled polygon (a triangle, a bar) is a mark when it encloses no pad
//!    and not the centre of its part's pads (an outline round a part points at no pin). What it names is measured
//!    (below). A mark that names another pin of its part, another part's pin, or no pin is left out (`omit`), each with
//!    its fact (G6).
//! 2. **Core drawings judged.** A `SilkCircle`/`SilkPoly` line is the mark of the part it names, measured across parts
//!    within `own` of it; one that names another pin, names none, or breaks G2-G5 is an error at its line. Farther than
//!    `own` from every part it is decoration, held to the fab's clearances only.
//! 3. **Marks.** A part that takes a mark and has no good library or core mark gets one generated: a filled dot by pin
//!    1 (a cathode bar past a two-terminal part's cathode end), searched on the 0.05 mm grid, ranked by clearance tier,
//!    biggest mark, nearest its pad. Its own library outline yields when no spot clears it (the drawings it crosses are
//!    left out). A required mark with no spot fails the stage (`place.mark`); an optional dot with none is a note.
//! 4. **References.** Each part's reference at the nearest spot outside every body, the fab's clearance from every mask
//!    opening and every silk drawing, inside the edge by its tolerance, nearer its own part than any other part; a core
//!    `Ref` line is a lock. No such spot: hidden, a note. Fiducials' references are hidden (no reader looks for one).
//!
//! **A good mark (G2-G6)**: ink at least `dot_min` across and the fab's silk line; the clearance tier (`aim`, else the
//! fab's) from every mask opening and the fab's clearance from other silk; inside the edge by its tolerance; outside
//! every part's body; its nearest ink within `reach` of its pad's opening (of the body's edge when the pad is under the
//! body); and it names its pad: the nearest of its part's pads by `nearer`, or in line with its pad and `nearer` nearer
//! it than any other in-line pad with none nearer; and its part `nearer` nearer than every other part (each part's
//! distance its nearest pad's opening, or its body's edge for a pad under the body). A dot is read against every part
//! on the board, a directional mark (a polygon) against the parts that take a mark.
//!
//! **Fixed point.** Generated items are judged against every fixed item (pads, library silk, every core line) and the
//! items generated before them, and ranked only by their own geometry, so a gen line pasted into the core removes
//! candidates the run had passed over and changes no choice. The `aim` tier is held against mask openings only (silk to
//! silk keeps the fab's number), so a pasted mark changes no other mark's tier.

use crate::scene::Scene;
use pcbc_model::geom::{gap_between, Convex};
pub use pcbc_model::layout::SilkShape;
use pcbc_model::layout::{mm, mm_text, nm, BoardCircle, BoardPoly, Nm, Rect, RefDecl, RefText, SilkDecl, GRID_NM};
use pcbc_model::orient::{Need, Shape};
use pcbc_model::{Design, Fact};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

mod field;
mod marks;
mod refs;

use field::{box_of, convex_mm, world, Block, Field, Owner, EPS};
pub use marks::reserve;
use marks::{generate, library_marks, yield_outline};
use refs::{place_ref, text_box};

/// Every number the silk pass enforces, with its kind and source (direction §0.3).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// The fab's pad-to-silkscreen distance; silk to silk keeps it too (direction §4c G3's "else the fab's").
    pub mask: f64,
    /// The clearance tried first from mask openings (direction §4c G3).
    pub aim: f64,
    /// The fab's thinnest silk line, smallest text and its text stroke (height times its preferred ratio).
    pub line: f64,
    pub text: f64,
    pub stroke: f64,
    /// Ink to a routed edge: the edge's dimension tolerance.
    pub edge: f64,
    pub dot_min: f64,
    pub dot_max: f64,
    pub bar_widths: [f64; 3],
    pub bar_past: f64,
    pub reach: f64,
    pub nearer: f64,
    pub own: f64,
}

/// One number as the record states it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NumberRecord {
    pub name: String,
    pub value: f64,
    /// `fab limit`, `owner preference`, `measured` or `measuring tolerance`.
    pub kind: String,
    pub source: String,
}

impl Rules {
    pub fn of(design: &Design) -> Option<Rules> {
        let l = &design.board.as_ref()?.fab.limits;
        Some(Rules {
            mask: l.silk_clearance.value,
            aim: 0.20,
            line: l.silk_line.value,
            text: l.silk_text.value,
            stroke: l.silk_line.value.max(l.silk_text.value * l.silk_stroke_ratio.value),
            edge: l.outline_tolerance.value,
            dot_min: 0.40,
            dot_max: 1.00,
            bar_widths: [0.30, 0.25, 0.20],
            bar_past: 0.20,
            reach: 1.0,
            nearer: 0.20,
            own: 3.0,
        })
    }

    /// The table `pcbc place --json` prints: each number, its kind, its source.
    pub fn numbers(&self, design: &Design) -> Vec<NumberRecord> {
        let cite = |n: &pcbc_model::Num| match &n.source {
            pcbc_model::Source::Fab { profile, cite } => format!("{profile}: {cite}"),
            pcbc_model::Source::Owner { cite } => format!("owner: {cite}"),
            pcbc_model::Source::Written { cite } => cite.clone().unwrap_or_default(),
        };
        let Some(b) = &design.board else { return Vec::new() };
        let l = &b.fab.limits;
        let r = |name: &str, value: f64, kind: &str, source: String| NumberRecord {
            name: name.into(),
            value,
            kind: kind.into(),
            source,
        };
        let c4 = |g: &str| format!("direction §4c {g}");
        vec![
            r("silk to mask opening, silk to silk (mm)", self.mask, "fab limit", cite(&l.silk_clearance)),
            r("silk line (mm)", self.line, "fab limit", cite(&l.silk_line)),
            r("text height (mm)", self.text, "fab limit", cite(&l.silk_text)),
            r("text stroke (mm)", self.stroke, "fab limit", format!("{} x {}", cite(&l.silk_text), cite(&l.silk_stroke_ratio))),
            r("silk to routed edge (mm)", self.edge, "fab limit", cite(&l.outline_tolerance)),
            r("mark clearance tried first, from mask openings (mm)", self.aim, "owner preference", c4("G3 (docs/rust-architecture.md §18.10 question 5)")),
            r("dot, least across (mm)", self.dot_min, "owner preference", c4("G2, \"Kept, generated, failed\"")),
            r("dot, most across (mm)", self.dot_max, "owner preference", c4("\"Kept, generated, failed\"")),
            r("cathode bar widths (mm)", self.bar_widths[0], "owner preference", c4("\"Kept, generated, failed\": 0.30/0.25/0.20")),
            r("cathode bar past the pad's width (mm)", self.bar_past, "owner preference", c4("\"Kept, generated, failed\"")),
            r("mark within its pad's opening (mm)", self.reach, "owner preference", c4("G5")),
            r("mark nearer its pad, its part nearer (mm)", self.nearer, "owner preference", c4("G6")),
            r("a board drawing is a part's mark within (mm)", self.own, "owner preference", c4("\"Whose mark it is\"")),
            r("search grid (mm)", mm(GRID_NM), "owner preference", "direction §5d and §4c (the search is a 0.05 mm grid)".into()),
            r("reference text box", self.text, "measured", "KiCad 10.0.6's stroke font, per glyph (crates/pcbc-place/src/font.rs); KiCad's DRC judges the printed text".into()),
            r("pads coincide (mm)", pcbc_model::orient::FIT_TOL, "measuring tolerance", "the Python tree's orient.FIT_TOL: library coordinates written to 0.01 mm (an owner question)".into()),
            r("a body lands on itself (mm)", pcbc_model::orient::BODY_TOL, "measuring tolerance", "one step of the 0.05 mm grid (an owner question)".into()),
            r("a polygon is round within (share of its radius)", pcbc_kicad::silk::ROUND_TOL, "measuring tolerance", "the Python tree's orient.ROUND_TOL (an owner question)".into()),
        ]
    }
}

/// A generated or written mark.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarkRecord {
    pub reference: String,
    /// `required` or `optional`.
    pub need: String,
    pub pad: String,
    pub pin: Option<String>,
    /// `dot`, `bar` or `plus`.
    pub shape: String,
    /// `library`, `core`, `generated`, or `none`.
    pub by: String,
    /// The clearance tier the generated mark keeps from mask openings, mm.
    pub tier_mm: Option<f64>,
    pub size_mm: Option<f64>,
}

/// A reference designator's place.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RefRecord {
    pub reference: String,
    /// `core`, `generated`, `hidden`.
    pub by: String,
    pub at: Option<(f64, f64)>,
    pub rotate: Option<u32>,
}

/// What the pass decided.
pub struct Silk {
    pub facts: Vec<Fact>,
    /// Each part's reference field, by foot index.
    pub refs: BTreeMap<usize, RefText>,
    /// The library drawings left out, by foot.
    pub omit: BTreeMap<usize, Vec<u32>>,
    /// The marks generated (gen lines with their primitives) and the core drawings (their primitives).
    pub drawings: Vec<Drawing>,
    pub marks: Vec<MarkRecord>,
    pub ref_records: Vec<RefRecord>,
    pub numbers: Vec<NumberRecord>,
}

/// A board silk drawing: its shape, whether it is the core's, and whose mark it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub shape: SilkShape,
    pub core: bool,
    pub mark_of: Option<String>,
}

impl Drawing {
    /// The decision line (`layout.core.star`'s vocabulary).
    pub fn line(&self) -> String {
        shape_line(&self.shape)
    }
}

pub fn shape_line(s: &SilkShape) -> String {
    let pt = |p: &(Nm, Nm)| format!("({}, {})", mm_text(p.0), mm_text(p.1));
    match s {
        SilkShape::Circle { center, diameter } => {
            format!("SilkCircle(at={}, diameter={})", pt(center), mm_text(*diameter))
        }
        SilkShape::Poly { pts } => format!("SilkPoly(pts=[{}])", pts.iter().map(pt).collect::<Vec<_>>().join(", ")),
    }
}

/// A drawing's ink, mm.
pub fn shape_ink(s: &SilkShape) -> Vec<Convex> {
    match s {
        SilkShape::Circle { center, diameter } => {
            vec![Convex::new(vec![(mm(center.0), mm(center.1))], mm(*diameter) / 2.0)]
        }
        SilkShape::Poly { pts } => {
            vec![Convex::new(pcbc_model::geom::hull(&pts.iter().map(|p| (mm(p.0), mm(p.1))).collect::<Vec<_>>()), 0.0)]
        }
    }
}

/// The primitive a drawing is written as (its uuid from its geometry, so a pasted line writes the same board).
pub fn prim(title: &str, s: &SilkShape) -> pcbc_model::layout::BoardPrim {
    let uuid = pcbc_model::uid(title, &format!("silk:{}", shape_line(s)));
    match s {
        SilkShape::Circle { center, diameter } => pcbc_model::layout::BoardPrim::Circle(BoardCircle {
            center: *center,
            radius: diameter / 2,
            layer: "F.SilkS".into(),
            uuid,
        }),
        SilkShape::Poly { pts } => {
            pcbc_model::layout::BoardPrim::Poly(BoardPoly { pts: pts.clone(), layer: "F.SilkS".into(), uuid })
        }
    }
}

fn count_text(by: &BTreeMap<Block, usize>) -> String {
    let mut v: Vec<(&Block, &usize)> = by.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    v.iter().take(6).map(|(b, n)| format!("{n} by {}", b.text())).collect::<Vec<_>>().join(", ")
}

/// Run the silk pass (module note). `outline`: the final outline. `core`: the core's Ref and silk lines.
pub fn pass(
    design: &Design,
    scene: &Scene,
    outline: Option<Rect>,
    refs: &[RefDecl],
    silk: &[SilkDecl],
    fiducials: &[usize],
) -> Silk {
    let mut out = Silk {
        facts: Vec::new(),
        refs: BTreeMap::new(),
        omit: BTreeMap::new(),
        drawings: Vec::new(),
        marks: Vec::new(),
        ref_records: Vec::new(),
        numbers: Vec::new(),
    };
    let Some(rules) = Rules::of(design) else { return out };
    out.numbers = rules.numbers(design);
    for n in out.numbers.iter().filter(|n| n.kind == "measuring tolerance") {
        out.facts.push(Fact::warning(
            "place.silk_number",
            format!(
                "the silk pass reads with {} = {}: a measuring tolerance that is neither a fab limit nor an owner preference written in direction.md ({})",
                n.name, n.value, n.source
            ),
        ));
    }
    let mut f = Field::new(scene, &rules, outline);
    let placed = |i: usize| scene.poses[i].filter(|_| scene.placed[i]);
    // 1. Library marks read; the ones that name the wrong pin, another part, or nothing are left out.
    let mut library_good: BTreeMap<usize, bool> = BTreeMap::new();
    for i in 0..scene.feet.len() {
        if placed(i).is_some() && library_marks(&mut f, i, &mut out.facts).is_some() {
            library_good.insert(i, true);
        }
    }
    // 2. Core drawings judged: each is the mark of the part it names, or decoration.
    let mut core_marked: BTreeSet<usize> = BTreeSet::new();
    for (k, s) in silk.iter().enumerate() {
        let ink = shape_ink(&s.shape);
        let directional = matches!(s.shape, SilkShape::Poly { .. });
        let line = shape_line(&s.shape);
        let err = |m: String| Fact::error("place.mark_core", format!("{line}: {m}")).at(Some(s.at.clone()));
        // Whose: the nearest part within `own`, by the across-parts measure.
        let bx = box_of(&ink).grown(nm(rules.own) + 1);
        let mut near: BTreeMap<usize, f64> = BTreeMap::new();
        for (q, _) in f.pad_bins.overlapping(&bx) {
            let w = &f.pads[q];
            if directional && !f.takes_mark[w.foot] {
                continue;
            }
            let d = f.part_pad_distance(&ink, w);
            let e = near.entry(w.foot).or_insert(f64::INFINITY);
            *e = e.min(d);
        }
        let owner =
            near.iter().filter(|(_, d)| **d <= rules.own + EPS).min_by(|a, b| a.1.total_cmp(b.1)).map(|(j, _)| *j);
        let fab = f.clear(&ink, rules.mask, &|_| false, false);
        match owner {
            None => {
                if let Err(b) = fab {
                    out.facts.push(err(format!(
                        "decoration (no part within {} mm) that breaks the fab's limits: {}",
                        rules.own,
                        b.text()
                    )));
                }
                out.drawings.push(Drawing { shape: s.shape.clone(), core: true, mark_of: None });
            }
            Some(j) => {
                let ft = &scene.feet[j];
                let want = ft.orient.as_ref().and_then(|o| o.pad.clone()).unwrap_or_default();
                let own_lib = |ow: &Owner| matches!(ow, Owner::Library { foot, .. } if *foot == j);
                match f.judge(&ink, j, &want, directional, rules.mask, &own_lib) {
                    Ok(()) if f.takes_mark[j] => {
                        yield_outline(&mut f, &mut out.facts, j, &ink, &rules);
                        core_marked.insert(j);
                        out.drawings.push(Drawing {
                            shape: s.shape.clone(),
                            core: true,
                            mark_of: Some(ft.reference.clone()),
                        });
                    }
                    Ok(()) => out.drawings.push(Drawing { shape: s.shape.clone(), core: true, mark_of: None }),
                    Err(b) => {
                        out.facts.push(err(format!(
                            "a board drawing within {} mm of {} is its mark (direction §4c), and it {}",
                            rules.own,
                            ft.reference,
                            match &b {
                                Block::Names(n) => format!("names {n}, not pad {want}"),
                                other => format!("breaks a rule of a good mark: {}", other.text()),
                            }
                        )));
                        out.drawings.push(Drawing { shape: s.shape.clone(), core: true, mark_of: None });
                    }
                }
            }
        }
        f.add_silk(Owner::Core(k), ink);
    }
    // Core references are locks: their boxes are fixed for every candidate.
    let mut core_ref: BTreeMap<usize, &RefDecl> = BTreeMap::new();
    for r in refs {
        match scene.feet.iter().position(|ft| ft.reference == r.key) {
            Some(i) => {
                let bx = text_box(&rules, &r.key, r.at_nm, r.rotate);
                f.add_silk(Owner::Ref(i), vec![convex_mm(&bx)]);
                core_ref.insert(i, r);
            }
            None => out.facts.push(
                Fact::error(
                    "place.unknown",
                    format!("Ref({:?}) names {}, which is no part of the board", r.key, r.key),
                )
                .at(Some(r.at.clone())),
            ),
        }
    }
    // 3. Marks: required first, then optional, each by reference.
    let mut order: Vec<usize> = (0..scene.feet.len()).filter(|i| placed(*i).is_some() && f.takes_mark[*i]).collect();
    order.sort_by_key(|i| {
        (scene.feet[*i].orient.as_ref().map(|o| o.need != Need::Required), scene.feet[*i].reference.clone())
    });
    for i in order {
        let ft = &scene.feet[i];
        let o = ft.orient.clone().expect("takes a mark");
        let pad = o.pad.clone().unwrap_or_default();
        let need = if o.need == Need::Required { "required" } else { "optional" };
        let shape = match o.shape {
            Shape::Bar => "bar",
            Shape::Plus => "plus",
            Shape::Dot => "dot",
        };
        let mut rec = MarkRecord {
            reference: ft.reference.clone(),
            need: need.into(),
            pad: pad.clone(),
            pin: o.pin.clone(),
            shape: shape.into(),
            by: "none".into(),
            tier_mm: None,
            size_mm: None,
        };
        if library_good.contains_key(&i) {
            rec.by = "library".into();
            out.marks.push(rec);
            continue;
        }
        if core_marked.contains(&i) {
            rec.by = "core".into();
            out.marks.push(rec);
            continue;
        }
        if o.shape == Shape::Plus {
            out.facts.push(
                Fact::error(
                    "place.mark_shape",
                    format!(
                        "{}: its mark is a + at pin {} (direction §4c), and no + is generated: the size of its arms is neither a fab limit nor an owner preference written in direction.md (an owner question); a SilkPoly in layout.core.star marks it",
                        ft.reference, pad
                    ),
                )
                .items([ft.reference.clone()]),
            );
            out.marks.push(rec);
            continue;
        }
        let mut blocks: BTreeMap<Block, usize> = BTreeMap::new();
        let found = generate(&f, i, &o, &pad, false, &mut blocks)
            .map(|g| (g, false))
            .or_else(|| generate(&f, i, &o, &pad, true, &mut blocks).map(|g| (g, true)));
        match found {
            Some(((s, tier, size), yielded)) => {
                let ink = shape_ink(&s);
                if yielded {
                    yield_outline(&mut f, &mut out.facts, i, &ink, &rules);
                }
                f.add_silk(Owner::Mark(i), ink);
                rec.by = "generated".into();
                rec.tier_mm = Some(tier);
                rec.size_mm = Some(size);
                out.drawings.push(Drawing {
                    shape: s,
                    core: false,
                    mark_of: Some(format!("{} pad {pad}", ft.reference)),
                });
            }
            None => {
                let why = o.why();
                let counts = count_text(&blocks);
                let f2 = if o.need == Need::Required {
                    Fact::error(
                        "place.mark",
                        format!(
                            "{}: its orientation matters ({why}) and no {shape} mark at pad {pad}{} has a legal spot: of the spots tried, {counts}",
                            ft.reference,
                            o.pin.as_ref().map(|p| format!(" ({p})")).unwrap_or_default()
                        ),
                    )
                } else {
                    Fact::note(
                        "place.mark_optional",
                        format!(
                            "{}: no room for its optional pin-1 dot at pad {pad}: of the spots tried, {counts}",
                            ft.reference
                        ),
                    )
                };
                out.facts.push(f2.items([ft.reference.clone()]));
            }
        }
        out.marks.push(rec);
    }
    // 4. References.
    let size = nm(rules.text);
    let thickness = nm(rules.stroke);
    let mut ref_order: Vec<usize> = (0..scene.feet.len()).filter(|i| placed(*i).is_some()).collect();
    ref_order.sort_by_key(|i| scene.feet[*i].reference.clone());
    for i in ref_order {
        let ft = &scene.feet[i];
        let pose = placed(i).expect("placed");
        let hidden = |r: &str| RefText { at: pose.at, angle: 0, size, thickness, hide: !r.is_empty() };
        if fiducials.contains(&i) {
            out.refs.insert(i, hidden("fiducial"));
            continue;
        }
        if let Some(r) = core_ref.get(&i) {
            let bx = text_box(&rules, &ft.reference, r.at_nm, r.rotate);
            let ink = [convex_mm(&bx)];
            let me = |o: &Owner| *o == Owner::Ref(i);
            if let Err(b) = f.clear(&ink, rules.mask, &me, true) {
                out.facts.push(
                    Fact::error(
                        "place.ref",
                        format!("Ref({:?}): its text {} breaks {}", ft.reference, bx.text(), b.text()),
                    )
                    .at(Some(r.at.clone())),
                );
            }
            out.refs.insert(i, RefText { at: r.at_nm, angle: r.rotate, size, thickness, hide: false });
            out.ref_records.push(RefRecord {
                reference: ft.reference.clone(),
                by: "core".into(),
                at: Some((mm(r.at_nm.0), mm(r.at_nm.1))),
                rotate: Some(r.rotate),
            });
            continue;
        }
        match place_ref(&f, i) {
            Some((c, angle)) => {
                let bx = text_box(&rules, &ft.reference, c, angle);
                f.add_silk(Owner::Ref(i), vec![convex_mm(&bx)]);
                out.refs.insert(i, RefText { at: c, angle, size, thickness, hide: false });
                out.ref_records.push(RefRecord {
                    reference: ft.reference.clone(),
                    by: "generated".into(),
                    at: Some((mm(c.0), mm(c.1))),
                    rotate: Some(angle),
                });
            }
            None => {
                out.refs.insert(i, hidden("no spot"));
                out.ref_records.push(RefRecord {
                    reference: ft.reference.clone(),
                    by: "hidden".into(),
                    at: None,
                    rotate: None,
                });
                out.facts.push(
                    Fact::note(
                        "place.ref_hidden",
                        format!(
                            "{}: its reference is not printed: no spot for {} mm text outside every body, {} mm from every mask opening and every silk drawing, {} mm inside the edge, nearer its own part than any other",
                            ft.reference, rules.text, rules.mask, rules.edge
                        ),
                    )
                    .items([ft.reference.clone()]),
                );
            }
        }
    }
    // The libraries' own drawings nearer their own pads than the fab's clearance: the fab clips them (stated, one
    // fact per part; KiCad's rules leave them to this).
    for (i, ft) in scene.feet.iter().enumerate() {
        let Some(pose) = placed(i) else { continue };
        let mut near: Vec<(u32, f64)> = Vec::new();
        for d in &ft.ink {
            if f.omit.get(&i).is_some_and(|s| s.contains(&d.index)) {
                continue;
            }
            let ink: Vec<Convex> = d.ink.iter().map(|c| world(&pose, c)).collect();
            let g =
                f.pads.iter().filter(|w| w.foot == i).map(|w| gap_between(&ink, &w.mask)).fold(f64::INFINITY, f64::min);
            if g < rules.mask - EPS {
                near.push((d.index, g));
            }
        }
        if let Some(least) = near.iter().map(|x| x.1).reduce(f64::min) {
            out.facts.push(
                Fact::note(
                    "place.library_silk",
                    format!(
                        "{}: {} of its footprint's silk drawings (#{}) stand under the fab's {} mm from its own pads (the least {least:.3} mm): the library draws them so, and the fab clips silk that near a pad",
                        ft.reference,
                        near.len(),
                        near.iter().map(|x| x.0.to_string()).collect::<Vec<_>>().join(", #"),
                        rules.mask
                    ),
                )
                .items([ft.reference.clone()]),
            );
        }
    }
    out.omit = f.omit.iter().map(|(k, v)| (*k, v.iter().copied().collect())).collect();
    out
}

#[cfg(test)]
mod tests;
