//! The move engine (direction §0.7, docs/rust-architecture.md §18.6; `pcbc tool move` is step 8): the named part takes
//! a new pose as its own lock, and placement runs again from the edited core. The parts hung on it by `to=` follow; the
//! generated items (the derived outline, fiducials, edge-docked parts, draft parts) shift as they must, and every shift
//! is reported. A part with its own lock the moved part would overlap moves only when the caller accepts it by name.

use crate::{place, Input, Output};
use pcbc_model::layout::{grid_toward, Anchor, LayoutCore, Nm, Place, Pose, Rect, GRID_NM};
use pcbc_model::{Fact, Span};
use serde::Serialize;

/// A box in mm: x0, y0, x1, y1.
pub type Box4 = (f64, f64, f64, f64);

/// One item whose pose changed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub reference: String,
    /// `moved` (the named part), `hung` (its `to=` tree), `accepted` (a lock the caller let move), `knock_on` (a
    /// generated item).
    pub kind: String,
    pub from: Option<(f64, f64, u32)>,
    pub to: Option<(f64, f64, u32)>,
}

/// What a move did.
pub struct Moved {
    pub core: LayoutCore,
    pub output: Output,
    pub changes: Vec<Change>,
    /// The outline before and after (mm: x0, y0, x1, y1), when it changed.
    pub outline: Option<(Box4, Box4)>,
    /// The named part's `to=` relation, dropped by the move.
    pub dropped_relation: Option<String>,
}

fn p3(p: &Option<Pose>) -> Option<(f64, f64, u32)> {
    p.map(|p| (pcbc_model::layout::mm(p.at.0), pcbc_model::layout::mm(p.at.1), p.turn.degrees()))
}

fn mm4(r: &Rect) -> Box4 {
    use pcbc_model::layout::mm;
    (mm(r.x0), mm(r.y0), mm(r.x1), mm(r.y1))
}

/// The references hung on `key` by a chain of `to=` relations.
fn hung_on(core: &LayoutCore, key: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut frontier = vec![key.to_string()];
    while let Some(k) = frontier.pop() {
        for p in &core.places {
            if let Anchor::To { target, .. } = &p.anchor {
                let r = target.split_once('.').map(|x| x.0).unwrap_or(target);
                if r == k && !out.contains(&p.key) && p.key != key {
                    out.push(p.key.clone());
                    frontier.push(p.key.clone());
                }
            }
        }
    }
    out
}

/// Move `key` to `to`. `accept` names the locks it may push aside.
pub fn move_part(input: &Input<'_>, key: &str, to: Pose, accept: &[String]) -> Result<Moved, Vec<Fact>> {
    let before = place(input);
    let Some(Some(_)) = before.poses.get(key) else {
        return Err(vec![Fact::error("move.unknown", format!("move {key}: no placed part has that reference"))]);
    };
    if !pcbc_model::layout::on_grid(to.at.0) || !pcbc_model::layout::on_grid(to.at.1) {
        return Err(vec![Fact::error(
            "move.unknown",
            format!("move {key}: the pose {} is off the 0.05 mm grid (direction §5d)", to.text()),
        )]);
    }
    let mut core = input.core.clone();
    let span = core.place(key).map(|p| p.at.clone()).unwrap_or_else(|| Span::new("move", 0, 0));
    let mut dropped = None;
    match core.places.iter_mut().find(|p| p.key == key) {
        Some(p) => {
            if let Anchor::To { target, .. } = &p.anchor {
                dropped = Some(target.clone());
            }
            p.anchor = Anchor::At { x: to.at.0, y: to.at.1 };
            p.rotate = Some(to.turn);
        }
        None => core.places.push(Place { key: key.into(), anchor: Anchor::At { x: to.at.0, y: to.at.1 }, rotate: Some(to.turn), at: span }),
    }
    // The locks the moved part would overlap: each moves only when accepted.
    let court_at = |r: &str, pose: Pose| -> Option<Rect> { before.keeps.get(r).map(|c| pose.place_rect(c)) };
    let Some(moved) = court_at(key, to) else {
        return Err(vec![Fact::error("move.unknown", format!("move {key}: it has no courtyard"))]);
    };
    let mut refused = Vec::new();
    let mut accepted: Vec<String> = Vec::new();
    let locks: Vec<(String, Pose)> = core
        .places
        .iter()
        .filter(|p| p.key != key && p.anchor.is_lock())
        .filter_map(|p| Some((p.key.clone(), before.poses.get(&p.key).copied().flatten()?)))
        .collect();
    for (r, pose) in &locks {
        let Some(c) = court_at(r, *pose) else { continue };
        if !c.overlaps(&moved) {
            continue;
        }
        if !accept.contains(r) {
            refused.push(r.clone());
            continue;
        }
        // The nearest legal grid pose: rings of grid steps around it, clear of the moved part and the other locks. The
        // rings stop once a ring stands wholly past every obstacle (a pose there is always clear), so the search has
        // no bound of its own.
        let others: Vec<Rect> =
            locks.iter().filter(|(o, _)| o != r).filter_map(|(o, p)| court_at(o, *p)).chain(std::iter::once(moved)).collect();
        let span = others.iter().fold(c, |a, b| a.union(b));
        let far = [span.x1 - c.x0, c.x1 - span.x0, span.y1 - c.y0, c.y1 - span.y0].into_iter().max().unwrap_or(0);
        let rings = far / GRID_NM + 2;
        let mut found = None;
        'rings: for k in 1..=rings {
            for dx in -k..=k {
                for dy in [-k, k] {
                    for (ax, ay) in [(dx, dy), (dy, dx)] {
                        let at: (Nm, Nm) = (pose.at.0 + ax * GRID_NM, pose.at.1 + ay * GRID_NM);
                        let cand = Pose { at, turn: pose.turn };
                        if let Some(cc) = court_at(r, cand) {
                            if !others.iter().any(|o| o.overlaps(&cc)) {
                                found = Some(cand);
                                break 'rings;
                            }
                        }
                    }
                }
            }
        }
        match found {
            Some(np) => {
                if let Some(p) = core.places.iter_mut().find(|p| &p.key == r) {
                    p.anchor = Anchor::At { x: grid_toward(np.at.0, 0), y: grid_toward(np.at.1, 0) };
                    p.rotate = Some(np.turn);
                }
                accepted.push(r.clone());
            }
            None => {
                return Err(vec![Fact::error(
                    "move.no_room",
                    format!("moving {key} to {}: {r} is accepted, and no grid pose clear of the other locks was found for it", to.text()),
                )
                .items([r.clone()])])
            }
        }
    }
    if !refused.is_empty() {
        return Err(vec![Fact::error(
            "move.needs_accept",
            format!(
                "moving {key} to {} overlaps {}, each with its own Place() line; a part the AI placed moves only when the move accepts it by name",
                to.text(),
                refused.join(", ")
            ),
        )
        .items(refused)]);
    }
    let after_input = Input {
        design: input.design,
        compiled: input.compiled,
        verdicts: input.verdicts,
        core: &core,
        title: input.title,
        fiducial_land: input.fiducial_land.clone(),
        net_names: input.net_names.clone(),
        objective: input.objective,
    };
    let after = place(&after_input);
    let hung = hung_on(&core, key);
    let mut changes = Vec::new();
    let mut refs: Vec<&String> = before.poses.keys().chain(after.poses.keys()).collect();
    refs.sort();
    refs.dedup();
    for r in refs {
        let (a, b) = (before.poses.get(r).copied().flatten(), after.poses.get(r).copied().flatten());
        if a == b {
            continue;
        }
        let kind = if r == key {
            "moved"
        } else if hung.contains(r) {
            "hung"
        } else if accepted.contains(r) {
            "accepted"
        } else {
            "knock_on"
        };
        changes.push(Change { reference: r.clone(), kind: kind.into(), from: p3(&a), to: p3(&b) });
    }
    let outline = match (&before.outline, &after.outline) {
        (Some(a), Some(b)) if a != b => Some((mm4(a), mm4(b))),
        _ => None,
    };
    Ok(Moved { core, output: after, changes, outline, dropped_relation: dropped })
}
