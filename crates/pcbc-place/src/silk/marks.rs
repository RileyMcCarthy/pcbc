//! Orientation marks: the library's read (and left out where they name the wrong pin), the one a part reserves in its
//! own frame, and the one generated on the board.

use super::field::{box_of, centre_of, world, Block, Field, Named, Owner, EPS};
use super::{shape_ink, Rules};
use crate::foot::Foot;
use crate::scene::Scene;
use pcbc_model::geom::{gap_between, Convex};
use pcbc_model::layout::{grid_nearest, grid_toward, mm, nm, Nm, Pose, Rect, SilkShape, GRID_NM};
use pcbc_model::orient::{Need, Shape};
use pcbc_model::Fact;
use std::collections::BTreeMap;

/// Part `i`'s library marks read (step 1): a mark naming the wrong pin, another part or no pin is left out with its
/// fact; the ink of a good mark of the pin the part's mark names, when there is one.
pub(super) fn library_marks(f: &mut Field<'_>, i: usize, facts: &mut Vec<Fact>) -> Option<Vec<Convex>> {
    let scene = f.scene;
    let rules = f.rules;
    let ft = &scene.feet[i];
    let pose = scene.poses[i]?;
    let o = ft.orient.as_ref()?;
    let mut good: Option<Vec<Convex>> = None;
    let pads_centre = ft.pad_box().map(|b| pose.place_rect(&b)).map(|b| centre_of(&b));
    for d in &ft.ink {
        // Left out where it prints too near a mask opening or past the edge (`Field::new`): no mark.
        if f.omit.get(&i).is_some_and(|o| o.contains(&d.index)) {
            continue;
        }
        let directional = d.round.is_none() && d.filled && d.kind == "fp_poly";
        if d.round.is_none() && !directional {
            continue;
        }
        let ink: Vec<Convex> = d.ink.iter().map(|c| world(&pose, c)).collect();
        let bx = box_of(&ink);
        // An outline round the part (it holds a pad, or its pads' centre) points at no pin.
        let holds = |p: (f64, f64)| mm(bx.x0) <= p.0 && p.0 <= mm(bx.x1) && mm(bx.y0) <= p.1 && p.1 <= mm(bx.y1);
        let holds_pad = ft.pads.iter().any(|p| {
            let c = p.world(&pose);
            holds((mm(c.0), mm(c.1)))
        });
        if holds_pad || pads_centre.is_some_and(holds) {
            continue;
        }
        let named = f.names(&ink, i, directional);
        let wrong = match (&named, o.pad.as_deref()) {
            (Some(Named::Pad(_, n)), Some(want)) if n == want => None,
            (Some(Named::Pad(_, n)), Some(want)) if o.matters() => {
                Some(format!("pad {n}, not pad {want} its mark names"))
            }
            (Some(Named::Pad(_, _)), _) => None,
            (Some(Named::None(w)), _) => Some(format!("no pad: {w}")),
            (None, _) => None,
        };
        match wrong {
            Some(w) => {
                f.omit.entry(i).or_default().insert(d.index);
                facts.push(
                    Fact::warning(
                        "place.mark_left_out",
                        format!(
                            "{}: its footprint's silk {} #{} reads as a {} mark naming {w}; it is left out, since a mark at the wrong pin is worse than none (direction §4c G6)",
                            ft.reference,
                            d.kind,
                            d.index,
                            if directional { "directional" } else { "dot" }
                        ),
                    )
                    .items([ft.reference.clone()]),
                );
            }
            None => {
                if let (true, Some(want)) = (o.matters(), o.pad.as_deref()) {
                    let skip = |ow: &Owner| matches!(ow, Owner::Library { foot, .. } if *foot == i);
                    if f.judge(&ink, i, want, directional, rules.mask, &skip).is_ok()
                        && d.round.is_none_or(|r| r.2 >= rules.dot_min - EPS)
                    {
                        good = good.or(Some(ink));
                    }
                }
            }
        }
    }
    good
}

/// The mark a part that must take one reserves in its own frame (placement grows its keep by it, so no part placed
/// beside it takes its room or comes near enough to change what it names): its good library mark, else the mark the
/// silk pass would generate on the footprint alone; its box (nm, the footprint's frame) and how far its nearest ink
/// stands from the pad it names (G6's reading distance). None when the part needs no mark or no spot exists even on the
/// footprint alone (the silk pass then states it).
pub fn reserve(foot: &Foot, rules: &Rules) -> Option<(Rect, f64)> {
    let o = foot.orient.clone()?;
    if o.need != Need::Required || o.shape == Shape::Plus {
        return None;
    }
    let pad = o.pad.clone()?;
    let mut scene = Scene::new(vec![foot.clone()], Vec::new(), None, 0);
    scene.commit(0, Pose { at: (0, 0), turn: pcbc_model::layout::Turn::R0 });
    let mut f = Field::new(&scene, rules, None);
    let mut facts = Vec::new();
    let ink = match library_marks(&mut f, 0, &mut facts) {
        Some(ink) => ink,
        None => {
            let mut blocks = BTreeMap::new();
            let (s, _, _) = generate(&f, 0, &o, &pad, false, &mut blocks)
                .or_else(|| generate(&f, 0, &o, &pad, true, &mut blocks))?;
            shape_ink(&s)
        }
    };
    let d = f.reach_of(&ink, 0, &pad);
    Some((box_of(&ink), d))
}

/// The part's own library outline yields to its mark: each drawing the mark's ink comes within the fab's clearance of is
/// left out, with a note.
pub(super) fn yield_outline(f: &mut Field<'_>, facts: &mut Vec<Fact>, i: usize, ink: &[Convex], rules: &Rules) {
    let bx = box_of(ink).grown(nm(rules.mask) + 1);
    let mut cut = Vec::new();
    for (k, _) in f.silk_bins.overlapping(&bx) {
        let s = &f.silk[k];
        if let Owner::Library { foot, index } = s.owner {
            if foot == i && !f.omitted(&s.owner) && gap_between(ink, &s.ink) < rules.mask - EPS {
                cut.push(index);
            }
        }
    }
    if cut.is_empty() {
        return;
    }
    cut.sort_unstable();
    cut.dedup();
    let r = f.reference(i).to_string();
    f.omit.entry(i).or_default().extend(cut.iter().copied());
    facts.push(
        Fact::note(
            "place.outline_yield",
            format!(
                "{r}: its own library outline yields to its mark (direction §4c): silk drawing(s) #{} within {} mm of the mark are left out",
                cut.iter().map(u32::to_string).collect::<Vec<_>>().join(", #"),
                rules.mask
            ),
        )
        .items([r.clone()]),
    );
}

/// The best generated mark for part `i` at pad `num`: (shape, tier, size). `yield_own`: its own library outline may
/// be crossed (it then yields).
pub(super) fn generate(
    f: &Field<'_>,
    i: usize,
    o: &pcbc_model::orient::Orientation,
    num: &str,
    yield_own: bool,
    blocks: &mut BTreeMap<Block, usize>,
) -> Option<(SilkShape, f64, f64)> {
    let rules = f.rules;
    let ft: &Foot = &f.scene.feet[i];
    let pose = f.scene.poses[i]?;
    let pads: Vec<&crate::foot::FootPad> = ft.pads.iter().filter(|p| p.number == num).collect();
    let pad_box = pads.iter().map(|p| p.world_copper(&pose)).reduce(|a, b| a.union(&b))?;
    let mask_box = pads.iter().map(|p| pose.place_rect(&p.mask_box)).reduce(|a, b| a.union(&b))?;
    let under = f.pads.iter().any(|w| w.foot == i && ft.pads[w.pad].number == num && w.under);
    let body = ft.world_body(&pose);
    let anchor = if under { body } else { mask_box };
    // How far the pad's opening stands in from its body's edge (a pad under the body).
    let extra = if under {
        (mask_box.x0 - body.x0).min(body.x1 - mask_box.x1).min(mask_box.y0 - body.y0).min(body.y1 - mask_box.y1).max(0)
    } else {
        0
    };
    let skip = |ow: &Owner| yield_own && matches!(ow, Owner::Library { foot, .. } if *foot == i);
    let directional = o.shape == Shape::Bar;
    let tiers = [rules.aim, rules.mask];
    let narrow = mm(pad_box.width().min(pad_box.height()));
    match o.shape {
        Shape::Dot => {
            let top = narrow.clamp(rules.dot_min, rules.dot_max);
            let mut sizes = Vec::new();
            let mut d = (top / mm(GRID_NM)).floor() * mm(GRID_NM);
            while d >= rules.dot_min - EPS {
                sizes.push(d);
                d -= mm(GRID_NM);
            }
            for tier in tiers {
                for &d in &sizes {
                    // Centres on the grid whose dot's nearest ink is within reach of the anchor and that can be nearest
                    // its pad (within reach of the anchor, plus the pad's own distance to it), outside its body,
                    // nearest the pad first.
                    let half = nm(d / 2.0);
                    let region = mask_box
                        .grown(nm(rules.reach) + half + extra)
                        .intersection(&anchor.grown(nm(rules.reach) + half));
                    let mut cands: Vec<(Nm, (Nm, Nm))> = Vec::new();
                    if let Some(region) = region {
                        let mut x = grid_toward(region.x0, 1);
                        while x <= region.x1 {
                            let mut y = grid_toward(region.y0, 1);
                            while y <= region.y1 {
                                let dot = Rect::new(x - half, y - half, x + half, y + half);
                                if anchor.gap(&dot) <= nm(rules.reach) && !dot.overlaps(&body) {
                                    cands.push((mask_box.gap(&dot), (x, y)));
                                }
                                y += GRID_NM;
                            }
                            x += GRID_NM;
                        }
                    }
                    cands.sort();
                    for (_, c) in cands {
                        let s = SilkShape::Circle { center: c, diameter: nm(d) };
                        match f.judge(&shape_ink(&s), i, num, directional, tier, &skip) {
                            Ok(()) => return Some((s, tier, d)),
                            Err(b) => *blocks.entry(b).or_default() += 1,
                        }
                    }
                }
            }
            None
        }
        Shape::Bar => {
            // The axis from the other pad's centre to the cathode's; the bar across it, past the cathode's outer end.
            let other = ft.pads.iter().find(|p| !p.number.is_empty() && p.number != num)?;
            let a = other.world(&pose);
            let k = pads[0].world(&pose);
            let horizontal = (k.0 - a.0).abs() >= (k.1 - a.1).abs();
            let dir: Nm = if horizontal { (k.0 - a.0).signum() } else { (k.1 - a.1).signum() };
            let across = if horizontal { pad_box.height() } else { pad_box.width() };
            let len = across + nm(rules.bar_past);
            let mid = if horizontal {
                grid_nearest((pad_box.y0 + pad_box.y1) / 2)
            } else {
                grid_nearest((pad_box.x0 + pad_box.x1) / 2)
            };
            let edge = match (horizontal, dir > 0) {
                (true, true) => anchor.x1,
                (true, false) => anchor.x0,
                (false, true) => anchor.y1,
                (false, false) => anchor.y0,
            };
            for tier in tiers {
                for &w in &rules.bar_widths {
                    let wn = nm(w);
                    // The bar's centre along the axis, on the grid, from the anchor's edge out to the reach.
                    let first = grid_toward(edge + dir * (wn / 2), dir as i32);
                    let mut c = first;
                    while (c - edge) * dir - wn / 2 <= nm(rules.reach) {
                        let (x0, x1, y0, y1) = if horizontal {
                            (c - wn / 2, c - wn / 2 + wn, mid - len / 2, mid - len / 2 + len)
                        } else {
                            (mid - len / 2, mid - len / 2 + len, c - wn / 2, c - wn / 2 + wn)
                        };
                        let s = SilkShape::Poly { pts: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)] };
                        match f.judge(&shape_ink(&s), i, num, directional, tier, &skip) {
                            Ok(()) => return Some((s, tier, w)),
                            Err(b) => *blocks.entry(b).or_default() += 1,
                        }
                        c += dir * GRID_NM;
                    }
                }
            }
            None
        }
        Shape::Plus => None,
    }
}
