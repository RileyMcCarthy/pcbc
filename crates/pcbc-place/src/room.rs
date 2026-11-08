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
    /// Each part's reserved spot: the text's centre and its angle (the silk pass tries it first).
    pub spot: Vec<Option<((Nm, Nm), u32)>>,
    /// Half the fab's silk clearance (silk to a mask opening, silk to silk).
    half: Nm,
    /// Ink to a routed edge's line: the edge's dimension tolerance and half the outline's stroke.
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
            spot: vec![None; feet.len()],
            half: cl.silk_half,
            edge: nm(rules.edge) + OUTLINE_STROKE / 2,
        })
    }

    /// A foot added after the scene was made (a fiducial): it has no reference to keep room for.
    pub fn add_foot(&mut self) {
        self.text.push(None);
        self.spot.push(None);
    }

    /// Take back the foot added last.
    pub fn pop_foot(&mut self) {
        self.text.pop();
        self.spot.pop();
    }
}

/// The grid centres on the ring at Chebyshev distance `r` round `b` for a box of half-size (hw, hh) (the silk pass's
/// ring), nearest the middle of each side first: the four middles, then one step either way along each side, and on.
fn ring(b: &Rect, hw: Nm, hh: Nm, r: Nm) -> Vec<(Nm, Nm)> {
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
            let x = xm + d * GRID_NM;
            if (x0..=x1).contains(&x) {
                any = true;
                out.push((x, y0));
                out.push((x, y1));
            }
            let y = ym + d * GRID_NM;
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
        let mut r: Nm = 0;
        loop {
            let mut within = false;
            for (probe, angle) in t.probes.iter().zip([0u32, 90]) {
                let (hw, hh) = (probe.width() / 2, probe.height() / 2);
                for c in ring(&body, hw, hh, r) {
                    let bx = probe.moved(c);
                    within |= bx.overlaps(&keep);
                    if fits(&bx) {
                        return Some((bx, c, angle));
                    }
                }
            }
            if !within {
                return None;
            }
            r += GRID_NM;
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

    /// Reserve part `i`'s spot at its committed pose.
    pub(crate) fn reserve_ref(&mut self, i: usize) {
        let Some(pose) = self.poses[i] else { return };
        let spot = self.ref_spot(i, &pose);
        if let (Some(room), Some((bx, c, angle))) = (self.refs.as_mut(), spot) {
            room.reserved.insert(i, bx.grown(room.half));
            room.spot[i] = Some((c, angle));
        }
    }
}
