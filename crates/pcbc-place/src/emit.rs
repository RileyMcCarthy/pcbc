//! The placement written out (docs/rust-architecture.md §18.7): `layout.gen.star` (one decision per line, then one
//! board primitive per line) and the board primitives `layout.kicad_pcb` is written from. Every decision line is valid
//! `layout.core.star`, and any set of them pasted there is a fixed point: a core line comes back as the line it is, an
//! edge part with its along term resolved, a draft part as its pose.

use crate::engine::{Decision, How};
use crate::outline::SideWhy;
use crate::scene::Scene;
use pcbc_model::layout::{
    mm_text, Anchor, BoardFootprint, BoardPrim, BoardRect, BoardRuleArea, BoxTerm, Keepout, Nm, Pose, Rect, Side,
};
use std::collections::BTreeMap;

fn q(s: &str) -> String {
    format!("{s:?}")
}

fn pt(p: (Nm, Nm)) -> String {
    format!("({}, {})", mm_text(p.0), mm_text(p.1))
}

fn term(t: &BoxTerm) -> String {
    format!("{}={}", t.side.word(), mm_text(t.at))
}

fn rot(r: Option<pcbc_model::layout::Turn>) -> String {
    r.map(|t| format!(", rotate={}", t.degrees())).unwrap_or_default()
}

/// A core `Place` line, as the parser reads it back.
pub fn place_line(key: &str, anchor: &Anchor, rotate: Option<pcbc_model::layout::Turn>) -> String {
    match anchor {
        Anchor::At { x, y } => format!("Place({}, at={}{})", q(key), pt((*x, *y)), rot(rotate)),
        Anchor::Box { x, y } => format!("Place({}, {}, {}{})", q(key), term(x), term(y), rot(rotate)),
        Anchor::Edge { side, along } => {
            let a = along.map(|t| format!(", {}", term(&t))).unwrap_or_default();
            format!("Place({}, edge={}{}{})", q(key), q(side.word()), a, rot(rotate))
        }
        Anchor::To { target, side } => {
            let s = side.map(|s| format!(", side={}", q(s.word()))).unwrap_or_default();
            format!("Place({}, to={}{}{})", q(key), q(target), s, rot(rotate))
        }
    }
}

/// A keepout line.
pub fn keepout_line(k: &Keepout) -> String {
    let layers = if k.layers.is_empty() {
        q("all")
    } else {
        format!("[{}]", k.layers.iter().map(|l| q(l)).collect::<Vec<_>>().join(", "))
    };
    format!(
        "Keepout({}, box=({}, {}, {}, {}), no=[{}], layers={}",
        q(&k.name),
        mm_text(k.rect.x0),
        mm_text(k.rect.y0),
        mm_text(k.rect.x1),
        mm_text(k.rect.y1),
        k.no.iter().map(|w| q(w.word())).collect::<Vec<_>>().join(", "),
        layers
    ) + &k.edge.map(|s| format!(", edge={}", q(s.word()))).unwrap_or_default()
        + ")"
}

/// An outline line.
pub fn outline_line(r: &Rect) -> String {
    format!("Outline(at={}, width={}, height={})", pt((r.x0, r.y0)), mm_text(r.width()), mm_text(r.height()))
}

/// What gen says of a part.
pub struct PartLine {
    pub line: String,
    pub comment: String,
}

/// The decision line for one part at its final pose.
pub fn part_line(scene: &Scene, i: usize, d: &Decision) -> PartLine {
    let f = &scene.feet[i];
    let Some(pose) = scene.poses[i] else {
        return PartLine { line: format!("# {}: not placed (place.no_spot)", f.reference), comment: String::new() };
    };
    let posed = pose.text();
    match (&d.how, &d.anchor) {
        (How::Lock, Some(a)) => PartLine { line: place_line(&f.reference, a, d.rotate), comment: format!("core; {posed}") },
        (How::Relation { .. }, Some(a)) => {
            PartLine { line: place_line(&f.reference, a, d.rotate), comment: format!("core; {posed}") }
        }
        (How::Edge { side, along }, _) => {
            // The along term resolved: the courtyard's edge where it stands, which resolves back to this pose.
            let c = f.world_courtyard(&pose);
            let t = match along {
                Some(t) => *t,
                None => match side {
                    Side::Left | Side::Right => BoxTerm { side: Side::Top, at: c.y0 },
                    Side::Top | Side::Bottom => BoxTerm { side: Side::Left, at: c.x0 },
                },
            };
            let t = BoxTerm { side: t.side, at: c.side(t.side) };
            let a = Anchor::Edge { side: *side, along: Some(t) };
            PartLine { line: place_line(&f.reference, &a, Some(pose.turn)), comment: format!("core edge; {posed}") }
        }
        _ => PartLine {
            line: place_line(&f.reference, &Anchor::At { x: pose.at.0, y: pose.at.1 }, Some(pose.turn)),
            comment: "auto: draft".into(),
        },
    }
}

/// The board primitives: every placed part and fiducial, every keepout, the outline.
#[allow(clippy::too_many_arguments)]
pub fn prims(
    scene: &Scene,
    decisions: &[Decision],
    fiducials: &[usize],
    pinned: &[String],
    outline: Option<&Rect>,
    copper: &[String],
    title: &str,
    net_name: &dyn Fn(&str) -> String,
    silk: &crate::silk::Silk,
) -> Vec<BoardPrim> {
    let mut out = Vec::new();
    for (i, f) in scene.feet.iter().enumerate() {
        let is_fid = fiducials.contains(&i);
        if i >= decisions.len() && !is_fid {
            continue;
        }
        let Some(pose) = scene.poses[i].filter(|_| scene.placed[i]) else { continue };
        let mut nets: Vec<(String, String)> = Vec::new();
        for p in &f.pads {
            if let Some(n) = &p.net {
                if !nets.iter().any(|(k, _)| *k == p.number) {
                    nets.push((p.number.clone(), net_name(n)));
                }
            }
        }
        let locked = if is_fid { pinned.contains(&f.reference) } else { !matches!(decisions[i].how, How::Draft) };
        out.push(BoardPrim::Footprint(BoardFootprint {
            lib_id: pcbc_model::layout::footprint_id(&f.footprint),
            source: f.source.clone(),
            reference: f.reference.clone(),
            value: f.value.clone(),
            fields: f.fields.clone(),
            at: pose.at,
            angle: pose.turn.degrees(),
            locked,
            uuid: pcbc_model::uid(title, &format!("fp:{}", f.reference)),
            path: if f.sheet_key.is_empty() {
                String::new()
            } else {
                format!("/{}", pcbc_model::uid(title, &format!("sym:{}", f.sheet_key)))
            },
            nets,
            ref_text: silk.refs.get(&i).cloned().unwrap_or(pcbc_model::layout::RefText {
                at: pose.at,
                angle: 0,
                size: 1_000_000,
                thickness: 150_000,
                hide: true,
            }),
            omit: silk.omit.get(&i).cloned().unwrap_or_default(),
            cut: silk.cuts.get(&i).cloned().unwrap_or_default(),
        }));
    }
    for d in &silk.drawings {
        out.push(crate::silk::prim(title, &d.shape));
    }
    for k in &scene.keepouts {
        let r = k.rect;
        out.push(BoardPrim::RuleArea(BoardRuleArea {
            name: k.name.clone(),
            layers: if k.layers.is_empty() { copper.to_vec() } else { k.layers.clone() },
            no: k.no.clone(),
            pts: vec![(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)],
            uuid: pcbc_model::uid(title, &format!("keepout:{}", k.name)),
        }));
    }
    if let Some(o) = outline {
        // KiCad's default Edge.Cuts line width (BOARD_DESIGN_SETTINGS), a drawing's stroke, not a fab number.
        out.push(BoardPrim::Rect(BoardRect {
            start: (o.x0, o.y0),
            end: (o.x1, o.y1),
            width: crate::foot::OUTLINE_STROKE,
            layer: "Edge.Cuts".into(),
            uuid: pcbc_model::uid(title, "outline"),
        }));
    }
    out
}

/// What the gen file's head states.
pub struct Head<'a> {
    pub title: &'a str,
    pub airwire_mm: f64,
    pub objective: &'a str,
    pub outline_why: Option<&'a BTreeMap<Side, SideWhy>>,
    pub derived: bool,
}

/// `layout.gen.star`.
#[allow(clippy::too_many_arguments)]
pub fn gen_text(
    head: &Head<'_>,
    scene: &Scene,
    decisions: &[Decision],
    order: &[usize],
    fiducials: &[(String, Pose, bool)],
    outline: Option<&Rect>,
    prims: &[BoardPrim],
    silk: &crate::silk::Silk,
) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# layout.gen.star - written by `pcbc place` for {}: the placement. BUILD OUTPUT.\n",
        head.title
    ));
    out.push_str("# Never edit it, and never read it as design input: it is rewritten on every run.\n");
    out.push_str("# To lock a decision, copy its line into layout.core.star beside the board file: any set of these lines\n");
    out.push_str("# pasted there places the board the same. A '# auto' line is the generator's draft.\n");
    out.push_str("# The lines after '# The board' are the placed board, one KiCad primitive per line: layout.kicad_pcb is\n");
    out.push_str("# written from them. They are build output, never locks.\n");
    out.push_str(&format!(
        "# airwire {:.3} mm: an engine objective (a tie-breaker), never an enforced number. Objective: {}\n",
        head.airwire_mm, head.objective
    ));
    if let Some(o) = outline {
        let why = head
            .outline_why
            .map(|w| w.iter().map(|(s, y)| format!("{} {}", s.word(), y.text())).collect::<Vec<_>>().join(", "))
            .unwrap_or_default();
        let kind = if head.derived { "derived" } else { "core" };
        out.push_str(&format!("{}  # {kind}: {why}\n", outline_line(o)));
    }
    for k in &scene.keepouts {
        out.push_str(&format!("{}  # core\n", keepout_line(k)));
    }
    for &i in order {
        let l = part_line(scene, i, &decisions[i]);
        if l.comment.is_empty() {
            out.push_str(&format!("{}\n", l.line));
        } else {
            out.push_str(&format!("{}  # {}\n", l.line, l.comment));
        }
    }
    for (name, p, pinned) in fiducials {
        out.push_str(&format!("Fiducial({}, at={})  # {}\n", q(name), pt(p.at), if *pinned { "core" } else { "auto" }));
    }
    for d in &silk.drawings {
        let whose = d.mark_of.as_ref().map(|m| format!(": the mark of {m}")).unwrap_or_else(|| ": decoration".into());
        out.push_str(&format!("{}  # {}{whose}\n", d.line(), if d.core { "core" } else { "auto" }));
    }
    for r in &silk.ref_records {
        match (r.at, r.rotate) {
            (Some(at), Some(rot)) => out.push_str(&format!(
                "Ref({}, at=({}, {}), rotate={})  # {}\n",
                q(&r.reference),
                mm_text(pcbc_model::layout::nm(at.0)),
                mm_text(pcbc_model::layout::nm(at.1)),
                rot,
                if r.by == "core" { "core" } else { "auto" }
            )),
            _ => out.push_str(&format!("# Ref({}): not printed (place.ref_hidden)\n", q(&r.reference))),
        }
    }
    out.push_str("# The board, primitive by primitive (what layout.kicad_pcb is written from):\n");
    for p in pcbc_kicad::board::sorted(prims) {
        out.push_str(&pcbc_kicad::board::prim_line(p));
        out.push('\n');
    }
    out
}

/// gen's primitive lines read back.
pub fn gen_prims(gen: &str) -> Result<Vec<BoardPrim>, pcbc_kicad::sheet::Unmapped> {
    gen.lines()
        .filter(|l| pcbc_kicad::board::PRIM_NAMES.iter().any(|n| l.starts_with(&format!("{n}("))))
        .map(pcbc_kicad::board::parse_prim_line)
        .collect()
}
