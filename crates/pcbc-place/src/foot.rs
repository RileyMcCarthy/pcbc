//! A part as placement sees it: its courtyard, its pads with their nets and copper boxes, in its own frame in nm, and
//! what the board writer needs to draw it. Built once per instance from the design (`feet`).

use pcbc_model::layout::{nm, Nm, Pose, Rect};
use pcbc_model::{Design, Device, Fact, NetKind, PartDef};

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

    /// The numbered pads' copper box in the footprint's frame.
    pub fn pad_box(&self) -> Option<Rect> {
        self.pads.iter().filter(|p| !p.number.is_empty()).map(|p| p.copper).reduce(|a, b| a.union(&b))
    }
}

fn rect_mm(b: (f64, f64, f64, f64)) -> Rect {
    Rect::of_mm(b.0, b.1, b.2, b.3)
}

fn pads_of(part: &PartDef, pins: &std::collections::BTreeMap<String, String>) -> Vec<FootPad> {
    part.pads
        .iter()
        .map(|p| {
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
            FootPad {
                number: p.number.clone(),
                net,
                pin: pin.map(|pin| pin.name.clone()),
                at: (nm(p.at.0), nm(p.at.1)),
                copper,
            }
        })
        .collect()
}

/// The keep box: the courtyard and the pads grown by `half` (nm).
pub fn keep_of(courtyard: &Rect, pads: &[FootPad], half: Nm) -> Rect {
    pads.iter().fold(*courtyard, |k, p| k.union(&p.copper.grown(half)))
}

/// Half the fab's pad-to-pad clearance between parts, rounded up to the nanometre.
pub fn half_pad_clearance(design: &Design) -> Nm {
    design.board.as_ref().map_or(0, |b| (nm(b.fab.limits.smd_pad_clearance.value) + 1) / 2)
}

/// Every instance as a part to place, in the design's order, and the facts its footprint gives (`place.no_courtyard`).
pub fn feet(design: &Design) -> (Vec<Foot>, Vec<Fact>) {
    let half = half_pad_clearance(design);
    let libs = design.footprint_libs();
    let mut out = Vec::new();
    let mut facts = Vec::new();
    for inst in &design.instances {
        let Some(part) = design.library.iter().find(|p| p.key == inst.part) else { continue };
        let Some(geom) = &part.footprint else { continue };
        let pads = pads_of(part, &inst.pins);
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
        out.push(Foot {
            reference: inst.reference.clone(),
            part: part.key.clone(),
            device: Some(part.device),
            value: inst.shown_value(part),
            keep: keep_of(&courtyard, &pads, half),
            courtyard,
            courtyard_drawn: drawn,
            pads,
            footprint: libs.get(&part.key).map(|(n, _)| n.clone()).unwrap_or_else(|| geom.name.clone()),
            source: libs.get(&part.key).map(|(_, s)| s.clone()).unwrap_or_default(),
            text: geom.text.clone(),
            sheet_key,
        });
    }
    (out, facts)
}

/// A fiducial as a part: the fab profile's land.
pub fn fiducial(name: &str, file: &str, text: &str, half: Nm) -> Option<Foot> {
    let fp = pcbc_kicad::read_footprint(text).ok()?;
    let pads: Vec<FootPad> = fp
        .pads
        .iter()
        .map(|p| FootPad {
            number: p.number.clone(),
            net: None,
            pin: None,
            at: (nm(p.at.0), nm(p.at.1)),
            copper: Rect::of_mm(p.at.0 - p.size.0 / 2.0, p.at.1 - p.size.1 / 2.0, p.at.0 + p.size.0 / 2.0, p.at.1 + p.size.1 / 2.0),
        })
        .collect();
    let courtyard = rect_mm(fp.courtyard?);
    Some(Foot {
        reference: name.to_string(),
        part: String::new(),
        device: None,
        value: fp.name.clone(),
        keep: keep_of(&courtyard, &pads, half),
        courtyard,
        courtyard_drawn: true,
        pads,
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
