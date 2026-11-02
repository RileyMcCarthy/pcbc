//! The board as the silk pass sees it: every mask opening, body and silk drawing in the frame, indexed; what any ink
//! must keep (the fab's clearances, the edge, the bodies), and what a mark names (G6).

use super::Rules;
use crate::index::Bins;
use crate::scene::Scene;
use pcbc_model::geom::{gap_between, Convex};
use pcbc_model::layout::{mm, nm, Pose, Rect};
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
            for d in &ft.ink {
                let ink: Vec<Convex> = d.ink.iter().map(|c| world(&pose, c)).collect();
                f.add_silk(Owner::Library { foot: i, index: d.index }, ink);
            }
        }
        f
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
