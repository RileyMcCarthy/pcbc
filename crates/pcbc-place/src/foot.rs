//! A part as placement sees it: its courtyard, its pads with their nets and copper boxes, in its own frame in nm, and
//! what the board writer needs to draw it. Built once per instance from the design (`feet`).

use pcbc_model::geom::Convex;
use pcbc_model::layout::{nm, Nm, Pose, Rect};
use pcbc_model::orient::Orientation;
use pcbc_model::{Design, Device, Fact, NetKind, PartDef};

/// The outline's stroke on Edge.Cuts: the model's (one number for both stages).
pub use pcbc_model::layout::OUTLINE_STROKE;

/// How far ink keeps from a routed edge's centre line: the edge's dimension tolerance (`tolerance_mm`, the fab's)
/// from the outline's drawn stroke, where KiCad's `silk_clearance` rule against an Edge.Cuts item measures it (KiCad
/// 10.0.6 reads ink 0.2 mm from the centre line of a 0.05 mm outline as "actual 0.1750 mm"). Every keep of ink from the
/// edge is this one distance.
pub fn ink_to_edge_line(tolerance_mm: f64) -> Nm {
    nm(tolerance_mm) + OUTLINE_STROKE / 2
}

/// The clearances a part's keep and edge box are grown by, from the fab profile (each cited there), nm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clearances {
    /// Half the pad-to-pad clearance between parts.
    pub pad_half: Nm,
    /// Half the silk-to-mask clearance (the fab's pad-to-silkscreen distance; silk to silk keeps the same, §4c G3).
    pub silk_half: Nm,
    /// Copper to a routed edge's line (its centre line, where the fab cuts): the fab's edge clearance.
    pub edge: Nm,
    /// Ink to a routed edge's centre line (`ink_to_edge_line`); copper is measured from the centre line, where the
    /// fab cuts (`edge`).
    pub tolerance: Nm,
    /// The fab's thinnest silk line, mm: a thinner library line prints widened to it (the silk pass).
    pub line: f64,
}

impl Clearances {
    /// How far a library drawing's ink reaches past its box as it prints: half of what widening adds to its line.
    fn widened(&self, d: &Ink) -> Nm {
        if d.filled || d.round.is_some() {
            return 0;
        }
        nm(((self.line - d.stroke) / 2.0).max(0.0))
    }
}

impl Clearances {
    pub fn of(design: &Design) -> Clearances {
        let Some(b) = &design.board else { return Clearances::default() };
        let l = &b.fab.limits;
        let half = |v: f64| (nm(v) + 1) / 2;
        Clearances {
            pad_half: half(l.smd_pad_clearance.value),
            silk_half: half(l.silk_clearance.value),
            edge: nm(l.edge_clearance.value),
            tolerance: ink_to_edge_line(l.outline_tolerance.value),
            line: l.silk_line.value,
        }
    }
}

/// One library `F.SilkS` drawing, in the footprint's frame (mm, as KiCad draws it).
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    /// Its index among the footprint's silk drawings (what the board writer leaves out by).
    pub index: u32,
    pub kind: String,
    pub ink: Vec<Convex>,
    /// Its stroke as the library draws it, mm.
    pub stroke: f64,
    pub filled: bool,
    /// (centre x, centre y, outer diameter) when it reads as a dot.
    pub round: Option<(f64, f64, f64)>,
    /// Its box, nm.
    pub bbox: Rect,
}

/// One pad: its number, the net its pin is on (None: unconnected or unnumbered), its centre and its copper's box in the
/// footprint's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FootPad {
    pub number: String,
    pub net: Option<String>,
    /// The symbol pin it lands, when one does.
    pub pin: Option<String>,
    pub at: (Nm, Nm),
    pub copper: Rect,
    /// The solder-mask opening: the copper grown by the pad's mask margin, as convex pieces in the footprint's frame
    /// (mm), and its box (nm).
    pub mask: Vec<Convex>,
    pub mask_box: Rect,
}

impl FootPad {
    /// Its centre in the frame at `pose`.
    pub fn world(&self, pose: &Pose) -> (Nm, Nm) {
        pose.place(self.at)
    }

    pub fn world_copper(&self, pose: &Pose) -> Rect {
        pose.place_rect(&self.copper)
    }
}

/// A part to place.
#[derive(Clone, Debug, PartialEq)]
pub struct Foot {
    pub reference: String,
    /// `PartDef::key`; empty for a fiducial.
    pub part: String,
    pub device: Option<Device>,
    pub value: String,
    /// Its part's BOM fields (`PartDef::bom_fields`), which the board footprint carries as its symbol does.
    pub fields: Vec<(String, String)>,
    /// The courtyard box in the footprint's frame; `courtyard_drawn` false when the footprint draws none and the pads'
    /// copper box stands in.
    pub courtyard: Rect,
    pub courtyard_drawn: bool,
    /// What legality keeps clear of every other part's: the courtyard and every pad's copper grown by half the fab's
    /// pad-to-pad clearance between parts, so two parts whose keeps share no area have disjoint courtyards (KiCad's
    /// courtyard rule) and pads at least that clearance apart (an EasyEDA courtyard is the body, and pads stand outside
    /// it).
    pub keep: Rect,
    pub pads: Vec<FootPad>,
    /// The footprint's name, its source (for the board writer) and its own text.
    pub footprint: String,
    pub source: String,
    pub text: String,
    /// The sheet symbol its footprint's path names: the reference, or for a part of several units its first unit
    /// (`U1:A`), as the sheet keys it. Empty for a part the sheet does not draw (a fiducial).
    pub sheet_key: String,
    /// What must stand inside the outline: the courtyard, every pad's copper grown by the fab's edge clearance, every
    /// silk drawing grown by the edge's tolerance.
    pub edge_box: Rect,
    /// What an edge part keeps inside the outline: its courtyard and every pad's copper grown by the fab's edge
    /// clearance. Its library silk past the edge is cut there and its mark is generated inside (the silk pass), so its
    /// mating face stands flush with the edge (§18.2; refutation round 4).
    pub flush_box: Rect,
    /// The body (`F.Fab`'s box, else the courtyard: an EasyEDA courtyard is the body), where a mark is not seen after
    /// assembly (direction §4c G4).
    pub body: Rect,
    /// The library's silk drawings.
    pub ink: Vec<Ink>,
    /// Its orientation (direction §4c G1); None for a fiducial.
    pub orient: Option<Orientation>,
}

impl Foot {
    pub fn world_courtyard(&self, pose: &Pose) -> Rect {
        pose.place_rect(&self.courtyard)
    }

    pub fn world_keep(&self, pose: &Pose) -> Rect {
        pose.place_rect(&self.keep)
    }

    /// The pads on `net`.
    pub fn pads_on<'a>(&'a self, net: &'a str) -> impl Iterator<Item = (usize, &'a FootPad)> + 'a {
        self.pads.iter().enumerate().filter(move |(_, p)| p.net.as_deref() == Some(net))
    }

    /// The nets its pads are on, each once, in pad order.
    pub fn nets(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for p in &self.pads {
            if let Some(n) = p.net.as_deref() {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// The box of every silk drawing, nm.
    pub fn ink_box(&self) -> Option<Rect> {
        self.ink.iter().map(|d| d.bbox).reduce(|a, b| a.union(&b))
    }

    pub fn world_body(&self, pose: &Pose) -> Rect {
        pose.place_rect(&self.body)
    }

    pub fn world_edge_box(&self, pose: &Pose) -> Rect {
        pose.place_rect(&self.edge_box)
    }

    pub fn world_flush_box(&self, pose: &Pose) -> Rect {
        pose.place_rect(&self.flush_box)
    }

    /// The numbered pads' copper box in the footprint's frame.
    pub fn pad_box(&self) -> Option<Rect> {
        self.pads.iter().filter(|p| !p.number.is_empty()).map(|p| p.copper).reduce(|a, b| a.union(&b))
    }
}

fn rect_mm(b: (f64, f64, f64, f64)) -> Rect {
    Rect::of_mm(b.0, b.1, b.2, b.3)
}

fn convex_box(pieces: &[Convex]) -> Option<Rect> {
    let mut b: Option<Rect> = None;
    for c in pieces {
        let ((x0, y0), (x1, y1)) = c.extent();
        let r = Rect::of_mm(x0, y0, x1, y1);
        b = Some(b.map_or(r, |o| o.union(&r)));
    }
    b
}

fn grown_pieces(pieces: &[Convex], by: f64) -> Vec<Convex> {
    pieces.iter().map(|c| Convex::new(c.pts.clone(), c.r + by)).collect()
}

fn pads_of(part: &PartDef, pins: &std::collections::BTreeMap<String, String>, margins: &[f64]) -> Vec<FootPad> {
    part.pads
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let pin = part.pins.iter().find(|pin| pin.pads.iter().any(|n| n == &p.number));
            let net = pin.and_then(|pin| pins.get(&pin.name)).cloned();
            let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
            for c in &p.copper {
                let ((x0, y0), (x1, y1)) = c.extent();
                lo = (lo.0.min(x0), lo.1.min(y0));
                hi = (hi.0.max(x1), hi.1.max(y1));
            }
            let copper = if lo.0.is_finite() {
                Rect::of_mm(lo.0, lo.1, hi.0, hi.1)
            } else {
                Rect::of_mm(p.at.0 - p.size.0 / 2.0, p.at.1 - p.size.1 / 2.0, p.at.0 + p.size.0 / 2.0, p.at.1 + p.size.1 / 2.0)
            };
            let pieces = if p.copper.is_empty() {
                vec![Convex::rect(p.size.0, p.size.1, 0.0).placed(0.0, p.at)]
            } else {
                p.copper.clone()
            };
            let mask = grown_pieces(&pieces, margins.get(k).copied().unwrap_or(0.0));
            FootPad {
                number: p.number.clone(),
                net,
                pin: pin.map(|pin| pin.name.clone()),
                at: (nm(p.at.0), nm(p.at.1)),
                copper,
                mask_box: convex_box(&mask).unwrap_or(copper),
                mask,
            }
        })
        .collect()
}

/// The keep box: the courtyard, each pad's copper grown by half the pad clearance and its mask opening by half the silk
/// clearance, and each silk drawing grown by half the silk clearance. Two parts whose keeps share no area have
/// disjoint courtyards, pads the fab's pad clearance apart, and one's silk the fab's silk clearance from the other's
/// mask openings and silk.
pub fn keep_of(courtyard: &Rect, pads: &[FootPad], ink: &[Ink], c: &Clearances) -> Rect {
    let k = pads.iter().fold(*courtyard, |k, p| k.union(&p.copper.grown(c.pad_half)).union(&p.mask_box.grown(c.silk_half)));
    ink.iter().fold(k, |k, d| k.union(&d.bbox.grown(c.silk_half + c.widened(d))))
}

/// A part that must take a mark keeps room for it (`silk::reserve`: its good library mark, else the one it would
/// generate): its keep holds the mark grown so that every other part's mask opening stands the mark's reading margin
/// farther from it than its own pad (G6), and its edge box holds the mark inside the edge.
fn reserve_mark(
    foot: &mut Foot,
    rules: Option<&crate::silk::Rules>,
    cl: &Clearances,
    cache: &mut std::collections::HashMap<String, Option<(Rect, f64)>>,
) {
    let Some(rules) = rules else { return };
    // One footprint reserves the same room wherever it stands: measured once per library part.
    let got = *cache.entry(foot.part.clone()).or_insert_with(|| crate::silk::reserve(foot, rules));
    let Some((b, d_own)) = got else { return };
    let grow = (nm(d_own + rules.nearer) - cl.silk_half).max(cl.silk_half);
    foot.keep = foot.keep.union(&b.grown(grow));
    foot.edge_box = foot.edge_box.union(&b.grown(cl.tolerance));
}

/// What must stand inside the outline (`Foot::edge_box`).
pub fn edge_box_of(courtyard: &Rect, pads: &[FootPad], ink: &[Ink], c: &Clearances) -> Rect {
    let k = pads.iter().fold(*courtyard, |k, p| k.union(&p.copper.grown(c.edge)));
    ink.iter().fold(k, |k, d| k.union(&d.bbox.grown(c.tolerance + c.widened(d))))
}

/// A footprint's library silk and each pad's mask margin, read from its text.
fn silk_of(text: &str) -> (Vec<Ink>, Vec<f64>) {
    match pcbc_kicad::silk::read_silk(text) {
        Ok(s) => (
            s.drawings
                .into_iter()
                .map(|d| Ink {
                    index: d.index,
                    kind: d.kind,
                    bbox: convex_box(&d.ink).unwrap_or(Rect::new(0, 0, 0, 0)),
                    ink: d.ink,
                    stroke: d.stroke,
                    filled: d.filled,
                    round: d.round,
                })
                .collect(),
            s.mask_margin,
        ),
        Err(_) => (Vec::new(), Vec::new()),
    }
}

/// Every instance as a part to place, in the design's order, and the facts its footprint gives (`place.no_courtyard`).
pub fn feet(design: &Design) -> (Vec<Foot>, Vec<Fact>) {
    let cl = Clearances::of(design);
    let rules = crate::silk::Rules::of(design);
    let mut reserved = std::collections::HashMap::new();
    let libs = design.footprint_libs();
    let mut out = Vec::new();
    let mut facts = Vec::new();
    for inst in &design.instances {
        let Some(part) = design.library.iter().find(|p| p.key == inst.part) else { continue };
        let Some(geom) = &part.footprint else { continue };
        let (ink, margins) = silk_of(&geom.text);
        let pads = pads_of(part, &inst.pins, &margins);
        let pad_box = pads.iter().map(|p| p.copper).reduce(|a, b| a.union(&b)).unwrap_or(Rect::new(0, 0, 0, 0));
        let (courtyard, drawn) = match geom.courtyard {
            Some(c) => (rect_mm(c), true),
            None => {
                facts.push(
                    Fact::warning(
                        "place.no_courtyard",
                        format!(
                            "{}: its footprint {} draws no F.CrtYd, so placement cannot judge its overlap by a courtyard; its pads' copper box {} stands in",
                            inst.reference,
                            geom.name,
                            pad_box.text()
                        ),
                    )
                    .at(Some(inst.at.clone()))
                    .items([inst.reference.clone()]),
                );
                (pad_box, false)
            }
        };
        let sheet_key = match part.symbol.as_ref().map(|s| s.units.as_slice()) {
            Some(units) if units.len() > 1 => {
                format!("{}:{}", inst.reference, pcbc_model::symbol::unit_letter(units[0].unit))
            }
            _ => inst.reference.clone(),
        };
        let mut foot = Foot {
            reference: inst.reference.clone(),
            part: part.key.clone(),
            device: Some(part.device),
            value: inst.shown_value(part),
            fields: part.bom_fields(),
            keep: keep_of(&courtyard, &pads, &ink, &cl),
            edge_box: edge_box_of(&courtyard, &pads, &ink, &cl),
            flush_box: edge_box_of(&courtyard, &pads, &[], &cl),
            body: geom.body.map(rect_mm).unwrap_or(courtyard),
            courtyard,
            courtyard_drawn: drawn,
            pads,
            ink,
            orient: Some(pcbc_model::orient::orientation(part)),
            footprint: libs.get(&part.key).map(|(n, _)| n.clone()).unwrap_or_else(|| geom.name.clone()),
            source: libs.get(&part.key).map(|(_, s)| s.clone()).unwrap_or_default(),
            text: geom.text.clone(),
            sheet_key,
        };
        reserve_mark(&mut foot, rules.as_ref(), &cl, &mut reserved);
        out.push(foot);
    }
    (out, facts)
}

/// A fiducial as a part: the fab profile's land.
pub fn fiducial(name: &str, file: &str, text: &str, cl: &Clearances) -> Option<Foot> {
    let fp = pcbc_kicad::read_footprint(text).ok()?;
    let (ink, margins) = silk_of(text);
    let pads: Vec<FootPad> = fp
        .pads
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let copper = Rect::of_mm(p.at.0 - p.size.0 / 2.0, p.at.1 - p.size.1 / 2.0, p.at.0 + p.size.0 / 2.0, p.at.1 + p.size.1 / 2.0);
            let mask = grown_pieces(&p.copper, margins.get(k).copied().unwrap_or(0.0));
            FootPad {
                number: p.number.clone(),
                net: None,
                pin: None,
                at: (nm(p.at.0), nm(p.at.1)),
                copper,
                mask_box: convex_box(&mask).unwrap_or(copper),
                mask,
            }
        })
        .collect();
    let courtyard = rect_mm(fp.courtyard?);
    Some(Foot {
        reference: name.to_string(),
        part: String::new(),
        device: None,
        value: fp.name.clone(),
        fields: Vec::new(),
        keep: keep_of(&courtyard, &pads, &ink, cl),
        edge_box: edge_box_of(&courtyard, &pads, &ink, cl),
        flush_box: edge_box_of(&courtyard, &pads, &[], cl),
        body: fp.body.map(rect_mm).unwrap_or(courtyard),
        courtyard,
        courtyard_drawn: true,
        pads,
        ink,
        orient: None,
        footprint: fp.name,
        source: format!("@pcbc//footprints/{file}"),
        text: text.to_string(),
        sheet_key: String::new(),
    })
}

/// The kind of every net, by name.
pub fn net_kind(design: &Design, net: &str) -> Option<NetKind> {
    design.nets.iter().find(|n| n.name == net).map(|n| n.kind)
}
