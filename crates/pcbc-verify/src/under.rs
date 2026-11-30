//! V9 (docs/rust-architecture.md §25.8): a datasheet layout rule on one part, `Under(part, nets=, routes=, layers=,
//! body= | region=)`. The region is the part's body less its own pads (`body=`, the package outline), or a region of
//! the part's own (`region=`, an antenna's keep-out), both in the footprint frame, moved onto the board as the footprint
//! stands. Measured exactly on integer nm (`pcbc_geom::clip`): each named net's track centre line inside the region, its
//! vias whose barrel meets it, its fills that share area with it, the pads of other parts and the copper drawings that
//! share area with it, and each named route's centre line inside it. With no `nets=` every net is named, and copper on
//! no net with them. The rule holds when all are none. Centre line, not copper: a wide track ending on a pad at the
//! body's edge reaches past the pad under the body while its current enters the pad.

use pcbc_geom::clip::{length_inside, regions_meet};
use pcbc_geom::{Polygon, Shape};
use pcbc_judge::scene::What;
use pcbc_judge::Judge;
use pcbc_kicad::{pcb::Side, KicadBoard};
use pcbc_model::layout::{mm, nm, Nm};
use pcbc_model::{Design, PadRef, ReqBody, Subject};

/// §25.8 V9's tolerance for the F.Fab cross-check: a body= and the footprint's F.Fab box may differ by this much on a
/// side before it is a fact (owner preference: the F.Fab box is drawn at nominal dimensions, body= at maximum).
pub const BODY_CHECK_MM: f64 = 0.1;

/// What runs under the part.
#[derive(Clone, Debug, Default)]
pub struct Measured {
    /// The region on the board.
    pub region: Option<Polygon>,
    /// (net, layer, centre line inside, nm), each with some length.
    pub tracks: Vec<(String, String, f64)>,
    /// The vias (by name) whose barrel meets the region.
    pub vias: Vec<String>,
    /// (net, layer, area inside on the 0.05 mm raster, mm²) of each fill island that shares area with it.
    pub fills: Vec<(String, String, f64)>,
    /// (name, net, layer) of each pad of another part, and each copper drawing, that shares area with it.
    pub copper: Vec<(String, String, String)>,
    /// (route key, centre line inside, nm).
    pub routes: Vec<(String, f64)>,
    /// What stops it being measured (the part not on the board, a route that does not close).
    pub missing: Vec<String>,
}

impl Measured {
    pub fn clear(&self) -> bool {
        self.missing.is_empty() && self.tracks.is_empty() && self.vias.is_empty() && self.fills.is_empty() && self.copper.is_empty() && self.routes.iter().all(|r| r.1 == 0.0)
    }
}

/// The outline (footprint frame, mm) on the board, as the footprint stands: a back-side footprint's children are written
/// mirrored in y within its frame (§25.3).
fn on_board(k: &KicadBoard, reference: &str, pts: &[(f64, f64)]) -> Option<Polygon> {
    board_corners(k, reference, pts).map(|ring| Polygon::new(vec![ring]))
}

/// The outline's corners on the board, nm, as the footprint stands.
fn board_corners(k: &KicadBoard, reference: &str, pts: &[(f64, f64)]) -> Option<Vec<(Nm, Nm)>> {
    let f = k.footprints.iter().find(|f| f.reference == reference)?;
    Some(
        pts.iter()
            .map(|&(x, y)| {
                let y = if f.side == Side::Back { -y } else { y };
                f.to_board((nm(x), nm(y)))
            })
            .collect(),
    )
}

/// The track centre lines of a route a Loop closes through (its net steps' conductors), nm.
/// A centre line's two ends, nm.
type Line = ((Nm, Nm), (Nm, Nm));

fn route_lines(design: &Design, loops: &crate::loops::Loops<'_>, route: &[PadRef]) -> Option<Vec<Line>> {
    let req = design.spec.iter().find(|r| matches!(&r.subject, Subject::Loop { pads } if pads == route))?;
    let m = loops.measure(&req.id, route)?;
    if m.chain.bars.is_empty() {
        return None;
    }
    Some(
        m.chain
            .bars
            .iter()
            .zip(&m.chain.steps)
            .filter(|(c, step)| step.starts_with("net ") && (c.a[0], c.a[1]) != (c.b[0], c.b[1]))
            .map(|(c, _)| ((nm(c.a[0]), nm(c.a[1])), (nm(c.b[0]), nm(c.b[1]))))
            .collect(),
    )
}

/// Measure one Under on the board.
pub fn measure(design: &Design, j: &Judge, k: &KicadBoard, loops: &crate::loops::Loops<'_>, reference: &str, body: &ReqBody) -> Measured {
    let ReqBody::Under { nets, routes, layers, body: outline, region: own } = body else { return Measured::default() };
    let mut out = Measured::default();
    let Some(pts) = outline.as_ref().or(own.as_ref()) else { return out };
    let Some(region) = on_board(k, reference, pts) else {
        out.missing.push(format!("{reference} is not on {}", k.file));
        return out;
    };
    // The body is the part less its own pads, on each layer the pads it has there; a region of its own is the region
    // whole.
    let own: Vec<(u64, Shape)> = if outline.is_some() {
        j.scene
            .items
            .iter()
            .flatten()
            .filter(|it| matches!(it.what, What::Pad(p) if j.scene.board.pads[p].reference == reference))
            .flat_map(|it| it.copper.iter().map(move |s| (it.layers, s.clone())))
            .collect()
    } else {
        Vec::new()
    };
    let holes_on = |layer: &str| -> Vec<Shape> {
        match j.numbers.copper.iter().position(|c| c == layer) {
            Some(l) => own.iter().filter(|(on, _)| on & (1 << l) != 0).map(|(_, s)| s.clone()).collect(),
            None => Vec::new(),
        }
    };
    let holes: Vec<Shape> = own.iter().map(|(_, s)| s.clone()).collect();
    let on_layer = |l: &str| layers.as_ref().is_none_or(|ls| ls.iter().any(|x| x == l));
    let nets: Option<&Vec<String>> = nets.as_ref();
    // No nets= is every net, and copper on none with them.
    let named = |n: &Option<String>| match (n.as_deref().filter(|s| !s.is_empty()), &nets) {
        (_, None) => true,
        (None, Some(_)) => false,
        (Some(x), Some(ns)) => ns.iter().any(|y| y == x),
    };
    let net_name = |n: &Option<String>| n.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| NO_NET.to_string());
    let mut by: std::collections::BTreeMap<(String, String), f64> = std::collections::BTreeMap::new();
    for t in k.tracks.iter().filter(|t| named(&t.net) && on_layer(&t.layer)) {
        let pts = match t.mid {
            Some(m) => pcbc_geom::arc::chords(t.start, m, t.end).pts,
            None => vec![t.start, t.end],
        };
        let holes = holes_on(&t.layer);
        let len: f64 = pts.windows(2).map(|w| length_inside(w[0], w[1], &region, &holes)).sum();
        if len > 0.0 {
            *by.entry((net_name(&t.net), t.layer.clone())).or_default() += len;
        }
    }
    out.tracks = by.into_iter().map(|((n, l), v)| (n, l, v)).collect();
    // A via's barrel runs through every layer: it is under the body unless the part's own pad copper holds the whole
    // hole (the 64-gon about it, a superset of its disc).
    for v in k.vias.iter().filter(|v| named(&v.net)) {
        let r = (v.drill + 1) / 2;
        let barrel = Shape::point(v.at, r);
        let mut rim = (0..64).map(|i| {
            let a = i as f64 * std::f64::consts::TAU / 64.0;
            let r = r as f64 / (std::f64::consts::PI / 64.0).cos();
            ((v.at.0 as f64 + r * a.cos()).round() as Nm, (v.at.1 as f64 + r * a.sin()).round() as Nm)
        });
        let in_pad = rim.all(|p| holes.iter().any(|h| h.contains(p)));
        if region.touches(&barrel) && !in_pad {
            out.vias.push(format!("via at ({}, {}) on {}", mm(v.at.0), mm(v.at.1), net_name(&v.net)));
        }
    }
    for z in k.zones.iter().filter(|z| z.rule_area.is_none() && named(&z.net)) {
        for i in z.fills.iter().filter(|i| on_layer(&i.layer)) {
            let island = Polygon::new(vec![i.pts.clone()]);
            let holes = holes_on(&i.layer);
            if regions_meet(&island, &region, &holes) {
                out.fills.push((net_name(&z.net), i.layer.clone(), area_inside(&region, &island, &holes)));
            }
        }
    }
    // The pads of other parts and the copper drawings: their copper sharing area with the region on a named layer.
    for (id, it) in j.scene.items.iter().enumerate().filter_map(|(i, x)| Some((i, x.as_ref()?))) {
        let other = match it.what {
            What::Pad(p) => j.scene.board.pads[p].reference != reference,
            What::Drawing(_) => true,
            _ => false,
        };
        if !other || !named(&it.net) {
            continue;
        }
        // Another part's copper cannot lie in this part's own pads (that would be a short), so the holes do not bear on
        // a pad; a drawing's area is met outside them.
        let meets = it.copper.iter().any(|c| region.gap_cmp(c, 0) == std::cmp::Ordering::Less) || it.area.as_ref().is_some_and(|a| regions_meet(a, &region, &holes));
        if !meets {
            continue;
        }
        for layer in j.numbers.copper.iter().enumerate().filter(|(l, name)| it.on(*l) && on_layer(name)).map(|(_, name)| name) {
            out.copper.push((j.scene.name(id), net_name(&it.net), layer.clone()));
        }
    }
    for route in routes {
        let key = route.iter().map(ToString::to_string).collect::<Vec<_>>().join(">");
        match route_lines(design, loops, route) {
            Some(lines) => out.routes.push((key, lines.iter().map(|(a, b)| length_inside(*a, *b, &region, &holes)).sum())),
            None => out.missing.push(format!("the route {key} does not close on {}", k.file)),
        }
    }
    out
}

/// How the evidence names copper on no net.
const NO_NET: &str = "no net";

/// The cell of the fill-area evidence, nm: evidence only (whether a fill meets the region is exact), so a cell five
/// times the width raster's keeps an antenna-sized region to a few ten thousand cells.
const AREA_CELL: Nm = 50_000;

/// The area of the island inside the region and outside the holes, on the 0.05 mm raster (evidence only).
fn area_inside(region: &Polygon, island: &Polygon, holes: &[Shape]) -> f64 {
    let b = region.bbox();
    let cell = AREA_CELL;
    let mut n = 0u64;
    let mut y = b.y0 + cell / 2;
    while y < b.y1 {
        let mut x = b.x0 + cell / 2;
        while x < b.x1 {
            let p = (x, y);
            if region.contains(p) && island.contains(p) && !holes.iter().any(|h| h.contains(p)) {
                n += 1;
            }
            x += cell;
        }
        y += cell;
    }
    n as f64 * (mm(cell) * mm(cell))
}

/// The name of the rule area that carries an `Under` region into KiCad's DRC.
pub fn area_name(reference: &str) -> String {
    format!("pcbc Under {reference}")
}

/// An `Under` KiCad can hold as a rule area: a region of the part's own (`region=`), every net (no `nets=`), and no
/// route (a keep-out area keeps every net's copper out, and judges no Loop). The reference and the region.
pub fn as_area(r: &pcbc_model::Requirement) -> Option<(&str, &[(f64, f64)])> {
    match (&r.subject, &r.body) {
        (Subject::Part { reference }, ReqBody::Under { nets: None, routes, region: Some(region), body: None, .. }) if routes.is_empty() => {
            Some((reference.as_str(), region.as_slice()))
        }
        _ => None,
    }
}

/// One `Under` region's rule area on the board: KiCad checks the region only when the area is there, at the part's
/// pose, keeping tracks, vias, pads and copper pour out on every layer the region holds on.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub req: String,
    pub reference: String,
    /// The region's corners on the board, mm, as the part stands; None when the part is not on the board.
    pub corners: Option<Vec<(f64, f64)>>,
    /// The copper layers the area must cover.
    pub layers: Vec<String>,
    /// Why the area does not hold the region: None when it does.
    pub off: Option<String>,
}

/// The farthest any corner of one list stands from the nearest corner of the other, both ways, mm (what the fact says
/// of an area that is not the region).
fn corner_distance(a: &[(Nm, Nm)], b: &[(Nm, Nm)]) -> f64 {
    let one_way = |p: &[(Nm, Nm)], q: &[(Nm, Nm)]| {
        p.iter().map(|&(x, y)| q.iter().map(|&(u, v)| mm(x - u).hypot(mm(y - v))).fold(f64::INFINITY, f64::min)).fold(0.0, f64::max)
    };
    one_way(a, b).max(one_way(b, a))
}

/// The same corners, whatever the corner a ring starts at and whichever way it runs.
fn same_corners(a: &[(Nm, Nm)], b: &[(Nm, Nm)]) -> bool {
    let sorted = |v: &[(Nm, Nm)]| {
        let mut v = v.to_vec();
        v.sort_unstable();
        v
    };
    sorted(a) == sorted(b)
}

/// Every `Under` KiCad can hold as a rule area, and whether the board's area named for it holds it.
pub fn areas(design: &Design, k: &KicadBoard) -> Vec<Area> {
    let mut out = Vec::new();
    for r in &design.spec {
        let Some((reference, region)) = as_area(r) else { continue };
        let ReqBody::Under { layers, .. } = &r.body else { continue };
        let layers: Vec<String> = layers.clone().unwrap_or_else(|| k.copper.clone());
        let name = area_name(reference);
        let Some(expected) = board_corners(k, reference, region) else {
            out.push(Area { req: r.id.clone(), reference: reference.into(), corners: None, layers, off: Some(format!("{reference} is not on {}", k.file)) });
            continue;
        };
        let found: Vec<&pcbc_kicad::pcb::KZone> = k.zones.iter().filter(|z| z.rule_area.is_some() && z.name.as_deref() == Some(name.as_str())).collect();
        let off = match found.as_slice() {
            [] => Some(format!("{} has no rule area named {name:?}", k.file)),
            [z] => {
                let ra = z.rule_area.as_ref().expect("a rule area");
                let drawn: Vec<(Nm, Nm)> = z.outline.first().cloned().unwrap_or_default();
                let on = k.copper_of(&z.layers);
                let missing: Vec<&String> = layers.iter().filter(|l| !on.contains(l)).collect();
                let keeps: Vec<&str> = [("tracks", ra.tracks), ("vias", ra.vias), ("pads", ra.pads), ("copperpour", ra.copperpour)]
                    .into_iter()
                    .filter(|(_, k)| !k)
                    .map(|(w, _)| w)
                    .collect();
                if z.outline.len() != 1 || !same_corners(&drawn, &expected) {
                    Some(format!(
                        "the rule area {name:?} is not the region at {reference}'s pose: {} corners drawn against the region's {}, the farthest {:.6} mm off (KiCad holds the region only when the area's corners are its corners, on KiCad's integer nanometres)",
                        drawn.len(),
                        expected.len(),
                        corner_distance(&drawn, &expected)
                    ))
                } else if !missing.is_empty() {
                    Some(format!("the rule area {name:?} is not on {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")))
                } else if !keeps.is_empty() {
                    Some(format!("the rule area {name:?} does not keep out {}", keeps.join(", ")))
                } else {
                    None
                }
            }
            many => Some(format!("{} has {} rule areas named {name:?}", k.file, many.len())),
        };
        out.push(Area { req: r.id.clone(), reference: reference.into(), corners: Some(expected.iter().map(|&(x, y)| (mm(x), mm(y))).collect()), layers, off });
    }
    out
}

/// `under.area` (W) for each region KiCad does not hold: the rule area to draw, its corners in board millimetres.
pub fn area_facts(areas: &[Area]) -> Vec<pcbc_model::Fact> {
    areas
        .iter()
        .filter_map(|a| {
            let why = a.off.as_ref()?;
            let corners = a.corners.as_ref()?;
            let pts: Vec<String> = corners.iter().map(|(x, y)| format!("({x}, {y})")).collect();
            Some(
                pcbc_model::Fact::warning(
                    "under.area",
                    format!(
                        "{}: {why}, so KiCad's DRC does not check the region; draw a rule area named {:?} keeping out tracks, vias, pads and copper pour on {}, at the corners {} mm",
                        a.req,
                        area_name(&a.reference),
                        a.layers.join(", "),
                        pts.join(", ")
                    ),
                )
                .req(&a.req)
                .items([area_name(&a.reference)]),
            )
        })
        .collect()
}

/// The F.Fab cross-check: the body= box against the footprint's F.Fab body box (footprint frame), each side within
/// `BODY_CHECK_MM`. None when they agree; the words of the difference otherwise.
pub fn body_check(design: &Design, reference: &str, body: &[(f64, f64)]) -> Option<String> {
    let part = design.instances.iter().find(|i| i.reference == reference).and_then(|i| design.library.iter().find(|p| p.key == i.part))?;
    let (x0, y0, x1, y1) = body.iter().fold((f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)));
    let name = part.footprint.as_ref().map_or_else(|| "its footprint".to_string(), |f| f.name.clone());
    match part.footprint.as_ref().and_then(|f| f.body) {
        None => Some(format!("{reference}'s footprint {name} draws no F.Fab body to check body= ({x0}, {y0}, {x1}, {y1}) against")),
        Some(f) => {
            let worst = [(x0 - f.0).abs(), (y0 - f.1).abs(), (x1 - f.2).abs(), (y1 - f.3).abs()].into_iter().fold(0.0, f64::max);
            (worst > BODY_CHECK_MM + 1e-9).then(|| {
                format!("{reference}'s body= box ({x0}, {y0}, {x1}, {y1}) and its footprint {name}'s F.Fab box ({}, {}, {}, {}) differ by {worst:.3} mm on a side, over {BODY_CHECK_MM} mm", f.0, f.1, f.2, f.3)
            })
        }
    }
}
