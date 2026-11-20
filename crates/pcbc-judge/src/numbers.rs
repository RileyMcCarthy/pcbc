//! Every number the judge enforces, gathered once from the compiled record, the requirements and the fab profile, each
//! with where it comes from (docs/rust-architecture.md §24.4): clearance per class pair and layer side (IPC-2221C via
//! compile, a `KeepAway`), the fab's floors by item kind, each link's widths, layers and vias, each Path's topology and
//! budgets, each tee's span and disc. Nothing here is a default: a number compile did not derive stays absent and the
//! judge falls back only to the fab's cited floor, saying so.

use pcbc_model::compiled::{Compiled, Outcome};
use pcbc_model::copper::LinkKey;
use pcbc_model::layout::{nm, Nm};
use pcbc_model::{Design, PadRef, ReqBody, Requirement, Subject};
use std::collections::{BTreeMap, HashMap};

/// The fab's cited numbers the judge reads (direction §0.3 kind 2), nm.
#[derive(Clone, Debug, Default)]
pub struct Fab {
    pub track_min: Nm,
    pub clearance_min: Nm,
    pub pad_track: Nm,
    pub via_hole: Nm,
    pub pth_hole: Nm,
    pub npth_hole: Nm,
    pub via_hole_to_hole: Nm,
    pub pad_hole_to_hole: Nm,
    pub edge: Nm,
    pub via_drill_min: Nm,
    pub via_diameter_min: Nm,
    pub via_annular_min: Nm,
    /// The via the profile places.
    pub via_drill: Nm,
    pub via_diameter: Nm,
    /// IPC-4761 VII: a via may sit in a pad.
    pub via_in_pad: bool,
    /// The least angle between consecutive legs, degrees (a profile setting; the owner's 90 by default).
    pub min_bend: f64,
    /// Each limit's source (`pcbc_model::Source::text`), by the field's name here.
    pub sources: BTreeMap<&'static str, String>,
}

impl Fab {
    /// The source of the limit named `field`.
    pub fn source(&self, field: &str) -> String {
        self.sources.get(field).cloned().unwrap_or_default()
    }
}

/// One link's numbers on one layer: the least width (None: not derived, so a track must write one), and the most
/// (an impedance band's wide edge).
#[derive(Clone, Debug, PartialEq)]
pub struct Width {
    /// The compiled governing width (the exact impedance width, or the current's width over the fab's narrowest): what an
    /// omitted `width=` lays.
    pub nominal: Option<Nm>,
    pub min: Option<Nm>,
    pub max: Option<Nm>,
    /// Why the least is what it is, or why it is absent.
    pub why: String,
}

/// What a link is in its Path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Link,
    /// A tee's lead: one pad of a multi-pad end station to the tee point.
    Lead,
    /// A link one of whose stations is a tee: it meets that station only at the tee.
    Trunk,
}

impl Role {
    pub fn word(self) -> &'static str {
        match self {
            Role::Link => "link",
            Role::Lead => "lead",
            Role::Trunk => "trunk",
        }
    }
}

/// One compiled link, as the judge reads it.
#[derive(Clone, Debug)]
pub struct LinkSpec {
    pub key: LinkKey,
    pub net: String,
    pub path: usize,
    pub role: Role,
    /// The pads of its two stations (`REF.PAD`); a lead's `to` is empty (the tee), a trunk's tee end too.
    pub from: Vec<String>,
    pub to: Vec<String>,
    /// The tee station (its key) a lead or trunk joins at.
    pub tee: Option<String>,
    /// Per allowed layer.
    pub widths: BTreeMap<String, Width>,
    pub vias_per_change: Option<u32>,
    pub one_via_drill: Option<Nm>,
}

impl LinkSpec {
    /// Its own station pads (where it may meet other copper): a lead's own pad, a trunk's non-tee station.
    pub fn station_pads(&self) -> Vec<String> {
        self.from.iter().chain(self.to.iter()).cloned().collect()
    }
}

/// One Path, as the judge reads it.
#[derive(Clone, Debug)]
pub struct PathSpec {
    pub req: String,
    pub net: String,
    /// Each station's pads, in order.
    pub stations: Vec<Vec<String>>,
    pub links: Vec<usize>,
    pub sense: bool,
    pub amps: bool,
    pub vias_max: Option<u32>,
    pub vias_allowed: bool,
    pub length_mm: Option<f64>,
    /// The layer the net is poured on: the pour is the path's copper.
    pub pour: Option<String>,
}

/// A tee: a multi-pad end station's leads merging into its trunk.
#[derive(Clone, Debug)]
pub struct TeeSpec {
    pub station: String,
    pub net: String,
    pub pads: Vec<String>,
    pub leads: Vec<usize>,
    pub trunks: Vec<usize>,
    /// The largest distance between two of its pad centres, nm (owner, 2026-10-18: the tee point within it of each).
    pub span: Nm,
    /// The net's clearance, nm (compile's, floored at the fab's).
    pub clearance: Nm,
    /// The widest compiled width of its links, nm (the fab's narrowest track where compile derives none).
    pub width: Nm,
    /// The disc around the tee point where leads and trunk may meet at the compiled width, nm (derived, §24.4); copper
    /// wider at the point widens it (`TeeSpec::radius_for`).
    pub radius: Nm,
    /// The current is written on a link that ends here (`amps=`): the station's pads are its leads' alone.
    pub amps: bool,
}

/// A clearance between two nets on one side of the board, nm, and what it comes from.
#[derive(Clone, Debug)]
pub struct Clear {
    pub mm: Nm,
    pub why: String,
}

/// The clearance two items keep: the distance, why it stands (the derivation, the KeepAway, or the fab's floor),
/// whether compile derived their class pair (else the verdict stays not_checked), and the source of the number (the
/// derivation's standard, the KeepAway's citation, or the fab profile's cite).
#[derive(Clone, Debug, PartialEq)]
pub struct Clearance {
    pub mm: Nm,
    pub why: String,
    pub derived: bool,
    pub source: String,
}

/// Everything the judge enforces.
#[derive(Clone, Debug, Default)]
pub struct Numbers {
    pub copper: Vec<String>,
    pub fab: Fab,
    /// net → its class (compile's voltage class).
    class: HashMap<String, usize>,
    /// (class, class) → (inner, outer).
    pair: HashMap<(usize, usize), (Option<Clear>, Option<Clear>)>,
    /// (net, net), ordered → a KeepAway's mm and its requirement.
    /// Each KeepAway's pair: its clearance, its requirement and the requirement's citation.
    keep_away: HashMap<(String, String), (Nm, String, String)>,
    pub links: Vec<LinkSpec>,
    pub paths: Vec<PathSpec>,
    pub tees: Vec<TeeSpec>,
    /// (net, layer): the declared pours.
    pub planes: Vec<(String, String)>,
    /// Each copper layer's top and bottom in the stack, mm from the board's top: a via's barrel between two layers runs
    /// from the upper's top to the lower's bottom (KiCad's via length, measured: the copper Path length counts it).
    pub z: Vec<(f64, f64)>,
    /// The extra exact directions (`Angles(extra=)`), reduced.
    pub directions: Vec<(i64, i64)>,
    /// The largest clearance any rule asks, nm: the search radius's numbers part.
    pub reach: Nm,
}

fn width_of(o: &Option<Outcome>) -> Width {
    match o {
        Some(Outcome::Derived(d)) => Width { nominal: Some(nm(d.value)), min: Some(nm(d.value)), max: None, why: d.formula.clone() },
        Some(Outcome::NotDerived { missing, reason }) => Width {
            nominal: None,
            min: None,
            max: None,
            why: format!("not derived: {reason} (missing {})", missing.join(", ")),
        },
        None => Width { nominal: None, min: None, max: None, why: "no width asked".into() },
    }
}

impl Numbers {
    /// The numbers of a design compiled against its fab profile. `compiled` None: the fab's floors alone.
    pub fn of(design: &Design, compiled: Option<&Compiled>, directions: &[(i64, i64)]) -> Numbers {
        let mut n = Numbers { directions: directions.to_vec(), ..Default::default() };
        let Some(board) = &design.board else { return n };
        let fab = &board.fab;
        let l = &fab.limits;
        let sources = [
            ("track_min", &l.track_min),
            ("clearance_min", &l.clearance_min),
            ("pad_track", &l.pad_track_clearance),
            ("via_hole", &l.via_hole_clearance),
            ("pth_hole", &l.pth_hole_clearance),
            ("npth_hole", &l.npth_hole_clearance),
            ("via_hole_to_hole", &l.via_hole_to_hole),
            ("pad_hole_to_hole", &l.pad_hole_to_hole),
            ("edge", &l.edge_clearance),
            ("min_bend", &fab.min_bend),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.source.text()))
        .collect();
        n.fab = Fab {
            track_min: nm(l.track_min.value),
            clearance_min: nm(l.clearance_min.value),
            pad_track: nm(l.pad_track_clearance.value),
            via_hole: nm(l.via_hole_clearance.value),
            pth_hole: nm(l.pth_hole_clearance.value),
            npth_hole: nm(l.npth_hole_clearance.value),
            via_hole_to_hole: nm(l.via_hole_to_hole.value),
            pad_hole_to_hole: nm(l.pad_hole_to_hole.value),
            edge: nm(l.edge_clearance.value),
            via_drill_min: nm(l.via_drill_min.value),
            via_diameter_min: nm(l.via_diameter_min.value),
            via_annular_min: nm(l.via_annular_min.value),
            via_drill: nm(fab.via.drill.value),
            via_diameter: nm(fab.via.diameter.value),
            via_in_pad: fab.via_fill.as_ref().is_some_and(|f| f.filled_and_capped()),
            min_bend: fab.min_bend.value,
            sources,
        };
        n.copper = fab.copper_layers().into_iter().map(str::to_string).collect();
        let mut depth = 0.0;
        for item in &fab.stack {
            match item {
                pcbc_model::StackItem::Copper { thickness, .. } => {
                    n.z.push((depth, depth + thickness.value));
                    depth += thickness.value;
                }
                pcbc_model::StackItem::Dielectric { thickness, .. } => depth += thickness.value,
            }
        }
        n.planes = design.planes.iter().map(|p| (p.net.clone(), p.layer.clone())).collect();
        let merged = pcbc_model::merged(&design.spec);
        for r in &merged {
            if let (Subject::NetToNet { victim, aggressor }, ReqBody::KeepAway { mm: Some(mm) }) = (&r.subject, &r.body) {
                let k = order(victim, aggressor);
                let v = nm(mm.value);
                let cite = r.cite.clone().unwrap_or_default();
                let e = n.keep_away.entry(k).or_insert((v, r.id.clone(), cite.clone()));
                if v > e.0 {
                    *e = (v, r.id.clone(), cite);
                }
            }
        }
        if let Some(c) = compiled {
            for cl in &c.clearances {
                let (ca, cb) = (class_id(&mut n.class, &cl.a), class_id(&mut n.class, &cl.b));
                let clear = |o: &Outcome| o.derived().map(|d| Clear { mm: nm(d.value), why: d.formula.clone() });
                let entry = (cl.internal.as_ref().and_then(clear), clear(&cl.external));
                n.pair.insert((ca.min(cb), ca.max(cb)), entry);
            }
            paths(&mut n, design, c, &merged);
        }
        let mut reach = [n.fab.clearance_min, n.fab.pad_track, n.fab.via_hole, n.fab.pth_hole, n.fab.npth_hole, n.fab.via_hole_to_hole, n.fab.pad_hole_to_hole, n.fab.edge]
            .into_iter()
            .max()
            .unwrap_or(0);
        for (a, b) in n.pair.values() {
            for c in [a, b].into_iter().flatten() {
                reach = reach.max(c.mm);
            }
        }
        for (v, _, _) in n.keep_away.values() {
            reach = reach.max(*v);
        }
        n.reach = reach;
        n
    }

    /// A via barrel's length between two copper layers, mm.
    pub fn barrel(&self, a: usize, b: usize) -> f64 {
        let (lo, hi) = (a.min(b), a.max(b));
        match (self.z.get(lo), self.z.get(hi)) {
            (Some(t), Some(bt)) if lo != hi => bt.1 - t.0,
            _ => 0.0,
        }
    }

    pub fn layer(&self, name: &str) -> Option<usize> {
        self.copper.iter().position(|c| c == name)
    }

    /// An outer layer (the first or the last copper).
    pub fn outer(&self, layer: usize) -> bool {
        layer == 0 || layer + 1 == self.copper.len()
    }

    /// The clearance two nets keep on `layer` between two items, the larger of: their class pair's (compile, by the
    /// layer's side), a KeepAway on the pair, and the fab's floor for the item kinds, the fab limit named `floor`
    /// (`pad_track` or `clearance_min`).
    pub fn clearance(&self, a: &str, b: &str, layer: usize, floor: &str) -> Clearance {
        let mut best = self.floor(floor, "the fab's floor for these items");
        if let (Some(ca), Some(cb)) = (self.class.get(a), self.class.get(b)) {
            if let Some((inner, outer)) = self.pair.get(&((*ca).min(*cb), (*ca).max(*cb))) {
                let side = if self.outer(layer) { outer.as_ref() } else { inner.as_ref().or(outer.as_ref()) };
                if let Some(c) = side {
                    best.derived = true;
                    if c.mm > best.mm {
                        best = Clearance { mm: c.mm, why: c.why.clone(), derived: true, source: c.why.clone() };
                    }
                }
            }
        }
        if let Some((v, req, cite)) = self.keep_away.get(&order(a, b)) {
            if *v > best.mm {
                best = Clearance { mm: *v, why: req.clone(), derived: best.derived, source: cite.clone() };
            }
        }
        best
    }

    /// The fab's floor `field` (`pad_track` or `clearance_min`) alone, `why` it stands.
    pub fn floor(&self, field: &str, why: &str) -> Clearance {
        let mm = if field == "pad_track" { self.fab.pad_track } else { self.fab.clearance_min };
        Clearance { mm, why: why.to_string(), derived: false, source: self.fab.source(field) }
    }

    /// Every class pair compile derived: its two classes' nets and its inner and outer clearance.
    #[allow(clippy::type_complexity)]
    pub fn class_pairs(&self) -> Vec<(Vec<String>, Vec<String>, Option<Clear>, Option<Clear>)> {
        let nets_of = |c: usize| -> Vec<String> {
            let mut v: Vec<String> = self.class.iter().filter(|(_, k)| **k == c).map(|(n, _)| n.clone()).collect();
            v.sort();
            v
        };
        let mut keys: Vec<&(usize, usize)> = self.pair.keys().collect();
        keys.sort();
        keys.into_iter().map(|k| {
            let (i, o) = &self.pair[k];
            (nets_of(k.0), nets_of(k.1), i.clone(), o.clone())
        }).collect()
    }

    /// Every KeepAway: its two nets, its clearance and its requirement.
    pub fn keep_aways(&self) -> Vec<(String, String, Nm, String)> {
        let mut v: Vec<(String, String, Nm, String)> = self.keep_away.iter().map(|((a, b), (mm, req, _))| (a.clone(), b.clone(), *mm, req.clone())).collect();
        v.sort();
        v
    }

    /// The link a written key names on `net`: one only.
    pub fn link(&self, net: &str, key: &LinkKey) -> Result<usize, usize> {
        let hits: Vec<usize> = (0..self.links.len()).filter(|&i| self.links[i].net == net && self.links[i].key == *key).collect();
        match hits.as_slice() {
            [one] => Ok(*one),
            many => Err(many.len()),
        }
    }

    /// The paths on a net.
    pub fn paths_on<'a>(&'a self, net: &'a str) -> impl Iterator<Item = (usize, &'a PathSpec)> + 'a {
        self.paths.iter().enumerate().filter(move |(_, p)| p.net == net)
    }

    /// The pour of a net on a layer.
    pub fn plane(&self, net: &str) -> Vec<&str> {
        self.planes.iter().filter(|(n, _)| n == net).map(|(_, l)| l.as_str()).collect()
    }
}

fn order(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

fn class_id(class: &mut HashMap<String, usize>, nets: &[String]) -> usize {
    if let Some(c) = nets.iter().find_map(|n| class.get(n)) {
        return *c;
    }
    let id = class.values().copied().max().map_or(0, |m| m + 1);
    for net in nets {
        class.insert(net.clone(), id);
    }
    id
}

/// The tee disc's radius: two legs of width `w` leaving a point in octile directions (at least 45° apart, direction
/// §0.7) stay within the clearance `c` of each other until their centres are (c + w) / (2 sin 22.5°) from it; the
/// disc reaches that less `c`. It holds every contact of two such legs (their copper touches no farther than
/// w / (2 sin 22.5°) from the point, which the disc exceeds by c (1 / (2 sin 22.5°) − 1)). Rounded up to the
/// nanometre.
pub fn tee_radius(c: Nm, w: Nm) -> Nm {
    let r = (c + w) as f64 / (2.0 * (22.5f64).to_radians().sin()) - c as f64;
    r.ceil() as Nm
}

fn paths(n: &mut Numbers, design: &Design, c: &Compiled, merged: &[Requirement]) {
    let pads_of = |text: &str| -> Vec<String> { PadRef::parse(text).map(|p| design.station_pads(&p)).unwrap_or_default() };
    // The impedance band per (req, layer).
    let mut band: HashMap<(String, String), (Nm, Nm)> = HashMap::new();
    for line in &c.lines {
        if let Some((lo, hi)) = line.band {
            band.insert((line.req.clone(), line.layer.clone()), (nm(lo.min(hi)), nm(lo.max(hi))));
        }
    }
    let mut tee_at: BTreeMap<(String, String), usize> = BTreeMap::new();
    // The stations compile built a tee at (a lead's `to` is `tee(STATION)`), on any Path of the net: a second Path
    // ending at the station has its trunk there and no leads of its own.
    let teed: Vec<(String, String)> = c
        .paths
        .iter()
        .flat_map(|cp| cp.links.iter().filter(|l| l.lead).filter_map(move |l| {
            l.to.strip_prefix("tee(").and_then(|x| x.strip_suffix(')')).map(|s| (cp.net.clone(), s.to_string()))
        }))
        .collect();
    for cp in &c.paths {
        let Some(r) = merged.iter().find(|r| r.id == cp.req) else { continue };
        let (Subject::Path { stations, .. }, ReqBody::Path { amps, draws, vias, vias_max, length_mm, sense, .. }) = (&r.subject, &r.body)
        else {
            continue;
        };
        let p = n.paths.len();
        let amps_written = amps.is_some() || !draws.is_empty();
        n.paths.push(PathSpec {
            req: cp.req.clone(),
            net: cp.net.clone(),
            stations: stations.iter().map(|s| design.station_pads(s)).collect(),
            links: Vec::new(),
            sense: *sense,
            amps: amps_written,
            vias_max: vias_max.as_ref().map(|v| v.value.max(0.0) as u32),
            vias_allowed: *vias != Some(false) && vias_max.as_ref().is_none_or(|m| m.value > 0.0),
            length_mm: length_mm.as_ref().map(|v| v.value),
            pour: cp.pour.clone(),
        });
        for cl in &cp.links {
            let key = LinkKey { from: cl.from.clone(), to: cl.to.clone() };
            let teed = |s: &str| teed.contains(&(cp.net.clone(), s.to_string()));
            let (role, tee, from, to) = if cl.lead {
                let st = cl.to.strip_prefix("tee(").and_then(|x| x.strip_suffix(')')).map(str::to_string);
                (Role::Lead, st, pads_of(&cl.from), Vec::new())
            } else if teed(&cl.from) {
                (Role::Trunk, Some(cl.from.clone()), Vec::new(), pads_of(&cl.to))
            } else if teed(&cl.to) {
                (Role::Trunk, Some(cl.to.clone()), pads_of(&cl.from), Vec::new())
            } else {
                (Role::Link, None, pads_of(&cl.from), pads_of(&cl.to))
            };
            let widths = cl
                .layers
                .iter()
                .map(|lw| {
                    let mut w = match &lw.width {
                        None => Width {
                            nominal: Some(n.fab.track_min),
                            min: Some(n.fab.track_min),
                            max: None,
                            why: "the link asks no width (no current, no impedance): the fab's narrowest track (direction §5b, the class floor)".into(),
                        },
                        some => width_of(some),
                    };
                    if let Some((lo, hi)) = band.get(&(cp.req.clone(), lw.layer.clone())) {
                        w = Width { nominal: w.nominal, min: Some(*lo), max: Some(*hi), why: format!("the impedance band of {} on {}", cp.req, lw.layer) };
                    }
                    (lw.layer.clone(), w)
                })
                .collect();
            let li = n.links.len();
            n.links.push(LinkSpec {
                key,
                net: cp.net.clone(),
                path: p,
                role,
                from,
                to,
                tee: tee.clone(),
                widths,
                vias_per_change: cl.vias_per_change.as_ref().map(|d| d.value.max(1.0) as u32),
                one_via_drill: cl.one_via_drill.as_ref().map(|d| nm(d.value)),
            });
            n.paths[p].links.push(li);
            if let Some(t) = tee {
                let k = (cp.net.clone(), t.clone());
                let ti = *tee_at.entry(k).or_insert_with(|| {
                    n.tees.push(TeeSpec {
                        station: t.clone(),
                        net: cp.net.clone(),
                        pads: PadRef::parse(&t).map(|p| design.station_pads(&p)).unwrap_or_default(),
                        leads: Vec::new(),
                        trunks: Vec::new(),
                        span: 0,
                        clearance: 0,
                        width: 0,
                        radius: 0,
                        amps: false,
                    });
                    n.tees.len() - 1
                });
                if role == Role::Lead {
                    n.tees[ti].leads.push(li);
                } else {
                    n.tees[ti].trunks.push(li);
                }
                n.tees[ti].amps |= amps_written;
            }
        }
    }
}

/// The tees' spans and discs, once the pads are placed (they need the pads' centres and the links' widths).
pub fn finish_tees(n: &mut Numbers, centre: &dyn Fn(&str) -> Option<(Nm, Nm)>) {
    for t in 0..n.tees.len() {
        let pts: Vec<(Nm, Nm)> = n.tees[t].pads.iter().filter_map(|p| centre(p)).collect();
        let mut span: f64 = 0.0;
        for a in &pts {
            for b in &pts {
                span = span.max((((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt());
            }
        }
        n.tees[t].span = span.floor() as Nm;
        let w = n.tees[t]
            .leads
            .iter()
            .chain(n.tees[t].trunks.iter())
            .flat_map(|&l| n.links[l].widths.values().filter_map(|w| w.min))
            .max()
            .unwrap_or(n.fab.track_min);
        let net = n.tees[t].net.clone();
        let c = n.clearance(&net, &net, 0, "clearance_min").mm;
        n.tees[t].clearance = c;
        n.tees[t].width = w;
        n.tees[t].radius = tee_radius(c, w);
    }
}

impl TeeSpec {
    /// The disc's radius for copper `w` wide at the point: the legs of the widest of it and the compiled width touch
    /// until that far from the point (`tee_radius`).
    pub fn radius_for(&self, w: Nm) -> Nm {
        tee_radius(self.clearance, self.width.max(w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Python's known answer (`constraints.tee_radius`'s docstring): 0.584 mm for a 0.2 mm clearance and 0.4 mm
    /// tracks: (0.2 + 0.4) / (2 sin 22.5°) - 0.2.
    #[test]
    fn the_tee_disc_is_pythons_known_answer() {
        let r = tee_radius(200_000, 400_000) as f64 / 1e6;
        assert!((r - 0.584).abs() < 0.0005, "{r}");
        assert_eq!(tee_radius(200_000, 400_000), 583_938);
    }
}
