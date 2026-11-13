//! V8 (docs/rust-architecture.md §25.8, §25.8.2): a Pair on a model's board.
//!
//! - **Sections.** Legs of the two members on one layer, parallel, overlapping in projection, and not surely apart:
//!   each stretch of a P leg is paired with the nearest N leg beside it. Strips of one width are surely apart past the
//!   gap at which their coupling surely falls under the Pair's tolerance (`impedance::coupled_gaps`); such legs are no
//!   section, their copper uncoupled. A section is surely coupled when nothing stands beside it (the coupled
//!   microstrip's own structure, whose coupling `coupled_gaps` states) and its gap is at most the surely-coupled gap;
//!   otherwise its coupling is not known (side ground takes coupling from the strips; a strip outside
//!   Kirschning-Jansen). A section has a length, the members' widths (unequal is `pair.asymmetric`, not derived), the
//!   gap between their copper, and the side ground on each outer side, sampled every `SAMPLE` along it: the first
//!   reference-net copper (fills, tracks, pads, vias) a ray from the strip's outer edge meets within coupled CPWG's
//!   widest row; past it the structure is bounded by that row below and by none above.
//! - **Structures**, each refusing a geometry outside its validity (`pair.outside_validity`): coupled CPWG
//!   (`impedance::coupled_cpwg_bounds`, its openEMS rows' interval), and coupled microstrip where no reference copper
//!   stands within `REACH_H` heights of either strip at any sample (Kirschning-Jansen with Jansen's thickness, its own
//!   openEMS rows' ±5 %). Two methods are decided by §25.7.
//! - **Reference.** The return-share screen of `loop_measure::displaced` over the plane under the section's layer: past
//!   `DISPLACED_MAX` the section is not derived (`pair.no_reference`).
//! - **Lengths.** Each member's Path copper is the legs carrying its Path's links (all its legs when no Path names it);
//!   the legs in no link are its stubs. A member's uncoupled copper is all its copper, stubs too, outside its sections:
//!   a stub is copper of the line that no section holds in the band. The uncoupled length is the larger member's, and
//!   lies between its copper outside every section and its copper outside the surely coupled ones.
//! - **Copper V8 cannot measure.** Sections and lengths are read on straight legs; an arc, a fill or a copper drawing
//!   of a member is `pair.member_copper` (E), and the three verdicts are not checked.
//! - **Skew** is the difference of Σ L·√eeff / c over each member's Path copper. A section is the two members side by
//!   side, one length on both in one odd mode, so it adds the same time to both and cancels whatever its eeff; the skew
//!   is the members' copper outside the sections, each at Hammerstad-Jensen's microstrip eeff inside its validity, its
//!   interval the coupled CPWG rows' eeff ratios. Not derived when a leg lies outside the microstrip's validity or a
//!   layer the members run on has no stack.

use crate::decide::{self, Call, Limit, Said};
use pcbc_geom::clip::first_hit;
use pcbc_geom::{Core, Polygon, Shape};
use pcbc_judge::scene::What;
use pcbc_judge::Judge;
use pcbc_model::layout::{mm, Nm};
use pcbc_model::{Design, NetKind, StackItem};
use pcbc_physics::impedance::{self as z, Form, KJ_INTERVAL};
use pcbc_physics::inductance::Conductor;
use pcbc_physics::loop_measure::{displaced, Cover, DISPLACED_MAX};

/// How often the side ground is sampled along a section, nm (§25.8 V8).
pub const SAMPLE: Nm = 50_000;
/// How far a side ground is looked for, in heights over the plane: the lateral extent of the openEMS rows' model (20 h
/// past the copper, `tools/openems_coupled_cpwg.py`). Nothing within it is the rows' "none".
pub const REACH_H: f64 = 20.0;

/// One stretch of the pair run side by side.
#[derive(Clone, Debug)]
pub struct Section {
    pub layer: String,
    /// The P leg's stretch, nm.
    pub from: (Nm, Nm),
    pub to: (Nm, Nm),
    pub length_mm: f64,
    pub w_p: f64,
    pub w_n: f64,
    pub gap_mm: f64,
    /// The side ground's (least, most) gap on the P side and the N side, mm, within the rows' widest side gap; None
    /// where no sample met any that near.
    pub side: [Option<(f64, f64)>; 2],
    /// Some sample on that side met none that near.
    pub open_side: [bool; 2],
    /// The interval of Zdiff by each structure that holds, with its name; empty when none does.
    pub z: Vec<(String, f64, f64)>,
    /// Whether the members are surely coupled along it.
    pub coupling: Coupling,
    /// Why it is not derived, when it is not, and which refusal that is.
    pub not_derived: Option<String>,
    pub refused: Refused,
    /// The share of its return over no plane copper.
    pub displaced: Option<f64>,
}

/// A section's coupling (`impedance::coupled_gaps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coupling {
    /// Nothing beside it, and its gap at most the one at which its strips are surely coupled by the tolerance.
    Coupled,
    /// Side ground beside it, a strip outside Kirschning-Jansen, unequal strips, no tolerance, or a gap between the
    /// surely-coupled and the surely-apart one.
    NotKnown,
}

/// Why a section is not derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Refused {
    /// Its members differ in width.
    Asymmetric,
    /// More of its return than the screen allows falls off the plane.
    NoReference,
    /// Outside every structure's validity.
    #[default]
    Outside,
}

/// The pair measured.
#[derive(Clone, Debug)]
pub struct Measured {
    pub sections: Vec<Section>,
    /// Each member's copper length (its Path's links), mm, P then N.
    pub member_mm: [f64; 2],
    /// Each member's stubs (legs in no link), mm.
    pub stub_mm: [f64; 2],
    /// The larger member's uncoupled copper (its Path copper and its stubs), mm: at least its copper outside every
    /// section, at most its copper outside the surely coupled ones.
    pub uncoupled_mm: (f64, f64),
    /// Copper of a member that is no straight leg (an arc, a fill, a drawing), by name: V8 measures none of it.
    pub unmeasured: Vec<String>,
    /// Each member's flight time outside the sections, ps; or why it is not derived.
    pub time_ps: Result<[f64; 2], String>,
}

/// A sum of lengths: zero when there is none (an empty f64 sum is -0.0).
fn total(it: impl Iterator<Item = f64>) -> f64 {
    it.fold(0.0, |a, b| a + b)
}

/// The stack under a copper layer: (h to the nearest other copper layer, its Dk, the layer's copper thickness), mm.
fn stack_of(design: &Design, layer: &str) -> Option<(f64, f64, f64)> {
    let stack = &design.board.as_ref()?.fab.stack;
    let i = stack.iter().position(|x| matches!(x, StackItem::Copper { layer: l, .. } if l == layer))?;
    let t = match &stack[i] {
        StackItem::Copper { thickness, .. } => thickness.value,
        StackItem::Dielectric { .. } => return None,
    };
    let side = |range: Box<dyn Iterator<Item = usize>>| -> Option<(f64, f64)> {
        let (mut h, mut dk) = (0.0, None);
        for k in range {
            match &stack[k] {
                StackItem::Dielectric { thickness, dk: d, .. } => {
                    h += thickness.value;
                    dk.get_or_insert(d.value);
                }
                StackItem::Copper { .. } => return Some((h, dk?)),
            }
        }
        None
    };
    let below = side(Box::new(i + 1..stack.len()));
    let above = side(Box::new((0..i).rev()));
    let (h, dk) = match (below, above) {
        (Some(b), Some(a)) => if a.0 < b.0 { a } else { b },
        (Some(x), None) | (None, Some(x)) => x,
        (None, None) => return None,
    };
    Some((h, dk, t))
}

/// A leg of a member: its ends, width, layer index, and whether it carries the member's Path.
#[derive(Clone, Debug)]
struct Leg {
    a: (Nm, Nm),
    b: (Nm, Nm),
    w: Nm,
    layer: usize,
    on_path: bool,
}

/// A member's straight legs, and the names of its copper that is neither a straight leg, a via nor a pad.
fn legs(j: &Judge, net: &str) -> (Vec<Leg>, Vec<String>) {
    let path_links: Vec<usize> = j.numbers.paths.iter().filter(|p| p.net == net).flat_map(|p| p.links.clone()).collect();
    let named = !path_links.is_empty();
    let mut out = Vec::new();
    let mut unmeasured = Vec::new();
    for i in j.scene.by_net.get(net).into_iter().flatten() {
        let Some(it) = j.scene.item(*i) else { continue };
        match (&it.what, it.copper.first().map(|c| &c.core)) {
            (What::Leg { track, .. }, Some(Core::Seg(a, b))) => out.push(Leg {
                a: *a,
                b: *b,
                w: j.scene.copper.tracks[*track].width,
                layer: (0..64).find(|l| it.on(*l)).unwrap_or(0),
                on_path: !named || it.links.iter().any(|l| path_links.contains(l)),
            }),
            (What::Via(_) | What::Pad(_), _) => {}
            _ => unmeasured.push(j.scene.name(*i)),
        }
    }
    unmeasured.sort();
    (out, unmeasured)
}

fn len(l: &Leg) -> f64 {
    (((l.b.0 - l.a.0) as f64).powi(2) + ((l.b.1 - l.a.1) as f64).powi(2)).sqrt()
}

/// The reference plane's copper on one layer, as the loop measure's cover reads it.
struct Plane<'a>(Vec<&'a Polygon>);

impl Cover for Plane<'_> {
    fn plane(&self, x: f64, y: f64) -> bool {
        let p = ((x * 1e6).round() as Nm, (y * 1e6).round() as Nm);
        self.0.iter().any(|r| r.contains(p))
    }
    fn beyond(&self, _net: &str, _x: f64, _y: f64) -> bool {
        false
    }
}

/// Measure the pair `p`/`n` (the board's names) on the board; `reference` the board's reference nets, `tol` the
/// Pair's impedance tolerance as a fraction (what coupled means, `impedance::coupled_gaps`).
pub fn measure(design: &Design, j: &Judge, p: &str, n: &str, reference: &[String], tol: Option<f64>) -> Measured {
    let ((lp, mut unmeasured), (ln, un)) = (legs(j, p), legs(j, n));
    unmeasured.extend(un);
    let mut member_mm = [0.0; 2];
    let mut stub_mm = [0.0; 2];
    for (k, ls) in [&lp, &ln].into_iter().enumerate() {
        member_mm[k] = total(ls.iter().filter(|l| l.on_path).map(len)) / 1e6;
        stub_mm[k] = total(ls.iter().filter(|l| !l.on_path).map(len)) / 1e6;
    }
    // The reference copper per layer: fill regions, and the shapes of every other item of a reference net.
    let layers = j.numbers.copper.clone();
    let mut regions: Vec<Vec<&Polygon>> = vec![Vec::new(); layers.len()];
    let mut shapes: Vec<Vec<Shape>> = vec![Vec::new(); layers.len()];
    for net in reference {
        for it in j.scene.by_net.get(net).into_iter().flatten().filter_map(|i| j.scene.item(*i)) {
            for l in (0..layers.len()).filter(|l| it.on(*l)) {
                if let Some(a) = &it.area {
                    regions[l].push(a.as_ref());
                }
                shapes[l].extend(it.copper.iter().cloned());
            }
        }
    }
    // Where strips of a width on a layer stop being coupled by the tolerance (None: not stated, KJ refusing the strip).
    let gaps = |w: Nm, layer: usize| -> Option<(Option<f64>, Option<f64>)> {
        let (h, er, t) = stack_of(design, &layers[layer])?;
        z::coupled_gaps(mm(w), h, t, er, tol?).ok()
    };
    let mut sections = Vec::new();
    for a in lp.iter().filter(|l| l.on_path) {
        let d = ((a.b.0 - a.a.0) as f64, (a.b.1 - a.a.1) as f64);
        let la = len(a);
        if la == 0.0 {
            continue;
        }
        let u = (d.0 / la, d.1 / la);
        // Every N leg beside it and not surely apart: (its stretch along a, in nm from a.a, and the gap between the
        // centre lines).
        let mut beside: Vec<(f64, f64, f64, &Leg)> = Vec::new();
        for b in ln.iter().filter(|b| b.on_path && b.layer == a.layer) {
            let e = ((b.b.0 - b.a.0) as i128, (b.b.1 - b.a.1) as i128);
            if (d.0 as i128) * e.1 - (d.1 as i128) * e.0 != 0 || e == (0, 0) {
                continue;
            }
            let proj = |q: (Nm, Nm)| ((q.0 - a.a.0) as f64) * u.0 + ((q.1 - a.a.1) as f64) * u.1;
            let (t0, t1) = (proj(b.a).min(proj(b.b)).max(0.0), proj(b.a).max(proj(b.b)).min(la));
            let centre = (((b.a.0 - a.a.0) as f64) * u.1 - ((b.a.1 - a.a.1) as f64) * u.0).abs();
            let gap_mm = (centre - (a.w + b.w) as f64 / 2.0) / 1e6;
            let apart = a.w == b.w && matches!(gaps(a.w, a.layer), Some((_, Some(x))) if gap_mm > x);
            if t1 > t0 && centre * 2.0 > (a.w + b.w) as f64 && !apart {
                beside.push((t0, t1, centre, b));
            }
        }
        let mut cuts: Vec<f64> = beside.iter().flat_map(|x| [x.0, x.1]).collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        for w in cuts.windows(2) {
            let mid = 0.5 * (w[0] + w[1]);
            let Some(&(_, _, centre, b)) = beside.iter().filter(|x| x.0 <= mid && mid <= x.1).min_by(|x, y| x.2.total_cmp(&y.2)) else { continue };
            let at = |t: f64| ((a.a.0 as f64 + t * u.0).round() as Nm, (a.a.1 as f64 + t * u.1).round() as Nm);
            if at(w[0]) == at(w[1]) {
                continue;
            }
            let coupled_to = if a.w == b.w { gaps(a.w, a.layer).and_then(|g| g.0) } else { None };
            sections.push(section(design, &layers, a, b, (at(w[0]), at(w[1])), centre, u, &regions, &shapes, coupled_to));
        }
    }
    let all = total(sections.iter().map(|s| s.length_mm));
    let coupled = total(sections.iter().filter(|s| s.coupling == Coupling::Coupled).map(|s| s.length_mm));
    let larger = (member_mm[0] + stub_mm[0]).max(member_mm[1] + stub_mm[1]);
    let uncoupled_mm = ((larger - all).max(0.0), (larger - coupled).max(0.0));
    // Flight time outside the shared sections, each member at the microstrip's eeff.
    let time_ps = flight(design, &layers, [&lp, &ln], &sections);
    Measured { sections, member_mm, stub_mm, uncoupled_mm, unmeasured, time_ps }
}

/// Each member's flight time over its Path copper outside the sections, ps, at Hammerstad-Jensen's microstrip eeff of
/// its legs inside that form's validity (their mean, by length). The sections are the two members side by side, one
/// length on both in one odd mode, so their time is the same on both and no skew: whatever eeff a section has, it
/// cancels. Not derived where a leg lies outside the microstrip's validity or a layer has no stack.
fn flight(design: &Design, layers: &[String], members: [&Vec<Leg>; 2], sections: &[Section]) -> Result<[f64; 2], String> {
    let no_stack = |l: &str| format!("{l} has no dielectric to a plane in the fab profile's stack");
    let coupled = total(sections.iter().map(|s| s.length_mm));
    let mut out = [0.0; 2];
    for (k, ls) in members.into_iter().enumerate() {
        let (mut rest, mut rest_len) = (0.0, 0.0);
        for l in ls.iter().filter(|l| l.on_path) {
            let (h, dk, t) = stack_of(design, &layers[l.layer]).ok_or_else(|| no_stack(&layers[l.layer]))?;
            (Form::Microstrip { w: mm(l.w), h, er: dk }).check().map_err(|e| format!("a {} mm leg on {}: {e}", mm(l.w), layers[l.layer]))?;
            rest += len(l) / 1e6 * z::microstrip(mm(l.w), h, t, dk).1.sqrt();
            rest_len += len(l) / 1e6;
        }
        let mean_rest = if rest_len > 0.0 { rest / rest_len } else { 0.0 };
        out[k] = (rest_len - coupled).max(0.0) * mean_rest / z::C_MM_PER_PS;
    }
    Ok(out)
}

/// One section: its side ground, its structures, its reference.
#[allow(clippy::too_many_arguments)]
fn section(
    design: &Design,
    layers: &[String],
    a: &Leg,
    b: &Leg,
    (from, to): ((Nm, Nm), (Nm, Nm)),
    centre: f64,
    u: (f64, f64),
    regions: &[Vec<&Polygon>],
    shapes: &[Vec<Shape>],
    coupled_to: Option<f64>,
) -> Section {
    let layer = layers[a.layer].clone();
    let length = (((to.0 - from.0) as f64).powi(2) + ((to.1 - from.1) as f64).powi(2)).sqrt();
    let (w_p, w_n) = (mm(a.w), mm(b.w));
    let gap = (centre - (a.w + b.w) as f64 / 2.0) / 1e6;
    let mut s = Section { layer: layer.clone(), from, to, length_mm: length / 1e6, w_p, w_n, gap_mm: gap, side: [None, None], open_side: [false; 2], z: Vec::new(), coupling: Coupling::NotKnown, not_derived: None, refused: Refused::Outside, displaced: None };
    let Some((h, er, t)) = stack_of(design, &layer) else {
        s.not_derived = Some(format!("{layer} has no dielectric to a plane in the fab profile's stack"));
        return s;
    };
    // Which side of the P leg the N leg is: its outer side is away.
    let normal = (-u.1, u.0);
    let towards_n = {
        let v = ((b.a.0 - a.a.0) as f64, (b.a.1 - a.a.1) as f64);
        if v.0 * normal.0 + v.1 * normal.1 > 0.0 { 1.0 } else { -1.0 }
    };
    // The side ground is looked for out to the widest side gap of coupled CPWG's rows: a nearer ground is a gap the
    // structure takes; none that near is bounded by the widest gap below and by none above (`coupled_cpwg_bounds`).
    let widest = z::coupled_cpwg_box(true).g_h.1 * h * 1e6;
    let samples = ((length / SAMPLE as f64).ceil() as usize).max(1);
    let ray = |k: usize, i: usize, len: f64| -> ((Nm, Nm), (Nm, Nm)) {
        let (w, out_dir, base) = if k == 0 { (a.w, -towards_n, 0.0) } else { (b.w, towards_n, centre * towards_n) };
        let f = i as f64 / samples as f64;
        let c = (from.0 as f64 + f * (to.0 - from.0) as f64 + base * normal.0, from.1 as f64 + f * (to.1 - from.1) as f64 + base * normal.1);
        let edge = (c.0 + out_dir * normal.0 * w as f64 / 2.0, c.1 + out_dir * normal.1 * w as f64 / 2.0);
        ((edge.0.round() as Nm, edge.1.round() as Nm), ((edge.0 + out_dir * normal.0 * len).round() as Nm, (edge.1 + out_dir * normal.1 * len).round() as Nm))
    };
    for k in 0..2 {
        let mut lo_hi: Option<(f64, f64)> = None;
        for i in 0..=samples {
            let (p0, p1) = ray(k, i, widest);
            match first_hit(p0, p1, &regions[a.layer], &shapes[a.layer]) {
                Some(tt) => {
                    let g = tt * widest / 1e6;
                    lo_hi = Some(lo_hi.map_or((g, g), |(x, y)| (x.min(g), y.max(g))));
                }
                None => s.open_side[k] = true,
            }
        }
        s.side[k] = lo_hi;
    }
    // No reference copper within the rows' lateral extent on either side, at any sample: the coupled microstrip's own
    // structure (its rows model no side ground at all).
    let reach = REACH_H * h * 1e6;
    let bare = s.side.iter().all(Option::is_none)
        && (0..2).all(|k| (0..=samples).all(|i| {
            let (p0, p1) = ray(k, i, reach);
            first_hit(p0, p1, &regions[a.layer], &shapes[a.layer]).is_none()
        }));
    if bare && coupled_to.is_some_and(|c| gap <= c) {
        s.coupling = Coupling::Coupled;
    }
    if w_p != w_n {
        s.not_derived = Some(format!("its members are {w_p} and {w_n} mm wide: no structure is of unequal strips"));
        s.refused = Refused::Asymmetric;
        return s;
    }
    let w = w_p;
    // Coupled CPWG: the nearest side ground bounds it below, the farthest (or none) above; with nothing beside it
    // anywhere near, the family with none, below and above.
    let widest_mm = widest / 1e6;
    let near = if bare { [None, None] } else { [0, 1].map(|k| Some(s.side[k].map_or(widest_mm, |x| x.0))) };
    let far = [0, 1].map(|k| s.side[k].filter(|_| !s.open_side[k]).map(|x| x.1));
    let mut refused = Vec::new();
    match z::coupled_cpwg_bounds(w, gap, near, far, h, er, t) {
        Ok((lo, hi)) => s.z.push(("coupled CPWG (conformal map, its openEMS rows' interval)".into(), lo, hi)),
        Err(e) => refused.push(e.to_string()),
    }
    if bare {
        match (Form::CoupledMicrostrip { w, s: gap, h, er }).check() {
            Ok(()) => {
                let zd = z::zdiff(w, gap, h, t, er);
                s.z.push(("Kirschning-Jansen 1984 coupled microstrip, Jansen 1978's thickness (±5 %, its openEMS rows)".into(), zd * (1.0 - KJ_INTERVAL), zd * (1.0 + KJ_INTERVAL)));
            }
            Err(e) => refused.push(e.to_string()),
        }
    }
    if s.z.is_empty() {
        s.not_derived = Some(format!("outside every structure: {}", refused.join("; ")));
    }
    // The reference: the plane under the section's layer.
    let plane = if a.layer + 1 < layers.len() { a.layer + 1 } else { a.layer.saturating_sub(1) };
    if plane != a.layer {
        let cover = Plane(regions[plane].clone());
        let zc = h + t / 2.0;
        let bar = |c: (f64, f64), wd: f64| {
            let e = (c.0 + u.0 * length, c.1 + u.1 * length);
            Conductor::bar([c.0 / 1e6, c.1 / 1e6, zc], [e.0 / 1e6, e.1 / 1e6, zc], wd, t.max(1e-6), "")
        };
        let cp = (from.0 as f64, from.1 as f64);
        let cn = (cp.0 + towards_n * centre * normal.0, cp.1 + towards_n * centre * normal.1);
        if let (Ok(x), Ok(y)) = (bar(cp, w), bar(cn, w)) {
            let (share, _) = displaced(&[x, y], &cover);
            s.displaced = Some(share);
            if share > DISPLACED_MAX && s.not_derived.is_none() {
                s.not_derived = Some(format!("{:.1} % of its return falls where the plane on {} has no copper", share * 100.0, layers[plane]));
                s.refused = Refused::NoReference;
                s.z.clear();
            }
        }
    }
    s
}

/// A section's call against the band [lo, hi], by each structure, decided by §25.7: its status, the fact a section
/// not decided carries (`verify.methods_disagree` when two structures call it opposite ways, an error), and what each
/// structure said. `place` names the section.
pub fn call(s: &Section, band: (f64, f64), req: &str, place: &str) -> (pcbc_model::Status, Option<pcbc_model::Fact>, Vec<Said>) {
    let said: Vec<Said> = s
        .z
        .iter()
        .map(|(m, lo, hi)| {
            let c = match (decide::call(*lo, *hi, Limit::AtLeast(band.0)), decide::call(*lo, *hi, Limit::AtMost(band.1))) {
                (Call::Pass, Call::Pass) => Call::Pass,
                (Call::Fail, _) | (_, Call::Fail) => Call::Fail,
                _ => Call::Undecided,
            };
            Said::new(m.clone(), c)
        })
        .collect();
    let (status, fact) = decide::decide(&said, req, &format!("impedance of the section {place}"), "openEMS on the section");
    (status, fact, said)
}

/// The board's reference nets of a Pair: its `reference=`, else the spec's grounds, in the board's spelling.
pub fn reference_nets(design: &Design, reference: Option<&str>, namer: &dyn Fn(&str) -> String) -> Vec<String> {
    match reference {
        Some(r) => vec![namer(r)],
        None => design.nets.iter().filter(|n| n.kind == NetKind::Ground).map(|n| namer(&n.name)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(z: Vec<(&str, f64, f64)>) -> Section {
        Section {
            layer: "F.Cu".into(),
            from: (0, 0),
            to: (1_000_000, 0),
            length_mm: 1.0,
            w_p: 0.3,
            w_n: 0.3,
            gap_mm: 0.15,
            side: [None, None],
            open_side: [false; 2],
            z: z.into_iter().map(|(m, lo, hi)| (m.to_string(), lo, hi)).collect(),
            coupling: Coupling::Coupled,
            not_derived: None,
            refused: Refused::Outside,
            displaced: None,
        }
    }

    /// A section's call keeps decide's fact (§25.7): against the band 76.5-103.5 ohm, one structure surely in it and
    /// another surely out is not checked with `verify.methods_disagree`, an error naming both and the section; one
    /// straddling is not checked with `verify.within_uncertainty`; both in is a pass with no fact.
    #[test]
    fn a_sections_call_keeps_its_fact() {
        let band = (76.5, 103.5);
        let (st, fact, _) = call(&section(vec![("CPWG", 90.0, 99.0), ("KJ", 105.0, 115.0)]), band, "Pair(DP/DN)", "F.Cu 1 mm");
        let f = fact.unwrap();
        assert_eq!((st, f.code.as_str(), f.severity), (pcbc_model::Status::NotChecked, "verify.methods_disagree", pcbc_model::Severity::Error));
        assert!(f.message.contains("F.Cu 1 mm") && f.message.contains("CPWG") && f.message.contains("KJ"), "{}", f.message);
        let (st, fact, _) = call(&section(vec![("CPWG", 98.0, 110.0)]), band, "Pair(DP/DN)", "F.Cu 1 mm");
        assert_eq!((st, fact.unwrap().code.as_str()), (pcbc_model::Status::NotChecked, "verify.within_uncertainty"));
        let (st, fact, _) = call(&section(vec![("CPWG", 90.0, 99.0), ("KJ", 88.0, 97.0)]), band, "Pair(DP/DN)", "F.Cu 1 mm");
        assert_eq!((st, fact), (pcbc_model::Status::Pass, None));
    }
}
