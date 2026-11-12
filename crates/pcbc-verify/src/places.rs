//! Where on the KiCad board a fact or a measure stands (docs/rust-architecture.md §25.11 `places`): each item a fact
//! names (a pad as `REF.PAD`, a footprint by reference, a track, via, zone, drawing or group by uuid, a judge's
//! `<uuid> leg N` or `fill of zone <uuid> on <layer>`), or the board line a fact is `at`, found on the read board.
//! A name the board does not hold gives no place: a spec fact has none, and its `at` is the requirement's line.

use pcbc_judge::read::Legs;
use pcbc_kicad::pcb::{Geom, KFootprint, KPad, KicadBoard, Side};
use pcbc_model::layout::{mm, Nm};
use pcbc_model::{Fact, Place};
use std::collections::BTreeMap;

/// The board settings a fact may name, found at the board's `(setup …)`.
const SETUP: [&str; 6] = [
    "pad_to_mask_clearance",
    "solder_mask_min_width",
    "pad_to_paste_clearance",
    "pad_to_paste_clearance_ratio",
    "allow_soldermask_bridges_in_footprints",
    "tenting",
];

/// Where a footprint stands on the board.
pub fn footprint(k: &KicadBoard, f: &KFootprint) -> Place {
    Place {
        file: k.file.clone(),
        item: format!("Footprint {}", f.reference),
        uuid: f.uuid.clone(),
        layer: Some(match f.side {
            Side::Front => "F.Cu".into(),
            Side::Back => "B.Cu".into(),
        }),
        at_mm: Some(at(f.at)),
        line: Some(f.loc.line as usize),
    }
}

/// Where a pad stands on the board.
pub fn pad(k: &KicadBoard, f: &KFootprint, p: &KPad) -> Place {
    Place {
        file: k.file.clone(),
        item: format!("Footprint {} pad {}", f.reference, p.geom.number),
        uuid: p.uuid.clone(),
        layer: k.copper_of(&p.geom.layers).into_iter().next(),
        at_mm: Some(at(p.board_at)),
        line: Some(p.loc.line as usize),
    }
}

fn at(p: (Nm, Nm)) -> (f64, f64) {
    (mm(p.0), mm(p.1))
}

fn mid(a: (Nm, Nm), b: (Nm, Nm)) -> (Nm, Nm) {
    ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
}

/// A drawing's first point: where a reader finds it.
fn first(g: &Geom) -> (Nm, Nm) {
    match g {
        Geom::Line(a, _) | Geom::Rect(a, _) => *a,
        Geom::Circle { center, .. } => *center,
        Geom::Arc { mid, .. } => *mid,
        Geom::Poly(p) => p.first().copied().unwrap_or_default(),
    }
}

/// Every item of a board by the names facts and measures give it.
pub struct Places {
    file: String,
    by_name: BTreeMap<String, Vec<Place>>,
    by_line: BTreeMap<usize, Place>,
    /// Each net's pads as `REF.PAD`, by the board's name and, for KiCad's root-sheet `/NAME`, the spec's.
    by_net: BTreeMap<String, Vec<String>>,
}

impl Places {
    /// The board's items, and each leg the judge names (`<track> leg N`, its track the chain of segments the
    /// normalisation made) as the segment it was cut from (`legs`).
    pub fn new(k: &KicadBoard, legs: &Legs) -> Places {
        let mut by_name: BTreeMap<String, Vec<Place>> = BTreeMap::new();
        let mut add = |name: String, p: Place| by_name.entry(name).or_default().push(p);
        let item = |item: String, uuid: &Option<String>, layer: Option<String>, p: (Nm, Nm), line: u32| Place {
            file: k.file.clone(),
            item,
            uuid: uuid.clone(),
            layer,
            at_mm: Some(at(p)),
            line: Some(line as usize),
        };
        add(k.file.clone(), Place { file: k.file.clone(), item: "Board".into(), uuid: None, layer: None, at_mm: None, line: Some(1) });
        if k.setup.line > 0 {
            for key in SETUP {
                add(key.to_string(), Place { file: k.file.clone(), item: format!("Setup {key}"), uuid: None, layer: None, at_mm: None, line: Some(k.setup.line as usize) });
            }
        }
        for f in &k.footprints {
            let fp = footprint(k, f);
            add(f.reference.clone(), fp.clone());
            if let Some(u) = &f.uuid {
                add(u.clone(), fp);
            }
            for p in &f.pads {
                let pp = pad(k, f, p);
                add(format!("{}.{}", f.reference, p.geom.number), pp.clone());
                if let Some(u) = &p.uuid {
                    add(u.clone(), pp);
                }
            }
            for g in &f.graphics {
                if let Some(u) = &g.uuid {
                    add(u.clone(), item(format!("Footprint {} drawing {u}", f.reference), &g.uuid, Some(g.layer.clone()), f.to_board(first(&g.graphic.geom)), g.loc.line));
                }
            }
        }
        for t in &k.tracks {
            let (kind, p) = match t.mid {
                Some(m) => ("Arc", m),
                None => ("Segment", mid(t.start, t.end)),
            };
            let name = t.uuid.clone().unwrap_or_else(|| format!("track@{}", t.loc.line));
            add(name.clone(), item(format!("{kind} {name}"), &t.uuid, Some(t.layer.clone()), p, t.loc.line));
        }
        for v in &k.vias {
            let name = v.uuid.clone().unwrap_or_else(|| format!("via@{}", v.loc.line));
            add(name.clone(), item(format!("Via {name}"), &v.uuid, Some(v.layers.0.clone()), v.at, v.loc.line));
        }
        for z in &k.zones {
            let name = z.uuid.clone().unwrap_or_else(|| format!("line {}", z.loc.line));
            let what = if z.rule_area.is_some() { "Rule area" } else { "Zone" };
            let label = z.name.clone().or_else(|| z.net.clone()).map_or(String::new(), |n| format!(" {n}"));
            let p = z.outline.first().and_then(|o| o.first()).copied().unwrap_or_default();
            add(name.clone(), item(format!("{what}{label} {name}"), &z.uuid, k.copper_of(&z.layers).into_iter().next(), p, z.loc.line));
        }
        for d in &k.drawings {
            if let Some(u) = &d.uuid {
                add(u.clone(), item(format!("Drawing {u}"), &d.uuid, Some(d.layer.clone()), first(&d.graphic.geom), d.loc.line));
            }
        }
        for g in &k.groups {
            let p = Place { file: k.file.clone(), item: format!("Group {}", g.name), uuid: g.uuid.clone(), layer: None, at_mm: None, line: Some(g.loc.line as usize) };
            add(g.name.clone(), p.clone());
            if let Some(u) = &g.uuid {
                add(u.clone(), p);
            }
        }
        for (segment, pieces) in legs {
            if let Some(p) = by_name.get(segment).and_then(|p| p.first()).cloned() {
                for (track, leg) in pieces {
                    by_name.entry(format!("{track} leg {}", leg + 1)).or_default().push(p.clone());
                }
            }
        }
        let mut by_net: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in &k.footprints {
            for p in &f.pads {
                if let Some(net) = p.net.as_deref().filter(|n| !n.is_empty()) {
                    by_net.entry(net.to_string()).or_default().push(format!("{}.{}", f.reference, p.geom.number));
                }
            }
        }
        let aliases: Vec<(String, Vec<String>)> = by_net
            .iter()
            .filter_map(|(n, pads)| n.strip_prefix('/').filter(|b| !by_net.contains_key(*b)).map(|b| (b.to_string(), pads.clone())))
            .collect();
        by_net.extend(aliases);
        let mut by_line = BTreeMap::new();
        for ps in by_name.values() {
            for p in ps {
                if let Some(l) = p.line {
                    by_line.entry(l).or_insert_with(|| p.clone());
                }
            }
        }
        Places { file: k.file.clone(), by_name, by_line, by_net }
    }

    /// The pads on a net, as `REF.PAD`, in board order.
    pub fn pads_on(&self, net: &str) -> Vec<String> {
        self.by_net.get(net).cloned().unwrap_or_default()
    }

    /// The places one name gives: the item itself, a judge's leg (the segment it was cut from), a fill of a zone on its
    /// layer.
    pub fn of(&self, name: &str) -> Vec<Place> {
        if let Some(p) = self.by_name.get(name) {
            return p.clone();
        }
        if let Some((track, _)) = name.split_once(" leg ") {
            return self.of(track);
        }
        if let Some(rest) = name.strip_prefix("fill of zone ") {
            if let Some((zone, layer)) = rest.split_once(" on ") {
                let layer = layer.split(' ').next().unwrap_or(layer).to_string();
                return self.of(zone).into_iter().map(|p| Place { layer: Some(layer.clone()), ..p }).collect();
            }
        }
        if let Some((_, u)) = name.rsplit_once("drawing ") {
            return self.by_name.get(u).cloned().unwrap_or_default();
        }
        Vec::new()
    }

    /// The places of every name, in order, each once.
    pub fn of_all<'a>(&self, names: impl IntoIterator<Item = &'a String>) -> Vec<Place> {
        let mut out: Vec<Place> = Vec::new();
        for n in names {
            for p in self.of(n) {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        out
    }

    /// A fact's places: its items on the board, else the board line it is `at`.
    pub fn of_fact(&self, f: &Fact) -> Vec<Place> {
        let out = self.of_all(&f.items);
        if !out.is_empty() {
            return out;
        }
        match &f.at {
            Some(a) if a.file == self.file => self.by_line.get(&(a.line as usize)).cloned().into_iter().collect(),
            _ => Vec::new(),
        }
    }

    /// Give each fact with no places the places its items and line name.
    pub fn fill(&self, facts: &mut [Fact]) {
        for f in facts.iter_mut().filter(|f| f.places.is_empty()) {
            f.places = self.of_fact(f);
        }
    }
}
