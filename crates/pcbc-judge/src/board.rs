//! The board the judge reads (docs/rust-architecture.md §24.4, §25.5): every pad as placed, the outline as loops of
//! edges with their strokes, the rule areas as regions, the saved zone fills and any copper drawn on a copper layer.
//! It is built from either of the two boards pcbc meets: its own placed board (`PlacedBoard`, whose outline is a
//! rectangle and whose keepouts are rectangles) or a KiCad board as a model left it (`crate::read`).

use pcbc_geom::{arc, Bins, Polygon, Shape};
use pcbc_model::layout::{KeepoutWord, Nm, Rect, OUTLINE_STROKE};
use pcbc_model::placed::{PlacedBoard, PlacedPad};
use pcbc_model::Span;
use std::collections::BTreeMap;
use std::sync::Arc;

/// One edge of the outline: its stroke as shapes (a line's one segment, an arc's chords), each swept by half the
/// stroke; `exact` false when the shapes hold the stroke as a superset (an arc's chords, by `pcbc_geom::arc::Chords`'s
/// grow).
#[derive(Clone, Debug)]
pub struct Edge {
    pub shapes: Vec<Shape>,
    pub exact: bool,
    pub line: Option<u32>,
}

/// The outline: the region its loops bound (even-odd, an arc read along its chords) and its edges, indexed.
#[derive(Clone, Debug)]
pub struct Outline {
    pub region: Arc<Polygon>,
    pub edges: Vec<Edge>,
    index: Bins,
    refs: Vec<(usize, usize)>,
}

/// One loop's edge as read: a line or an arc (start, middle, end), its stroke width, its line in the file.
#[derive(Clone, Debug)]
pub enum LoopEdge {
    Line { a: (Nm, Nm), b: (Nm, Nm), width: Nm, line: Option<u32> },
    Arc { start: (Nm, Nm), mid: (Nm, Nm), end: (Nm, Nm), width: Nm, line: Option<u32> },
}

impl Outline {
    /// The outline of closed loops, each a list of edges end to end.
    pub fn of(loops: &[Vec<LoopEdge>]) -> Outline {
        let mut rings = Vec::new();
        let mut edges = Vec::new();
        for lp in loops {
            let mut ring: Vec<(Nm, Nm)> = Vec::new();
            for e in lp {
                match e {
                    LoopEdge::Line { a, b, width, line } => {
                        ring.push(*a);
                        edges.push(Edge {
                            shapes: vec![Shape::seg(*a, *b, half(*width))],
                            exact: width % 2 == 0,
                            line: *line,
                        });
                    }
                    LoopEdge::Arc { start, mid, end, width, line } => {
                        let c = arc::chords(*start, *mid, *end);
                        ring.extend(c.pts[..c.pts.len() - 1].iter().copied());
                        let r = half(*width) + c.grow;
                        let shapes = c.pts.windows(2).map(|w| Shape::seg(w[0], w[1], r)).collect();
                        edges.push(Edge { shapes, exact: false, line: *line });
                    }
                }
            }
            rings.push(ring);
        }
        let mut index = Bins::default();
        let mut refs = Vec::new();
        for (e, edge) in edges.iter().enumerate() {
            for (s, shape) in edge.shapes.iter().enumerate() {
                index.insert(refs.len(), shape.bbox());
                refs.push((e, s));
            }
        }
        Outline { region: Arc::new(Polygon::new(rings)), edges, index, refs }
    }

    /// pcbc's own outline: a rectangle drawn with pcbc's stroke.
    pub fn rect(r: Rect) -> Outline {
        let c = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
        let lp: Vec<LoopEdge> =
            (0..4).map(|i| LoopEdge::Line { a: c[i], b: c[(i + 1) % 4], width: OUTLINE_STROKE, line: None }).collect();
        Outline::of(&[lp])
    }

    /// The edge shapes whose boxes meet `r`: (edge, shape).
    pub fn near(&self, r: &Rect) -> Vec<(usize, &Shape)> {
        let mut ks: Vec<usize> = self.index.touching(r).into_iter().map(|(k, _)| k).collect();
        ks.sort_unstable();
        ks.into_iter().map(|k| (self.refs[k].0, &self.edges[self.refs[k].0].shapes[self.refs[k].1])).collect()
    }
}

/// A rule area: the region it holds, on its copper layers (empty: every one), and what it forbids there.
#[derive(Clone, Debug)]
pub struct RuleArea {
    pub name: String,
    pub region: Arc<Polygon>,
    pub layers: Vec<String>,
    pub no: Vec<KeepoutWord>,
    pub at: Span,
}

/// One saved island of a zone's fill: its net, its copper layer, its region, KiCad's island mark, and its zone's place.
#[derive(Clone, Debug)]
pub struct Fill {
    pub net: Option<String>,
    pub layer: String,
    pub region: Arc<Polygon>,
    pub island: bool,
    pub zone: String,
    pub at: Span,
}

/// Copper drawn on a copper layer (a board drawing, or a footprint's): its stroke as shapes and, when filled, its
/// region.
#[derive(Clone, Debug)]
pub struct Drawing {
    pub net: Option<String>,
    pub layer: String,
    pub shapes: Vec<Shape>,
    pub region: Option<Arc<Polygon>>,
    pub exact: bool,
    pub name: String,
    pub at: Span,
}

/// Everything on the board besides the tracks and vias.
#[derive(Clone, Debug, Default)]
pub struct Board {
    /// The copper layers, top to bottom.
    pub copper_layers: Vec<String>,
    pub pads: Vec<PlacedPad>,
    pub outline: Option<Outline>,
    pub rule_areas: Vec<RuleArea>,
    pub fills: Vec<Fill>,
    pub drawings: Vec<Drawing>,
    /// The name KiCad's netlist of the sheet gives each net, by the design's name.
    pub net_names: BTreeMap<String, String>,
}

pub(crate) fn half(w: Nm) -> Nm {
    (w + 1) / 2
}

impl Board {
    /// pcbc's own placed board: its rectangle outline and rectangle keepouts.
    pub fn placed(p: &PlacedBoard) -> Board {
        let rule_areas = p
            .keepouts
            .iter()
            .map(|k| {
                let r = k.rect;
                RuleArea {
                    name: k.name.clone(),
                    region: Arc::new(Polygon::new(vec![vec![(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]])),
                    layers: k.layers.clone(),
                    no: k.no.clone(),
                    at: k.at.clone(),
                }
            })
            .collect();
        Board {
            copper_layers: p.copper_layers.clone(),
            pads: p.pads.clone(),
            outline: p.outline.map(Outline::rect),
            rule_areas,
            fills: Vec::new(),
            drawings: Vec::new(),
            net_names: p.net_names.clone(),
        }
    }

    /// KiCad's name for a net.
    pub fn kicad_net(&self, net: &str) -> String {
        self.net_names.get(net).cloned().unwrap_or_else(|| net.to_string())
    }
}
