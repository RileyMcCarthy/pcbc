//! The copper verdicts (docs/rust-architecture.md §24.6): a property passes or fails only on a measurement, at stage
//! `route`. A Path's topology, vias and length are measured whole once every link is joined; its current and impedance
//! fail on a measured breach and otherwise stay `not_checked` for verify (the solved current is ngspice's, the
//! impedance openEMS's), with the widths as evidence; a net's clearance fails on any clearance item naming it, and
//! passes only when the net is routed whole and KiCad's DRC ran on the copper with the generated rules and neither it
//! nor the judge found one.

use crate::judge::Judge;
use pcbc_model::num::Quantity;
use pcbc_model::verdict::Measure;
use pcbc_model::{By, Design, Keep, Property, ReqBody, Stage, Status, Subject, Unit, Verdict};
use std::collections::BTreeSet;

/// What KiCad's DRC said about the copper, as the verdicts need it.
#[derive(Clone, Debug, Default)]
pub struct Kicad {
    /// The DRC ran on the routed board with the generated rules.
    pub ran: bool,
    /// The nets (the design's names) a clearance item named.
    pub clearance_nets: BTreeSet<String>,
    /// Each clearance item: the nets it names (the design's), the clearance its rule asks and the one it found (mm;
    /// None where KiCad states none, a short), and its items' uuids.
    pub clearances: Vec<Clearance>,
    /// KiCad's unconnected items: the plane's assumed connectivity is checked by them.
    pub unconnected: usize,
}

/// One clearance item of KiCad's DRC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clearance {
    pub nets: Vec<String>,
    pub required_mm: Option<f64>,
    pub actual_mm: Option<f64>,
    pub uuids: Vec<String>,
    pub words: String,
}

const JUDGE: &str = "pcbc judge (exact geometry on integer nm)";

fn count(v: f64) -> Quantity {
    Quantity { value: v, unit: Unit::Count }
}

fn mm(v: f64) -> Quantity {
    Quantity { value: pcbc_model::num::round_to(v, 6), unit: Unit::Mm }
}

fn measure(name: &str, measured: Option<Quantity>, limit: Option<Quantity>) -> Measure {
    Measure::new(name, measured, limit)
}

/// Refine the verdicts with what the copper measured.
pub fn refine(verdicts: &mut [Verdict], design: &Design, j: &Judge, kicad: &Kicad) {
    let n = &j.numbers;
    for path in &n.paths {
        let Some(r) = j.nets.get(&path.net) else { continue };
        let states: Vec<_> = path.links.iter().filter_map(|l| r.links.get(l)).collect();
        let joined = states.iter().filter(|s| s.joined).count();
        let all = joined == path.links.len() && !path.links.is_empty();
        let breaks = |p: Property| -> Vec<&str> { r.breaks.iter().filter(|(q, pp, _)| *q == path.req && *pp == p).map(|(_, _, m)| m.as_str()).collect() };
        let vias: u32 = states.iter().map(|s| s.vias).sum();
        let length: f64 = states.iter().map(|s| s.length_mm).sum();
        let plane = if j.numbers.plane(&path.net).is_empty() {
            String::new()
        } else if kicad.ran && kicad.unconnected == 0 {
            "; the plane's connectivity confirmed by KiCad's fill (no unconnected item)".into()
        } else {
            "; connectivity through the plane assumed until KiCad fills it".into()
        };
        for v in verdicts.iter_mut().filter(|v| v.req == path.req && v.status == Status::NotChecked && v.stage == Stage::Verify) {
            match v.property {
                Property::Topology => {
                    let b = breaks(Property::Topology);
                    v.evidence.push(measure("links joined by their own copper", Some(count(joined as f64)), Some(count(path.links.len() as f64))).keeps(Keep::AtLeast));
                    v.stage = Stage::Route;
                    v.checker = Some(JUDGE.into());
                    v.by = vec![By::Pcbc];
                    if b.is_empty() && all {
                        v.status = Status::Pass;
                        v.reason = format!("every link joins its stations, and no junction or tee rule breaks{plane}");
                    } else {
                        v.status = Status::Fail;
                        v.reason = b.first().map(|m| m.to_string()).unwrap_or_else(|| format!("{} of {} links joined", joined, path.links.len()));
                    }
                }
                Property::Vias => {
                    let limit = if path.vias_allowed { path.vias_max } else { Some(0) };
                    v.evidence.push(measure("vias on the Path's copper", Some(count(f64::from(vias))), limit.map(|m| count(f64::from(m)))).keeps(Keep::AtMost));
                    let b = breaks(Property::Vias);
                    if !b.is_empty() {
                        v.status = Status::Fail;
                        v.stage = Stage::Route;
                        v.checker = Some(JUDGE.into());
                        v.by = vec![By::Pcbc];
                        v.reason = b[0].to_string();
                    } else if all {
                        v.status = Status::Pass;
                        v.stage = Stage::Route;
                        v.checker = Some(JUDGE.into());
                        v.by = vec![By::Pcbc];
                        v.reason = format!("{vias} via(s) on the Path's copper");
                    }
                }
                Property::Length => {
                    if let Some(limit) = path.length_mm {
                        v.evidence.push(measure("the Path's copper length", Some(mm(length)), Some(mm(limit))).keeps(Keep::AtMost));
                        if all {
                            v.status = if length <= limit { Status::Pass } else { Status::Fail };
                            v.stage = Stage::Route;
                            v.checker = Some(JUDGE.into());
                        v.by = vec![By::Pcbc];
                            v.reason = format!("{length:.3} mm of copper against {limit} mm");
                        }
                    }
                }
                Property::Current | Property::Impedance => {
                    for l in &path.links {
                        let spec = &n.links[*l];
                        for (layer, w) in &spec.widths {
                            if let Some(min) = w.min {
                                v.evidence.push(measure(&format!("{} width on {layer} (the least it may be)", spec.key), None, Some(mm(pcbc_model::layout::mm(min)))).keeps(Keep::AtLeast));
                            }
                        }
                    }
                    let b = breaks(v.property);
                    if !b.is_empty() {
                        v.status = Status::Fail;
                        v.stage = Stage::Route;
                        v.checker = Some(JUDGE.into());
                        v.by = vec![By::Pcbc];
                        v.reason = b[0].to_string();
                    }
                }
                _ => {}
            }
        }
    }
    // Clearance and separation, by the nets they name.
    let found = j.clearance_nets();
    for req in pcbc_model::merged(&design.spec) {
        let (nets, property): (Vec<String>, Property) = match (&req.subject, &req.body) {
            (Subject::Net { net }, ReqBody::NetReq { .. }) | (Subject::Rail { net }, ReqBody::Rail { .. }) => (vec![net.clone()], Property::Clearance),
            (Subject::NetToNet { victim, aggressor }, ReqBody::KeepAway { .. }) => (vec![victim.clone(), aggressor.clone()], Property::Separation),
            _ => continue,
        };
        let unrouted: Vec<&String> = nets.iter().filter(|x| j.open().iter().any(|o| &o.net == *x)).collect();
        for v in verdicts.iter_mut().filter(|v| v.req == req.id && v.property == property && v.status == Status::NotChecked && v.stage == Stage::Verify) {
            let by_judge = nets.iter().any(|x| found.contains(x));
            let by_kicad = nets.iter().any(|x| kicad.clearance_nets.contains(x));
            let found_any = by_judge || by_kicad;
            if !found_any && !unrouted.is_empty() {
                // Nothing found on copper that is not all there yet: no pass.
                v.reason = format!("{} is not routed whole yet: a clearance passes only on the finished net", unrouted.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
                continue;
            }
            if by_judge || by_kicad {
                v.status = Status::Fail;
                v.stage = Stage::Route;
                v.checker = Some(if by_kicad { "KiCad DRC (rules generated from the requirement)".into() } else { JUDGE.into() });
                v.by = [(by_kicad, By::Kicad), (by_judge, By::Pcbc)].into_iter().filter_map(|(found, by)| found.then_some(by)).collect();
                v.reason = format!("a clearance item names {}", nets.join(", "));
                // KiCad's items on these nets, the nearest first: the measure that fails the verdict, with its items.
                let mut items: Vec<&Clearance> = kicad.clearances.iter().filter(|c| c.nets.iter().any(|x| nets.contains(x))).collect();
                items.sort_by(|a, b| a.actual_mm.unwrap_or(0.0).total_cmp(&b.actual_mm.unwrap_or(0.0)).then(a.words.cmp(&b.words)));
                for c in items {
                    v.evidence.push(
                        measure(&format!("KiCad DRC: {}", c.words), Some(mm(c.actual_mm.unwrap_or(0.0))), c.required_mm.map(mm)).keeps(Keep::AtLeast).on(c.uuids.clone()),
                    );
                }
            } else if kicad.ran {
                v.status = Status::Pass;
                v.stage = Stage::Route;
                v.checker = Some("KiCad DRC (rules generated from the requirement) and pcbc judge".into());
                v.by = vec![By::Kicad, By::Pcbc];
                v.reason = format!("no clearance item names {} on the copper as laid", nets.join(", "));
            }
        }
    }
}

impl Judge {
    /// The nets a clearance finding names.
    pub fn clearance_nets(&self) -> BTreeSet<String> {
        self.clearance_items().into_iter().flat_map(|(a, b)| [a, b]).flatten().collect()
    }
}
