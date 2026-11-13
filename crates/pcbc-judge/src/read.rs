//! A KiCad board as the judge reads it (docs/rust-architecture.md §25.5): the pads as KiCad placed them, the outline's
//! loops, the rule areas, the saved fills and copper drawings (`Board`), and the tracks and vias normalised into the
//! judge's copper (`Copper`).
//!
//! **Normalisation.** A model's board joins copper anywhere along a segment, so each segment is first split at every
//! point of its net that lies exactly on its centre line, strictly between its ends: another segment's end, a via's
//! centre, a pad's centre. The pieces are then chained into one `RTrack` through every point where exactly two pieces
//! of one net and layer end, of one width, and no via or pad centre of the net stands (a via or a pad is where copper
//! branches or changes layer: the bend rule never reads across one). A track's id is its first piece's segment uuid,
//! with `~k` for the k-th piece of a segment split in several; its place is that segment's line. The first piece is
//! the one with the least (uuid, piece) at an end of the chain, so the copper does not depend on the file's order.
//!
//! An arc track is read as stated (start, middle, end) and kept apart (`RArc`): the scene holds it as chords swept a
//! little wider for clearance and a little narrower for joining, so a false join can never close an open net.

use crate::board::{Board, Drawing, Fill, LoopEdge, Outline, RuleArea};
use crate::scene::{Copper, RArc, RTrack, RVia};
use pcbc_geom::{arc, Bins, Polygon, Shape};
use pcbc_kicad::pcb::{Geom, Graphic, KFootprint, KPad, PadKind};
use pcbc_kicad::KicadBoard;
use pcbc_model::geom::Convex;
use pcbc_model::layout::{mm, KeepoutWord, Nm, Rect};
use pcbc_model::placed::{PlacedHole, PlacedPad};
use pcbc_model::{Fact, Span};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

type Pt = (Nm, Nm);

/// A KiCad group, by name and members' uuids (a hint for the link inference, never an input).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub members: Vec<String>,
    pub line: u32,
}

/// Each segment's pieces, by its uuid: (the track's id, the leg).
pub type Legs = BTreeMap<String, Vec<(String, usize)>>;

/// What the judge reads of a KiCad board.
#[derive(Clone, Debug)]
pub struct Read {
    pub board: Board,
    pub copper: Copper,
    pub legs: Legs,
    pub groups: Vec<Group>,
    /// Copper on a layer the judge does not hold (`copper.layer`): not laid.
    pub facts: Vec<Fact>,
}

fn span(file: &str, line: u32) -> Span {
    Span::new(file, line, 0)
}

fn net_of(n: &Option<String>) -> Option<String> {
    n.as_ref().filter(|s| !s.is_empty()).cloned()
}

/// A footprint's frame point (mm) on the board (mm): turned by the footprint's angle as KiCad turns (y down,
/// counter-clockwise on screen), then moved to its position. A quarter turn is exact; any other leaves fractional
/// nanometres, which the scene rounds outward.
fn world(fp: &KFootprint, p: (f64, f64)) -> (f64, f64) {
    let c = Convex::new(vec![p], 0.0).placed(fp.angle.to_f64(), (mm(fp.at.0), mm(fp.at.1)));
    c.pts[0]
}

/// One pad as placed on the board.
fn pad(k: &KicadBoard, fp: &KFootprint, p: &KPad) -> PlacedPad {
    let lib = &p.copper;
    let npth = p.geom.kind == PadKind::NpThruHole;
    let layers = if npth { Vec::new() } else { k.copper_of(&p.geom.layers) };
    let copper: Vec<Convex> = if npth {
        Vec::new()
    } else {
        lib.copper.iter().map(|c| Convex::new(c.pts.iter().map(|q| world(fp, *q)).collect(), c.r)).collect()
    };
    let angle = p.board_angle.to_f64();
    let hole = lib.drill.as_ref().map(|d| {
        // The offset turns with the pad, then the footprint.
        let centre = Convex::new(vec![d.offset], 0.0).placed(lib.angle, lib.at).pts[0];
        PlacedHole { at: world(fp, centre), size: d.size, angle, plated: !npth }
    });
    PlacedPad {
        reference: fp.reference.clone(),
        number: p.geom.number.clone(),
        pin: None,
        net: net_of(&p.net),
        at: p.board_at,
        angle,
        layers,
        copper,
        exact: lib.exact && fp.angle.quarter().is_some(),
        hole,
    }
}

/// A drawing's geometry as outline edges (a rectangle, a circle and a polygon are each a loop by themselves).
fn loop_edges(g: &Geom, line: Option<u32>) -> Vec<LoopEdge> {
    let lines = |pts: &[Pt]| -> Vec<LoopEdge> {
        (0..pts.len()).map(|i| LoopEdge::Line { a: pts[i], b: pts[(i + 1) % pts.len()], line }).collect()
    };
    match g {
        Geom::Line(a, b) => vec![LoopEdge::Line { a: *a, b: *b, line }],
        Geom::Arc { start, mid, end } => vec![LoopEdge::Arc { start: *start, mid: *mid, end: *end, line }],
        Geom::Rect(a, b) => lines(&[*a, (b.0, a.1), *b, (a.0, b.1)]),
        Geom::Poly(pts) => lines(pts),
        Geom::Circle { center: c, end: e } => {
            // Two half circles, each from a point through the quarter beside it to the opposite point.
            let (dx, dy) = (e.0 - c.0, e.1 - c.1);
            let opp = (c.0 - dx, c.1 - dy);
            vec![
                LoopEdge::Arc { start: *e, mid: (c.0 - dy, c.1 + dx), end: opp, line },
                LoopEdge::Arc { start: opp, mid: (c.0 + dy, c.1 - dx), end: *e, line },
            ]
        }
    }
}

/// A copper drawing: its stroke as shapes and, when filled, its region.
fn drawing(g: &Graphic, layer: &str, net: Option<String>, name: String, at: Span) -> Drawing {
    let edges = loop_edges(&g.geom, None);
    let mut shapes = Vec::new();
    let mut ring: Vec<Pt> = Vec::new();
    let mut exact = g.width % 2 == 0;
    for e in &edges {
        match e {
            LoopEdge::Line { a, b, .. } => {
                ring.push(*a);
                if g.width > 0 {
                    shapes.push(Shape::seg(*a, *b, crate::board::half(g.width)));
                }
            }
            LoopEdge::Arc { start, mid, end, .. } => {
                let c = arc::chords(*start, *mid, *end);
                ring.extend(c.pts[..c.pts.len() - 1].iter().copied());
                exact = false;
                if g.width > 0 {
                    shapes
                        .extend(c.pts.windows(2).map(|w| Shape::seg(w[0], w[1], crate::board::half(g.width) + c.grow)));
                }
            }
        }
    }
    let closed = !matches!(g.geom, Geom::Line(..) | Geom::Arc { .. });
    let region = (g.fill && closed).then(|| Arc::new(Polygon::new(vec![ring])));
    Drawing { net, layer: layer.to_string(), shapes, region, exact, name, at }
}

fn moved(g: &Graphic, fp: &KFootprint) -> Graphic {
    let f = |p: Pt| fp.to_board(p);
    let geom = match &g.geom {
        Geom::Line(a, b) => Geom::Line(f(*a), f(*b)),
        Geom::Rect(a, b) => {
            // A turned rectangle is no longer axis-aligned: its four corners.
            Geom::Poly(vec![f(*a), f((b.0, a.1)), f(*b), f((a.0, b.1))])
        }
        Geom::Circle { center, end } => Geom::Circle { center: f(*center), end: f(*end) },
        Geom::Arc { start, mid, end } => Geom::Arc { start: f(*start), mid: f(*mid), end: f(*end) },
        Geom::Poly(pts) => Geom::Poly(pts.iter().map(|p| f(*p)).collect()),
    };
    Graphic { geom, ..g.clone() }
}

/// One straight piece of a segment.
#[derive(Clone, Debug)]
struct Piece {
    a: Pt,
    b: Pt,
    width: Nm,
    layer: usize,
    net: String,
    uuid: String,
    k: usize,
    line: u32,
}

/// Read a KiCad board into the judge's board and copper, on the judge's copper layers (top to bottom, by name).
pub fn read(k: &KicadBoard, copper: &[String]) -> Read {
    let file = k.file.clone();
    let mut facts = Vec::new();
    let layer = |name: &str| copper.iter().position(|c| c == name);
    let off_layer = |what: String, name: &str, line: u32, facts: &mut Vec<Fact>| {
        facts.push(
            Fact::error(
                "copper.layer",
                format!(
                    "{what} is on {name}, no copper layer of the fab profile ({}); the copper is not laid",
                    copper.join(", ")
                ),
            )
            .at(Some(span(&file, line))),
        );
    };
    let mut pads = Vec::new();
    let mut drawings = Vec::new();
    for fp in &k.footprints {
        for p in &fp.pads {
            pads.push(pad(k, fp, p));
        }
        for g in fp.graphics.iter().filter(|g| k.copper.contains(&g.layer)) {
            let name = format!("{} drawing {}", fp.reference, g.uuid.as_deref().unwrap_or("(no uuid)"));
            if layer(&g.layer).is_none() {
                off_layer(name, &g.layer, g.loc.line, &mut facts);
                continue;
            }
            drawings.push(drawing(&moved(&g.graphic, fp), &g.layer, None, name, span(&file, g.loc.line)));
        }
    }
    for d in &k.drawings {
        if k.copper.contains(&d.layer) {
            if layer(&d.layer).is_none() {
                off_layer("a drawing".into(), &d.layer, d.loc.line, &mut facts);
                continue;
            }
            let name = format!("drawing {}", d.uuid.as_deref().unwrap_or("(no uuid)"));
            drawings.push(drawing(&d.graphic, &d.layer, net_of(&d.net), name, span(&file, d.loc.line)));
        }
    }
    let loops: Vec<Vec<LoopEdge>> = k
        .outline
        .iter()
        .map(|l| l.edges.iter().flat_map(|e| loop_edges(&e.geom, Some(e.line))).collect())
        .collect();
    let outline = (!loops.is_empty()).then(|| Outline::of(&loops));
    let mut rule_areas = Vec::new();
    let mut fills = Vec::new();
    for z in &k.zones {
        let at = span(&file, z.loc.line);
        let zone = z.uuid.clone().unwrap_or_else(|| format!("line {}", z.loc.line));
        if let Some(ra) = &z.rule_area {
            let no: Vec<KeepoutWord> = [
                (ra.tracks, KeepoutWord::Tracks),
                (ra.vias, KeepoutWord::Vias),
                (ra.pads, KeepoutWord::Pads),
                (ra.copperpour, KeepoutWord::Copperpour),
                (ra.footprints, KeepoutWord::Footprints),
            ]
            .into_iter()
            .filter_map(|(on, w)| on.then_some(w))
            .collect();
            rule_areas.push(RuleArea {
                name: z.name.clone().unwrap_or(zone),
                region: Arc::new(Polygon::new(z.outline.clone())),
                layers: k.copper_of(&z.layers),
                no,
                at,
            });
            continue;
        }
        let bounds = Polygon::new(z.outline.clone());
        for f in &z.fills {
            if layer(&f.layer).is_none() {
                off_layer(format!("a fill of zone {zone}"), &f.layer, z.loc.line, &mut facts);
                continue;
            }
            // KiCad fills a zone only inside its outline: a saved fill past it is no fill KiCad made.
            if let Some(p) = f.pts.iter().find(|p| !bounds.contains(**p) && bounds.gap(&Shape::point(**p, 0)) > 1.0) {
                facts.push(
                    Fact::error(
                        "kicad.fill_outside",
                        format!("a fill of zone {zone} on {} reaches ({}, {}), outside the zone's outline: KiCad fills a zone only inside it, so the saved fill is not read", f.layer, mm(p.0), mm(p.1)),
                    )
                    .items([zone.clone()])
                    .at(Some(at.clone())),
                );
                continue;
            }
            fills.push(Fill {
                net: net_of(&z.net),
                layer: f.layer.clone(),
                region: Arc::new(Polygon::new(vec![f.pts.clone()])),
                island: f.island,
                zone: zone.clone(),
                at: at.clone(),
            });
        }
    }
    let board = Board {
        copper_layers: copper.to_vec(),
        pads,
        outline,
        rule_areas,
        fills,
        drawings,
        net_names: BTreeMap::new(),
    };

    // The copper: vias, arcs, then the segments normalised.
    let mut out = Copper::default();
    let last = copper.len().saturating_sub(1);
    for v in &k.vias {
        let (Some(a), Some(b)) = (layer(&v.layers.0), layer(&v.layers.1)) else {
            off_layer(
                format!("via {}", v.uuid.as_deref().unwrap_or("")),
                &format!("{}-{}", v.layers.0, v.layers.1),
                v.loc.line,
                &mut facts,
            );
            continue;
        };
        out.vias.push(RVia {
            id: v.uuid.clone().unwrap_or_else(|| format!("via@{}", v.loc.line)),
            net: net_of(&v.net).unwrap_or_default(),
            at_nm: v.at,
            drill: v.drill,
            diameter: v.size,
            layers: (a.min(b), a.max(b).min(last)),
            link: None,
            at: span(&file, v.loc.line),
        });
    }
    let mut segs: Vec<Piece> = Vec::new();
    for t in &k.tracks {
        let Some(l) = layer(&t.layer) else {
            off_layer(format!("track {}", t.uuid.as_deref().unwrap_or("")), &t.layer, t.loc.line, &mut facts);
            continue;
        };
        let uuid = t.uuid.clone().unwrap_or_else(|| format!("track@{}", t.loc.line));
        let net = net_of(&t.net).unwrap_or_default();
        match t.mid {
            Some(mid) => out.arcs.push(RArc {
                id: uuid,
                net,
                layer: l,
                width: t.width,
                start: t.start,
                mid,
                end: t.end,
                link: None,
                at: span(&file, t.loc.line),
            }),
            None => {
                segs.push(Piece { a: t.start, b: t.end, width: t.width, layer: l, net, uuid, k: 0, line: t.loc.line })
            }
        }
    }
    let (tracks, legs) = normalise(&segs, &board, &out.vias, &file, copper);
    out.tracks = tracks;
    let groups =
        k.groups.iter().map(|g| Group { name: g.name.clone(), members: g.members.clone(), line: g.loc.line }).collect();
    Read { board, copper: out, legs, groups, facts }
}

/// Split each segment at the points of its net on its centre line, then chain the pieces into tracks.
fn normalise(
    segs: &[Piece],
    board: &Board,
    vias: &[RVia],
    file: &str,
    copper: &[String],
) -> (Vec<RTrack>, Legs) {
    // The points a segment is split at, and the points no chain runs through, by (net, layer).
    let mut cut: BTreeMap<(String, usize), BTreeSet<Pt>> = BTreeMap::new();
    let mut stop: BTreeMap<(String, usize), BTreeSet<Pt>> = BTreeMap::new();
    for s in segs {
        let e = cut.entry((s.net.clone(), s.layer)).or_default();
        e.insert(s.a);
        e.insert(s.b);
    }
    for v in vias {
        for l in v.layers.0..=v.layers.1 {
            cut.entry((v.net.clone(), l)).or_default().insert(v.at_nm);
            stop.entry((v.net.clone(), l)).or_default().insert(v.at_nm);
        }
    }
    for p in &board.pads {
        let Some(net) = &p.net else { continue };
        for l in p.layers.iter().filter_map(|n| copper.iter().position(|c| c == n)) {
            cut.entry((net.clone(), l)).or_default().insert(p.at);
            stop.entry((net.clone(), l)).or_default().insert(p.at);
        }
    }
    let index: BTreeMap<(String, usize), (Bins, Vec<Pt>)> = cut
        .into_iter()
        .map(|(key, pts)| {
            let pts: Vec<Pt> = pts.into_iter().collect();
            let mut b = Bins::default();
            for (i, p) in pts.iter().enumerate() {
                b.insert(i, Rect::new(p.0, p.1, p.0, p.1));
            }
            (key, (b, pts))
        })
        .collect();
    let mut pieces: Vec<Piece> = Vec::new();
    for s in segs {
        let (a, b) = (s.a, s.b);
        let mut on: Vec<Pt> = match index.get(&(s.net.clone(), s.layer)) {
            Some((bins, pts)) => bins
                .touching(&Rect::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)))
                .into_iter()
                .map(|(i, _)| pts[i])
                .filter(|p| *p != a && *p != b && Shape::seg(a, b, 0).contains(*p))
                .collect(),
            None => Vec::new(),
        };
        let d2 = |p: &Pt| i128::from(p.0 - a.0).pow(2) + i128::from(p.1 - a.1).pow(2);
        on.sort_by_key(d2);
        on.dedup();
        let mut pts = vec![a];
        pts.extend(on);
        pts.push(b);
        for (k, w) in pts.windows(2).enumerate() {
            pieces.push(Piece { a: w[0], b: w[1], k, ..s.clone() });
        }
    }
    let split: BTreeMap<&str, usize> = pieces.iter().fold(BTreeMap::new(), |mut m, p| {
        *m.entry(p.uuid.as_str()).or_insert(0) += 1;
        m
    });
    // The pieces ending at each point of a net and layer.
    let mut ends: BTreeMap<(String, usize, Pt), Vec<usize>> = BTreeMap::new();
    for (i, p) in pieces.iter().enumerate() {
        ends.entry((p.net.clone(), p.layer, p.a)).or_default().push(i);
        ends.entry((p.net.clone(), p.layer, p.b)).or_default().push(i);
    }
    // The piece the chain runs on into at `at` from piece `i`, when `at` is a joint.
    let joint = |i: usize, at: Pt| -> Option<usize> {
        let p = &pieces[i];
        let here = &ends[&(p.net.clone(), p.layer, at)];
        if here.len() != 2 || here[0] == here[1] || stop.get(&(p.net.clone(), p.layer)).is_some_and(|s| s.contains(&at))
        {
            return None;
        }
        let other = if here[0] == i { here[1] } else { here[0] };
        (pieces[other].width == p.width).then_some(other)
    };
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by(|x, y| (&pieces[*x].uuid, pieces[*x].k).cmp(&(&pieces[*y].uuid, pieces[*y].k)));
    let mut seen = vec![false; pieces.len()];
    let mut tracks: Vec<RTrack> = Vec::new();
    let mut legs: Legs = BTreeMap::new();
    let mut walk = |start: usize, from: Pt, seen: &mut Vec<bool>| {
        let first = &pieces[start];
        let id =
            if split[first.uuid.as_str()] > 1 { format!("{}~{}", first.uuid, first.k) } else { first.uuid.clone() };
        let mut pts = vec![from];
        let mut at = from;
        let mut cur = start;
        loop {
            seen[cur] = true;
            let p = &pieces[cur];
            let next_pt = if p.a == at { p.b } else { p.a };
            legs.entry(p.uuid.clone()).or_default().push((id.clone(), pts.len() - 1));
            pts.push(next_pt);
            at = next_pt;
            match joint(cur, at) {
                Some(n) if !seen[n] => cur = n,
                _ => break,
            }
        }
        tracks.push(RTrack {
            id,
            net: first.net.clone(),
            layer: first.layer,
            width: first.width,
            written: true,
            pts,
            link: None,
            at: span(file, first.line),
        });
    };
    // Chains with an end first, each from its end piece of least (uuid, piece); then closed rings.
    for &i in &order {
        if seen[i] {
            continue;
        }
        let p = &pieces[i];
        if joint(i, p.a).is_none() {
            walk(i, p.a, &mut seen);
        } else if joint(i, p.b).is_none() {
            walk(i, p.b, &mut seen);
        }
    }
    for &i in &order {
        if !seen[i] {
            walk(i, pieces[i].a, &mut seen);
        }
    }
    (tracks, legs)
}
