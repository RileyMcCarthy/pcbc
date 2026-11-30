//! The outline (declared, or derived from the placement) and the fiducials (docs/rust-architecture.md §18.3, §18.5).
//!
//! A derived outline's side is fixed where a `Keepout(edge=)` names it (at the keepout's face: nothing was placed past
//! it), else where an edge part docked (its line); any other side is free: the box of the courtyards, keepouts and pads
//! plus the fab's edge clearance, rounded outward to the grid. Free sides are provisional: routing room is step 5's.
//!
//! Fiducials follow the fab profile's cited rule. Each centre stands at least the rule's edge distance plus half its
//! mask opening from the edge (the page counts "the fiducial keep-out area"), rounded up to the grid. On a fixed side
//! the candidate stands that far inside it; on a free side it stands just outside everything placed and the side grows
//! to keep it that far in. So the derived outline pasted as a declared one puts every fiducial where it stood.

use crate::attach::{walk, Hit};
use crate::foot::Foot;
use crate::scene::Scene;
use pcbc_model::layout::{grid_nearest, grid_toward, mm_text, nm, FiducialDecl, Nm, Pose, Rect, Side, Turn};
use pcbc_model::{Fact, FiducialRule};
use std::collections::BTreeMap;

/// Why a side of the outline stands where it does.
#[derive(Clone, Debug, PartialEq)]
pub enum SideWhy {
    Declared,
    /// The line of this edge part.
    Edge(String),
    /// The face of these keepouts.
    Keepout(Vec<String>),
    /// Free: round what is placed (provisional until step 5).
    Fit,
}

impl SideWhy {
    pub fn text(&self) -> String {
        match self {
            SideWhy::Declared => "declared".into(),
            SideWhy::Edge(r) => format!("edge {r}"),
            SideWhy::Keepout(k) => format!("keepout {}", k.join(", ")),
            SideWhy::Fit => "free (provisional)".into(),
        }
    }
}

pub const SIDES: [Side; 4] = [Side::Left, Side::Top, Side::Right, Side::Bottom];

fn sign(s: Side) -> i64 {
    match s {
        Side::Right | Side::Bottom => 1,
        Side::Left | Side::Top => -1,
    }
}

fn farther(s: Side, a: Nm, b: Nm) -> Nm {
    if sign(s) > 0 {
        a.max(b)
    } else {
        a.min(b)
    }
}

/// The box of every placed part's edge box (its courtyard, its pads grown by the fab's edge clearance, its silk grown by
/// the edge's tolerance; an edge part's flush box) and the keepouts.
pub fn placed_box(scene: &Scene) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    let mut add = |r: Rect| out = Some(out.map_or(r, |o| o.union(&r)));
    for i in 0..scene.feet.len() {
        let Some(p) = scene.poses[i].filter(|_| scene.placed[i]) else { continue };
        add(scene.edge_box(i, &p));
    }
    for k in &scene.keepouts {
        add(k.rect);
    }
    out
}

/// The provisional outline: declared, or each side fixed or fitted (see the module note).
pub fn provisional(scene: &Scene, edge_lines: &BTreeMap<Side, (Nm, String)>) -> Option<(Rect, BTreeMap<Side, SideWhy>)> {
    if let Some(o) = scene.outline {
        return Some((o, SIDES.iter().map(|s| (*s, SideWhy::Declared)).collect()));
    }
    let b = placed_box(scene)?;
    let mut why = BTreeMap::new();
    let mut v = BTreeMap::new();
    for s in SIDES {
        let fit = grid_toward(b.side(s), sign(s) as i32);
        // A keepout's face first: placement kept every part inside it, an edge part on that side docked at it.
        if let Some((line, names)) = scene.keepout_line(s) {
            v.insert(s, grid_toward(line, sign(s) as i32));
            why.insert(s, SideWhy::Keepout(names));
            continue;
        }
        if let Some((line, who)) = edge_lines.get(&s) {
            v.insert(s, farther(s, *line, fit));
            why.insert(s, SideWhy::Edge(who.clone()));
            continue;
        }
        v.insert(s, fit);
        why.insert(s, SideWhy::Fit);
    }
    Some((Rect::new(v[&Side::Left], v[&Side::Top], v[&Side::Right], v[&Side::Bottom]), why))
}

/// The fiducials' distance from the edge to their centre: the rule's edge distance plus half the mask opening, rounded
/// up to the grid.
pub fn inset(rule: &FiducialRule) -> Nm {
    grid_toward(nm(rule.edge_min_mm + rule.mask_mm / 2.0), 1)
}

/// What the fiducial pass did.
pub struct Fiducials {
    /// Foot indices of every fiducial (pinned and generated), in name order.
    pub feet: Vec<usize>,
    pub facts: Vec<Fact>,
}

/// Place the profile's fiducials: the pinned ones (`Fiducial()` lines, locks) and then generated ones at the
/// placement's corners and edge middles until the rule's count is met.
pub fn fiducials(
    scene: &mut Scene,
    rule: &FiducialRule,
    land: &Foot,
    pinned: &[FiducialDecl],
    prov: &(Rect, BTreeMap<Side, SideWhy>),
) -> Fiducials {
    let mut facts = Vec::new();
    let mut feet = Vec::new();
    // The placement box before any fiducial: candidates are named from the parts alone, so a fiducial pasted from gen
    // as a Fiducial() line leaves the others where they stood.
    let pb_parts = placed_box(scene);
    for d in pinned {
        let mut f = land.clone();
        f.reference = d.name.clone();
        let i = scene.add_foot(f);
        let p = Pose { at: d.at_nm, turn: Turn::R0 };
        let b = scene.blocked(i, &p);
        if !b.is_empty() {
            facts.push(
                Fact::error(
                    "place.overlap",
                    format!(
                        "Fiducial({:?}) at ({}, {}) meets {}",
                        d.name,
                        mm_text(p.at.0),
                        mm_text(p.at.1),
                        b.iter().map(|x| x.text()).collect::<Vec<_>>().join(", ")
                    ),
                )
                .at(Some(d.at.clone())),
            );
        }
        scene.commit(i, p);
        feet.push(i);
    }
    let (o, why) = prov;
    let ins = inset(rule);
    // A centre stands the inset inside every fixed side (the rule's edge distance with its keep-out area, cited); a
    // free side grows to keep it.
    let inside = |c: (Nm, Nm)| -> bool {
        SIDES.iter().all(|s| matches!(why.get(s), Some(SideWhy::Fit)) || sign(*s) * (o.side(*s) - (if matches!(s, Side::Left | Side::Right) { c.0 } else { c.1 })) >= ins)
    };

    let free = |s: Side| matches!(why.get(&s), Some(SideWhy::Fit));
    let r = land.keep.x1.max(land.keep.y1).max(-land.keep.x0).max(-land.keep.y0);
    let pb = pb_parts.unwrap_or(*o);
    let pinned_at: Vec<(Nm, Nm)> = pinned.iter().map(|d| d.at_nm).collect();
    let pinned_names: Vec<String> = pinned.iter().map(|d| d.name.clone()).collect();
    // A coordinate toward side s: inside a fixed side by the inset; outside everything placed on a free one.
    let coord = |s: Side| -> Nm {
        if free(s) {
            grid_toward(pb.side(s) + sign(s) * r, sign(s) as i32)
        } else {
            o.side(s) - sign(s) * ins
        }
    };
    let mid_x = grid_nearest((o.x0 + o.x1) / 2);
    let mid_y = grid_nearest((o.y0 + o.y1) / 2);
    let spots: Vec<((Nm, Nm), Side)> = vec![
        ((coord(Side::Right), coord(Side::Top)), Side::Right),
        ((coord(Side::Right), coord(Side::Bottom)), Side::Bottom),
        ((coord(Side::Left), coord(Side::Bottom)), Side::Left),
        ((coord(Side::Left), coord(Side::Top)), Side::Top),
        ((mid_x, coord(Side::Top)), Side::Top),
        ((mid_x, coord(Side::Bottom)), Side::Bottom),
        ((coord(Side::Left), mid_y), Side::Left),
        ((coord(Side::Right), mid_y), Side::Right),
    ];
    let mut n = 1;
    let taken: Vec<String> = pinned.iter().map(|d| d.name.clone()).collect();
    let mut tried = 0;
    for (at, toward) in spots {
        if feet.len() >= rule.count_min as usize {
            break;
        }
        while taken.contains(&format!("FID{n}")) {
            n += 1;
        }
        let mut f = land.clone();
        f.reference = format!("FID{n}");
        let i = scene.add_foot(f.clone());
        tried += 1;
        let p = Pose { at, turn: Turn::R0 };
        // Blocked: walk on outward along a free side, inward from a fixed one.
        let dir = if free(toward) { toward } else { toward.opposite() };
        // The walk ends at the inset's wall inside the outline, or past the parts' box: no search bound of its own.
        let world = o.union(&pb);
        let hit = |q: &Pose| -> Hit {
            if !inside(q.at) {
                return Hit::Wall;
            }
            let b = scene.blocked(i, q);
            if b.is_empty() {
                Hit::Free
            } else if b.iter().any(|x| matches!(x, crate::scene::Blocker::Edge(_))) && !free(toward) {
                Hit::Wall
            } else {
                Hit::Rects(Vec::new())
            }
        };
        // Where this spot lands with the pinned fiducials left out (as the run that generated them saw it): a pinned one
        // standing there fills the spot.
        let free_of_pinned = |q: &Pose| -> Vec<crate::scene::Blocker> {
            scene
                .blocked(i, q)
                .into_iter()
                .filter(|b| !matches!(b, crate::scene::Blocker::Part(r) if pinned_names.contains(r)))
                .collect()
        };
        let hit_unpinned = |q: &Pose| -> Hit {
            if !inside(q.at) {
                return Hit::Wall;
            }
            let b = free_of_pinned(q);
            if b.is_empty() {
                Hit::Free
            } else if b.iter().any(|x| matches!(x, crate::scene::Blocker::Edge(_))) && !free(toward) {
                Hit::Wall
            } else {
                Hit::Rects(Vec::new())
            }
        };
        let unpinned = if inside(p.at) && free_of_pinned(&p).is_empty() { Some(p) } else { walk(&f, p, dir, &world, &hit_unpinned) };
        if unpinned.is_some_and(|q| pinned_at.contains(&q.at)) {
            scene.pop_foot();
            continue;
        }
        let got = if inside(p.at) && scene.blocked(i, &p).is_empty() { Some(p) } else { walk(&f, p, dir, &world, &hit) };
        match got {
            Some(q) => {
                scene.commit(i, q);
                feet.push(i);
                n += 1;
            }
            None => scene.pop_foot(),
        }
    }
    if feet.len() < rule.count_min as usize {
        facts.push(
            Fact::warning(
                "place.fiducial_spots",
                format!(
                    "{} fiducial(s) found a legal spot of the {} the fab profile asks for ({} candidates tried, each centre {} mm from the edge): {}",
                    feet.len(),
                    rule.count_min,
                    tried,
                    mm_text(ins),
                    rule.cite
                ),
            )
            .number("count", pcbc_model::num::Quantity { value: feet.len() as f64, unit: pcbc_model::Unit::Count }),
        );
    }
    Fiducials { feet, facts }
}

/// The final outline: the provisional one, its free sides grown to keep every fiducial centre the inset in.
pub fn grown(prov: &(Rect, BTreeMap<Side, SideWhy>), scene: &Scene, fids: &[usize], ins: Nm) -> Rect {
    let (mut o, why) = (prov.0, &prov.1);
    for &i in fids {
        let Some(p) = scene.poses[i] else { continue };
        for s in SIDES {
            if !matches!(why.get(&s), Some(SideWhy::Fit)) {
                continue;
            }
            let c = if matches!(s, Side::Left | Side::Right) { p.at.0 } else { p.at.1 };
            let need = c + sign(s) * ins;
            match s {
                Side::Left => o.x0 = o.x0.min(need),
                Side::Right => o.x1 = o.x1.max(need),
                Side::Top => o.y0 = o.y0.min(need),
                Side::Bottom => o.y1 = o.y1.max(need),
            }
        }
    }
    o
}

/// A derived outline's free sides hold every reference's reserved spot with its ink to the edge (`Scene::ref_reach`),
/// rounded outward to the grid: a free side is not known while the draft is made, so the room searched past it, and
/// the outline pasted into the core (declared) finds the same spots. Fixed and declared sides stay.
pub fn hold_refs(mut o: Rect, why: &BTreeMap<Side, SideWhy>, reach: Option<Rect>) -> Rect {
    let Some(r) = reach else { return o };
    for s in SIDES {
        if !matches!(why.get(&s), Some(SideWhy::Fit)) {
            continue;
        }
        let line = grid_toward(r.side(s), sign(s) as i32);
        match s {
            Side::Left => o.x0 = o.x0.min(line),
            Side::Right => o.x1 = o.x1.max(line),
            Side::Top => o.y0 = o.y0.min(line),
            Side::Bottom => o.y1 = o.y1.max(line),
        }
    }
    o
}

/// A fiducial whose centre stands nearer an edge than the fab's rule.
pub fn edge_fact(name: &str, at: (Nm, Nm), rule: &FiducialRule, ins: Nm) -> Fact {
    Fact::error(
        "place.fiducial_edge",
        format!(
            "{name} at ({}, {}): its centre stands under {} mm from an edge of the outline ({} mm from the edge to its {} mm mask opening, {})",
            mm_text(at.0),
            mm_text(at.1),
            mm_text(ins),
            rule.edge_min_mm,
            rule.mask_mm,
            rule.cite
        ),
    )
    .items([name.to_string()])
}

/// Each fiducial's least distance from its centre to the outline's edges (mm), and an error for each under the inset.
pub fn check_fiducials(scene: &Scene, fids: &[usize], outline: &Rect, rule: &FiducialRule) -> Vec<Fact> {
    let ins = inset(rule);
    let need = nm(rule.edge_min_mm + rule.mask_mm / 2.0);
    fids.iter()
        .filter_map(|&i| {
            let p = scene.poses[i]?;
            let d = (p.at.0 - outline.x0).min(outline.x1 - p.at.0).min(p.at.1 - outline.y0).min(outline.y1 - p.at.1);
            (d < need).then(|| edge_fact(&scene.feet[i].reference, p.at, rule, ins))
        })
        .collect()
}
