//! Every net's voltage range against its ground (direction §0.7): a rail's from its `Rail(nominal=, tol_pct=,
//! peak=)`, a signal's from `NetReq(volts=)` when written, else derived from the parts that drive it. What a part does
//! between its pins is its `device=` (never its reference prefix).
//!
//! **Fixed nets** are the grounds (0 V), the rails and the declared signals. Every other net belongs to a **DC group**:
//! the nets joined by two-pin parts that conduct DC (resistor, inductor, bead, fuse, thermistor, switch, jumper, diode,
//! LED). A group's voltage comes from its **sources**: the fixed nets those parts reach, and the pins of ICs and
//! transistors on it that drive, each at the supplies on its part's other pins (owner, §0.7: "derived from the supply
//! of the parts that drive it"). What a pin does is its role from the datasheet (`part.star`'s `pin_roles=`, owner
//! 2026-10-31), else the role its symbol's electrical type states (`PinRole::of_etype`): a `driver` or `power_out` pin
//! sets a level; an `input`, `passive` or `open_drain` pin sets none (an open drain pulls to 0 V, which every range
//! holds), and a `power_in` pin sets none and sinks current. A pin with neither (a fetched symbol's `unspecified`)
//! may drive: a source of the bound, never of a certain range (`part.pin_roles` names such pins).
//!
//! - **The bound** (what spacing is sized from, and what passes a rating) is the hull of the sources, 0 V included: a
//!   network of resistors, conductors and diodes between sources cannot leave the range of its sources (the maximum
//!   principle), whatever the parts' values. A resistive group whose every resistor declares `tol_pct=` is bounded
//!   tighter: its node voltages at every corner of the tolerances (each one is monotonic in each resistance, so the
//!   extremes are at corners).
//! - **The certain range** (what a rating fails on) is a number the net surely reaches: a fixed net's range; a
//!   resistive group's at the tolerance corners least in its favour; or a group with exactly one source and nothing
//!   that sinks DC (no `power_in` pin, no pin that may drive, no diode, LED or switch between): the source's range.
//!   Anything else has none, and a rating only its bound exceeds is `not_checked`.
//! - **A fixed net carries its certain range apart from its bound** (§32.9). A rail with both numbers has the two equal;
//!   a rail whose `tol_pct` is GAP surely stands at its nominal, so its certain range is [0, nominal], and it has no
//!   bound: its highest voltage is owed. Every bound that reads it (a group it feeds, a pin it supplies, the voltage
//!   across two nets) is then owed too, and its certain range follows the rules above; no clearance is sized from it,
//!   and a net owed so is no `net.volts_not_derived` (the GAP's `spec.gap` names the cause).
//!
//! A group's voltage is **not derived** — the net needs `NetReq(volts=)` — where the derivation's premise fails, each
//! named in the record:
//!
//! - a connector on it: it is driven from off the board;
//! - a capacitor or crystal to a net that is not fixed: it sits at that net's voltage plus the stored charge (a
//!   bootstrap, a charge pump's flying capacitor, an AC coupling), which a DC derivation does not bound;
//! - an inductor on a net a part's pin drives, or a net declared `kind="switch"`: a switch node, which L·di/dt takes
//!   past its DC levels (a diode's drop below ground, a boost's flyback above its output);
//! - a part whose `device=` is `other`, or a two-terminal kind with more than two pins: what it joins is not known;
//! - a driving pin whose part has no rail on its other pins; a `Power()` with no `Rail()`.
//!
//! **Grounds.** Grounds joined by a part that conducts DC or by a `Bridge()` (not `kind="cap"`) are one domain. On a
//! board with more than one, a net is measured from the domain its two-pin parts and its single-ground parts reach;
//! a net that reaches none, or several, has no voltage, and the voltage between nets of two domains is not derived
//! (nothing defines one ground against the other).
//!
//! Every range holds 0 V (a board is also off), so between two nets that share no derivation the voltage is the
//! largest difference their ranges allow: a +12 V and a -12 V rail are 24 V (+ tolerance) apart.

use pcbc_model::compiled::{Input, NetVoltage, VoltageBasis};
use pcbc_model::{BridgeKind, Design, Device, Fact, NetKind, Pin, PinRole, ReqBody, Requirement, Subject, Unit};
use std::collections::{BTreeMap, BTreeSet};

/// Above this many resistors in one group, its tolerance corners are not enumerated (2^n solves): the group is
/// bounded by its sources.
const MAX_CORNER_RESISTORS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Range {
    pub lo: f64,
    pub hi: f64,
}

impl Range {
    const ZERO: Range = Range { lo: 0.0, hi: 0.0 };

    fn union(&self, o: &Range) -> Range {
        Range { lo: self.lo.min(o.lo), hi: self.hi.max(o.hi) }
    }

    /// The largest voltage between a net of this range and one of `o`'s, when nothing relates the two.
    pub fn across(&self, o: &Range) -> f64 {
        (self.hi - o.lo).max(o.hi - self.lo)
    }

    /// The largest magnitude the range reaches.
    pub fn peak(&self) -> f64 {
        self.hi.abs().max(self.lo.abs())
    }
}

/// A node voltage as a weighted sum of fixed nets' voltages (a resistive divider's solution).
type Form = BTreeMap<String, f64>;

fn cite(r: &Requirement) -> String {
    match &r.cite {
        Some(c) => format!("{} line {} (source: {c})", r.id, r.at.line),
        None => format!("{} line {} (no source=)", r.id, r.at.line),
    }
}

/// A net whose voltage is given: a ground, a rail, or a declared signal.
#[derive(Clone, Debug)]
struct Fixed {
    level: Level,
    basis: VoltageBasis,
    how: String,
    inputs: Vec<Input>,
}

/// What is known of a voltage: its bound (none while a rail's tolerance is owed: the input that owes it, as `missing`
/// names it), and a range it surely reaches.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Level {
    pub bound: Result<Range, String>,
    pub certain: Range,
}

impl Level {
    fn exact(r: Range) -> Level {
        Level { bound: Ok(r.clone()), certain: r }
    }

    fn union(&self, o: &Level) -> Level {
        let bound = match (&self.bound, &o.bound) {
            (Ok(a), Ok(b)) => Ok(a.union(b)),
            (Err(e), _) | (_, Err(e)) => Err(e.clone()),
        };
        Level { bound, certain: self.certain.union(&o.certain) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drive {
    /// `input`, `no_connect`: takes a level, draws no current to speak of.
    Input,
    /// `power_in`: takes a level and draws current.
    PowerIn,
    /// Sets a level at its part's supplies.
    Sets,
    /// Its symbol does not say whether it drives.
    May,
}

/// What a pin does to its net: its declared role (`pin_roles=`, from the datasheet), else the role its symbol's
/// electrical type states; with neither, it may drive at its part's supplies.
fn drive(pin: Option<&Pin>) -> Drive {
    match pin.and_then(Pin::effective_role) {
        Some(PinRole::PowerIn) => Drive::PowerIn,
        Some(PinRole::PowerOut | PinRole::Driver) => Drive::Sets,
        Some(PinRole::Input | PinRole::OpenDrain | PinRole::Passive) => Drive::Input,
        None => Drive::May,
    }
}

/// How a pin's drive was read, in words: its role and where the role came from.
fn drive_words(pin: Option<&Pin>) -> String {
    match pin {
        Some(p) if p.role.is_some() => format!("{}, its datasheet role", p.role.map_or("", PinRole::word)),
        Some(p) if p.effective_role().is_some() => format!("{}, its symbol's type", p.etype),
        Some(p) if !p.etype.is_empty() => format!("{}: no role", p.etype),
        _ => "untyped".into(),
    }
}

/// What one part does to one net.
#[derive(Clone, Debug)]
enum Att {
    /// A two-pin part that conducts DC to `other`.
    Dc { inst: usize, other: String, device: Device, ohms: Option<f64>, tol: Option<f64> },
    /// A capacitor or crystal to `other`.
    Couple { inst: usize, other: String },
    /// A pin of an IC or transistor; its supply is the level of the fixed nets on its part's other pins.
    Pin { inst: usize, pin: String, etype: String, drive: Drive, supply: Result<(Level, Vec<String>), String> },
    /// A connector's pin.
    Offboard { inst: usize },
    /// A part whose effect is not known.
    Opaque { inst: usize, why: String },
}

impl Att {
    fn inst(&self) -> usize {
        match self {
            Att::Dc { inst, .. }
            | Att::Couple { inst, .. }
            | Att::Pin { inst, .. }
            | Att::Offboard { inst }
            | Att::Opaque { inst, .. } => *inst,
        }
    }
}

/// One net of a group, as analysed: its bound (none while a source's is owed, naming the input that owes it), and the
/// range it surely reaches when one is known.
#[derive(Clone, Debug)]
struct NetResult {
    bound: Result<Range, String>,
    certain: Option<Range>,
    how: String,
}

/// A group's analysis.
#[derive(Clone, Debug)]
enum Group {
    Unknown(Vec<String>),
    Known {
        nets: BTreeMap<String, NetResult>,
        /// A resistive group with every tolerance declared: each member's form at every tolerance corner.
        corners: Option<Vec<BTreeMap<String, Form>>>,
    },
}

/// The voltage between two nets.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Between {
    Known {
        /// An upper bound on the largest voltage between them.
        bound: f64,
        /// A voltage surely reached between them, when one is known.
        certain: Option<f64>,
        how: String,
    },
    /// Only a voltage surely reached is known: a source's bound is owed (a rail's tolerance is GAP), named in
    /// `missing`.
    Surely {
        certain: f64,
        missing: Vec<String>,
        how: String,
    },
    NotKnown {
        missing: Vec<String>,
        reason: String,
    },
}

pub(crate) struct Voltages<'a> {
    pub nets: Vec<NetVoltage>,
    /// The bound of each net with a voltage: what spacing is sized from.
    pub ranges: BTreeMap<String, Range>,
    /// Each net whose bound is owed by a rail's GAP tolerance, and the input that owes it (`Rail("VIN", tol_pct=)`).
    pub owed: BTreeMap<String, String>,
    design: &'a Design,
    fixed: BTreeMap<String, Fixed>,
    att: BTreeMap<String, Vec<Att>>,
    /// Each non-fixed net's group index, and the groups (their members).
    group_of: BTreeMap<String, usize>,
    groups: Vec<Vec<String>>,
    analysed: Vec<Group>,
    /// Each net's ground domain (None: unknown); the domains' names.
    domain: BTreeMap<String, Option<usize>>,
    domain_names: Vec<String>,
}

pub(crate) fn derive<'a>(design: &'a Design, merged: &[Requirement], facts: &mut Vec<Fact>) -> Voltages<'a> {
    let fixed = fixed_nets(design, merged);
    let att = attachments(design, &fixed);
    let (group_of, groups) = dc_groups(design, &fixed, &att);
    let (domain, domain_names) = domains(design);
    let mut v = Voltages {
        nets: Vec::new(),
        ranges: BTreeMap::new(),
        owed: BTreeMap::new(),
        design,
        fixed,
        att,
        group_of,
        groups,
        analysed: Vec::new(),
        domain,
        domain_names,
    };
    v.analysed = (0..v.groups.len()).map(|g| v.analyse(g, None)).collect();
    v.record(facts);
    v
}

fn fixed_nets(design: &Design, merged: &[Requirement]) -> BTreeMap<String, Fixed> {
    let mut fixed: BTreeMap<String, Fixed> = BTreeMap::new();
    for net in design.nets.iter().filter(|n| n.kind == NetKind::Ground) {
        fixed.insert(
            net.name.clone(),
            Fixed {
                level: Level::exact(Range::ZERO),
                basis: VoltageBasis::Ground,
                how: "a Ground(): the 0 V its domain is measured from".into(),
                inputs: Vec::new(),
            },
        );
    }
    for r in merged {
        match (&r.subject, &r.body) {
            (Subject::Rail { net }, ReqBody::Rail { nominal: Some(n), tol_pct: Some(t), peak, .. }) => {
                let top = n.value.abs() * (1.0 + t.value / 100.0);
                let reach = peak.as_ref().map_or(top, |p| p.value.max(top));
                let range = if n.value >= 0.0 { Range { lo: 0.0, hi: reach } } else { Range { lo: -reach, hi: 0.0 } };
                let mut inputs = vec![
                    Input::new("nominal", n.value, Unit::V, cite(r)),
                    Input::new("tol_pct", t.value, Unit::Pct, cite(r)),
                ];
                let mut how = format!(
                    "nominal {} V, tolerance {} %, reaches {} V",
                    n.value,
                    t.value,
                    round(top.copysign(n.value))
                );
                if let Some(p) = peak {
                    inputs.push(Input::new("peak", p.value, Unit::V, cite(r)));
                    how.push_str(&format!(", peak {} V", p.value));
                }
                fixed.insert(net.clone(), Fixed { level: Level::exact(range), basis: VoltageBasis::Rail, how, inputs });
            }
            // A tolerance owed (GAP): the rail surely stands at its nominal, and its highest voltage is not derived.
            (Subject::Rail { net }, ReqBody::Rail { nominal: Some(n), tol_pct: None, .. }) => {
                let certain = if n.value >= 0.0 { Range { lo: 0.0, hi: n.value } } else { Range { lo: n.value, hi: 0.0 } };
                fixed.insert(
                    net.clone(),
                    Fixed {
                        level: Level { bound: Err(format!("Rail(\"{net}\", tol_pct=)")), certain },
                        basis: VoltageBasis::Rail,
                        how: format!("nominal {} V, tolerance owed (GAP): surely {} V, its highest voltage not derived", n.value, n.value),
                        inputs: vec![Input::new("nominal", n.value, Unit::V, cite(r))],
                    },
                );
            }
            (Subject::Net { net }, ReqBody::NetReq { volts: Some(v), .. }) => {
                let is_signal = design.net(net).is_some_and(|n| !matches!(n.kind, NetKind::Power | NetKind::Ground));
                if is_signal {
                    fixed.insert(
                        net.clone(),
                        Fixed {
                            level: Level::exact(Range { lo: v.value.min(0.0), hi: v.value.max(0.0) }),
                            basis: VoltageBasis::Declared,
                            how: format!("{}(volts={}) written on the net", design.net_statement(), v.value),
                            inputs: vec![Input::new("volts", v.value, Unit::V, cite(r))],
                        },
                    );
                }
            }
            _ => {}
        }
    }
    fixed
}

/// What every part does to every net it touches.
fn attachments(design: &Design, fixed: &BTreeMap<String, Fixed>) -> BTreeMap<String, Vec<Att>> {
    let mut att: BTreeMap<String, Vec<Att>> = BTreeMap::new();
    for (i, inst) in design.instances.iter().enumerate() {
        let Some(part) = design.part(&inst.part) else { continue };
        let d = part.device;
        let mut push = |net: &str, a: Att| att.entry(net.to_string()).or_default().push(a);
        if d.active() {
            for (pin, net) in &inst.pins {
                let etype = drive_words(part.pin(pin));
                let dr = drive(part.pin(pin));
                let mut supply: Option<Level> = None;
                let mut names: Vec<String> = Vec::new();
                for (p, n) in &inst.pins {
                    if p == pin || n == net {
                        continue;
                    }
                    let Some(f) = fixed.get(n) else { continue };
                    let counts = match d {
                        // A transistor joins its pins: a closed switch puts one pin at another's net.
                        Device::Transistor => true,
                        _ => matches!(f.basis, VoltageBasis::Rail | VoltageBasis::Ground),
                    };
                    if counts {
                        supply = Some(supply.map_or(f.level.clone(), |s| s.union(&f.level)));
                        if !names.contains(n) {
                            names.push(n.clone());
                        }
                    }
                }
                let supply = match supply {
                    Some(s)
                        if names.iter().any(|n| fixed[n].basis != VoltageBasis::Ground) || d == Device::Transistor =>
                    {
                        Ok((s, names))
                    }
                    _ => Err(format!(
                        "{}.{pin} ({}) may drive it, and none of {}'s other pins is on a Rail()",
                        inst.reference, part.name, inst.reference
                    )),
                };
                push(net, Att::Pin { inst: i, pin: pin.clone(), etype, drive: dr, supply });
            }
            continue;
        }
        if d == Device::Connector {
            for net in inst.pins.values() {
                push(net, Att::Offboard { inst: i });
            }
            continue;
        }
        let two_terminal = d.conducts_dc() || d.couples_ac();
        if d == Device::Other || (two_terminal && part.pins.len() != 2) {
            let why = if d == Device::Other {
                format!(
                    "{} ({}) is device=\"other\": what it does between its pins is not known",
                    inst.reference, part.name
                )
            } else {
                format!(
                    "{} ({}) is a {d} with {} pins: which of them it joins is not known",
                    inst.reference,
                    part.name,
                    part.pins.len()
                )
            };
            for net in inst.pins.values() {
                push(net, Att::Opaque { inst: i, why: why.clone() });
            }
            continue;
        }
        let nets: Vec<&String> = part.pins.iter().filter_map(|p| inst.pins.get(&p.name)).collect();
        let [a, b] = nets.as_slice() else { continue };
        if a == b {
            continue;
        }
        let ohms = inst.quantity.as_ref().filter(|q| q.unit == Unit::Ohm && q.value > 0.0).map(|q| q.value);
        let tol = part.ratings.tol_pct.as_ref().map(|t| t.value);
        for (x, y) in [(a, b), (b, a)] {
            let at = if d.conducts_dc() {
                Att::Dc { inst: i, other: (*y).clone(), device: d, ohms, tol }
            } else {
                Att::Couple { inst: i, other: (*y).clone() }
            };
            push(x, at);
        }
    }
    att
}

/// The DC groups: nets that are not fixed, joined by parts that conduct DC.
fn dc_groups(
    design: &Design,
    fixed: &BTreeMap<String, Fixed>,
    att: &BTreeMap<String, Vec<Att>>,
) -> (BTreeMap<String, usize>, Vec<Vec<String>>) {
    let mut group_of: BTreeMap<String, usize> = BTreeMap::new();
    let mut groups: Vec<Vec<String>> = Vec::new();
    for net in &design.nets {
        if fixed.contains_key(&net.name) || group_of.contains_key(&net.name) {
            continue;
        }
        let g = groups.len();
        let mut members = vec![net.name.clone()];
        group_of.insert(net.name.clone(), g);
        let mut i = 0;
        while i < members.len() {
            for a in att.get(&members[i]).map(Vec::as_slice).unwrap_or(&[]) {
                if let Att::Dc { other, .. } = a {
                    if !fixed.contains_key(other) && !group_of.contains_key(other) {
                        group_of.insert(other.clone(), g);
                        members.push(other.clone());
                    }
                }
            }
            i += 1;
        }
        groups.push(members);
    }
    (group_of, groups)
}

/// Ground domains (grounds joined by a part that conducts DC, or by a `Bridge()` that is not `kind="cap"`), and each
/// net's domain: on a board with one domain (or none), every net is in it.
fn domains(design: &Design) -> (BTreeMap<String, Option<usize>>, Vec<String>) {
    let grounds: Vec<&str> =
        design.nets.iter().filter(|n| n.kind == NetKind::Ground).map(|n| n.name.as_str()).collect();
    let mut parent: Vec<usize> = (0..grounds.len()).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        p[x] = r;
        r
    }
    let idx = |n: &str| grounds.iter().position(|g| *g == n);
    let tie = |p: &mut Vec<usize>, a: &str, b: &str| {
        if let (Some(x), Some(y)) = (idx(a), idx(b)) {
            let (rx, ry) = (find(p, x), find(p, y));
            if rx != ry {
                p[rx.max(ry)] = rx.min(ry);
            }
        }
    };
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        if part.device.conducts_dc() && part.pins.len() == 2 {
            let nets: Vec<&String> = inst.pins.values().collect();
            if let [a, b] = nets.as_slice() {
                tie(&mut parent, a, b);
            }
        }
    }
    for br in &design.bridges {
        let through_cap = br
            .via
            .first()
            .and_then(|r| design.instance(r))
            .and_then(|i| design.part(&i.part))
            .is_some_and(|p| p.device == Device::Capacitor);
        if br.kind != BridgeKind::Cap && !through_cap {
            tie(&mut parent, &br.a, &br.b);
        }
    }
    let mut roots: Vec<usize> = Vec::new();
    let mut of_ground: BTreeMap<String, usize> = BTreeMap::new();
    for (i, g) in grounds.iter().enumerate() {
        let r = find(&mut parent, i);
        let d = match roots.iter().position(|x| *x == r) {
            Some(d) => d,
            None => {
                roots.push(r);
                roots.len() - 1
            }
        };
        of_ground.insert(g.to_string(), d);
    }
    let names: Vec<String> = (0..roots.len())
        .map(|d| grounds.iter().filter(|g| of_ground[**g] == d).copied().collect::<Vec<_>>().join("+"))
        .collect();
    let mut out: BTreeMap<String, Option<usize>> = BTreeMap::new();
    if roots.len() <= 1 {
        for n in &design.nets {
            out.insert(n.name.clone(), Some(0));
        }
        return (out, names);
    }
    // Per net: the grounds its two-pin parts reach (through other nets, not through a ground), and the ground of each
    // larger part on it that touches one domain only.
    let mut two_pin: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut single: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        let nets: Vec<&str> = inst.pins.values().map(String::as_str).collect();
        if part.pins.len() == 2 {
            if let [a, b] = nets.as_slice() {
                two_pin.entry(a).or_default().push(b);
                two_pin.entry(b).or_default().push(a);
            }
        } else {
            let doms: BTreeSet<usize> = nets.iter().filter_map(|n| of_ground.get(*n).copied()).collect();
            if doms.len() == 1 {
                for n in &nets {
                    single.entry(n).or_default().extend(doms.iter().copied());
                }
            }
        }
    }
    for net in &design.nets {
        if let Some(d) = of_ground.get(&net.name) {
            out.insert(net.name.clone(), Some(*d));
            continue;
        }
        let mut seen: BTreeSet<&str> = BTreeSet::from([net.name.as_str()]);
        let mut todo: Vec<&str> = vec![net.name.as_str()];
        let mut found: BTreeSet<usize> = BTreeSet::new();
        while let Some(n) = todo.pop() {
            found.extend(single.get(n).into_iter().flatten().copied());
            for m in two_pin.get(n).map(Vec::as_slice).unwrap_or(&[]) {
                if let Some(d) = of_ground.get(*m) {
                    found.insert(*d);
                } else if seen.insert(m) {
                    todo.push(m);
                }
            }
        }
        out.insert(net.name.clone(), if found.len() == 1 { found.into_iter().next() } else { None });
    }
    (out, names)
}

/// Solve a resistive group's node voltages as forms over the fixed nets. `g` holds one conductance per resistor, in
/// `edges` order.
fn solve(members: &[String], edges: &[(usize, Result<usize, String>)], g: &[f64]) -> Option<BTreeMap<String, Form>> {
    let n = members.len();
    let mut sources: Vec<String> = Vec::new();
    for (_, b) in edges {
        if let Err(f) = b {
            if !sources.contains(f) {
                sources.push(f.clone());
            }
        }
    }
    let k = sources.len();
    let mut m = vec![vec![0.0; n + k]; n];
    for (e, (a, b)) in edges.iter().enumerate() {
        let c = g[e];
        m[*a][*a] += c;
        match b {
            Ok(b) => {
                m[*b][*b] += c;
                m[*a][*b] -= c;
                m[*b][*a] -= c;
            }
            Err(f) => {
                let j = sources.iter().position(|s| s == f).expect("listed");
                m[*a][n + j] += c;
            }
        }
    }
    for col in 0..n {
        let piv = (col..n).max_by(|x, y| m[*x][col].abs().total_cmp(&m[*y][col].abs()))?;
        if m[piv][col].abs() < 1e-300 {
            return None;
        }
        m.swap(col, piv);
        let p = m[col][col];
        for x in m[col].iter_mut() {
            *x /= p;
        }
        for r in 0..n {
            if r != col && m[r][col] != 0.0 {
                let f = m[r][col];
                let row = m[col].clone();
                for (x, y) in m[r].iter_mut().zip(row) {
                    *x -= f * y;
                }
            }
        }
    }
    Some(
        members
            .iter()
            .enumerate()
            .map(|(i, name)| {
                (name.clone(), sources.iter().enumerate().map(|(j, s)| (s.clone(), m[i][n + j])).collect())
            })
            .collect(),
    )
}

impl<'a> Voltages<'a> {
    /// A fixed net's range: its bound (owed while its tolerance is GAP), or with `certain` the range it surely reaches.
    fn fixed_range(&self, net: &str, certain: bool) -> Result<Range, String> {
        match self.fixed.get(net) {
            Some(f) if certain => Ok(f.level.certain.clone()),
            Some(f) => f.level.bound.clone(),
            None => Ok(Range::ZERO),
        }
    }

    /// A form's range over its sources' bounds, or with `certain` over the ranges they surely reach.
    fn form_range(&self, form: &Form, certain: bool) -> Result<Range, String> {
        let mut r = Range::ZERO;
        let (mut lo, mut hi) = (0.0, 0.0);
        for (s, w) in form {
            let f = self.fixed_range(s, certain)?;
            lo += (w * f.lo).min(w * f.hi);
            hi += (w * f.lo).max(w * f.hi);
        }
        r.lo = r.lo.min(lo);
        r.hi = r.hi.max(hi);
        Ok(r)
    }

    /// The largest value of `a - b` over the sources' bounds (or, with `certain`, the ranges they surely reach),
    /// either sign.
    fn form_across(&self, a: &Form, b: &Form, certain: bool) -> Result<f64, String> {
        let mut d: Form = a.clone();
        for (s, w) in b {
            *d.entry(s.clone()).or_default() -= w;
        }
        let mut side = [0.0, 0.0];
        for (s, w) in d.iter().filter(|(_, w)| **w != 0.0) {
            let f = self.fixed_range(s, certain)?;
            for (k, sign) in [1.0, -1.0].into_iter().enumerate() {
                side[k] += (sign * w * f.lo).max(sign * w * f.hi);
            }
        }
        Ok(side[0].max(side[1]))
    }

    /// Analyse one group; `exclude` leaves out one instance's pins as sources (a rating judges what the rest of the
    /// circuit applies to a part, not what the part itself drives).
    fn analyse(&self, g: usize, exclude: Option<usize>) -> Group {
        let design = self.design;
        let members = &self.groups[g];
        let refname = |i: usize| design.instances[i].reference.clone();
        let mut poison: Vec<String> = Vec::new();
        let mut sources: Vec<(String, Level, bool)> = Vec::new(); // (who, its level, sets a level surely)
        let mut fixed_sources: BTreeSet<&str> = BTreeSet::new();
        let mut may = false;
        let mut sinks = false;
        let mut blocking = false; // a diode, LED or switch between
        let mut resistive = true;
        let mut tol_all = true;
        let mut because: Vec<String> = Vec::new();
        let mut edges: Vec<(usize, Result<usize, String>)> = Vec::new();
        let mut edge_parts: Vec<(usize, Option<f64>, Option<f64>)> = Vec::new();
        let mut seen_inst: BTreeSet<usize> = BTreeSet::new();
        for (mi, net) in members.iter().enumerate() {
            match design.net(net).map(|n| n.kind) {
                Some(NetKind::Power) => poison.push(format!("{net} is a Power() with no Rail(nominal=, tol_pct=)")),
                Some(NetKind::Switch) => poison.push(format!(
                    "{net} is declared kind=\"switch\": a switch node swings past its DC levels, so its peak is {}(\"{net}\", volts=)'s",
                    self.design.net_statement()
                )),
                _ => {}
            }
            let atts = self.att.get(net).map(Vec::as_slice).unwrap_or(&[]);
            let drives_here = atts.iter().any(|a| matches!(a, Att::Pin { drive: Drive::Sets | Drive::May, .. }));
            for a in atts {
                let excluded = exclude == Some(a.inst());
                match a {
                    Att::Offboard { inst } => poison.push(format!(
                        "{} ({}) is a connector on {net}: what drives it is off the board",
                        refname(*inst),
                        design.part(&design.instances[*inst].part).map_or("", |p| p.name.as_str())
                    )),
                    Att::Opaque { why, .. } => poison.push(why.clone()),
                    Att::Couple { inst, other } => {
                        if !self.fixed.contains_key(other) {
                            poison.push(format!(
                                "{} couples {net} to {other}, which is not fixed: {net} sits at {other}'s voltage plus the stored charge (a bootstrap, a charge pump, an AC coupling), which a DC derivation does not bound",
                                refname(*inst)
                            ));
                        }
                    }
                    Att::Dc { inst, other, device, ohms, tol } => {
                        if *device == Device::Inductor && drives_here {
                            let pins: Vec<String> = atts
                                .iter()
                                .filter_map(|x| match x {
                                    Att::Pin { inst, pin, drive: Drive::Sets | Drive::May, .. } => {
                                        Some(format!("{}.{pin}", refname(*inst)))
                                    }
                                    _ => None,
                                })
                                .collect();
                            poison.push(format!(
                                "{} is an inductor on {net}, which {} drive(s): a switch node, which L·di/dt takes past its DC levels (a diode's drop below ground, a boost's flyback above its output)",
                                refname(*inst),
                                pins.join(", ")
                            ));
                        }
                        if matches!(device, Device::Diode | Device::Led | Device::Switch) {
                            blocking = true;
                        }
                        let first = seen_inst.insert(*inst);
                        if *device != Device::Resistor || ohms.is_none() {
                            resistive = false;
                        }
                        if tol.is_none() {
                            tol_all = false;
                        }
                        if let Some(f) = self.fixed.get(other) {
                            if fixed_sources.insert(other.as_str()) {
                                sources.push((other.clone(), f.level.clone(), true));
                            }
                            edges.push((mi, Err(other.clone())));
                            edge_parts.push((*inst, *ohms, *tol));
                            because.push(format!("{} ({device}) from {other}", refname(*inst)));
                        } else if first {
                            let j = members.iter().position(|m| m == other).expect("one group");
                            edges.push((mi, Ok(j)));
                            edge_parts.push((*inst, *ohms, *tol));
                        }
                    }
                    Att::Pin { inst, pin, etype, drive, supply } => {
                        if excluded {
                            continue;
                        }
                        match drive {
                            Drive::Input => {}
                            Drive::PowerIn => sinks = true,
                            Drive::Sets | Drive::May => match supply {
                                Err(why) => poison.push(why.clone()),
                                Ok((level, rails)) => {
                                    let sure = *drive == Drive::Sets;
                                    may |= !sure;
                                    sources.push((format!("{}.{pin}", refname(*inst)), level.clone(), sure));
                                    because.push(format!(
                                        "{}.{pin} ({}{}) at {}",
                                        refname(*inst),
                                        etype,
                                        if sure { "" } else { ": may drive" },
                                        rails.join(", ")
                                    ));
                                }
                            },
                        }
                    }
                }
            }
        }
        if !poison.is_empty() {
            poison.sort();
            poison.dedup();
            return Group::Unknown(poison);
        }
        if sources.is_empty() {
            return Group::Unknown(vec![format!(
                "nothing drives {}: no Rail, no {}(volts=), no part with a supply on it, and no part that conducts DC to a net with a voltage",
                members.join(", "),
                self.design.net_statement()
            )]);
        }
        because.sort();
        because.dedup();
        let hull = sources.iter().fold(Level::exact(Range::ZERO), |acc, (_, l, _)| acc.union(l)).bound;
        let pin_sources = sources.iter().any(|(w, _, _)| w.contains('.'));
        let mut nets: BTreeMap<String, NetResult> = BTreeMap::new();
        let mut corners: Option<Vec<BTreeMap<String, Form>>> = None;
        if resistive && !pin_sources && !sinks && !edges.is_empty() {
            let nominal: Vec<f64> = edge_parts.iter().map(|(_, o, _)| 1.0 / o.unwrap_or(f64::INFINITY)).collect();
            let nom = solve(members, &edges, &nominal);
            // One tolerance per resistor (a part appears once per edge it makes, and a resistor between two members
            // makes one edge).
            let n_res = edge_parts.len();
            if fixed_sources.len() == 1 {
                // One source and no current path to another: every node sits at the source, whatever the values.
                let only = fixed_sources.iter().next().expect("one").to_string();
                corners = Some(vec![members.iter().map(|m| (m.clone(), Form::from([(only.clone(), 1.0)]))).collect()]);
            } else if tol_all && n_res <= MAX_CORNER_RESISTORS {
                let mut all = Vec::new();
                for bits in 0..(1u32 << n_res) {
                    let gs: Vec<f64> = edge_parts
                        .iter()
                        .enumerate()
                        .map(|(e, (_, o, t))| {
                            let t = t.unwrap_or(0.0) / 100.0;
                            let r = o.unwrap_or(f64::INFINITY) * if bits >> e & 1 == 1 { 1.0 + t } else { 1.0 - t };
                            1.0 / r
                        })
                        .collect();
                    if let Some(f) = solve(members, &edges, &gs) {
                        all.push(f);
                    }
                }
                if !all.is_empty() {
                    corners = Some(all);
                }
            }
            for m in members {
                let nominal_text = nom.as_ref().and_then(|f| f.get(m)).map(|f| {
                    let terms: Vec<String> = f.iter().map(|(s, w)| format!("{} × {s}", round4(*w))).collect();
                    terms.join(" + ")
                });
                let (bound, certain, how) = match &corners {
                    Some(all) if fixed_sources.len() == 1 => (
                        self.form_range(&all[0][m], false),
                        self.form_range(&all[0][m], true).ok(),
                        "through resistors from one source and nothing else: no DC current flows, so it sits at the source".to_string(),
                    ),
                    Some(all) => {
                        let bound = all.iter().try_fold(Range::ZERO, |a, c| self.form_range(&c[m], false).map(|r| a.union(&r)));
                        let sure: Vec<Range> = all.iter().filter_map(|c| self.form_range(&c[m], true).ok()).collect();
                        let lo = sure.iter().map(|r| r.lo).fold(f64::NEG_INFINITY, f64::max).min(0.0);
                        let hi = sure.iter().map(|r| r.hi).fold(f64::INFINITY, f64::min).max(0.0);
                        (
                            bound,
                            Some(Range { lo, hi }),
                            format!(
                                "a resistive divider: {} at nominal values, bounded at the corners of every resistor's tol_pct=",
                                nominal_text.unwrap_or_default()
                            ),
                        )
                    }
                    None => (
                        hull.clone(),
                        None,
                        format!(
                            "a resistive divider: {} at nominal values; {}, so it is bounded by its sources",
                            nominal_text.unwrap_or_default(),
                            if tol_all {
                                format!("more than {MAX_CORNER_RESISTORS} resistors")
                            } else {
                                "a resistor in it declares no tol_pct=".to_string()
                            }
                        ),
                    ),
                };
                nets.insert(
                    m.clone(),
                    NetResult { bound, certain, how: format!("{how} (through {})", because.join("; ")) },
                );
            }
            return Group::Known { nets, corners };
        }
        let single = sources.len() == 1 && sources[0].2 && !may && !sinks && !blocking;
        let certain = single.then(|| sources[0].1.certain.clone());
        for m in members {
            nets.insert(
                m.clone(),
                NetResult {
                    bound: hull.clone(),
                    certain: certain.clone(),
                    how: format!(
                        "from the parts that drive {}: {}{}",
                        if members.len() > 1 { "its DC group" } else { "it" },
                        because.join("; "),
                        if single {
                            String::new()
                        } else {
                            "; the hull of its sources (nothing settles one number it surely reaches)".to_string()
                        }
                    ),
                },
            );
        }
        Group::Known { nets, corners: None }
    }

    /// The bound (owed while a source's tolerance is GAP) and the certain range of a net, and why when neither is known.
    fn view(&self, net: &str, exclude: Option<usize>) -> Result<(Result<Range, String>, Option<Range>), String> {
        if let Some(f) = self.fixed.get(net) {
            return Ok((f.level.bound.clone(), Some(f.level.certain.clone())));
        }
        if self.domain_names.len() > 1 && self.domain.get(net).copied().flatten().is_none() {
            return Err(self.no_ground(net));
        }
        let Some(&g) = self.group_of.get(net) else { return Err(format!("{net} is not a net of the board")) };
        let touches =
            |i: usize| self.groups[g].iter().any(|m| self.att.get(m).is_some_and(|a| a.iter().any(|x| x.inst() == i)));
        let group = match exclude {
            Some(i) if touches(i) => self.analyse(g, exclude),
            _ => self.analysed[g].clone(),
        };
        match group {
            Group::Unknown(why) => Err(why.join("; ")),
            Group::Known { nets, .. } => {
                let r = &nets[net];
                Ok((r.bound.clone(), r.certain.clone()))
            }
        }
    }

    fn no_ground(&self, net: &str) -> String {
        format!(
            "its ground is not known: the board's grounds are not tied ({}), and {net}'s two-pin parts and single-ground parts reach none of them, or several",
            self.domain_names.join("; ")
        )
    }

    /// The voltage between two nets.
    pub(crate) fn between(&self, a: &str, b: &str) -> Between {
        let need = |n: &str, why: String| Between::NotKnown {
            missing: vec![format!("{}(\"{n}\", volts=)", self.design.net_statement())],
            reason: format!("{n}'s voltage is not known: {why}"),
        };
        let (ra, _) = match self.view(a, None) {
            Ok(x) => x,
            Err(why) => return need(a, why),
        };
        let (rb, _) = match self.view(b, None) {
            Ok(x) => x,
            Err(why) => return need(b, why),
        };
        if let Some(why) = self.cross_domain(a, b) {
            return why;
        }
        match (self.form(a), self.form(b)) {
            (Some(fa), Some(fb)) => {
                // One group's corners are one set of tolerances: its nets are paired corner by corner. Two groups'
                // tolerances are independent: every pair of corners.
                let same = self.group_of.contains_key(a) && self.group_of.get(a) == self.group_of.get(b);
                let pairs: Vec<(&Form, &Form)> =
                    if same { fa.iter().zip(fb.iter()).collect() } else { fa.iter().flat_map(|x| fb.iter().map(move |y| (x, y))).collect() };
                let across = |certain: bool| -> Result<(f64, f64), String> {
                    let values = pairs.iter().map(|(x, y)| self.form_across(x, y, certain)).collect::<Result<Vec<f64>, String>>()?;
                    Ok(values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v))))
                };
                let how = "solved: the largest difference of the two nets' forms over their sources' ranges, at every tolerance corner";
                match across(false) {
                    Ok((lo, hi)) => Between::Known { bound: round(hi), certain: Some(round(lo)), how: how.into() },
                    Err(missing) => match across(true) {
                        Ok((lo, _)) => Between::Surely { certain: round(lo), missing: vec![missing], how: how.into() },
                        Err(missing) => Between::NotKnown { missing: vec![missing.clone()], reason: format!("{missing} is owed") },
                    },
                }
            }
            _ => match (ra, rb) {
                (Ok(ra), Ok(rb)) => Between::Known {
                    bound: round(ra.across(&rb)),
                    certain: None,
                    how: "the largest difference the two ranges allow: max(a.hi - b.lo, b.hi - a.lo)".into(),
                },
                (Err(missing), _) | (_, Err(missing)) => Between::NotKnown {
                    reason: format!("the voltage between {a} and {b} is bounded by their ranges, and {missing} is owed"),
                    missing: vec![missing],
                },
            },
        }
    }

    /// Each tolerance corner's form of a net, when it is fixed (one form, itself) or in a resistive group with every
    /// tolerance declared.
    fn form(&self, net: &str) -> Option<Vec<Form>> {
        if self.fixed.contains_key(net) {
            return Some(vec![Form::from([(net.to_string(), 1.0)])]);
        }
        match &self.analysed[*self.group_of.get(net)?] {
            Group::Known { corners: Some(all), .. } => Some(all.iter().map(|c| c[net].clone()).collect()),
            _ => None,
        }
    }

    /// Why the voltage between two nets is not defined: they are measured from grounds nothing ties.
    pub(crate) fn cross_domain(&self, a: &str, b: &str) -> Option<Between> {
        if self.domain_names.len() <= 1 {
            return None;
        }
        let (da, db) = (self.domain.get(a).copied().flatten()?, self.domain.get(b).copied().flatten()?);
        (da != db).then(|| {
            let (ga, gb) = (&self.domain_names[da], &self.domain_names[db]);
            Between::NotKnown {
                missing: vec![format!("Bridge(\"{}\", \"{}\")", first(ga), first(gb))],
                reason: format!(
                    "{a} is measured from {ga} and {b} from {gb}, which no part that conducts DC and no Bridge() ties: the voltage between them is not defined"
                ),
            }
        })
    }

    /// The ground domain a net is measured from, by name.
    /// The statement that writes a net's `volts=` (`Design::net_statement`).
    pub(crate) fn net_statement(&self) -> &'static str {
        self.design.net_statement()
    }

    pub(crate) fn ground(&self, net: &str) -> Option<&str> {
        self.domain.get(net).copied().flatten().and_then(|d| self.domain_names.get(d)).map(String::as_str)
    }

    /// What the circuit outside instance `inst` applies to its pin's net: the bound (owed while a source's tolerance is
    /// GAP), and the certain range.
    pub(crate) fn at_pin(&self, inst: usize, net: &str) -> Result<(Result<Range, String>, Option<Range>), String> {
        self.view(net, Some(inst))
    }

    fn record(&mut self, facts: &mut Vec<Fact>) {
        let mut unknown: Vec<(String, String)> = Vec::new();
        let design = self.design;
        for net in &design.nets {
            let ground = self.ground(&net.name).filter(|_| self.domain_names.len() > 1).map(str::to_string);
            if let Some(f) = self.fixed.get(&net.name) {
                let c = &f.level.certain;
                match &f.level.bound {
                    Ok(r) => {
                        self.ranges.insert(net.name.clone(), r.clone());
                    }
                    Err(missing) => {
                        self.owed.insert(net.name.clone(), missing.clone());
                    }
                }
                let bound = f.level.bound.as_ref().ok();
                self.nets.push(NetVoltage {
                    net: net.name.clone(),
                    basis: f.basis,
                    lo: bound.map(|r| round(r.lo)),
                    hi: bound.map(|r| round(r.hi)),
                    certain: Some((round(c.lo), round(c.hi))),
                    ground,
                    how: f.how.clone(),
                    inputs: f.inputs.clone(),
                });
                continue;
            }
            let found = self.view(&net.name, None).map(|(b, c)| {
                let how = match &self.analysed[self.group_of[&net.name]] {
                    Group::Known { nets, .. } => nets[&net.name].how.clone(),
                    Group::Unknown(_) => String::new(),
                };
                (b, c, how)
            });
            match found {
                Ok((Ok(bound), certain, how)) => {
                    self.ranges.insert(net.name.clone(), bound.clone());
                    self.nets.push(NetVoltage {
                        net: net.name.clone(),
                        basis: VoltageBasis::Derived,
                        lo: Some(round(bound.lo)),
                        hi: Some(round(bound.hi)),
                        certain: certain.map(|c| (round(c.lo), round(c.hi))),
                        ground,
                        how,
                        inputs: Vec::new(),
                    });
                }
                // Its bound is owed by a rail's GAP tolerance, which that GAP's `spec.gap` names: no
                // `net.volts_not_derived`.
                Ok((Err(missing), certain, how)) => {
                    self.owed.insert(net.name.clone(), missing.clone());
                    self.nets.push(NetVoltage {
                        net: net.name.clone(),
                        basis: VoltageBasis::Derived,
                        lo: None,
                        hi: None,
                        certain: certain.map(|c| (round(c.lo), round(c.hi))),
                        ground,
                        how: format!("{how}; its bound is owed: {missing}"),
                        inputs: Vec::new(),
                    });
                }
                Err(why) => {
                    // A Power() with no Rail is check's rail.missing; it is not repeated here.
                    if net.kind != NetKind::Power {
                        unknown.push((net.name.clone(), why.clone()));
                    }
                    self.nets.push(NetVoltage {
                        net: net.name.clone(),
                        basis: VoltageBasis::Unknown,
                        lo: None,
                        hi: None,
                        certain: None,
                        ground,
                        how: if net.kind == NetKind::Power {
                            "a Power() with no Rail(nominal=, tol_pct=)".into()
                        } else {
                            why
                        },
                        inputs: Vec::new(),
                    });
                }
            }
        }
        if !unknown.is_empty() {
            // A clearance compile cannot derive stops the build (owner, 2026-10-31): a net with no voltage has no
            // clearance to any other.
            facts.push(
                Fact::error(
                    "net.volts_not_derived",
                    format!(
                        "{} net(s) have no voltage, so no clearance to them is derived and the build stops; each needs {}(volts=): {}",
                        unknown.len(),
                        self.design.net_statement(),
                        unknown.iter().map(|(n, w)| format!("{n} ({w})")).collect::<Vec<_>>().join("; ")
                    ),
                )
                .items(unknown.iter().map(|(n, _)| n.clone()))
                .at(design.nets.iter().find(|n| n.name == unknown[0].0).map(|n| n.at.clone())),
            );
        }
    }
}

fn first(domain: &str) -> &str {
    domain.split('+').next().unwrap_or(domain)
}

fn round4(v: f64) -> f64 {
    pcbc_model::num::round_to(v, 4)
}

/// Volts in the record: to the µV.
pub(crate) fn round(v: f64) -> f64 {
    pcbc_model::num::round_to(v, 6)
}
