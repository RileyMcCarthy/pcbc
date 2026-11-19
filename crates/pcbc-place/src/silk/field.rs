//! The board as the silk pass sees it: every mask opening, body and silk drawing in the frame, indexed; what any ink
//! must keep (the fab's clearances, the edge, the bodies), and what a mark names (G6).

use super::Rules;
use crate::index::Bins;
use crate::scene::Scene;
use pcbc_model::geom::{gap_between, Convex};
use pcbc_model::layout::{mm, nm, Nm, Pose, Rect, SilkCut};
use pcbc_model::Fact;
use std::collections::{BTreeMap, BTreeSet};

/// A gap measured within a nanometre of a limit holds it.
pub(super) const EPS: f64 = 1e-6;

pub(super) fn convex_mm(r: &Rect) -> Convex {
    let (x0, y0, x1, y1) = (mm(r.x0), mm(r.y0), mm(r.x1), mm(r.y1));
    Convex::new(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)], 0.0)
}

pub(super) fn world(pose: &Pose, c: &Convex) -> Convex {
    Convex::new(
        c.pts
            .iter()
            .map(|p| {
                let (x, y) = pose.turn.apply_mm(*p);
                (x + mm(pose.at.0), y + mm(pose.at.1))
            })
            .collect(),
        c.r,
    )
}

pub(super) fn box_of(pieces: &[Convex]) -> Rect {
    let mut b: Option<Rect> = None;
    for c in pieces {
        let ((x0, y0), (x1, y1)) = c.extent();
        let r = Rect::of_mm(x0, y0, x1, y1);
        b = Some(b.map_or(r, |o| o.union(&r)));
    }
    b.unwrap_or(Rect::new(0, 0, 0, 0))
}

pub(super) fn centre_of(r: &Rect) -> (f64, f64) {
    (mm(r.x0 + r.x1) / 2.0, mm(r.y0 + r.y1) / 2.0)
}

/// Whose a silk drawing on the board is.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Library { foot: usize, index: u32 },
    Core(usize),
    Mark(usize),
    Ref(usize),
}

pub(super) struct WPad {
    pub(super) foot: usize,
    pub(super) pad: usize,
    pub(super) mask: Vec<Convex>,
    pub(super) under: bool,
}

pub(super) struct WSilk {
    pub(super) owner: Owner,
    pub(super) ink: Vec<Convex>,
}

/// What stopped a candidate, for the counts a failure states (§7b).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Block {
    Edge,
    Pad(String),
    Silk(String),
    Body(String),
    Reach,
    Names(String),
}

impl Block {
    pub(super) fn text(&self) -> String {
        match self {
            Block::Edge => "the board edge (its tolerance)".into(),
            Block::Pad(p) => format!("the mask opening of {p}"),
            Block::Silk(s) => format!("the silk of {s}"),
            Block::Body(b) => format!("the body of {b}"),
            Block::Reach => "the reach from its pad".into(),
            Block::Names(n) => format!("reads as naming {n}"),
        }
    }
}

/// What a mark names.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Named {
    /// Its part's pad (by number).
    Pad(usize, String),
    /// No pad by the margin: the nearest two.
    None(String),
}

/// The board as the silk pass sees it.
pub(super) struct Field<'a> {
    pub(super) scene: &'a Scene,
    pub(super) rules: &'a Rules,
    pub(super) inner: Option<Rect>,
    pub(super) pads: Vec<WPad>,
    pub(super) pad_bins: Bins,
    pub(super) bodies: Vec<(usize, Rect)>,
    pub(super) body_bins: Bins,
    pub(super) silk: Vec<WSilk>,
    pub(super) silk_bins: Bins,
    pub(super) takes_mark: Vec<bool>,
    /// The library drawings left out, by foot.
    pub(super) omit: BTreeMap<usize, BTreeSet<u32>>,
    /// The library line drawings printed cut or widened (`trim`), by foot.
    pub(super) cuts: BTreeMap<usize, Vec<SilkCut>>,
    /// What the trim did, one note per part.
    pub(super) trim_facts: Vec<Fact>,
}

impl<'a> Field<'a> {
    pub(super) fn new(scene: &'a Scene, rules: &'a Rules, outline: Option<Rect>) -> Field<'a> {
        let mut f = Field {
            scene,
            rules,
            inner: outline.map(|o| o.grown(-(nm(rules.edge) + crate::foot::OUTLINE_STROKE / 2))),
            pads: Vec::new(),
            pad_bins: Bins::default(),
            bodies: Vec::new(),
            body_bins: Bins::default(),
            silk: Vec::new(),
            silk_bins: Bins::default(),
            takes_mark: scene.feet.iter().map(|ft| ft.orient.as_ref().is_some_and(|o| o.matters())).collect(),
            omit: BTreeMap::new(),
            cuts: BTreeMap::new(),
            trim_facts: Vec::new(),
        };
        for (i, ft) in scene.feet.iter().enumerate() {
            let Some(pose) = scene.poses[i].filter(|_| scene.placed[i]) else { continue };
            let body = ft.world_body(&pose);
            f.body_bins.insert(f.bodies.len(), body);
            f.bodies.push((i, body));
            for (k, p) in ft.pads.iter().enumerate() {
                let mask: Vec<Convex> = p.mask.iter().map(|c| world(&pose, c)).collect();
                // Under the body: its whole opening inside the body's box (an LGA, a module); a pad that stands out of
                // the body is seen, and read by its opening.
                let under = body.contains(&box_of(&mask));
                f.pad_bins.insert(f.pads.len(), box_of(&mask));
                f.pads.push(WPad { foot: i, pad: k, mask, under });
            }
        }
        // The library silk as it prints: every drawing clear of every mask opening by the fab's distance and inside the
        // edge by its tolerance, every line at least the fab's thinnest (direction §4c, "silkscreen to mask, all of
        // it"): a line drawing is cut (and widened), any other drawing that breaks a limit is left out.
        for (i, ft) in scene.feet.iter().enumerate() {
            let Some(pose) = scene.poses[i].filter(|_| scene.placed[i]) else { continue };
            let mut said: Vec<String> = Vec::new();
            for d in &ft.ink {
                match f.trim(&pose, d) {
                    Trimmed::Whole(ink) => f.add_silk(Owner::Library { foot: i, index: d.index }, ink),
                    Trimmed::Cut { ink, cut, why } => {
                        said.push(format!("#{} {why}", d.index));
                        f.cuts.entry(i).or_default().push(cut);
                        f.add_silk(Owner::Library { foot: i, index: d.index }, ink);
                    }
                    Trimmed::Out(why) => {
                        said.push(format!("#{} ({}) left out: {why}", d.index, d.kind));
                        f.omit.entry(i).or_default().insert(d.index);
                    }
                }
            }
            if !said.is_empty() {
                f.trim_facts.push(
                    Fact::note(
                        "place.library_silk",
                        format!("{}: its footprint's silk printed within the fab's limits: {}", ft.reference, said.join("; ")),
                    )
                    .items([ft.reference.clone()]),
                );
            }
        }
        f
    }

    /// One library drawing of a part at `pose`, as it prints (`Field::new`).
    fn trim(&self, pose: &Pose, d: &crate::foot::Ink) -> Trimmed {
        let rules = self.rules;
        let w = d.stroke.max(rules.line);
        let widened = w > d.stroke + EPS;
        let segs: Vec<((f64, f64), (f64, f64))> =
            d.ink.iter().filter(|c| c.pts.len() == 2).map(|c| (c.pts[0], c.pts[1])).collect();
        let cuttable = !d.filled
            && d.round.is_none()
            && matches!(d.kind.as_str(), "fp_line" | "fp_rect" | "fp_poly")
            && segs.len() == d.ink.len();
        let place = |p: (f64, f64)| {
            let (x, y) = pose.turn.apply_mm(p);
            (x + mm(pose.at.0), y + mm(pose.at.1))
        };
        if !cuttable {
            let ink: Vec<Convex> = d.ink.iter().map(|c| world(pose, c)).collect();
            if !d.filled && widened {
                return Trimmed::Out(format!("its {:.3} mm line is under the fab's {} mm", d.stroke, rules.line));
            }
            return match self.breaks(&ink) {
                Some(why) => Trimmed::Out(why),
                None => Trimmed::Whole(ink),
            };
        }
        // Each segment in the frame, cut to the parameter intervals its widened stroke may print on.
        let mut pieces: Vec<((f64, f64), (f64, f64))> = Vec::new();
        let mut cut_any = false;
        for (a, b) in segs {
            let (a, b) = (place(a), place(b));
            let ivs = self.printable(a, b, w);
            if ivs != [(0.0, 1.0)] {
                cut_any = true;
            }
            for (lo, hi) in ivs {
                let at = |t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                pieces.push((at(lo), at(hi)));
            }
        }
        if !cut_any && !widened {
            return Trimmed::Whole(d.ink.iter().map(|c| world(pose, c)).collect());
        }
        // Back to the footprint's frame on whole nm; a piece that rounds to no length is none.
        let inv = pose.turn.inverse();
        let local = |p: (f64, f64)| -> (Nm, Nm) { inv.apply((nm(p.0) - pose.at.0, nm(p.1) - pose.at.1)) };
        let pieces: Vec<((Nm, Nm), (Nm, Nm))> =
            pieces.into_iter().map(|(a, b)| (local(a), local(b))).filter(|(a, b)| a != b).collect();
        if pieces.is_empty() {
            return Trimmed::Out("no part of it clears the mask openings and the edge".into());
        }
        let ink: Vec<Convex> = pieces
            .iter()
            .map(|(a, b)| {
                let q = |p: (Nm, Nm)| pose.place(p);
                let (wa, wb) = (q(*a), q(*b));
                Convex::new(vec![(mm(wa.0), mm(wa.1)), (mm(wb.0), mm(wb.1))], w / 2.0)
            })
            .collect();
        let why = match (cut_any, widened) {
            (true, true) => format!("cut clear of the mask openings and the edge, and widened from {:.3} to {} mm", d.stroke, rules.line),
            (true, false) => "cut clear of the mask openings and the edge".to_string(),
            _ => format!("widened from {:.3} to the fab's {} mm line", d.stroke, rules.line),
        };
        Trimmed::Cut { ink, cut: SilkCut { index: d.index, width: nm(w), pieces }, why }
    }

    /// The limit whole ink breaks: a mask opening nearer than the fab's distance, or the edge's tolerance.
    fn breaks(&self, ink: &[Convex]) -> Option<String> {
        let bx = box_of(ink);
        if let Some(inner) = &self.inner {
            if !inner.contains(&bx) {
                return Some("past the board edge's tolerance".into());
            }
        }
        for (k, _) in self.pad_bins.overlapping(&bx.grown(nm(self.rules.mask) + 1)) {
            let w = &self.pads[k];
            let g = gap_between(ink, &w.mask);
            if g < self.rules.mask - EPS {
                return Some(format!("{g:.3} mm from {}'s mask opening, under the fab's {} mm", self.pad_name(w), self.rules.mask));
            }
        }
        None
    }

    /// The parameter intervals of the segment a-b (frame mm) whose stroke `w` keeps the fab's distance from every mask
    /// opening and stays inside the edge by its tolerance. The distance from a point moving on a line to a convex set is
    /// convex in the parameter, so each opening forbids one interval, found by bisection to the side that holds; one
    /// nanometre (KiCad's unit) is kept past the limit so the rounded ends still hold it.
    fn printable(&self, a: (f64, f64), b: (f64, f64), w: f64) -> Vec<(f64, f64)> {
        let at = |t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let mut ivs: Vec<(f64, f64)> = vec![(0.0, 1.0)];
        if let Some(inner) = &self.inner {
            let r = inner.grown(-nm(w / 2.0) - 1);
            match clip(a, b, (mm(r.x0), mm(r.y0), mm(r.x1), mm(r.y1))) {
                Some(iv) => ivs = vec![iv],
                None => return Vec::new(),
            }
        }
        let need = self.rules.mask + w / 2.0 + 1e-6;
        let seg = Rect::of_mm(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)).grown(nm(need) + 1);
        for (k, _) in self.pad_bins.overlapping(&seg) {
            let m = &self.pads[k].mask;
            let f = |t: f64| gap_between(&[Convex::new(vec![at(t)], 0.0)], m);
            // The least distance along the segment (convex: ternary search).
            let (mut lo, mut hi) = (0.0f64, 1.0f64);
            for _ in 0..80 {
                let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
                if f(m1) <= f(m2) {
                    hi = m2;
                } else {
                    lo = m1;
                }
            }
            let tm = (lo + hi) / 2.0;
            if f(tm) >= need {
                continue;
            }
            // The forbidden interval's ends: the last t before tm, and the first after it, that hold.
            let edge = |from: f64, to: f64| -> f64 {
                if f(from) < need {
                    return from;
                }
                let (mut ok, mut bad) = (from, to);
                for _ in 0..60 {
                    let mid = (ok + bad) / 2.0;
                    if f(mid) >= need {
                        ok = mid;
                    } else {
                        bad = mid;
                    }
                }
                ok
            };
            let (t1, t2) = (edge(0.0, tm), edge(1.0, tm));
            let mut next = Vec::new();
            for (l, h) in ivs {
                if t2 <= l || t1 >= h {
                    next.push((l, h));
                    continue;
                }
                // t1 == 0 (or t2 == 1) with the end itself too near: nothing of that side holds.
                if t1 > l && !(t1 == 0.0 && f(0.0) < need) {
                    next.push((l, t1));
                }
                if t2 < h && !(t2 == 1.0 && f(1.0) < need) {
                    next.push((t2, h));
                }
            }
            ivs = next;
        }
        ivs
    }

    pub(super) fn add_silk(&mut self, owner: Owner, ink: Vec<Convex>) {
        self.silk_bins.insert(self.silk.len(), box_of(&ink));
        self.silk.push(WSilk { owner, ink });
    }

    pub(super) fn reference(&self, i: usize) -> &str {
        &self.scene.feet[i].reference
    }

    pub(super) fn pad_name(&self, w: &WPad) -> String {
        let f = &self.scene.feet[w.foot];
        let p = &f.pads[w.pad];
        match &p.pin {
            Some(pin) if pin != &p.number => format!("{}.{} (pad {})", f.reference, pin, p.number),
            _ => format!("{} pad {}", f.reference, p.number),
        }
    }

    pub(super) fn owner_name(&self, o: &Owner) -> String {
        match o {
            Owner::Library { foot, .. } => self.reference(*foot).to_string(),
            Owner::Core(k) => format!("layout.core.star silk line {}", k + 1),
            Owner::Mark(i) => format!("{}'s mark", self.reference(*i)),
            Owner::Ref(i) => format!("{}'s reference", self.reference(*i)),
        }
    }

    pub(super) fn omitted(&self, o: &Owner) -> bool {
        match o {
            Owner::Library { foot, index } => self.omit.get(foot).is_some_and(|s| s.contains(index)),
            _ => false,
        }
    }

    /// The fab's clearances, the edge, the bodies: what any ink must keep (G3, the edge, G4). `tier` is the clearance
    /// from mask openings; `skip` the silk the ink may meet (its own part's outline when it yields).
    pub(super) fn clear(
        &self,
        ink: &[Convex],
        tier: f64,
        skip: &dyn Fn(&Owner) -> bool,
        bodies: bool,
    ) -> Result<(), Block> {
        let bx = box_of(ink);
        if let Some(inner) = &self.inner {
            if !inner.contains(&bx) {
                return Err(Block::Edge);
            }
        }
        for (k, _) in self.pad_bins.overlapping(&bx.grown(nm(tier) + 1)) {
            let w = &self.pads[k];
            if gap_between(ink, &w.mask) < tier - EPS {
                return Err(Block::Pad(self.pad_name(w)));
            }
        }
        for (k, _) in self.silk_bins.overlapping(&bx.grown(nm(self.rules.mask) + 1)) {
            let s = &self.silk[k];
            if skip(&s.owner) || self.omitted(&s.owner) {
                continue;
            }
            if gap_between(ink, &s.ink) < self.rules.mask - EPS {
                return Err(Block::Silk(self.owner_name(&s.owner)));
            }
        }
        if bodies {
            for (k, _) in self.body_bins.overlapping(&bx.grown(1)) {
                let (j, b) = self.bodies[k];
                if gap_between(ink, &[convex_mm(&b)]) <= EPS {
                    return Err(Block::Body(self.reference(j).to_string()));
                }
            }
        }
        Ok(())
    }

    /// A pad's distance for the across-parts reading: its opening, or its body's edge when it is under the body.
    pub(super) fn part_pad_distance(&self, ink: &[Convex], w: &WPad) -> f64 {
        if w.under {
            let b = self.scene.feet[w.foot].world_body(&self.scene.poses[w.foot].expect("placed"));
            gap_between(ink, &[convex_mm(&b)])
        } else {
            gap_between(ink, &w.mask)
        }
    }

    /// What a mark names (G6, module note): measured on its own part's pads, then against every other part (a dot) or
    /// every part that takes a mark (`directional`).
    pub(super) fn names(&self, ink: &[Convex], i: usize, directional: bool) -> Option<Named> {
        let ft = &self.scene.feet[i];
        let pose = self.scene.poses[i]?;
        let own: Vec<&WPad> = self.pads.iter().filter(|w| w.foot == i && !ft.pads[w.pad].number.is_empty()).collect();
        let mut by_num: BTreeMap<&str, f64> = BTreeMap::new();
        for w in &own {
            let d = gap_between(ink, &w.mask);
            let e = by_num.entry(ft.pads[w.pad].number.as_str()).or_insert(f64::INFINITY);
            *e = e.min(d);
        }
        let mut ds: Vec<(&str, f64)> = by_num.into_iter().collect();
        ds.sort_by(|a, b| a.1.total_cmp(&b.1));
        let (best, d0) = *ds.first()?;
        let second = ds.get(1).map_or(f64::INFINITY, |x| x.1);
        let mut named = second >= d0 + self.rules.nearer - EPS;
        if !named {
            // In line: the ink's centre within its pad's span, and nearer it by the margin than any other in-line pad.
            let c = centre_of(&box_of(ink));
            let span = |num: &str| -> Option<Rect> {
                ft.pads.iter().filter(|p| p.number == num).map(|p| p.world_copper(&pose)).reduce(|a, b| a.union(&b))
            };
            let inline = |num: &str| {
                span(num).is_some_and(|r| (mm(r.x0) <= c.0 && c.0 <= mm(r.x1)) || (mm(r.y0) <= c.1 && c.1 <= mm(r.y1)))
            };
            named = inline(best)
                && ds.iter().skip(1).filter(|(n, _)| inline(n)).all(|(_, d)| *d >= d0 + self.rules.nearer - EPS);
        }
        if !named {
            return Some(Named::None(format!(
                "{} pads {} and {} alike within {} mm",
                ft.reference, best, ds[1].0, self.rules.nearer
            )));
        }
        // Across parts: its part's distance against every other's.
        let own_d = own
            .iter()
            .filter(|w| ft.pads[w.pad].number == best)
            .map(|w| self.part_pad_distance(ink, w))
            .fold(f64::INFINITY, f64::min);
        let bx = box_of(ink).grown(nm(own_d + self.rules.nearer) + 1);
        let mut near: BTreeMap<usize, f64> = BTreeMap::new();
        for (k, _) in self.pad_bins.overlapping(&bx) {
            let w = &self.pads[k];
            if w.foot == i || (directional && !self.takes_mark[w.foot]) {
                continue;
            }
            let d = self.part_pad_distance(ink, w);
            let e = near.entry(w.foot).or_insert(f64::INFINITY);
            *e = e.min(d);
        }
        if let Some((j, d)) =
            near.iter().filter(|(_, d)| **d < own_d + self.rules.nearer - EPS).min_by(|a, b| a.1.total_cmp(b.1))
        {
            return Some(Named::None(format!(
                "{} ({d:.3} mm) is not {} mm farther than {} ({own_d:.3} mm)",
                self.reference(*j),
                self.rules.nearer,
                ft.reference
            )));
        }
        Some(Named::Pad(i, best.to_string()))
    }

    /// The distance G5 reads: to the pad's opening, or to the body's edge when the pad is under the body.
    pub(super) fn reach_of(&self, ink: &[Convex], i: usize, num: &str) -> f64 {
        self.pads
            .iter()
            .filter(|w| w.foot == i && self.scene.feet[i].pads[w.pad].number == num)
            .map(|w| self.part_pad_distance(ink, w))
            .fold(f64::INFINITY, f64::min)
    }

    /// The whole judge for a mark of part `i` at pad `num` (G2-G6): Ok, or what broke.
    pub(super) fn judge(
        &self,
        ink: &[Convex],
        i: usize,
        num: &str,
        directional: bool,
        tier: f64,
        skip: &dyn Fn(&Owner) -> bool,
    ) -> Result<(), Block> {
        self.clear(ink, tier, skip, true)?;
        if self.reach_of(ink, i, num) > self.rules.reach + EPS {
            return Err(Block::Reach);
        }
        match self.names(ink, i, directional) {
            Some(Named::Pad(j, n)) if j == i && n == num => Ok(()),
            Some(Named::Pad(_, n)) => Err(Block::Names(format!("pad {n}"))),
            Some(Named::None(w)) => Err(Block::Names(w)),
            None => Err(Block::Names("nothing".into())),
        }
    }
}

/// A library drawing as it prints.
pub(super) enum Trimmed {
    /// As the library draws it.
    Whole(Vec<Convex>),
    /// Cut or widened: its ink and the pieces the board writes.
    Cut { ink: Vec<Convex>, cut: SilkCut, why: String },
    /// Left out, and why.
    Out(String),
}

/// The parameter interval of the segment a-b inside the box (x0, y0, x1, y1) (Liang-Barsky), or None.
fn clip(a: (f64, f64), b: (f64, f64), r: (f64, f64, f64, f64)) -> Option<(f64, f64)> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a.0 - r.0), (dx, r.2 - a.0), (-dy, a.1 - r.1), (dy, r.3 - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let t = q / p;
        if p < 0.0 {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
    }
    (t0 < t1).then_some((t0, t1))
}
