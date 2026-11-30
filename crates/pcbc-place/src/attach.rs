//! Candidate poses for a part beside a pad (docs/rust-architecture.md §18.3): for each target pad, each side of the
//! target's courtyard, each turn and each of the part's own pads on the net, the part starts with its pad on the
//! target pad's line just clear of the target's courtyard, on the grid outward (§5d), and walks three ways (on out,
//! and either way along the target's side) to the first pose nothing blocks. There is no step or reach constant: a walk
//! jumps past what blocks it (every pose it skips overlaps a blocker) and ends when it is clear, or at a wall.

use crate::foot::Foot;
use pcbc_model::layout::{grid_nearest, grid_toward, Nm, Pose, Rect, Side, Turn, GRID_NM};

/// What a pose meets.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Free,
    /// These boxes block it; walking on past them may free it.
    Rects(Vec<Rect>),
    /// A wall (an outline side, a half-plane): walking on does not free it.
    Wall,
}

fn sign(s: Side) -> i64 {
    match s {
        Side::Right | Side::Bottom => 1,
        Side::Left | Side::Top => -1,
    }
}

fn horizontal(s: Side) -> bool {
    matches!(s, Side::Left | Side::Right)
}

/// The side of `r` nearest the point `p` (the side a pad at `p` faces), first in a fixed order on ties.
pub fn facing(r: &Rect, p: (Nm, Nm)) -> Side {
    let d = [
        (Side::Left, p.0 - r.x0),
        (Side::Right, r.x1 - p.0),
        (Side::Top, p.1 - r.y0),
        (Side::Bottom, r.y1 - p.1),
    ];
    d.iter().min_by_key(|(_, v)| *v).map(|(s, _)| *s).unwrap_or(Side::Right)
}

/// Walk `foot` from `start` toward `dir` to the first pose `hit` calls free; None at a wall, or once its courtyard is
/// past `world` and still not free.
pub fn walk(foot: &Foot, start: Pose, dir: Side, world: &Rect, hit: &dyn Fn(&Pose) -> Hit) -> Option<Pose> {
    let cb = foot.keep.turned(start.turn);
    let mut pose = start;
    // Every step moves the part a grid step or more toward `dir`, so the walk ends: free, at a wall, or past `world`.
    loop {
        match hit(&pose) {
            Hit::Free => return Some(pose),
            Hit::Wall => return None,
            Hit::Rects(rs) => {
                let court = foot.world_keep(&pose);
                let past = match dir {
                    Side::Right => court.x0 >= world.x1,
                    Side::Left => court.x1 <= world.x0,
                    Side::Bottom => court.y0 >= world.y1,
                    Side::Top => court.y1 <= world.y0,
                };
                if past {
                    return None;
                }
                let (ox, oy) = pose.at;
                let next = match dir {
                    Side::Right => {
                        let v = rs.iter().map(|r| r.x1 - cb.x0).max().unwrap_or(ox + GRID_NM);
                        (grid_toward(v.max(ox + 1), 1), oy)
                    }
                    Side::Left => {
                        let v = rs.iter().map(|r| r.x0 - cb.x1).min().unwrap_or(ox - GRID_NM);
                        (grid_toward(v.min(ox - 1), -1), oy)
                    }
                    Side::Bottom => {
                        let v = rs.iter().map(|r| r.y1 - cb.y0).max().unwrap_or(oy + GRID_NM);
                        (ox, grid_toward(v.max(oy + 1), 1))
                    }
                    Side::Top => {
                        let v = rs.iter().map(|r| r.y0 - cb.y1).min().unwrap_or(oy - GRID_NM);
                        (ox, grid_toward(v.min(oy - 1), -1))
                    }
                };
                pose.at = next;
            }
        }
    }
}

/// Where a walk starts: the part turned `turn` with its pad `own` on the line out of target pad `tw` toward `dir`, its
/// courtyard just clear of the target's courtyard `tc`, its origin on the grid outward along `dir` and nearest across.
pub fn start(foot: &Foot, own: usize, turn: Turn, tw: (Nm, Nm), tc: &Rect, dir: Side) -> Pose {
    let ao = turn.apply(foot.pads[own].at);
    let cb = foot.keep.turned(turn);
    let at = match dir {
        Side::Right => (grid_toward((tw.0 - ao.0).max(tc.x1 - cb.x0), 1), grid_nearest(tw.1 - ao.1)),
        Side::Left => (grid_toward((tw.0 - ao.0).min(tc.x0 - cb.x1), -1), grid_nearest(tw.1 - ao.1)),
        Side::Bottom => (grid_nearest(tw.0 - ao.0), grid_toward((tw.1 - ao.1).max(tc.y1 - cb.y0), 1)),
        Side::Top => (grid_nearest(tw.0 - ao.0), grid_toward((tw.1 - ao.1).min(tc.y0 - cb.y1), -1)),
    };
    Pose { at, turn }
}

/// One target: a pad's centre and its part's courtyard, in the frame.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub pad: (Nm, Nm),
    pub court: Rect,
}

/// Every candidate pose of `foot` beside the targets: per target, side (`dirs`, else the four, the side the pad faces
/// first), turn and own pad, the three walks' first free poses, each once, in a fixed order.
pub fn candidates(
    foot: &Foot,
    own: &[usize],
    targets: &[Target],
    dirs: Option<Side>,
    turns: &[Turn],
    world: &Rect,
    hit: &dyn Fn(&Pose) -> Hit,
) -> Vec<Pose> {
    let mut out: Vec<Pose> = Vec::new();
    for t in targets {
        let sides: Vec<Side> = match dirs {
            Some(d) => vec![d],
            None => {
                let f = facing(&t.court, t.pad);
                let mut v = vec![f];
                v.extend([Side::Right, Side::Bottom, Side::Left, Side::Top].into_iter().filter(|s| *s != f));
                v
            }
        };
        for dir in sides {
            let across = dir.across();
            for &turn in turns {
                for &k in own {
                    let s = start(foot, k, turn, t.pad, &t.court, dir);
                    for d in [dir, across[0], across[1]] {
                        if let Some(p) = walk(foot, s, d, world, hit) {
                            if !out.contains(&p) {
                                out.push(p);
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

/// Every candidate pose of a part no earlier part shares a net with (`place.unanchored`): beside `region` on each of
/// its four sides, the part's keep just clear of it and centred along it on the grid, walking on out and either way
/// along to the first pose `hit` calls free; and, when `region` is a point (an empty board), the part centred on it
/// first. Each once, in a fixed order. `world` bounds the walks.
pub fn around(foot: &Foot, turns: &[Turn], region: &Rect, world: &Rect, hit: &dyn Fn(&Pose) -> Hit) -> Vec<Pose> {
    let mut out: Vec<Pose> = Vec::new();
    let mut push = |p: Option<Pose>| {
        if let Some(p) = p {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    };
    let (cx, cy) = region.centre();
    for &turn in turns {
        let cb = foot.keep.turned(turn);
        let (kx, ky) = ((cb.x0 + cb.x1) / 2, (cb.y0 + cb.y1) / 2);
        if region.width() == 0 && region.height() == 0 {
            let p = Pose { at: (grid_nearest(cx - kx), grid_nearest(cy - ky)), turn };
            if hit(&p) == Hit::Free {
                push(Some(p));
            }
        }
        for dir in [Side::Right, Side::Bottom, Side::Left, Side::Top] {
            let at = match dir {
                Side::Right => (grid_toward(region.x1 - cb.x0, 1), grid_nearest(cy - ky)),
                Side::Left => (grid_toward(region.x0 - cb.x1, -1), grid_nearest(cy - ky)),
                Side::Bottom => (grid_nearest(cx - kx), grid_toward(region.y1 - cb.y0, 1)),
                Side::Top => (grid_nearest(cx - kx), grid_toward(region.y0 - cb.y1, -1)),
            };
            let s = Pose { at, turn };
            let across = dir.across();
            for d in [dir, across[0], across[1]] {
                push(walk(foot, s, d, world, hit));
            }
        }
    }
    out
}

/// A group's translation by whole grid steps toward `dir` until `hit` frees every member; the steps (nm).
pub fn dock(members: &[(&Foot, Pose)], dir: Side, limit: Nm, hit: &dyn Fn(usize, &Pose) -> Hit) -> Option<Nm> {
    let s = sign(dir);
    let mut shift: Nm = 0;
    // Every step moves the group a grid step or more, so the dock ends: free, at a wall, or past `limit`.
    loop {
        if shift.abs() > limit {
            return None;
        }
        let mut need: Nm = 0;
        let mut free = true;
        for (m, (foot, pose)) in members.iter().enumerate() {
            let moved = Pose {
                at: if horizontal(dir) { (pose.at.0 + shift, pose.at.1) } else { (pose.at.0, pose.at.1 + shift) },
                turn: pose.turn,
            };
            match hit(m, &moved) {
                Hit::Free => {}
                Hit::Wall => return None,
                Hit::Rects(rs) => {
                    free = false;
                    let court = foot.world_keep(&moved);
                    for r in rs {
                        let d = match dir {
                            Side::Right => r.x1 - court.x0,
                            Side::Left => court.x1 - r.x0,
                            Side::Bottom => r.y1 - court.y0,
                            Side::Top => court.y1 - r.y0,
                        };
                        need = need.max(d);
                    }
                }
            }
        }
        if free {
            return Some(shift);
        }
        let step = grid_toward(need.max(1), 1);
        shift += s * step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::foot::FootPad;

    pub fn chip(reference: &str) -> Foot {
        Foot {
            reference: reference.into(),
            part: "p".into(),
            device: None,
            value: String::new(),
            fields: Vec::new(),
            courtyard: Rect::new(-900_000, -450_000, 900_000, 450_000),
            keep: Rect::new(-900_000, -450_000, 900_000, 450_000),
            edge_box: Rect::new(-900_000, -450_000, 900_000, 450_000),
            flush_box: Rect::new(-900_000, -450_000, 900_000, 450_000),
            body: Rect::new(-900_000, -450_000, 900_000, 450_000),
            ink: Vec::new(),
            orient: None,
            courtyard_drawn: true,
            pads: vec![
                FootPad { number: "1".into(), net: Some("A".into()), pin: Some("1".into()), at: (-500_000, 0), copper: Rect::new(-750_000, -250_000, -250_000, 250_000), mask: Vec::new(), mask_box: Rect::new(-750_000, -250_000, -250_000, 250_000) },
                FootPad { number: "2".into(), net: Some("B".into()), pin: Some("2".into()), at: (500_000, 0), copper: Rect::new(250_000, -250_000, 750_000, 250_000), mask: Vec::new(), mask_box: Rect::new(250_000, -250_000, 750_000, 250_000) },
            ],
            footprint: "R".into(),
            source: String::new(),
            text: String::new(),
            sheet_key: reference.into(),
        }
    }

    #[test]
    fn a_walk_jumps_past_what_blocks_it_onto_the_grid() {
        let f = chip("R1");
        let wall = Rect::new(-1_000_000, -1_000_000, 3_013_000, 1_000_000);
        let hit = |p: &Pose| {
            let c = f.world_keep(p);
            if c.overlaps(&wall) {
                Hit::Rects(vec![wall])
            } else {
                Hit::Free
            }
        };
        let p = walk(&f, Pose { at: (0, 0), turn: Turn::R0 }, Side::Right, &wall, &hit).unwrap();
        // The courtyard's left edge clears 3.013 mm; the origin goes to the next grid line past 3.913.
        assert_eq!(p.at, (3_950_000, 0));
        assert!(!f.world_keep(&p).overlaps(&wall));
        assert_eq!(walk(&f, Pose { at: (0, 0), turn: Turn::R0 }, Side::Right, &wall, &|_| Hit::Wall), None);
    }

    #[test]
    fn a_start_puts_the_pad_on_the_target_line_clear_of_its_courtyard() {
        let f = chip("C1");
        let tc = Rect::new(-2_000_000, -2_000_000, 2_000_000, 2_000_000);
        let s = start(&f, 0, Turn::R0, (2_000_000, 1_000_000), &tc, Side::Right);
        // Pad 1 at x -0.5: origin x = max(2.5, 2 + 0.9) = 2.9; y = 1.0.
        assert_eq!(s.at, (2_900_000, 1_000_000));
        assert_eq!(facing(&tc, (1_900_000, 0)), Side::Right);
    }
}
