//! What "readable" means for a sheet, as numbers (docs/schematic-layout.md §2.6), computed again from the written
//! primitives and the symbols' library geometry, not from the layout's own bookkeeping: the layout may not grade
//! itself. With KiCad's SVG of the sheet (`with_svg`), every text box is the one KiCad drew.
//!
//! **Hard** (each must be 0; each is a fact): body overlaps; text collisions (a label, power symbol, Reference or
//! Value over anything by at least 0.6 mm²); wires through text (a wire of another net through a text or a power
//! symbol); parts off the paper; region frames (two overlapping, or a body inside a region it is not a member of);
//! wires over pins (a wire crossing, along or ending on a pin's line anywhere but its electrical end); wire overlaps
//! (two wires on one stretch, or a junction where fewer than three ways meet). Two more are the generator's
//! invariants, counted with the hard numbers: wires crossing, wires through a symbol's graphics, and wires that are
//! neither horizontal nor vertical.
//!
//! **Soft** (reported): labels, the longest distance between two labels of one net, power symbols, power symbols
//! not upright, crowded texts, symbols whose library draws their own pin texts over one another, ambiguous names, the smallest gap between bodies and the pairs closer than 2.54 mm, the
//! extent, the fill, and the wire length.

use crate::bins::{diameter, Bins, Meets};
use crate::font::{self, HJust};
use crate::geom::{gap, near, overlap_area, overlaps, rect, Orient, Pt, Rect, Seg};
use crate::layout::power_boxes;
use crate::net::Board;
use crate::pack::{title_block, BORDER};
use pcbc_model::prim::{Prim, SheetSymbol};
use pcbc_model::sch::{Mirror, Paper, Side};
use serde::Serialize;
use std::collections::BTreeMap;

pub const COLLIDE_MM2: f64 = 0.6;
const CROWD_MM: f64 = 0.25;
/// Two bodies closer than this are a tight pair (two grid steps).
const TIGHT_MM: f64 = 2.54;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum TKind {
    Ref,
    Value,
    Label,
    Power,
    PinText,
    Title,
}

#[derive(Clone, Debug)]
struct TextItem {
    s: String,
    kind: TKind,
    owner: String,
    net: Option<String>,
    rect: Rect,
    graphic: Option<Rect>,
}

#[derive(Clone, Debug)]
struct Body {
    key: String,
    graphics: Rect,
    pins: Vec<(Seg, Option<String>)>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Readability {
    pub body_overlaps: usize,
    pub text_collisions: usize,
    pub wire_through_text: usize,
    pub parts_off_paper: usize,
    pub region_frames: usize,
    pub wire_over_pin: usize,
    pub wire_overlaps: usize,
    pub wire_crossings: usize,
    pub wire_through_symbol: usize,
    /// Wires that are not horizontal or vertical: the layout draws none (an invariant, counted with the hard ones).
    pub wire_diagonal: usize,
    pub hard: usize,
    pub labels: usize,
    pub label_partner_mm: f64,
    pub power_symbols: usize,
    pub power_flags: usize,
    pub upside_down_power: usize,
    pub text_crowding: usize,
    /// Symbols whose own pin numbers and names, as their library draws them, overlap one another (the layout cannot
    /// move them: the library symbol is the part's input). Each is named in `symbol_texts`.
    pub symbol_text_overlaps: usize,
    pub symbol_texts: Vec<String>,
    pub ambiguous_names: usize,
    pub min_gap_mm: Option<f64>,
    pub tight_pairs: usize,
    pub extent_mm: (f64, f64),
    pub fill_pct: f64,
    pub wire_mm: f64,
    pub paper: String,
    /// Where the text boxes came from: `model` (pcbc's font model) or `kicad-svg`.
    pub text_source: String,
    /// The findings behind the hard numbers, one sentence each.
    pub detail: Vec<String>,
}

impl Readability {
    pub fn line(&self) -> String {
        format!(
            "hard {} {} {} {} {} {} {} | invariants {} {} {} | labels {}, partner {:.1} mm, power symbols {}, extent {:.1} x {:.1} mm, paper {}",
            self.body_overlaps,
            self.text_collisions,
            self.wire_through_text,
            self.parts_off_paper,
            self.region_frames,
            self.wire_over_pin,
            self.wire_overlaps,
            self.wire_crossings,
            self.wire_through_symbol,
            self.wire_diagonal,
            self.labels,
            self.label_partner_mm,
            self.power_symbols,
            self.extent_mm.0,
            self.extent_mm.1,
            self.paper
        )
    }
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn orient_of(s: &SheetSymbol) -> Orient {
    Orient::new(s.angle.round() as u32, Mirror::parse(&s.mirror))
}

/// A field's drawn box from its written angle and justification.
fn field_rect(f: &pcbc_model::prim::SheetField, o: Orient) -> Rect {
    let vis = ((f.angle.round() as u32) + o.rot) % 180;
    let vertical = vis == 90;
    let written = if f.justify.iter().any(|j| j == "left") {
        HJust::Left
    } else if f.justify.iter().any(|j| j == "right") {
        HJust::Right
    } else {
        HJust::Center
    };
    let seen = crate::emit::file_just(written, vertical, o.rot, o.mirror);
    font::field_box(&f.value, f.at, seen, vertical)
}

struct Scene {
    bodies: Vec<Body>,
    texts: Vec<TextItem>,
    wires: Vec<(Seg, String)>,
    junctions: Vec<Pt>,
    power_pts: Vec<Pt>,
    regions: Vec<(String, Rect, Vec<String>)>,
    upside: usize,
    flags: usize,
}

fn scene(board: &Board, prims: &[Prim], members: &BTreeMap<String, Vec<String>>) -> Scene {
    let by_id: BTreeMap<String, usize> = board.libs.iter().enumerate().map(|(i, l)| (l.lib_id(), i)).collect();
    let mut sc = Scene {
        bodies: Vec::new(),
        texts: Vec::new(),
        wires: Vec::new(),
        junctions: Vec::new(),
        power_pts: Vec::new(),
        regions: Vec::new(),
        upside: 0,
        flags: 0,
    };
    // Wire nets: from the labels, power symbols and pins the layout bound them to are not in the file; the score
    // reads a wire's net through what touches its group.
    let mut raw_wires: Vec<Seg> = Vec::new();
    let mut points: Vec<(Pt, String)> = Vec::new();
    let mut titles: Vec<(Pt, String)> = Vec::new();
    for p in prims {
        match p {
            Prim::Wire(w) => raw_wires.push(Seg::new(w.a, w.b)),
            Prim::Junction(j) => sc.junctions.push(j.at),
            Prim::Label(l) => {
                let runs = match l.angle.round() as i64 {
                    90 => Side::Top,
                    180 => Side::Left,
                    270 => Side::Bottom,
                    _ => Side::Right,
                };
                sc.texts.push(TextItem {
                    s: l.text.clone(),
                    kind: TKind::Label,
                    owner: format!("label {} at ({:.2}, {:.2})", l.text, l.at.0, l.at.1),
                    net: Some(l.text.clone()),
                    rect: font::label_box(&l.text, l.at, runs),
                    graphic: None,
                });
                points.push((l.at, l.text.clone()));
            }
            Prim::Rect(r) => {
                sc.regions.push((String::new(), rect(r.start.0, r.start.1, r.end.0, r.end.1), Vec::new()));
            }
            Prim::Text(t) => {
                let w = font::width(&t.text) * t.size / font::SIZE;
                let h = t.size * 1.25;
                sc.texts.push(TextItem {
                    s: t.text.clone(),
                    kind: TKind::Title,
                    owner: format!("title {}", t.text),
                    net: None,
                    rect: rect(t.at.0, t.at.1 - 0.2, t.at.0 + w, t.at.1 + h),
                    graphic: None,
                });
                titles.push((t.at, t.text.clone()));
            }
            Prim::NoConnect(_) => {}
            Prim::Symbol(s) => {
                let Some(&li) = by_id.get(&s.lib_id) else { continue };
                let lib = &board.libs[li];
                let o = orient_of(s);
                let value = s.fields.iter().find(|f| f.name == "Value").map(|f| f.value.clone()).unwrap_or_default();
                if lib.def.power {
                    let flag = li == board.flag_lib;
                    let ground = li == board.ground_lib;
                    // Where it points from its rotation.
                    let rot = s.angle.round() as u32 % 360;
                    let points_to = [Side::Top, Side::Bottom, Side::Left, Side::Right]
                        .into_iter()
                        .find(|&x| crate::layout::power_rotate(x, ground) == rot)
                        .unwrap_or(Side::Top);
                    let (g, _, _) = power_boxes(s.at, points_to, &value, ground, flag);
                    let vf = s.fields.iter().find(|f| f.name == "Value");
                    let text = vf.map(|f| font::field_box(&f.value, f.at, HJust::Center, false)).unwrap_or(g);
                    if flag {
                        sc.flags += 1;
                    } else if rot != 0 {
                        sc.upside += 1;
                    }
                    sc.texts.push(TextItem {
                        s: value.clone(),
                        kind: TKind::Power,
                        owner: format!("{} symbol at ({:.2}, {:.2})", value, s.at.0, s.at.1),
                        net: if flag { None } else { Some(value.clone()) },
                        rect: text,
                        graphic: Some(g),
                    });
                    sc.power_pts.push(s.at);
                    if !flag {
                        points.push((s.at, value.clone()));
                    }
                    continue;
                }
                let reference =
                    s.fields.iter().find(|f| f.name == "Reference").map(|f| f.value.clone()).unwrap_or_default();
                let key = if board.units_of.get(&reference).is_some_and(|u| u.len() > 1) {
                    format!("{reference}:{}", pcbc_model::symbol::unit_letter(s.unit))
                } else {
                    reference.clone()
                };
                let Some(si) = board.sym(&key) else { continue };
                let sym = &board.syms[si];
                let g = crate::layout::graphics(sym, s.at, o);
                let mut pins = Vec::new();
                for i in 0..sym.pins.len() {
                    let pg = crate::layout::pin_geo(sym, i, s.at, o);
                    let net = sym.pins[i].net.map(|n| board.net(n).name.clone());
                    if let Some(n) = &net {
                        points.push((pg.end, n.clone()));
                    }
                    pins.push((pg.line, net));
                }
                let shown = sym.shown();
                for f in &s.fields {
                    if f.hide || !(f.name == "Reference" || f.name == "Value") {
                        continue;
                    }
                    let mut f2 = f.clone();
                    if f.name == "Reference" {
                        f2.value = shown.clone();
                    }
                    sc.texts.push(TextItem {
                        s: f2.value.clone(),
                        kind: if f.name == "Reference" { TKind::Ref } else { TKind::Value },
                        owner: key.clone(),
                        net: None,
                        rect: field_rect(&f2, o),
                        graphic: None,
                    });
                }
                for t in crate::layout::pin_texts(board, sym, s.at, o) {
                    sc.texts.push(TextItem {
                        s: String::new(),
                        kind: TKind::PinText,
                        owner: key.clone(),
                        net: None,
                        rect: t,
                        graphic: None,
                    });
                }
                sc.bodies.push(Body { key, graphics: g, pins });
            }
        }
    }
    // Each wire's net: the net of a point on its connected wire group.
    let n = raw_wires.len();
    let mut group: Vec<usize> = (0..n).collect();
    fn find(g: &mut [usize], i: usize) -> usize {
        let mut r = i;
        while g[r] != r {
            r = g[r];
        }
        g[i] = r;
        r
    }
    // Wires meet where one's end touches the other: compare only wires that share a grid cell.
    let mut cells: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (i, w) in raw_wires.iter().enumerate() {
        let r = w.bounds();
        for cx in ((r.x0 / 5.08).floor() as i64)..=((r.x1 / 5.08).floor() as i64) {
            for cy in ((r.y0 / 5.08).floor() as i64)..=((r.y1 / 5.08).floor() as i64) {
                cells.entry((cx, cy)).or_default().push(i);
            }
        }
    }
    for ids in cells.values() {
        for (k, &i) in ids.iter().enumerate() {
            for &j in &ids[k + 1..] {
                let (a, b) = (raw_wires[i], raw_wires[j]);
                if a.touches(b.a) || a.touches(b.b) || b.touches(a.a) || b.touches(a.b) {
                    let (ri, rj) = (find(&mut group, i), find(&mut group, j));
                    group[rj] = ri;
                }
            }
        }
    }
    let mut net_of: BTreeMap<usize, String> = BTreeMap::new();
    let point_bins = Bins::of(points.iter().map(|(p, _)| rect(p.0, p.1, p.0, p.1)));
    for (i, w) in raw_wires.iter().enumerate() {
        let r = find(&mut group, i);
        if net_of.contains_key(&r) {
            continue;
        }
        if let Some(k) = point_bins.near(&w.bounds()).into_iter().find(|&k| w.touches(points[k].0)) {
            net_of.insert(r, points[k].1.clone());
        }
    }
    for (i, w) in raw_wires.iter().enumerate() {
        let r = find(&mut group, i);
        sc.wires.push((*w, net_of.get(&r).cloned().unwrap_or_else(|| format!("?{r}"))));
    }
    // Each region's title stands just inside its frame's top-left corner.
    let title_bins = Bins::of(titles.iter().map(|(p, _)| rect(p.0, p.1, p.0, p.1)));
    for (name, r, refs) in sc.regions.iter_mut() {
        let corner = (r.x0 + 1.27, r.y0 + 1.27);
        let probe = rect(corner.0 - 0.01, corner.1 - 0.01, corner.0 + 0.01, corner.1 + 0.01);
        if let Some(k) = title_bins.near(&probe).into_iter().find(|&k| {
            let p = titles[k].0;
            (p.0 - corner.0).abs() < 0.01 && (p.1 - corner.1).abs() < 0.01
        }) {
            *name = titles[k].1.clone();
        }
        if let Some(m) = members.get(name.as_str()) {
            *refs = m.clone();
        }
    }
    sc
}

/// KiCad's own text boxes, from its SVG export: every `<text>` it writes over a stroked text (its anchor, length,
/// size and rotation), as (string, box).
pub fn svg_texts(svg: &str) -> Vec<(String, Rect)> {
    let mut out = Vec::new();
    let mut rest = svg;
    let mut pending_rot: Option<(f64, f64, f64)> = None;
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        let end = rest.find('>').map_or(rest.len(), |e| e + 1);
        let tag = &rest[..end];
        if tag.starts_with("<g") && tag.contains("rotate(") {
            let inner = &tag[tag.find("rotate(").unwrap_or(0) + 7..];
            let nums: Vec<f64> = inner.split([')', ' ', ',']).take(3).filter_map(|s| s.parse().ok()).collect();
            if nums.len() == 3 {
                pending_rot = Some((nums[0], nums[1], nums[2]));
            }
        } else if tag.starts_with("</g") {
            pending_rot = None;
        } else if tag.starts_with("<text") {
            let attr = |name: &str| -> Option<String> {
                let k = format!("{name}=\"");
                let mut from = 0;
                loop {
                    let i = tag[from..].find(&k)? + from;
                    if i > 0 && tag.as_bytes()[i - 1].is_ascii_whitespace() {
                        let s = i + k.len();
                        let e = tag[s..].find('"')? + s;
                        return Some(tag[s..e].to_string());
                    }
                    from = i + 1;
                }
            };
            let close = rest.find("</text>").unwrap_or(end);
            let body = rest.get(end..close).unwrap_or("");
            let s = body
                .replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'");
            let num = |n: &str| attr(n).and_then(|v| v.parse::<f64>().ok());
            if let (Some(x), Some(y), Some(len), Some(fs)) = (num("x"), num("y"), num("textLength"), num("font-size")) {
                let h = fs * 0.75;
                let anchor = attr("text-anchor").unwrap_or_else(|| "start".into());
                let x0 = match anchor.as_str() {
                    "middle" => x - len / 2.0,
                    "end" => x - len,
                    _ => x,
                };
                let mut corners = [(x0, y - h), (x0 + len, y - h), (x0 + len, y + h * 0.05), (x0, y + h * 0.05)];
                if let Some((a, cx, cy)) = pending_rot {
                    let (c, sn) = (a.to_radians().cos(), a.to_radians().sin());
                    for p in corners.iter_mut() {
                        *p = (cx + (p.0 - cx) * c - (p.1 - cy) * sn, cy + (p.0 - cx) * sn + (p.1 - cy) * c);
                    }
                }
                let xs = corners.map(|p| p.0);
                let ys = corners.map(|p| p.1);
                out.push((
                    s.trim().to_string(),
                    rect(
                        xs.iter().cloned().fold(f64::MAX, f64::min),
                        ys.iter().cloned().fold(f64::MAX, f64::min),
                        xs.iter().cloned().fold(f64::MIN, f64::max),
                        ys.iter().cloned().fold(f64::MIN, f64::max),
                    ),
                ));
            }
        }
        rest = &rest[end.min(rest.len())..];
        if end == 0 {
            break;
        }
    }
    out
}

/// Score a sheet. `svg`, when given, is KiCad's drawing of it: each text's box is taken from it.
pub fn score(
    board: &Board,
    prims: &[Prim],
    paper: Paper,
    members: &BTreeMap<String, Vec<String>>,
    svg: Option<&str>,
) -> (Readability, usize) {
    let mut sc = scene(board, prims, members);
    let mut matched = 0;
    if let Some(svg) = svg {
        // Per string, KiCad's boxes and their bins: a text takes the nearest unused box of its string within 8 mm.
        let mut boxes: BTreeMap<String, (Vec<(Rect, bool)>, Bins)> = BTreeMap::new();
        for (s, r) in svg_texts(svg) {
            let e = boxes.entry(s).or_default();
            e.1.insert(e.0.len(), &r);
            e.0.push((r, false));
        }
        for t in sc.texts.iter_mut() {
            if t.kind == TKind::PinText || t.s.is_empty() {
                continue;
            }
            let c = ((t.rect.x0 + t.rect.x1) / 2.0, (t.rect.y0 + t.rect.y1) / 2.0);
            let Some((v, bins)) = boxes.get_mut(&font::drawn(&t.s)) else { continue };
            let best = bins
                .near(&rect(c.0 - 8.0, c.1 - 8.0, c.0 + 8.0, c.1 + 8.0))
                .into_iter()
                .filter(|&i| !v[i].1)
                .map(|i| (i, ((v[i].0.x0 + v[i].0.x1) / 2.0 - c.0).hypot((v[i].0.y0 + v[i].0.y1) / 2.0 - c.1)))
                .filter(|(_, d)| *d <= 8.0)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, _)) = best {
                v[i].1 = true;
                t.rect = v[i].0;
                matched += 1;
            }
        }
    }
    let mut v = Readability {
        paper: paper.word().into(),
        text_source: if svg.is_some() { "kicad-svg".into() } else { "model".into() },
        ..Default::default()
    };
    let b = &sc.bodies;
    let body_bins = Bins::of(b.iter().map(|x| x.graphics));
    // Bodies: overlaps and the pairs closer than 2.54 mm.
    for i in 0..b.len() {
        for j in body_bins.near(&b[i].graphics.grow(TIGHT_MM)) {
            if j <= i {
                continue;
            }
            let ov = overlap_area(&b[i].graphics, &b[j].graphics);
            if ov > 0.0 {
                v.body_overlaps += 1;
                v.detail.push(format!("body_overlaps: {} overlaps {} by {:.2} mm²", b[i].key, b[j].key, ov));
            } else if gap(&b[i].graphics, &b[j].graphics) < TIGHT_MM - 1e-3 {
                v.tight_pairs += 1;
            }
        }
    }
    // The smallest gap between two bodies that do not overlap, exactly: each body against those within a reach that
    // doubles until a gap within it is found (or the reach spans every body).
    let span = b.iter().map(|x| x.graphics).reduce(|a, c| a.union(c)).map_or(0.0, |e| e.width().hypot(e.height()));
    let mut reach = 4.0 * TIGHT_MM;
    v.min_gap_mm = loop {
        let mut best: Option<f64> = None;
        for i in 0..b.len() {
            for j in body_bins.near(&b[i].graphics.grow(reach)) {
                if j > i && overlap_area(&b[i].graphics, &b[j].graphics) <= 0.0 {
                    let g = gap(&b[i].graphics, &b[j].graphics);
                    best = Some(best.map_or(g, |x: f64| x.min(g)));
                }
            }
        }
        match best {
            Some(g) if g <= reach => break Some(g),
            _ if reach >= span => break best,
            _ => reach *= 2.0,
        }
    }
    .map(|g| (g * 1000.0).round() / 1000.0);
    // Texts against everything.
    let t = &sc.texts;
    let reach = |x: &TextItem| x.graphic.map_or(x.rect, |g| x.rect.union(g));
    let text_bins = Bins::of(t.iter().map(reach));
    let mut seen_pairs = std::collections::BTreeSet::new();
    for i in 0..t.len() {
        if !matches!(t[i].kind, TKind::Ref | TKind::Value | TKind::Label | TKind::Power) {
            continue;
        }
        let mine = [Some(t[i].rect), t[i].graphic];
        for j in text_bins.near(&reach(&t[i]).grow(CROWD_MM)) {
            if i == j || (j < i && matches!(t[j].kind, TKind::Ref | TKind::Value | TKind::Label | TKind::Power)) {
                continue;
            }
            if t[i].owner == t[j].owner
                && matches!((&t[i].kind, &t[j].kind), (TKind::Ref, TKind::Value) | (TKind::Value, TKind::Ref))
            {
                continue;
            }
            if t[i].owner == t[j].owner && t[j].kind == TKind::PinText {
                continue;
            }
            let theirs = [Some(t[j].rect), t[j].graphic];
            let ov = mine
                .iter()
                .flatten()
                .flat_map(|a| theirs.iter().flatten().map(move |b| overlap_area(a, b)))
                .fold(0.0, f64::max);
            if ov >= COLLIDE_MM2 {
                let key = (t[i].owner.clone().min(t[j].owner.clone()), t[i].owner.clone().max(t[j].owner.clone()));
                if seen_pairs.insert(key) {
                    v.text_collisions += 1;
                    v.detail.push(format!(
                        "text_collisions: {} {:?} overlaps {} {:?} by {:.2} mm²",
                        t[i].owner, t[i].kind, t[j].owner, t[j].kind, ov
                    ));
                }
            } else if t[j].kind != TKind::Title {
                let g = mine
                    .iter()
                    .flatten()
                    .flat_map(|a| theirs.iter().flatten().map(move |b| gap(a, b)))
                    .fold(f64::MAX, f64::min);
                if g < CROWD_MM
                    && matches!(t[j].kind, TKind::Ref | TKind::Value | TKind::Label | TKind::Power | TKind::PinText)
                {
                    v.text_crowding += 1;
                }
            }
        }
        for k in body_bins.near(&reach(&t[i])) {
            let (k, r) = (&b[k].key, &b[k].graphics);
            if k == &t[i].owner {
                continue;
            }
            let ov = mine.iter().flatten().map(|a| overlap_area(a, r)).fold(0.0, f64::max);
            if ov >= COLLIDE_MM2 {
                v.text_collisions += 1;
                v.detail.push(format!(
                    "text_collisions: {} {:?} overlaps symbol {k} by {:.2} mm²",
                    t[i].owner, t[i].kind, ov
                ));
            }
        }
    }
    // A symbol's own pin texts over one another: its library's drawing, counted once per symbol.
    let mut own_text: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for i in 0..t.len() {
        if t[i].kind != TKind::PinText || own_text.contains(&t[i].owner) {
            continue;
        }
        if text_bins.near(&t[i].rect).into_iter().any(|j| {
            j != i
                && t[j].kind == TKind::PinText
                && t[j].owner == t[i].owner
                && overlap_area(&t[i].rect, &t[j].rect) >= COLLIDE_MM2
        }) {
            own_text.insert(t[i].owner.clone());
        }
    }
    v.symbol_text_overlaps = own_text.len();
    v.symbol_texts = own_text.into_iter().collect();
    // Wires.
    let w = &sc.wires;
    // A body's reach: its graphics and its pins' lines.
    let body_reach = Bins::of(b.iter().map(|x| x.pins.iter().fold(x.graphics, |r, (l, _)| r.union(l.bounds()))));
    for (seg, net) in w {
        let pad = seg.padded(0.25);
        for x in text_bins.near(&pad).into_iter().map(|k| &t[k]) {
            if x.net.as_deref() == Some(net.as_str()) || x.kind == TKind::Title {
                continue;
            }
            let hit_text = overlap_area(&pad, &x.rect) > COLLIDE_MM2 && seg.through(&x.rect.grow(0.0));
            let hit_graphic = x.graphic.is_some_and(|g| seg.through(&g));
            if hit_text || hit_graphic {
                v.wire_through_text += 1;
                v.detail.push(format!(
                    "wire_through_text: wire {net} ({:.2}, {:.2})-({:.2}, {:.2}) runs through {} {:?}",
                    seg.a.0, seg.a.1, seg.b.0, seg.b.1, x.owner, x.kind
                ));
            }
        }
        for body in body_reach.near(&pad).into_iter().map(|k| &b[k]) {
            if seg.through(&body.graphics) {
                v.wire_through_symbol += 1;
                v.detail.push(format!("wire_through_symbol: wire {net} runs through {}", body.key));
            }
            for (line, _) in &body.pins {
                if over_pin_line(seg, line) {
                    v.wire_over_pin += 1;
                    v.detail.push(format!("wire_over_pin: wire {net} ({:.2}, {:.2})-({:.2}, {:.2}) runs over {}'s pin line at ({:.2}, {:.2})", seg.a.0, seg.a.1, seg.b.0, seg.b.1, body.key, line.a.0, line.a.1));
                }
            }
        }
    }
    for (seg, net) in w {
        if !seg.horizontal() && !seg.vertical() {
            v.wire_diagonal += 1;
            v.detail.push(format!(
                "wire_diagonal: wire {net} ({:.2}, {:.2})-({:.2}, {:.2}) is neither horizontal nor vertical",
                seg.a.0, seg.a.1, seg.b.0, seg.b.1
            ));
        }
    }
    let wire_bins = Bins::of(w.iter().map(|(s, _)| s.bounds()));
    for i in 0..w.len() {
        for j in wire_bins.near(&w[i].0.bounds()) {
            if j <= i {
                continue;
            }
            if w[i].0.crosses(&w[j].0) {
                v.wire_crossings += 1;
                v.detail.push(format!("wire_crossings: wire {} crosses wire {}", w[i].1, w[j].1));
            }
            if w[i].0.collinear_overlap(&w[j].0) {
                v.wire_overlaps += 1;
                v.detail.push(format!("wire_overlaps: wire {} runs along wire {}", w[i].1, w[j].1));
            }
        }
    }
    // A junction where fewer than three ways meet.
    let pin_ends: Vec<Pt> =
        b.iter().flat_map(|x| x.pins.iter().filter(|(_, n)| n.is_some()).map(|(l, _)| l.a)).collect();
    let wire_nets: Vec<(Seg, u32)> = w.iter().map(|(s, _)| (*s, 0)).collect();
    let meets = Meets::new(&wire_nets, &pin_ends, &sc.power_pts);
    for j in &sc.junctions {
        let ways = meets.ways(*j);
        if ways < 3 {
            v.wire_overlaps += 1;
            v.detail.push(format!("wire_overlaps: a junction at ({:.2}, {:.2}) where {ways} ways meet", j.0, j.1));
        }
    }
    // Paper.
    let (pw, ph) = paper.size();
    let tb = title_block(paper);
    for body in b {
        let g = body.graphics;
        if g.x0 < BORDER || g.y0 < BORDER || g.x1 > pw - BORDER || g.y1 > ph - BORDER || overlaps(&g, &tb) {
            v.parts_off_paper += 1;
            v.detail.push(format!(
                "parts_off_paper: {} lies outside the {} sheet's border or on its title block",
                body.key,
                paper.word()
            ));
        }
    }
    // Region frames.
    let r = &sc.regions;
    let region_bins = Bins::of(r.iter().map(|x| x.1));
    for i in 0..r.len() {
        for j in region_bins.near(&r[i].1) {
            if j <= i {
                continue;
            }
            if overlap_area(&r[i].1, &r[j].1) > 0.0 {
                v.region_frames += 1;
                v.detail.push(format!("region_frames: region {} overlaps region {}", r[i].0, r[j].0));
            }
        }
        let members: std::collections::BTreeSet<&String> = r[i].2.iter().collect();
        for body in body_bins.near(&r[i].1).into_iter().map(|k| &b[k]) {
            if !members.contains(&body.key) && overlap_area(&r[i].1, &body.graphics) > 0.0 {
                v.region_frames += 1;
                v.detail.push(format!(
                    "region_frames: {} is inside region {} and not one of its members",
                    body.key, r[i].0
                ));
            }
        }
    }
    // Soft numbers.
    let mut labels: BTreeMap<&str, Vec<Pt>> = BTreeMap::new();
    for x in t.iter().filter(|x| x.kind == TKind::Label) {
        labels.entry(x.s.as_str()).or_default().push(((x.rect.x0 + x.rect.x1) / 2.0, (x.rect.y0 + x.rect.y1) / 2.0));
    }
    v.labels = t.iter().filter(|x| x.kind == TKind::Label).count();
    let partner = labels.values().map(|pts| diameter(pts)).fold(0.0, f64::max);
    v.label_partner_mm = r1(partner);
    v.power_symbols = t.iter().filter(|x| x.kind == TKind::Power && x.net.is_some()).count();
    v.power_flags = sc.flags;
    v.upside_down_power = sc.upside;
    // Ambiguous names: a Reference or Value nearer another body than its own.
    let mut amb = std::collections::BTreeSet::new();
    let body_of: BTreeMap<&str, usize> = b.iter().enumerate().map(|(i, x)| (x.key.as_str(), i)).collect();
    for x in t.iter().filter(|x| matches!(x.kind, TKind::Ref | TKind::Value)) {
        let Some(own) = body_of.get(x.owner.as_str()).map(|&i| &b[i]) else { continue };
        let d_own = gap(&x.rect, &own.graphics);
        // Only a body nearer than its own can make a name ambiguous: those within d_own of it.
        let d_other = body_bins
            .near(&x.rect.grow(d_own))
            .into_iter()
            .map(|k| &b[k])
            .filter(|y| y.key != x.owner)
            .map(|y| gap(&x.rect, &y.graphics))
            .fold(f64::MAX, f64::min);
        if d_other + 0.5 < d_own {
            amb.insert(x.owner.clone());
        }
    }
    v.ambiguous_names = amb.len();
    let mut ext: Option<Rect> = None;
    for x in t.iter().filter(|x| x.kind != TKind::Title) {
        ext = Some(ext.map_or(x.rect, |e| e.union(x.rect)));
    }
    for body in b {
        ext = Some(ext.map_or(body.graphics, |e| e.union(body.graphics)));
    }
    for (seg, _) in w {
        ext = Some(ext.map_or(seg.bounds(), |e| e.union(seg.bounds())));
    }
    if let Some(e) = ext {
        v.extent_mm = (r1(e.width()), r1(e.height()));
        let area: f64 = b.iter().map(|x| x.graphics.width() * x.graphics.height()).sum();
        if e.width() * e.height() > 0.0 {
            v.fill_pct = r1(100.0 * area / (e.width() * e.height()));
        }
    }
    v.wire_mm = r1(w.iter().map(|(s, _)| s.len()).sum());
    v.hard = v.body_overlaps
        + v.text_collisions
        + v.wire_through_text
        + v.parts_off_paper
        + v.region_frames
        + v.wire_over_pin
        + v.wire_overlaps
        + v.wire_crossings
        + v.wire_through_symbol
        + v.wire_diagonal;
    (v, matched)
}

/// A wire meets a pin's drawn line anywhere but the pin's electrical end (`line.a`).
pub fn over_pin_line(w: &Seg, line: &Seg) -> bool {
    if line.is_point() {
        return false;
    }
    if w.crosses(line) || w.collinear_overlap(line) {
        return true;
    }
    for p in [w.a, w.b] {
        if line.touches(p) && !near(p, line.a) {
            return true;
        }
    }
    line.interior(w.a) || line.interior(w.b) || (w.interior(line.a))
}
