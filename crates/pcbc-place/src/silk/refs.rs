//! Reference designators: the text's box (KiCad's stroke font, measured) and the nearest spot nearer its own part.

use super::field::{convex_mm, Field, Owner};
use super::Rules;
use pcbc_model::geom::gap_between;
use pcbc_model::layout::{grid_toward, nm, Nm, Rect, GRID_NM};

/// The text box of a reference centred at `c` (nm), reading across (0) or up (90): KiCad's stroke font, measured
/// (`font`).
pub(crate) fn text_box(rules: &Rules, text: &str, c: (Nm, Nm), angle: u32) -> Rect {
    let (x0, y0, x1, y1) = crate::font::text_box(text, rules.text, rules.stroke);
    let r = Rect::of_mm(x0, y0, x1, y1);
    let r = if angle == 90 { r.turned(pcbc_model::layout::Turn::R90) } else { r };
    r.moved(c)
}

/// Grid points on the ring at Chebyshev distance `r` (nm, a whole number of steps) round the box `b` of half-size
/// (hw, hh) centres: every centre whose box stands `r` outside `b` on some side, walking the ring.
pub(super) fn ring(b: &Rect, hw: Nm, hh: Nm, r: Nm) -> Vec<(Nm, Nm)> {
    let x0 = grid_toward(b.x0 - r - hw, -1);
    let x1 = grid_toward(b.x1 + r + hw, 1);
    let y0 = grid_toward(b.y0 - r - hh, -1);
    let y1 = grid_toward(b.y1 + r + hh, 1);
    let mut out = Vec::new();
    let mut x = x0;
    while x <= x1 {
        out.push((x, y0));
        out.push((x, y1));
        x += GRID_NM;
    }
    let mut y = y0 + GRID_NM;
    while y < y1 {
        out.push((x0, y));
        out.push((x1, y));
        y += GRID_NM;
    }
    out
}

/// A reference candidate's rank: its gap from its body, its distance from the body's centre, its centre.
type RefRank = (Nm, Nm, (Nm, Nm));

/// Part `i`'s reference text centred at `c` reading `angle`: None when it stands nearer another part's body than its
/// own, or past the edge's tolerance; else whether it clears every mask opening and silk drawing.
fn ref_fits(f: &Field<'_>, i: usize, c: (Nm, Nm), angle: u32) -> Option<bool> {
    let ft = &f.scene.feet[i];
    let pose = f.scene.poses[i]?;
    let bx = text_box(f.rules, &ft.reference, c, angle);
    if f.inner.is_some_and(|o| !o.contains(&bx)) {
        return None;
    }
    let ink = [convex_mm(&bx)];
    // Nearer its own part than any other: its body against every other body.
    let own_body = convex_mm(&ft.world_body(&pose));
    let d_own = gap_between(&ink, std::slice::from_ref(&own_body));
    let near = f
        .body_bins
        .overlapping(&bx.grown(nm(d_own) + 1))
        .into_iter()
        .any(|(k, _)| f.bodies[k].0 != i && gap_between(&ink, &[convex_mm(&f.bodies[k].1)]) <= d_own);
    if near {
        return None;
    }
    let me = |o: &Owner| *o == Owner::Ref(i);
    Some(f.clear(&ink, f.rules.mask, &me, true).is_ok())
}

/// A reference's spot: the nearest ring round its body, across before up, first legal by the walk's order.
pub(super) fn place_ref(f: &Field<'_>, i: usize) -> Option<((Nm, Nm), u32)> {
    let rules = f.rules;
    let ft = &f.scene.feet[i];
    let pose = f.scene.poses[i]?;
    let body = ft.world_body(&pose);
    // The rings stop at the board: the outline, else everything the scene holds.
    let limit = f.inner.or_else(|| f.scene.world()).map(|o| o.width().max(o.height())).unwrap_or(0);
    let probes =
        [(0u32, text_box(rules, &ft.reference, (0, 0), 0)), (90u32, text_box(rules, &ft.reference, (0, 0), 90))];
    let mut r: Nm = 0;
    while r <= limit {
        let mut any_nearest = false;
        for (angle, probe) in &probes {
            let angle = *angle;
            let (hw, hh) = (probe.width() / 2, probe.height() / 2);
            let mut cands: Vec<(RefRank, (Nm, Nm))> = ring(&body, hw, hh, r)
                .into_iter()
                .map(|c| {
                    let bx = probe.moved(c);
                    (
                        (
                            body.gap(&bx),
                            (c.0 - (body.x0 + body.x1) / 2).abs() + (c.1 - (body.y0 + body.y1) / 2).abs(),
                            c,
                        ),
                        c,
                    )
                })
                .collect();
            cands.sort_unstable();
            for (_, c) in cands {
                match ref_fits(f, i, c, angle) {
                    None => continue,
                    Some(ok) => {
                        any_nearest = true;
                        if ok {
                            return Some((c, angle));
                        }
                    }
                }
            }
        }
        if !any_nearest && r > 0 {
            return None;
        }
        r += GRID_NM;
    }
    None
}
