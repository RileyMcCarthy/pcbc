//! `board.lines`, the review lens (docs/rust-architecture.md §25.9.7, h2h DECISION item 7): the board the model
//! wrote, one line per item, every field verify reads of it written out, the lines sorted, so a change to the board
//! reads as a diff of lines. It is derived and never read back as a source. Lengths are exact decimals of the file's
//! nanometres; a fill is its area per layer to 0.001 mm² (the islands are KiCad's, rewritten on every refill).

use pcbc_kicad::pcb::{Geom, KicadBoard, Pt, Side};
use pcbc_model::layout::Nm;
use std::collections::BTreeMap;

/// A length in nm as an exact decimal of mm (`12.3`, `-0.000001`).
fn n(v: Nm) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let a = v.unsigned_abs();
    let (whole, frac) = (a / 1_000_000, a % 1_000_000);
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    format!("{sign}{whole}.{}", format!("{frac:06}").trim_end_matches('0'))
}

fn pt(p: Pt) -> String {
    format!("({}, {})", n(p.0), n(p.1))
}

fn pts(p: &[Pt]) -> String {
    format!("[{}]", p.iter().map(|x| pt(*x)).collect::<Vec<_>>().join(", "))
}

fn s(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

fn opt(text: &Option<String>) -> String {
    text.as_deref().map_or("None".into(), s)
}

fn list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|x| s(x)).collect::<Vec<_>>().join(", "))
}

fn geom(g: &Geom) -> String {
    match g {
        Geom::Line(a, b) => format!("line={}", pts(&[*a, *b])),
        Geom::Rect(a, b) => format!("rect={}", pts(&[*a, *b])),
        Geom::Circle { center, end } => format!("circle={}", pts(&[*center, *end])),
        Geom::Arc { start, mid, end } => format!("arc={}", pts(&[*start, *mid, *end])),
        Geom::Poly(p) => format!("poly={}", pts(p)),
    }
}

/// The board as lines: a two-line banner, then one line per item, sorted.
pub fn lines(k: &KicadBoard) -> String {
    let mut out: Vec<String> = Vec::new();
    for f in &k.footprints {
        out.push(format!(
            "Footprint({}, lib={}, at={}, angle={}, side={}, locked={}, uuid={})",
            s(&f.reference),
            s(&f.lib_id),
            pt(f.at),
            f.angle,
            if f.side == Side::Back { "B" } else { "F" },
            f.locked,
            opt(&f.uuid)
        ));
        for p in &f.pads {
            out.push(format!(
                "Pad({}, net={}, at={}, angle={}, kind={:?}, shape={:?}, size={}, layers={}, uuid={})",
                s(&format!("{}.{}", f.reference, p.geom.number)),
                opt(&p.net),
                pt(p.board_at),
                p.board_angle,
                p.geom.kind,
                p.geom.shape,
                pt(p.geom.size),
                list(&p.geom.layers),
                opt(&p.uuid)
            ));
        }
    }
    for t in &k.tracks {
        out.push(match t.mid {
            None => format!(
                "Segment(net={}, layer={}, width={}, start={}, end={}, uuid={})",
                opt(&t.net),
                s(&t.layer),
                n(t.width),
                pt(t.start),
                pt(t.end),
                opt(&t.uuid)
            ),
            Some(m) => format!(
                "Arc(net={}, layer={}, width={}, start={}, mid={}, end={}, uuid={})",
                opt(&t.net),
                s(&t.layer),
                n(t.width),
                pt(t.start),
                pt(m),
                pt(t.end),
                opt(&t.uuid)
            ),
        });
    }
    for v in &k.vias {
        out.push(format!(
            "Via(net={}, at={}, size={}, drill={}, layers={}, uuid={})",
            opt(&v.net),
            pt(v.at),
            n(v.size),
            n(v.drill),
            list(&[v.layers.0.clone(), v.layers.1.clone()]),
            opt(&v.uuid)
        ));
    }
    for z in &k.zones {
        let outline = format!("[{}]", z.outline.iter().map(|o| pts(o)).collect::<Vec<_>>().join(", "));
        match &z.rule_area {
            Some(r) => {
                let no: Vec<String> = [(r.tracks, "tracks"), (r.vias, "vias"), (r.pads, "pads"), (r.copperpour, "copperpour"), (r.footprints, "footprints")]
                    .into_iter()
                    .filter(|(on, _)| *on)
                    .map(|(_, w)| w.to_string())
                    .collect();
                out.push(format!("RuleArea(name={}, layers={}, no={}, outline={outline}, uuid={})", opt(&z.name), list(&z.layers), list(&no), opt(&z.uuid)));
            }
            None => {
                let mut fill: BTreeMap<&str, f64> = BTreeMap::new();
                for i in &z.fills {
                    *fill.entry(i.layer.as_str()).or_default() += crate::kicad::area_mm2(&i.pts);
                }
                let fill: Vec<String> = fill.iter().map(|(l, a)| format!("({}, {:.3})", s(l), a)).collect();
                out.push(format!(
                    "Zone(net={}, name={}, layers={}, priority={}, connect={:?}, clearance={}, min_thickness={}, outline={outline}, fill_mm2=[{}], uuid={})",
                    opt(&z.net),
                    opt(&z.name),
                    list(&z.layers),
                    z.priority,
                    z.connect,
                    z.clearance.map_or("None".into(), n),
                    z.min_thickness.map_or("None".into(), n),
                    fill.join(", "),
                    opt(&z.uuid)
                ));
            }
        }
    }
    for d in &k.drawings {
        out.push(format!(
            "Drawing(layer={}, net={}, {}, width={}, filled={}, uuid={})",
            s(&d.layer),
            opt(&d.net),
            geom(&d.graphic.geom),
            n(d.graphic.width),
            d.graphic.fill,
            opt(&d.uuid)
        ));
    }
    for g in &k.groups {
        let mut members = g.members.clone();
        members.sort();
        out.push(format!("Group({}, members={}, uuid={})", s(&g.name), list(&members), opt(&g.uuid)));
    }
    out.sort();
    let mut text = format!("# board.lines - the review lens of {}: one line per item, sorted. BUILD OUTPUT by `pcbc verify`.\n", k.file);
    text.push_str("# Never edit it, and never read it as design input: it is rewritten on every run.\n");
    for l in out {
        text.push_str(&l);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nanometres print as exact decimals of mm, trailing zeros dropped.
    #[test]
    fn lengths_are_exact_decimals() {
        assert_eq!(n(116_399_999), "116.399999");
        assert_eq!(n(12_300_000), "12.3");
        assert_eq!(n(-1), "-0.000001");
        assert_eq!(n(0), "0");
        assert_eq!(n(5_000_000), "5");
    }
}
