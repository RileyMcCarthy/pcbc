//! The verdicts of v1 on a model's board (docs/rust-architecture.md §25.8):
//!
//! - V3 span: the farthest two pad centres of the net against the limit, exact on nm (`pcbc_geom::span`, the function
//!   place holds a placement to), with the copper's extent and its area per layer as evidence;
//! - V4 current and V5 vias: `width`, hop by hop, on the copper the inference gives each link. Each is decided by
//!   `decide` over its two methods (§25.7); a hop passes when both hold and fails when either fails;
//! - V6 topology: the inference's links (open, station order, tees, the junction rules), each bypass stated with how
//!   far it reaches past its station pad, its width and its length.
//!
//! The properties no v1 verdict here judges (a net's clearance, a KeepAway's separation, a Path's length and via
//! count) are the judge's and KiCad's (`pcbc_judge::verdicts::refine`).

use crate::decide::{self, Call, Said};
use crate::raster::Raster;
use crate::width::{self, Inputs};
use pcbc_judge::scene::What;
use pcbc_judge::Judge;
use pcbc_kicad::KicadBoard;
use pcbc_model::layout::{mm, Nm};
use pcbc_model::num::{round_to, Quantity};
use pcbc_model::verdict::Measure;
use pcbc_model::{Design, Fact, Keep, NetKind, Property, ReqBody, Stage, Status, Subject, Unit, Verdict};
use std::collections::BTreeSet;

const SPAN: &str = "pcbc_geom::span: the farthest two pad centres, exact on integer nm";
const EXACT: &str = "exact item cores and the isolated narrow cut, on integer nm";
const RASTER: &str = "0.01 mm raster with a distance transform";
const BARRELS: &str = "the minimum cut of the barrels, IPC-2221B's internal curve on each (Brooks and Adam 2021 ch. 9)";
const BARRELS_RASTER: &str = "the minimum cut of the barrels on the 0.01 mm raster's pieces";

fn q(value: f64, unit: Unit) -> Quantity {
    Quantity { value: round_to(value, 6), unit }
}

fn q_mm(v: f64) -> Quantity {
    q(v, Unit::Mm)
}

/// The fills a fill-dependent verdict was judged on, as its checker names them (§25.7 Records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fill {
    /// The fills the project saved.
    Saved,
    /// KiCad's refill in the arbiter's run, by KiCad's version.
    Refilled(String),
}

impl Fill {
    pub fn words(&self) -> String {
        match self {
            Fill::Saved => "on the saved fill".into(),
            Fill::Refilled(v) => format!("on KiCad {v}'s refill"),
        }
    }
}

/// Every verdict of the spec, judged on the board: V3, V4/V5 and V6 here, the rest by the judge's refinement.
pub fn judge(design: &Design, verdicts: &[Verdict], j: &Judge, k: &KicadBoard, kicad: &pcbc_judge::verdicts::Kicad, fill: &Fill) -> (Vec<Verdict>, Vec<Fact>) {
    // A Reference two footprints carry maps no spec part onto the board (parity says which): nothing is judged on it.
    let dup: Vec<&str> = crate::parity::duplicated(k).into_keys().collect();
    if !dup.is_empty() {
        let why = format!("not judged: [parity.duplicate_reference] the board carries {} on several footprints", dup.join(", "));
        let out = verdicts
            .iter()
            .map(|v| if v.status == Status::NotChecked && v.stage != Stage::Spec { Verdict { stage: Stage::Verify, reason: why.clone(), ..v.clone() } } else { v.clone() })
            .collect();
        return (out, Vec::new());
    }
    let mut refined = verdicts.to_vec();
    pcbc_judge::verdicts::refine(&mut refined, design, j, kicad);
    let mut facts = Vec::new();
    let mut out = Vec::new();
    let loops = crate::loops::Loops::new(design, j, k);
    // A Pair's copper, measured once for its three verdicts.
    let mut pairs: std::collections::BTreeMap<String, crate::pair::Measured> = std::collections::BTreeMap::new();
    for (v, r) in verdicts.iter().zip(refined) {
        let open = v.status == Status::NotChecked && v.stage != Stage::Spec && v.stage != Stage::Compile;
        let Some(req) = design.spec.iter().find(|x| x.id == v.req) else {
            out.push(r);
            continue;
        };
        let mine = match (v.property, &req.subject, &req.body) {
            (Property::Span, Subject::Net { net }, ReqBody::NetReq { span_mm: Some(limit), .. }) if open => {
                Some(span(v, net, limit.value, j, k))
            }
            (Property::Current, _, ReqBody::Path { amps: Some(a), temp_rise_c: Some(rise), reference, .. }) if open => {
                Some(current(v, design, &Stated { amps: a.value, rise: rise.value, reference: reference.as_deref() }, j, fill, &mut facts))
            }
            (Property::Topology, _, ReqBody::Path { .. }) if v.status == Status::NotChecked && v.stage == Stage::Verify => Some(topology(v, j)),
            // A pair's copper is judged whether or not compile could size it: a gap compile lacks stops the sizing only.
            (Property::Impedance | Property::Uncoupled | Property::Skew, Subject::Pair { p, n }, ReqBody::Pair { z_diff_ohm, z_tol_pct, uncoupled_mm, skew_ps, reference, .. })
                if v.status == Status::NotChecked && v.stage != Stage::Spec =>
            {
                let stated = PairStated {
                    z: z_diff_ohm.as_ref().map(|x| x.value),
                    tol: z_tol_pct.as_ref().map(|x| x.value),
                    uncoupled: uncoupled_mm.as_ref().map(|x| x.value),
                    skew: skew_ps.as_ref().map(|x| x.value),
                    reference: reference.as_deref(),
                };
                let m = pairs.entry(v.req.clone()).or_insert_with(|| {
                    let namer = crate::full::kicad_namer(k);
                    let reference = crate::pair::reference_nets(design, stated.reference, &namer);
                    let m = crate::pair::measure(design, j, &namer(p), &namer(n), &reference, stated.tol.map(|t| t / 100.0));
                    if !m.unmeasured.is_empty() {
                        facts.push(
                            Fact::error(
                                "pair.member_copper",
                                format!("{}: {} of the members is copper V8 does not measure (sections and lengths are read on straight legs)", v.req, m.unmeasured.join(", ")),
                            )
                            .req(&v.req)
                            .items(m.unmeasured.clone()),
                        );
                    }
                    m
                });
                Some(pair(v, m, (p, n), &stated, fill, &mut facts))
            }
            (Property::Under, Subject::Part { reference }, body @ ReqBody::Under { .. }) if open => Some(under(v, design, j, k, &loops, reference, body, fill, &mut facts)),
            (Property::Inductance, Subject::Loop { pads }, ReqBody::Loop { max_nh }) if open || blocker(v) == Some("loop.no_budget") => {
                Some(inductance(v, &loops, k, pads, max_nh.as_ref().map(|n| n.value), fill, &mut facts))
            }
            _ => None,
        };
        out.push(mine.unwrap_or(r));
    }
    (out, facts)
}

/// The code of the fact that stopped a verdict at the spec (`not judged: [code] …`, as check writes it).
fn blocker(v: &Verdict) -> Option<&str> {
    (v.stage == Stage::Spec).then(|| v.reason.strip_prefix("not judged: [")?.split(']').next()).flatten()
}

fn judged(v: &Verdict, status: Status, checker: &str, evidence: Vec<Measure>, reason: String) -> Verdict {
    Verdict { status, stage: Stage::Verify, checker: Some(checker.into()), evidence, reason, ..v.clone() }
}

/// The board's name of a spec net: itself, or KiCad's root-sheet `/NAME`.
fn board_net(k: &KicadBoard, net: &str) -> String {
    crate::full::kicad_namer(k)(net)
}

/// V3: the farthest two pad centres of the net.
fn span(v: &Verdict, net: &str, limit: f64, j: &Judge, k: &KicadBoard) -> Verdict {
    let name = board_net(k, net);
    let pads: Vec<(String, (Nm, Nm))> = k
        .footprints
        .iter()
        .flat_map(|f| f.pads.iter().filter(|p| p.net.as_deref() == Some(name.as_str())).map(move |p| (format!("{}.{}", f.reference, p.geom.number), p.board_at)))
        .collect();
    let pts: Vec<(Nm, Nm)> = pads.iter().map(|p| p.1).collect();
    let Some(f) = pcbc_geom::span::farthest(&pts) else {
        return judged(v, Status::NotChecked, SPAN, vec![], format!("{net} has fewer than two pads on {}", k.file));
    };
    let d = f.mm();
    let (a, b) = (&pads[f.a].0, &pads[f.b].0);
    // The pad centres are whole nanometres and the limit is one, so the comparison is exact and never undecided.
    let mut evidence = vec![Measure::new(format!("the farthest two pad centres of {net}: {a} and {b}"), Some(q_mm(d)), Some(q_mm(limit))).within(d, d).keeps(Keep::AtMost).on([a.clone(), b.clone()])];
    evidence.extend(extent(j, &name));
    let status = if f.within((limit * 1e6).round() as Nm) { Status::Pass } else { Status::Fail };
    let reason = format!("{net}'s pads {a} and {b} are {d:.3} mm apart, centre to centre; {net}'s span is {limit} mm");
    judged(v, status, SPAN, evidence, reason)
}

/// The net's copper: its extent (the farthest two points of it) and its area per layer on the raster.
fn extent(j: &Judge, net: &str) -> Vec<Measure> {
    let items: Vec<&pcbc_judge::scene::Item> = j.scene.by_net.get(net).into_iter().flatten().filter_map(|i| j.scene.item(*i)).collect();
    let mut pts: Vec<((f64, f64), f64)> = Vec::new();
    for it in &items {
        for s in &it.copper {
            pts.extend(s.core.points().into_iter().map(|p| ((p.0 as f64, p.1 as f64), s.r as f64)));
        }
        if let Some(r) = &it.area {
            pts.extend(r.rings().iter().flatten().map(|p| ((p.0 as f64, p.1 as f64), 0.0)));
        }
    }
    let mut far = 0.0f64;
    for (x, (p, r)) in pts.iter().enumerate() {
        for (q, s) in &pts[x + 1..] {
            far = far.max(((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt() + r + s);
        }
    }
    let mut out = vec![Measure::new(format!("{net}'s copper extent (its farthest two points)"), Some(q_mm(far / 1e6)), None)];
    let Some(bbox) = items.iter().map(|i| i.bbox).reduce(|a, b| a.union(&b)) else { return out };
    let layers = j.numbers.copper.len();
    let mut r = Raster::new(&bbox, width::CELL, layers);
    for it in &items {
        for l in (0..layers).filter(|l| it.on(*l)) {
            for s in &it.copper {
                r.paint(l, s);
            }
            if let Some(a) = &it.area {
                r.paint_region(l, a);
            }
        }
    }
    for (l, name) in j.numbers.copper.iter().enumerate() {
        out.push(Measure::new(format!("{net}'s copper area on {name} (0.01 mm raster)"), Some(q(r.area_mm2(l), Unit::Mm2)), None));
    }
    out
}

const LOOP: &str = "pcbc_physics::loop_measure (Hoer and Love 1965; Ruehli 1972; Grover 1946; Campbell 1915; Paul 2010), an upper bound: [L/1.19, L]";

/// V7: a Loop's inductance on the board's copper and fills; its area, nH per step and routes always reported.
#[allow(clippy::too_many_arguments)]
fn inductance(v: &Verdict, loops: &crate::loops::Loops<'_>, k: &KicadBoard, pads: &[pcbc_model::PadRef], max_nh: Option<f64>, fill: &Fill, facts: &mut Vec<Fact>) -> Verdict {
    let checker = format!("{LOOP}, {}", fill.words());
    let Some(m) = loops.measure(&v.req, pads) else {
        return judged(v, Status::NotChecked, &checker, vec![], format!("{} names a pad the board does not have (parity)", v.req));
    };
    let mut evidence = vec![Measure::new("the loop's area, its routed chain projected onto the board", m.area_mm2.map(|a| q(a, Unit::Mm2)), None)];
    evidence.push(Measure::new(format!("the loop's copper: {} conductors, {} via(s)", m.conductors, m.vias), Some(q_mm(m.copper_mm)), None));
    for (step, nh) in &m.by_step {
        evidence.push(Measure::new(format!("{step}: its share of the loop"), Some(q(*nh, Unit::NH)), None));
    }
    if let Some(d) = m.displaced {
        evidence.push(Measure::new("the share of the return over no plane copper", Some(q(d, Unit::Ratio)), Some(q(pcbc_physics::loop_measure::DISPLACED_MAX, Unit::Ratio))).keeps(Keep::AtMost));
    }
    let limit = max_nh.map(|x| q(x, Unit::NH));
    let Some(nh) = m.nh else {
        facts.push(Fact::warning("loop.withheld", format!("{}: no number on {}: {}", v.req, k.file, m.fact)).req(&v.req));
        evidence.push(Measure::new("the loop's inductance", None, limit).keeps(Keep::AtMost));
        let stage = if max_nh.is_some() { Stage::Verify } else { v.stage };
        return Verdict { stage, ..judged(v, Status::NotChecked, &checker, evidence, format!("withheld: {}", m.fact)) };
    };
    let lo = nh / crate::loops::UPPER_BOUND_FACTOR;
    evidence.insert(0, Measure::new(format!("the loop's inductance ({})", m.reference), Some(q(nh, Unit::NH)), limit).within(lo, nh).keeps(Keep::AtMost));
    let Some(budget) = max_nh else {
        return Verdict { stage: v.stage, ..judged(v, Status::NotChecked, &checker, evidence, format!("{}; at most {nh:.3} nH, area {:.3} mm²", v.reason, m.area_mm2.unwrap_or(0.0))) };
    };
    let (status, fact) = decide::decide(&[Said::new(LOOP, decide::call(lo, nh, decide::Limit::AtMost(budget)))], &v.req, "inductance", "openEMS");
    facts.extend(fact);
    let reason = format!("at most {nh:.3} nH (at least {lo:.3}) against {budget} nH; area {:.3} mm²", m.area_mm2.unwrap_or(0.0));
    judged(v, status, &checker, evidence, reason)
}

const UNDER: &str = "pcbc_geom::clip: centre lines, vias and fills inside the region, exact on integer nm";

/// V9: what runs under a part.
#[allow(clippy::too_many_arguments)]
fn under(v: &Verdict, design: &Design, j: &Judge, k: &KicadBoard, loops: &crate::loops::Loops<'_>, reference: &str, body: &ReqBody, fill: &Fill, facts: &mut Vec<Fact>) -> Verdict {
    let namer = crate::full::kicad_namer(k);
    if let ReqBody::Under { body: Some(b), .. } = body {
        if let Some(words) = crate::under::body_check(design, reference, b) {
            facts.push(Fact::warning("under.body_check", format!("{}: {words}", v.req)).req(&v.req));
        }
    }
    let m = crate::under::measure(design, j, k, loops, reference, body, &namer);
    let checker = format!("{UNDER}; fills {}", fill.words());
    if !m.missing.is_empty() {
        return judged(v, Status::NotChecked, &checker, vec![], m.missing.join("; "));
    }
    let mut evidence = Vec::new();
    let mut found = Vec::new();
    for (net, layer, len) in &m.tracks {
        evidence.push(Measure::new(format!("{net}'s track centre line under {reference} on {layer}"), Some(q_mm(len / 1e6)), Some(q_mm(0.0))).within(len / 1e6, len / 1e6).keeps(Keep::AtMost));
        found.push(format!("{net} {:.3} mm on {layer}", len / 1e6));
    }
    for (key, len) in &m.routes {
        evidence.push(Measure::new(format!("the route {key}'s centre line under {reference}"), Some(q_mm(len / 1e6)), Some(q_mm(0.0))).within(len / 1e6, len / 1e6).keeps(Keep::AtMost));
        if *len > 0.0 {
            found.push(format!("the route {key} {:.3} mm", len / 1e6));
        }
    }
    if !m.vias.is_empty() {
        evidence.push(Measure::new(format!("vias under {reference}: {}", m.vias.join(", ")), Some(q(m.vias.len() as f64, Unit::Count)), Some(q(0.0, Unit::Count))).keeps(Keep::AtMost).on(m.vias.iter().cloned()));
        found.push(format!("{} via(s)", m.vias.len()));
    }
    for (name, net, layer) in &m.copper {
        evidence.push(Measure::new(format!("{name} ({net}) shares area with the region under {reference} on {layer}"), None, None));
        found.push(format!("{name} ({net}) on {layer}"));
    }
    for (net, layer, area) in &m.fills {
        evidence.push(Measure::new(format!("{net}'s fill under {reference} on {layer} (0.05 mm raster)"), Some(q(*area, Unit::Mm2)), None));
        found.push(format!("{net}'s fill on {layer}"));
    }
    let (status, reason) = if m.clear() {
        (Status::Pass, format!("nothing the rule names runs under {reference}"))
    } else {
        (Status::Fail, format!("under {reference}: {}", found.join("; ")))
    };
    judged(v, status, &checker, evidence, reason)
}

/// What a Pair states.
struct PairStated<'a> {
    z: Option<f64>,
    tol: Option<f64>,
    uncoupled: Option<f64>,
    skew: Option<f64>,
    reference: Option<&'a str>,
}

/// V8: a Pair's impedance (its sections in the band, the rest within uncoupled_mm), its uncoupled length, its skew.
fn pair(v: &Verdict, m: &crate::pair::Measured, (p, n): (&str, &str), st: &PairStated<'_>, fill: &Fill, facts: &mut Vec<Fact>) -> Verdict {
    let checker = format!("pcbc pair sections on the board's copper; side ground and reference {}", fill.words());
    let mut evidence = vec![
        Measure::new(format!("{p}'s copper (its Path's links)"), Some(q_mm(m.member_mm[0])), None),
        Measure::new(format!("{n}'s copper (its Path's links)"), Some(q_mm(m.member_mm[1])), None),
        Measure::new(format!("stubs off {p} / {n}: {:.3} / {:.3} mm", m.stub_mm[0], m.stub_mm[1]), None, None),
    ];
    let (unc_lo, unc_hi) = m.uncoupled_mm;
    if !m.unmeasured.is_empty() {
        return judged(v, Status::NotChecked, &checker, evidence, format!("not judged: [pair.member_copper] {} is no straight leg", m.unmeasured.join(", ")));
    }
    match v.property {
        Property::Uncoupled => {
            let Some(budget) = st.uncoupled else { return v.clone() };
            evidence.insert(0, Measure::new("the larger member's copper, stubs included, outside its sections, and outside its surely coupled ones", Some(q_mm(unc_hi)), Some(q_mm(budget))).within(unc_lo, unc_hi).keeps(Keep::AtMost));
            let (status, fact) = decide::decide(&[Said::new(PAIR_LENGTHS, decide::call(unc_lo, unc_hi, decide::Limit::AtMost(budget)))], &v.req, "uncoupled length", "a field solver's coupling on the sections pcbc cannot call coupled");
            facts.extend(fact);
            judged(v, status, &checker, evidence, format!("{unc_lo:.3}-{unc_hi:.3} mm uncoupled against {budget} mm"))
        }
        Property::Skew => {
            let Some(budget) = st.skew else { return v.clone() };
            let times = match &m.time_ps {
                Ok(t) => *t,
                Err(why) => {
                    facts.push(Fact::warning("pair.skew_not_derived", format!("{}: {why}", v.req)).req(&v.req));
                    return judged(v, Status::NotChecked, &checker, evidence, format!("no flight time: {why}"));
                }
            };
            let skew = (times[0] - times[1]).abs();
            let (e1, e2) = (pcbc_physics::impedance::coupled_cpwg_interval(true).1, pcbc_physics::impedance::coupled_cpwg_interval(false).1);
            let (elo, ehi) = (e1.0.min(e2.0), e1.1.max(e2.1));
            let (lo, hi) = (skew * elo.min(1.0).sqrt(), skew * ehi.max(1.0).sqrt());
            evidence.insert(
                0,
                Measure::new(format!("the members' flight times outside their shared sections differ ({:.3} and {:.3} ps)", times[0], times[1]), Some(q(skew, Unit::Ps)), Some(q(budget, Unit::Ps)))
                    .within(lo, hi)
                    .keeps(Keep::AtMost),
            );
            let (status, fact) = decide::decide(&[Said::new("Σ L·√eeff / c per member", decide::call(lo, hi, decide::Limit::AtMost(budget)))], &v.req, "skew", "a field solver's eeff");
            facts.extend(fact);
            judged(v, status, &checker, evidence, format!("{skew:.3} ps between the members against {budget} ps; length difference {:.3} mm", (m.member_mm[0] - m.member_mm[1]).abs()))
        }
        _ => {
            let (Some(zd), Some(tol)) = (st.z, st.tol) else { return v.clone() };
            // The length not surely in the band is held to the uncoupled budget: without one the verdict is not checked
            // (the missing input is check's `pair.no_uncoupled`), never judged against nothing.
            let Some(budget) = st.uncoupled else {
                return judged(v, Status::NotChecked, &checker, evidence, "not judged: [pair.no_uncoupled] no uncoupled_mm= to hold the length not surely in the band to".into());
            };
            let band = (zd * (1.0 - tol / 100.0), zd * (1.0 + tol / 100.0));
            let within = Keep::Within { lo: band.0, hi: band.1 };
            let (mut sure, mut maybe) = (unc_lo, unc_lo);
            for s in &m.sections {
                let place = format!("{} {:.3} mm at ({}, {}): {}/{} mm at {:.3} mm", s.layer, s.length_mm, mm(s.from.0), mm(s.from.1), s.w_p, s.w_n, s.gap_mm);
                if let Some(why) = &s.not_derived {
                    let words = format!("{}: the section {place}: {why}", v.req);
                    let fact = match s.refused {
                        crate::pair::Refused::Asymmetric => Fact::warning("pair.asymmetric", words),
                        crate::pair::Refused::NoReference => Fact::warning("pair.no_reference", words),
                        crate::pair::Refused::Outside => Fact::warning("pair.outside_validity", words),
                    };
                    facts.push(fact.req(&v.req));
                    evidence.push(Measure::new(format!("section {place}: not derived"), None, Some(q(zd, Unit::Ohm))).keeps(within));
                    maybe += s.length_mm;
                    continue;
                }
                let (status, fact, said) = crate::pair::call(s, band, &v.req, &place);
                facts.extend(fact);
                let (lo, hi) = s.z.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, x| (a.0.min(x.1), a.1.max(x.2)));
                evidence.push(
                    Measure::new(format!("section {place}, side ground {:?}: Zdiff by {}", s.side, said.iter().map(|x| x.method.as_str()).collect::<Vec<_>>().join(" and ")), Some(q(0.5 * (lo + hi), Unit::Ohm)), Some(q(zd, Unit::Ohm)))
                        .within(lo, hi)
                        .keeps(within),
                );
                match status {
                    Status::Pass => {}
                    Status::Fail => {
                        sure += s.length_mm;
                        maybe += s.length_mm;
                    }
                    Status::NotChecked => maybe += s.length_mm,
                }
            }
            evidence.insert(0, Measure::new("the pair's length out of the band, uncoupled or not derived", Some(q_mm(maybe)), Some(q_mm(budget))).within(sure, maybe).keeps(Keep::AtMost));
            let (status, fact) = decide::decide(&[Said::new(PAIR_LENGTHS, decide::call(sure, maybe, decide::Limit::AtMost(budget)))], &v.req, "impedance", "openEMS on the sections not derived or not decided");
            facts.extend(fact);
            let reason = format!(
                "{} section(s), {unc_lo:.3} mm outside them; {sure:.3} mm surely out of the band {:.1}-{:.1} ohm or uncoupled, {maybe:.3} mm not surely in it, against {budget} mm",
                m.sections.len(),
                band.0,
                band.1,
            );
            judged(v, status, &checker, evidence, reason)
        }
    }
}

/// The method of a Pair's length verdicts: its sections and their structures on the board's copper, exact lengths.
const PAIR_LENGTHS: &str = "pcbc pair sections: exact lengths of the members' copper, each section called by its structures";

/// What a Path states of its current: the amps, the rise, and the reference net it names.
#[derive(Clone, Copy)]
struct Stated<'a> {
    amps: f64,
    rise: f64,
    reference: Option<&'a str>,
}

/// V4 and V5: every hop of the Path.
fn current(v: &Verdict, design: &Design, stated: &Stated<'_>, j: &Judge, fill: &Fill, facts: &mut Vec<Fact>) -> Verdict {
    let Stated { amps, rise, reference } = *stated;
    let Some(b) = &design.board else {
        return v.clone();
    };
    let Some(p) = j.numbers.paths.iter().position(|p| p.req == v.req) else {
        return v.clone();
    };
    let (layers, board_mm) = width::layers(&b.fab);
    let reference: BTreeSet<String> = match reference {
        Some(r) => [r.to_string()].into(),
        None => design.nets.iter().filter(|n| n.kind == NetKind::Ground).map(|n| n.name.clone()).collect(),
    };
    let inp = Inputs { j, layers: &layers, board_mm, standard: b.fab.width_standard, amps, rise, plating_mm: b.fab.limits.via_plating.value, reference };
    let net = j.numbers.paths[p].net.clone();
    let mut evidence = Vec::new();
    let mut statuses = Vec::new();
    let mut reasons = Vec::new();
    for hop in width::hops(&j.numbers, p) {
        let h = width::hop_width(&inp, &net, &hop);
        if !h.missing.is_empty() {
            reasons.push(format!("{}: not judged, the board has no pad {} (parity)", h.hop, h.missing.join(", ")));
            statuses.push(Status::NotChecked);
            continue;
        }
        let mut said = vec![Said::new(EXACT, h.exact)];
        let hi_req = h.required.1;
        let measured = h.narrowest.map(|w| q_mm(mm(w)));
        let mut m = Measure::new(format!("hop {}: the narrowest track of the widest route (exact)", h.hop), measured, Some(q_mm(hi_req))).keeps(Keep::AtLeast);
        if let Some(w) = h.narrowest {
            m = m.within(mm(w), mm(w)).on(h.narrowest_at.iter().cloned());
        }
        evidence.push(m);
        for n in &h.needs {
            let governs = if n.need.mm == n.need.ipc2221 { "IPC-2221B governs" } else { "IPC-2152 governs" };
            let under = n.plane_mm.map_or("no plane under it".to_string(), |p| format!("a plane {p} mm under it"));
            evidence.push(Measure::new(
                format!("hop {}: the width its current needs on {}, {under}: IPC-2221B {:.6} mm, IPC-2152 {:.6} mm; {governs}", h.hop, n.layer, n.need.ipc2221, n.need.ipc2152),
                None,
                Some(q_mm(n.need.mm)),
            )
            .keeps(Keep::AtLeast));
        }
        if let Some((c, w)) = h.raster {
            said.push(Said::new(RASTER, c));
            let cell = width::CELL as f64 / 1e6;
            let mut m = Measure::new(format!("hop {}: the widest route's narrowest width (0.01 mm raster)", h.hop), w.map(|x| q_mm(x / 1e6)), Some(q_mm(hi_req))).keeps(Keep::AtLeast);
            if let Some(x) = w {
                m = m.within(x / 1e6 - cell, x / 1e6 + cell);
            }
            evidence.push(m);
        }
        let (width_status, fact) = decide::decide(&said, &v.req, "current", RASTER);
        facts.extend(fact);
        facts.extend(h.facts.iter().cloned().map(|f| f.req(&v.req)));
        // V5 is a second condition on the same current, not a method of the width: the hop passes when both hold.
        let via_status = match &h.vias {
            None => Status::Pass,
            Some(cut) => {
                let total = cut.cut as f64 * cut.amps_each;
                evidence.push(
                    Measure::new(
                        format!("hop {}: the barrels its current must share, by the exact pieces ({}: {} of {} mm drill, {:.3} A each at {rise} °C)", h.hop, cut.barrels.join(", "), cut.cut, mm(cut.drill), cut.amps_each),
                        Some(q(total, Unit::A)),
                        Some(q(amps, Unit::A)),
                    )
                    .within(total, total)
                    .keeps(Keep::AtLeast)
                    .on(cut.barrels.iter().cloned()),
                );
                if cut.call == Call::Fail {
                    facts.push(
                        Fact::error(
                            "verify.via_current",
                            format!(
                                "hop {} of {} changes layer through {} barrel(s) of {} mm drill at its tightest ({}): {total:.3} A at {rise} °C against {amps} A",
                                h.hop,
                                v.req,
                                cut.cut,
                                mm(cut.drill),
                                cut.barrels.join(", ")
                            ),
                        )
                        .req(&v.req)
                        .items(cut.barrels.iter().cloned()),
                    );
                }
                let mut said = vec![Said::new(BARRELS, cut.call)];
                if let Some(rc) = cut.raster_cut {
                    let total = rc as f64 * cut.amps_each;
                    evidence.push(
                        Measure::new(format!("hop {}: the barrels its current must share by the raster's labelling ({rc})", h.hop), Some(q(total, Unit::A)), Some(q(amps, Unit::A)))
                            .within(total, total)
                            .keeps(Keep::AtLeast),
                    );
                    said.push(Said::new(BARRELS_RASTER, decide::call(total, total, decide::Limit::AtLeast(amps))));
                }
                let (status, fact) = decide::decide(&said, &v.req, "via current", BARRELS);
                facts.extend(fact);
                status
            }
        };
        let status = match (width_status, via_status) {
            (Status::Fail, _) | (_, Status::Fail) => Status::Fail,
            (Status::Pass, Status::Pass) => Status::Pass,
            _ => Status::NotChecked,
        };
        reasons.push(format!(
            "{} {}: {}{}",
            h.hop,
            status,
            h.narrowest.map_or("no route of copper".to_string(), |w| format!("{} mm narrowest against {:.6} mm", mm(w), hi_req)),
            h.vias.as_ref().map_or(String::new(), |c| format!("; {} barrel(s) carry {:.3} A against {amps} A", c.cut, c.cut as f64 * c.amps_each))
        ));
        statuses.push(status);
    }
    let status = if statuses.contains(&Status::Fail) {
        Status::Fail
    } else if !statuses.is_empty() && statuses.iter().all(|s| *s == Status::Pass) {
        Status::Pass
    } else {
        Status::NotChecked
    };
    let checker = format!("{EXACT}; {RASTER} where it cannot decide; {BARRELS}, and {BARRELS_RASTER}; widths by {:?} at {amps} A, {rise} °C; the plane {}", b.fab.width_standard, fill.words());
    judged(v, status, &checker, evidence, reasons.join("; "))
}

/// V6: the inference's links on the Path's net, and what they break.
fn topology(v: &Verdict, j: &Judge) -> Verdict {
    let Some(path) = j.numbers.paths.iter().find(|p| p.req == v.req) else { return v.clone() };
    let Some(r) = j.nets.get(&path.net) else {
        return judged(v, Status::Fail, "pcbc inference (§25.6)", vec![], format!("{} has no copper", path.net));
    };
    let joined = path.links.iter().filter(|l| r.links.get(l).is_some_and(|s| s.joined)).count();
    let mut evidence = vec![Measure::new("links joined by their own copper", Some(q(joined as f64, Unit::Count)), Some(q(path.links.len() as f64, Unit::Count))).keeps(Keep::AtLeast)];
    for s in r.shared.iter().filter(|s| s.links.iter().any(|l| path.links.contains(l))) {
        let Some((pad, depth)) = &s.bypass else { continue };
        let legs: Vec<(Nm, f64)> = s
            .items
            .iter()
            .filter_map(|i| j.scene.item(*i))
            .filter_map(|it| match (&it.what, it.copper.first().map(|c| &c.core)) {
                (What::Leg { track, .. }, Some(pcbc_geom::Core::Seg(a, b))) => {
                    Some((j.scene.copper.tracks[*track].width, (((b.0 - a.0) as f64).powi(2) + ((b.1 - a.1) as f64).powi(2)).sqrt()))
                }
                _ => None,
            })
            .collect();
        let width = legs.iter().map(|l| l.0).min();
        let length: f64 = legs.iter().map(|l| l.1).sum();
        let names: Vec<String> = s.items.iter().map(|i| j.scene.name(*i)).collect();
        evidence.push(
            Measure::new(
                format!(
                    "a bypass past {pad}: {} (width {}, length {:.3} mm)",
                    names.join(", "),
                    width.map_or("not one width".into(), |w| format!("{} mm", mm(w))),
                    length / 1e6
                ),
                Some(q_mm(depth / 1e6)),
                Some(q_mm(pcbc_judge::links::TAU as f64 / 1e6)),
            )
            .within(depth / 1e6 - 1e-6, depth / 1e6 + 1e-6)
            .keeps(Keep::AtMost)
            .on(names),
        );
    }
    let breaks: Vec<&str> = r.breaks.iter().filter(|(q, p, _)| *q == path.req && *p == Property::Topology).map(|(_, _, m)| m.as_str()).collect();
    let all = joined == path.links.len() && !path.links.is_empty();
    let (status, reason) = if breaks.is_empty() && all {
        (Status::Pass, "every link joins its stations, and no order, tee or junction rule breaks".to_string())
    } else {
        (Status::Fail, breaks.first().map(|m| m.to_string()).unwrap_or_else(|| format!("{joined} of {} links joined", path.links.len())))
    };
    judged(v, status, "pcbc link inference on the contact graph (§25.6)", evidence, reason)
}
