//! Room for each part's reference designator while the draft is made (docs/rust-architecture.md §22.4). The silk pass
//! prints a reference only where its text stands outside every body and the fab's silk clearance from every mask
//! opening and drawing (§20.1); a draft that packs keep against keep leaves it none. So placement keeps a spot for each
//! placed part's text, found with what is earlier in the schedule, and a candidate is scored by the references it
//! leaves with no room: its own, and every earlier reserved spot it covers. It is an engine objective serving a
//! requirement the brief states (references printed), ranked after every physics tier and before airwire; it moves no
//! lock and grows no keep.
//!
//! Everything it reads is earlier in the schedule (the placed parts, their reserved spots, the declared outline and
//! the sides fixed so far), so gen's lines pasted into the core reserve the same spots and the pass stays a fixed point.

use crate::foot::{Clearances, Foot, OUTLINE_STROKE};
use crate::index::Bins;
use crate::scene::Scene;
use pcbc_model::layout::{grid_nearest, grid_toward, nm, Nm, Pose, Rect, Side, GRID_NM};
use pcbc_model::Design;

/// One part's reference as text boxes, and what of the part must keep clear of other text.
#[derive(Clone, Debug)]
struct Text {
    /// The text box centred on the origin, reading across (0) and up (90): KiCad's stroke font, measured (`font`).
    probes: [Rect; 2],
    /// Its mask openings and library drawings in its own frame, grown by half the silk clearance.
    print: Vec<Rect>,
}

/// The references' room: each part's text, the spots reserved so far, the clearances.
#[derive(Clone, Debug)]
pub struct RefRoom {
    text: Vec<Option<Text>>,
    /// Reserved spots, grown by half the silk clearance, by foot.
    reserved: Bins,
    /// Half the fab's silk clearance (silk to a mask opening, silk to silk).
    half: Nm,
    /// Ink to a routed edge: the edge's dimension tolerance from the outline's drawn stroke (`Clearances::tolerance`).
    edge: Nm,
}

impl RefRoom {
    /// The room for every foot of the scene, from the fab's smallest legible text; None with no fab profile.
    pub fn of(design: &Design, feet: &[Foot]) -> Option<RefRoom> {
        let rules = crate::silk::Rules::of(design)?;
        let cl = Clearances::of(design);
        let text = feet
            .iter()
            .map(|f| {
                if f.part.is_empty() {
                    return None;
                }
                let probe = |angle: u32| crate::silk::text_box_at(&rules, &f.reference, (0, 0), angle);
                let print = f
                    .pads
                    .iter()
                    .map(|p| p.mask_box.grown(cl.silk_half))
                    .chain(f.ink.iter().map(|d| d.bbox.grown(cl.silk_half)))
                    .collect();
                Some(Text { probes: [probe(0), probe(90)], print })
            })
            .collect();
        Some(RefRoom {
            text,
            reserved: Bins::default(),
            half: cl.silk_half,
            edge: nm(rules.edge) + OUTLINE_STROKE / 2,
        })
    }

    /// A foot added after the scene was made (a fiducial): it has no reference to keep room for.
    pub fn add_foot(&mut self) {
        self.text.push(None);
    }

    /// Take back the foot added last.
    pub fn pop_foot(&mut self) {
        self.text.pop();
    }
}

/// The centres on the ring at Chebyshev distance `r` round `b` for a box of half-size (hw, hh) (the silk pass's ring),
/// `step` apart along each side, nearest the middle of each side first: the four middles, then one step either way
/// along each side, and on.
fn ring(b: &Rect, hw: Nm, hh: Nm, r: Nm, step: Nm) -> Vec<(Nm, Nm)> {
    let x0 = grid_toward(b.x0 - r - hw, -1);
    let x1 = grid_toward(b.x1 + r + hw, 1);
    let y0 = grid_toward(b.y0 - r - hh, -1);
    let y1 = grid_toward(b.y1 + r + hh, 1);
    let (xm, ym) = (grid_nearest((x0 + x1) / 2), grid_nearest((y0 + y1) / 2));
    let mut out = Vec::new();
    let mut k: Nm = 0;
    loop {
        let mut any = false;
        for d in if k == 0 { vec![0] } else { vec![k, -k] } {
            let x = xm + d * step;
            if (x0..=x1).contains(&x) {
                any = true;
                out.push((x, y0));
                out.push((x, y1));
            }
            let y = ym + d * step;
            if y0 < y && y < y1 {
                any = true;
                out.push((x0, y));
                out.push((x1, y));
            }
        }
        if !any {
            return out;
        }
        k += 1;
    }
}

/// The four lines of centres one ring holds (its top and bottom rows, its left and right columns, on the grid), and
/// which centres on each a text box certainly cannot take: inside a placed body, its clearance short of a placed mask
/// opening, drawing or reserved spot, or no nearer its own body than another (by the least gap to its own along that
/// line). A centre not ruled out is tried in full; this only skips, in time linear in the obstacles and the centres.
struct Lines {
    x0: Nm,
    y0: Nm,
    x1: Nm,
    y1: Nm,
    /// Top, bottom (by x from x0), left, right (by y from y0).
    blocked: [Vec<bool>; 4],
}

impl Lines {
    #[allow(clippy::too_many_arguments)]
    fn new(body: &Rect, probe: &Rect, hw: Nm, hh: Nm, r: Nm, bodies: &[Rect], prints: &[Rect], half: Nm) -> Lines {
        let x0 = grid_toward(body.x0 - r - hw, -1);
        let x1 = grid_toward(body.x1 + r + hw, 1);
        let y0 = grid_toward(body.y0 - r - hh, -1);
        let y1 = grid_toward(body.y1 + r + hh, 1);
        let nx = ((x1 - x0) / GRID_NM + 1) as usize;
        let ny = ((y1 - y0) / GRID_NM + 1) as usize;
        // One line: horizontal (centres (t, fixed)) or vertical ((fixed, t)), from lo over n centres; the least gap
        // from any of its boxes to the own body.
        let line = |horizontal: bool, fixed: Nm, lo: Nm, n: usize, own: Nm| -> Vec<bool> {
            let mut diff = vec![0i32; n + 1];
            let (p_lo, p_hi, q_lo, q_hi) =
                if horizontal { (probe.x0, probe.x1, probe.y0, probe.y1) } else { (probe.y0, probe.y1, probe.x0, probe.x1) };
            let span = |o: &Rect| if horizontal { (o.x0, o.x1, o.y0, o.y1) } else { (o.y0, o.y1, o.x0, o.x1) };
            let mut mark = |a: Nm, b: Nm, closed: bool| {
                let (first, last) = if closed {
                    ((a - lo + GRID_NM - 1).div_euclid(GRID_NM), (b - lo).div_euclid(GRID_NM))
                } else {
                    ((a - lo).div_euclid(GRID_NM) + 1, (b - lo - 1).div_euclid(GRID_NM))
                };
                let (first, last) = (first.max(0), last.min(n as Nm - 1));
                if first <= last {
                    diff[first as usize] += 1;
                    diff[last as usize + 1] -= 1;
                }
            };
            let mut obstacle = |o: &Rect, grow: Nm, closed: bool| {
                let (o_lo, o_hi, oq_lo, oq_hi) = span(o);
                let (b_lo, b_hi) = (fixed + q_lo - grow, fixed + q_hi + grow);
                let across = if closed { b_lo <= oq_hi && oq_lo <= b_hi } else { b_lo < oq_hi && oq_lo < b_hi };
                if across {
                    mark(o_lo - p_hi - grow, o_hi - p_lo + grow, closed);
                }
            };
            for b in bodies {
                obstacle(b, 0, false);
                obstacle(b, own, true);
            }
            for p in prints {
                obstacle(p, half, false);
            }
            let mut on = 0;
            diff[..n]
                .iter()
                .map(|d| {
                    on += d;
                    on > 0
                })
                .collect()
        };
        let top = line(true, y0, x0, nx, (body.y0 - (y0 + probe.y1)).max(0));
        let bottom = line(true, y1, x0, nx, ((y1 + probe.y0) - body.y1).max(0));
        let left = line(false, x0, y0, ny, (body.x0 - (x0 + probe.x1)).max(0));
        let right = line(false, x1, y0, ny, ((x1 + probe.x0) - body.x1).max(0));
        Lines { x0, y0, x1, y1, blocked: [top, bottom, left, right] }
    }

    /// The centre `c` of the ring is ruled out.
    fn blocked(&self, c: (Nm, Nm)) -> bool {
        let at = |v: &Vec<bool>, k: Nm| usize::try_from(k / GRID_NM).ok().and_then(|k| v.get(k).copied()).unwrap_or(false);
        if c.1 == self.y0 {
            at(&self.blocked[0], c.0 - self.x0)
        } else if c.1 == self.y1 {
            at(&self.blocked[1], c.0 - self.x0)
        } else if c.0 == self.x0 {
            at(&self.blocked[2], c.1 - self.y0)
        } else if c.0 == self.x1 {
            at(&self.blocked[3], c.1 - self.y0)
        } else {
            false
        }
    }
}

impl Scene {
    fn print_of(&self, j: usize, pose: &Pose) -> impl Iterator<Item = Rect> + '_ {
        let p = *pose;
        self.refs
            .as_ref()
            .and_then(|r| r.text[j].as_ref())
            .into_iter()
            .flat_map(move |t| t.print.iter().map(move |r| p.place_rect(r)))
    }

    /// The spot part `i`'s reference would take at `pose`: the first text box, across before up, on the nearest ring
    /// round its body that prints: outside every placed body and its own, the silk clearance from every placed mask
    /// opening and drawing and every other reserved spot, inside the outline or the fixed sides. The rings run until a
    /// whole ring stands clear of the part's own keep: a spot farther out is nearer some other part's room than its
    /// own. None when no spot prints.
    pub fn ref_spot(&self, i: usize, pose: &Pose) -> Option<(Rect, (Nm, Nm), u32)> {
        let room = self.refs.as_ref()?;
        let t = room.text.get(i)?.as_ref()?;
        let f = &self.feet[i];
        let body = f.world_body(pose);
        let keep = f.world_keep(pose);
        // What any ring's text could meet: the keep grown by the largest text box and a step, and the clearance.
        let big = t.probes.iter().map(|p| p.width().max(p.height())).max().unwrap_or(0);
        let reach = keep.union(&body).grown(big + GRID_NM + room.half);
        let mut bodies: Vec<Rect> = Vec::new();
        let mut prints: Vec<Rect> = self.print_of(i, pose).collect();
        for (j, _) in self.earlier.overlapping(&reach) {
            if j == i {
                continue;
            }
            let Some(pj) = self.poses[j] else { continue };
            bodies.push(self.feet[j].world_body(&pj));
            prints.extend(self.print_of(j, &pj));
        }
        prints.extend(room.reserved.overlapping(&reach).into_iter().filter(|(j, _)| *j != i).map(|(_, r)| r));
        let mut sides: Vec<(Side, Nm)> = self.lines.iter().map(|(s, l)| (*s, *l)).collect();
        if let Some(o) = &self.outline {
            sides.extend([Side::Left, Side::Top, Side::Right, Side::Bottom].map(|s| (s, o.side(s))));
        }
        let fits = |bx: &Rect| -> bool {
            let inside = sides.iter().all(|(s, line)| match s {
                Side::Left => bx.x0 >= line + room.edge,
                Side::Right => bx.x1 <= line - room.edge,
                Side::Top => bx.y0 >= line + room.edge,
                Side::Bottom => bx.y1 <= line - room.edge,
            });
            let g = bx.grown(room.half);
            // Outside every body and nearer its own than any other (the silk pass's rule).
            let own = body.gap(bx);
            inside
                && !body.overlaps(bx)
                && !bodies.iter().any(|b| b.overlaps(bx) || b.gap(bx) <= own)
                && !prints.iter().any(|r| r.overlaps(&g))
        };
        let step = GRID_NM;
        let mut r: Nm = 0;
        loop {
            let mut within = false;
            for (probe, angle) in t.probes.iter().zip([0u32, 90]) {
                let (hw, hh) = (probe.width() / 2, probe.height() / 2);
                let lines = Lines::new(&body, probe, hw, hh, r, &bodies, &prints, room.half);
                for c in ring(&body, hw, hh, r, step) {
                    let bx = probe.moved(c);
                    within |= bx.overlaps(&keep);
                    if !lines.blocked(c) && fits(&bx) {
                        return Some((bx, c, angle));
                    }
                }
            }
            if !within {
                return None;
            }
            r += step;
        }
    }

    /// What part `i` at `pose` costs the references: 1 when its own finds no spot, and 1 for every earlier part's
    /// reserved spot its body, mask openings or drawings would print over.
    pub fn ref_cost(&self, i: usize, pose: &Pose) -> f64 {
        let Some(room) = &self.refs else { return 0.0 };
        if room.text.get(i).is_none_or(Option::is_none) {
            return 0.0;
        }
        let mut covered: Vec<usize> = Vec::new();
        for r in std::iter::once(self.feet[i].world_body(pose)).chain(self.print_of(i, pose)) {
            for (j, _) in room.reserved.overlapping(&r) {
                if j != i && !covered.contains(&j) {
                    covered.push(j);
                }
            }
        }
        f64::from(u8::from(self.ref_spot(i, pose).is_none())) + covered.len() as f64
    }

    /// The box a derived outline's free sides must hold for every reserved spot to print: each spot with its ink to a
    /// routed edge (`ref_spot` holds a spot that far inside the sides it knows). A free side is not known while the
    /// draft is made, so the outline grows to the spots, and the outline pasted into the core finds the same ones.
    pub fn ref_reach(&self) -> Option<Rect> {
        let room = self.refs.as_ref()?;
        room.reserved.extent().map(|r| r.grown(room.edge - room.half))
    }

    /// Reserve part `i`'s spot at its committed pose.
    pub(crate) fn reserve_ref(&mut self, i: usize) {
        let Some(pose) = self.poses[i] else { return };
        let spot = self.ref_spot(i, &pose);
        if let (Some(room), Some((bx, _, _))) = (self.refs.as_mut(), spot) {
            room.reserved.insert(i, bx.grown(room.half));
        }
    }
}
