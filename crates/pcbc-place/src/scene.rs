//! The board as placement builds it: every part's pose so far, the locks known from the start, the keepouts, the
//! outline (declared) or the sides fixed so far (derived), each indexed, and the legality question every candidate
//! asks (docs/rust-architecture.md §18.3).
//!
//! Two questions, on purpose. `blocked_earlier` asks only what is earlier in the schedule (and the keepouts, which are
//! the core's): candidates are generated against it. `blocked` asks every fixed item (every lock, the outline, the
//! fixed sides): candidates are filtered by it. So a lock pasted from gen removes candidates and never adds one, which
//! is what makes the pass a fixed point.

use crate::foot::Foot;
use crate::index::Bins;
use pcbc_model::layout::{Keepout, KeepoutWord, Nm, Pose, Rect, Side};
use std::collections::BTreeMap;

/// What stands in a candidate's way.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Blocker {
    Part(String),
    Keepout(String),
    /// The declared outline, or a side a derived outline has fixed, on that side.
    Edge(Side),
}

impl Blocker {
    pub fn text(&self) -> String {
        match self {
            Blocker::Part(r) => r.clone(),
            Blocker::Keepout(k) => format!("Keepout {k}"),
            Blocker::Edge(s) => format!("the board's {} edge", s.word()),
        }
    }
}

/// Each side a `Keepout(edge=)` names: the farthest face out on that side among them, and their names.
pub fn keepout_faces(keepouts: &[Keepout]) -> BTreeMap<Side, (Nm, Vec<String>)> {
    let mut out: BTreeMap<Side, (Nm, Vec<String>)> = BTreeMap::new();
    for k in keepouts {
        let Some(s) = k.edge else { continue };
        let face = k.rect.side(s);
        let farther = |a: Nm, b: Nm| if matches!(s, Side::Right | Side::Bottom) { a.max(b) } else { a.min(b) };
        let e = out.entry(s).or_insert((face, Vec::new()));
        if farther(e.0, face) != e.0 {
            *e = (face, Vec::new());
        }
        if e.0 == face {
            e.1.push(k.name.clone());
        }
    }
    out
}

#[derive(Clone)]
pub struct Scene {
    pub feet: Vec<Foot>,
    pub poses: Vec<Option<Pose>>,
    /// Placed so far in the schedule (earlier items).
    pub placed: Vec<bool>,
    /// Whose pose is a lock known from the start.
    pub lock: Vec<bool>,
    /// The edge parts (`Place(edge=)`): they keep their flush box inside the outline, not their edge box.
    pub flush: Vec<bool>,
    locks: Bins,
    pub(crate) earlier: Bins,
    pub keepouts: Vec<Keepout>,
    keepout_bins: Bins,
    /// The declared outline.
    pub outline: Option<Rect>,
    /// The sides a derived outline has fixed so far: left, top, right, bottom.
    pub lines: BTreeMap<Side, Nm>,
    /// The fab's copper-to-edge clearance.
    pub clearance: Nm,
    /// Every placed pad by net: (foot, pad).
    pub by_net: BTreeMap<String, Vec<(usize, usize)>>,
    /// Room for the references (`room`): None leaves them out of the score.
    pub refs: Option<crate::room::RefRoom>,
}

impl Scene {
    pub fn new(feet: Vec<Foot>, keepouts: Vec<Keepout>, outline: Option<Rect>, clearance: Nm) -> Scene {
        let n = feet.len();
        let mut keepout_bins = Bins::default();
        for (i, k) in keepouts.iter().enumerate() {
            keepout_bins.insert(i, k.rect);
        }
        // A derived outline's side a `Keepout(edge=)` names stands at the keepout's face from the start: nothing is
        // placed past it (an antenna's keep-out stays at the board's edge whatever the draft does).
        let mut lines = BTreeMap::new();
        if outline.is_none() {
            for (s, face) in keepout_faces(&keepouts) {
                lines.insert(s, face.0);
            }
        }
        Scene {
            feet,
            poses: vec![None; n],
            placed: vec![false; n],
            lock: vec![false; n],
            flush: vec![false; n],
            locks: Bins::default(),
            earlier: Bins::default(),
            keepouts,
            keepout_bins,
            outline,
            lines,
            clearance,
            by_net: BTreeMap::new(),
            refs: None,
        }
    }

    /// The side a `Keepout(edge=)` fixes, its line and the keepouts that set it (`keepout_faces`).
    pub fn keepout_line(&self, side: Side) -> Option<(Nm, Vec<String>)> {
        keepout_faces(&self.keepouts).remove(&side)
    }

    /// A foot added after the scene was made (a generated fiducial); its index.
    pub fn add_foot(&mut self, f: Foot) -> usize {
        self.feet.push(f);
        self.poses.push(None);
        self.placed.push(false);
        self.lock.push(false);
        self.flush.push(false);
        if let Some(r) = self.refs.as_mut() {
            r.add_foot();
        }
        self.feet.len() - 1
    }

    /// Take back the foot added last, which was never placed (a fiducial with no spot).
    pub fn pop_foot(&mut self) {
        if self.feet.len() > self.placed.len() || self.placed.last() == Some(&false) {
            self.feet.pop();
            self.poses.pop();
            self.placed.pop();
            self.lock.pop();
            self.flush.pop();
            if let Some(r) = self.refs.as_mut() {
                r.pop_foot();
            }
        }
    }

    /// Record a lock's pose before anything is placed: every candidate's legality counts it.
    pub fn set_lock(&mut self, i: usize, pose: Pose) {
        self.poses[i] = Some(pose);
        self.lock[i] = true;
        self.locks.insert(i, self.feet[i].world_keep(&pose));
    }

    /// The part takes its pose at its turn in the schedule.
    pub fn commit(&mut self, i: usize, pose: Pose) {
        self.poses[i] = Some(pose);
        self.placed[i] = true;
        self.earlier.insert(i, self.feet[i].world_keep(&pose));
        for (k, p) in self.feet[i].pads.iter().enumerate() {
            if let Some(n) = &p.net {
                self.by_net.entry(n.clone()).or_default().push((i, k));
            }
        }
        self.reserve_ref(i);
    }

    /// The box of everything placed so far and the keepouts (what a derived outline grows from, an edge docks against).
    pub fn earlier_extent(&self) -> Option<Rect> {
        let k = self.keepout_bins.extent();
        match (self.earlier.extent(), k) {
            (Some(a), Some(b)) => Some(a.union(&b)),
            (a, b) => a.or(b),
        }
    }

    /// The box an edge part docks past: every placed part's and every lock's keep and edge box, and the keepouts.
    pub fn dock_extent(&self) -> Option<Rect> {
        let mut out: Option<Rect> = self.keepout_bins.extent();
        for (i, f) in self.feet.iter().enumerate() {
            if !(self.placed[i] || self.lock[i]) {
                continue;
            }
            let Some(pose) = &self.poses[i] else { continue };
            let r = f.world_keep(pose).union(&self.edge_box(i, pose));
            out = Some(out.map_or(r, |o| o.union(&r)));
        }
        out
    }

    fn keepout_hits(&self, i: usize, pose: &Pose, court: &Rect, out: &mut Vec<Blocker>) {
        for (k, _) in self.keepout_bins.overlapping(&court.grown(1)) {
            let ko = &self.keepouts[k];
            // A keepout that bars footprints holds the courtyard out, as KiCad's rule area does; one that bars pads
            // holds every pad's copper out.
            let f = &self.feet[i];
            let hit = (ko.blocks_footprints() && ko.rect.overlaps(&pose.place_rect(&f.courtyard)))
                || (ko.no.contains(&KeepoutWord::Pads) && f.pads.iter().any(|p| ko.rect.overlaps(&p.world_copper(pose))));
            if hit {
                out.push(Blocker::Keepout(ko.name.clone()));
            }
        }
    }

    /// What blocks the part at `pose` among the items earlier in the schedule and the keepouts.
    pub fn blocked_earlier(&self, i: usize, pose: &Pose) -> Vec<Blocker> {
        let court = self.feet[i].world_keep(pose);
        let mut out = Vec::new();
        for (j, _) in self.earlier.overlapping(&court) {
            if j != i {
                out.push(Blocker::Part(self.feet[j].reference.clone()));
            }
        }
        self.keepout_hits(i, pose, &court, &mut out);
        out
    }

    /// The edges a pose crosses: its edge box (its courtyard, its pads grown by the fab's edge clearance, its silk grown
    /// by the edge's tolerance) past a side.
    pub fn edge_hits(&self, i: usize, pose: &Pose) -> Vec<Blocker> {
        let e = self.edge_box(i, pose);
        let mut out = Vec::new();
        let mut side = |s: Side, line: Nm| {
            let past = match s {
                Side::Left => e.x0 < line,
                Side::Right => e.x1 > line,
                Side::Top => e.y0 < line,
                Side::Bottom => e.y1 > line,
            };
            if past {
                out.push(Blocker::Edge(s));
            }
        };
        if let Some(o) = &self.outline {
            for s in [Side::Left, Side::Top, Side::Right, Side::Bottom] {
                side(s, o.side(s));
            }
        }
        for (s, line) in &self.lines {
            side(*s, *line);
        }
        out.sort();
        out.dedup();
        out
    }

    /// What part `i` keeps inside the outline at `pose`: its flush box when it is an edge part, else its edge box.
    pub fn edge_box(&self, i: usize, pose: &Pose) -> Rect {
        if self.flush[i] {
            self.feet[i].world_flush_box(pose)
        } else {
            self.feet[i].world_edge_box(pose)
        }
    }

    /// What blocks the part at `pose` among every fixed item: the earlier ones, every lock, the keepouts, the outline
    /// or the fixed sides.
    pub fn blocked(&self, i: usize, pose: &Pose) -> Vec<Blocker> {
        let court = self.feet[i].world_keep(pose);
        let mut out = self.blocked_earlier(i, pose);
        for (j, _) in self.locks.overlapping(&court) {
            if j != i && !self.placed[j] {
                out.push(Blocker::Part(self.feet[j].reference.clone()));
            }
        }
        out.extend(self.edge_hits(i, pose));
        out.sort();
        out.dedup();
        out
    }

    /// What a candidate pose meets, for a walk: the boxes that block it among the earlier items and the keepouts, and
    /// with `all` the locks too; with `all`, crossing an edge is a wall.
    pub fn hit(&self, i: usize, pose: &Pose, all: bool) -> crate::attach::Hit {
        let court = self.feet[i].world_keep(pose);
        let mut rects: Vec<Rect> = Vec::new();
        for (j, r) in self.earlier.overlapping(&court) {
            if j != i {
                rects.push(r);
            }
        }
        let mut ks = Vec::new();
        self.keepout_hits(i, pose, &court, &mut ks);
        for b in &ks {
            if let Blocker::Keepout(name) = b {
                if let Some(k) = self.keepouts.iter().find(|k| &k.name == name) {
                    rects.push(k.rect);
                }
            }
        }
        if all {
            for (j, r) in self.locks.overlapping(&court) {
                if j != i && !self.placed[j] {
                    rects.push(r);
                }
            }
            if !self.edge_hits(i, pose).is_empty() {
                return crate::attach::Hit::Wall;
            }
        }
        if rects.is_empty() {
            crate::attach::Hit::Free
        } else {
            crate::attach::Hit::Rects(rects)
        }
    }

    /// The box of everything the scene holds: placed parts, locks, keepouts, the outline and fixed sides.
    pub fn world(&self) -> Option<Rect> {
        let mut r = self.earlier_extent();
        let mut add = |b: Rect| r = Some(r.map_or(b, |o| o.union(&b)));
        if let Some(l) = self.locks.extent() {
            add(l);
        }
        if let Some(o) = self.outline {
            add(o);
        }
        r
    }
}
