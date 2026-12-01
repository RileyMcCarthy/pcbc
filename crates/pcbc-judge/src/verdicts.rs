//! The copper verdicts (docs/rust-architecture.md §24.6): a property passes or fails only on a measurement, at stage
//! `route`. A Path's topology, vias and length are measured whole once every link is joined; its current and impedance
//! fail on a measured breach and otherwise stay `not_checked` for verify (the solved current is ngspice's, the
//! impedance openEMS's), with the widths as evidence. A net's clearance and a KeepAway's separation are KiCad DRC's,
//! with no verdict (§37.18): KiCad's DRC holds them, beside pcbc, by the rules pcbc writes.

use crate::judge::Judge;
use pcbc_model::num::Quantity;
use pcbc_model::verdict::Measure;
use pcbc_model::{By, Keep, Property, Stage, Status, Unit, Verdict};
use std::collections::BTreeSet;

/// What KiCad's DRC said about the copper, as the verdicts need it: whether it ran, and its unconnected items, which a
/// plane's assumed connectivity is checked by. (Its clearance items are its own findings: no verdict reads them.)
#[derive(Clone, Debug, Default)]
pub struct Kicad {
    /// The DRC ran on the routed board with the generated rules.
    pub ran: bool,
    /// KiCad's unconnected items: the plane's assumed connectivity is checked by them.
    pub unconnected: usize,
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
pub fn refine(verdicts: &mut [Verdict], j: &Judge, kicad: &Kicad) {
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
}

impl Judge {
    /// The nets a clearance finding names.
    pub fn clearance_nets(&self) -> BTreeSet<String> {
        self.clearance_items().into_iter().flat_map(|(a, b)| [a, b]).flatten().collect()
    }
}
