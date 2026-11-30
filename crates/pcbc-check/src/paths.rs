//! What a `Path()` may say, asked of the netlist (docs/physics-subjects.md §3, §5, §7; docs/net-path-physics.md).
//! Carried from the Python tree's `paths._path_refusals`, `_link_cycles`, `_backwards` and `_balance`: each refusal is
//! a fact on the Path's line, and a Path refused for what it says is left out of the net's link, loop, sense and
//! balance rules, as there.
//!
//! A station is its pads: `U1.GND` is every pad of pin GND, `U1.4` the one pad 4, and two spellings that share a pad
//! are one station.

use crate::{on, Index};
use pcbc_model::{Fact, NetKind, PadRef, ReqBody, Requirement, Subject};
use std::collections::{BTreeMap, BTreeSet};

/// One Path, resolved.
struct P<'a> {
    req: &'a Requirement,
    written: &'a [PadRef],
    /// Each station's pads (`REF.PAD`), sorted.
    st: Vec<Vec<String>>,
    amps: Option<f64>,
    /// Each draw (`amps={station: A}`) at the index of the station it names by its pads; None: it names none.
    draws: Vec<(Option<usize>, f64)>,
    /// Each link's current (`Design::link_amps`, the one compile reads).
    links: Vec<Option<f64>>,
    sense: bool,
}

impl P<'_> {
    /// What this Path leaves at its station `i` (> 0): its draw there, or for a number `amps=` all of it at the last
    /// station and nothing in between.
    fn draw_at(&self, i: usize) -> f64 {
        if !self.draws.is_empty() {
            return self.draws.iter().filter(|(k, _)| *k == Some(i)).map(|(_, a)| a).sum();
        }
        if i == self.st.len() - 1 {
            self.amps.unwrap_or(0.0)
        } else {
            0.0
        }
    }

    /// The current link `i` carries: the draws beyond it (Kirchhoff), or the number on every link.
    fn link_amps(&self, i: usize) -> f64 {
        self.links.get(i).copied().flatten().unwrap_or(0.0)
    }

    fn who(&self) -> &str {
        &self.req.id
    }
}

fn g(x: f64) -> String {
    let r = pcbc_model::num::round_to(x, 9);
    format!("{r}")
}

fn and(xs: &[String]) -> String {
    match xs {
        [] => String::new(),
        [one] => one.clone(),
        _ => format!("{} and {}", xs[..xs.len() - 1].join(", "), xs[xs.len() - 1]),
    }
}

fn pad_numbers(st: &[String]) -> Vec<String> {
    st.iter().map(|x| x.split_once('.').map_or(x.clone(), |(_, n)| n.to_string())).collect()
}

pub(crate) fn check(idx: &Index, facts: &mut Vec<Fact>) {
    let design = idx.design;
    // Which statement times each net: a Pair's member, a Bus's member.
    let mut pair_of: BTreeMap<&str, &Requirement> = BTreeMap::new();
    let mut bus_of: BTreeMap<&str, &Requirement> = BTreeMap::new();
    for r in &design.spec {
        match &r.subject {
            Subject::Pair { p, n } => {
                pair_of.entry(p.as_str()).or_insert(r);
                pair_of.entry(n.as_str()).or_insert(r);
            }
            Subject::Bus { nets } => {
                for n in nets {
                    bus_of.entry(n.as_str()).or_insert(r);
                }
            }
            _ => {}
        }
    }
    let mut ok: BTreeMap<&str, Vec<P>> = BTreeMap::new();
    for req in &design.spec {
        let (Subject::Path { net, stations }, ReqBody::Path { amps, draws, sense, .. }) = (&req.subject, &req.body)
        else {
            continue;
        };
        let st: Vec<Vec<String>> = stations.iter().map(|s| idx.station_pads(s)).collect();
        let on_net = stations.iter().all(|s| {
            idx.resolve(s).is_ok_and(|r| r.inst.pins.get(&r.pin.name).map(String::as_str) == Some(net.as_str()))
        });
        if !on_net || idx.net(net).is_none() {
            continue; // spec.rs names the station that does not resolve or is off the net
        }
        let p = P {
            req,
            written: stations,
            st,
            amps: amps.as_ref().map(|a| a.value),
            draws: draws.iter().map(|(s, a)| (design.draw_station(stations, s), a.value)).collect(),
            links: design.link_amps(stations, amps.as_ref().map(|a| a.value), draws),
            sense: *sense,
        };
        if let Some(f) = refusal(idx, &p, net, pair_of.get(net.as_str()).copied(), bus_of.get(net.as_str()).copied()) {
            facts.push(f);
            continue;
        }
        let twice = (0..p.st.len()).any(|i| (0..i).any(|j| p.st[i] == p.st[j] || p.written[i] == p.written[j]));
        let bad_draw = p.draws.iter().any(|(k, _)| matches!(k, None | Some(0)));
        if twice || bad_draw {
            continue; // spec.rs states it
        }
        ok.entry(net.as_str()).or_default().push(p);
    }
    for (net, paths) in &ok {
        let poured = idx.plane(net).is_some();
        links_twice(paths, facts);
        if !poured {
            cycles(net, paths, facts);
            balance(net, paths, facts);
        }
        for p in paths.iter().filter(|p| p.sense) {
            every_pad(idx, net, p, facts);
            if let Some(why) = backwards(idx, net, p, paths) {
                facts.push(on(p.req, Fact::error("path.sense_backwards", format!("{}: {why}", p.who()))));
            }
        }
    }
}

/// The first thing a Path may not say, as a fact (direction §7b: no rewritten line).
fn refusal(idx: &Index, p: &P, net: &str, pair: Option<&Requirement>, bus: Option<&Requirement>) -> Option<Fact> {
    let who = p.who();
    let err = |code: &str, msg: String| Some(on(p.req, Fact::error(code, msg)));
    let ReqBody::Path {
        amps,
        temp_rise_c,
        vias,
        vias_max,
        layers,
        reference,
        z_se_ohm,
        z_tol_pct,
        length_mm,
        sense,
        ..
    } = &p.req.body
    else {
        return None;
    };
    let n = p.st.len();
    // A pair member's Path starts and ends on one pad each, so its length runs between two points. A station of
    // several pads in the middle of a Path is one pin's pads, joined inside the part (a flow-through ESD array's pads
    // 1 and 6): the current enters the station at any of them and leaves from any (docs/rust-architecture.md §25.6).
    if let Some(i) = [0, n - 1].into_iter().find(|&i| p.st[i].len() > 1) {
        if let Some(pr) = pair {
            return err(
                "path.pair_station_pads",
                format!(
                    "{who}: {} is pads {}; a pair's Path starts and ends on one pad each ({})",
                    p.written[i],
                    and(&pad_numbers(&p.st[i])),
                    pr.id
                ),
            );
        }
    }
    // Inside the part nothing is known to carry a current between a pin's pads: a Path with a current enters and
    // leaves each middle station by one pad.
    if let (Some(_), Some(i)) = (amps, (1..n.saturating_sub(1)).find(|&i| p.st[i].len() > 1)) {
        return err(
            "path.mid_station_pads",
            format!(
                "{who}: {} is pads {} of {}, in the middle of a Path with amps=; its current would pass between {} inside the part, which nothing rates: name the pad it passes",
                p.written[i],
                and(&pad_numbers(&p.st[i])),
                p.written[i].part,
                and(&p.st[i])
            ),
        );
    }
    let fields: Vec<&str> = [
        ("amps", amps.is_some()),
        ("temp_rise_c", temp_rise_c.is_some()),
        ("vias", vias.is_some()),
        ("vias_max", vias_max.is_some()),
        ("layers", layers.is_some()),
        ("reference", reference.is_some()),
        ("z_se_ohm", z_se_ohm.is_some()),
        ("z_tol_pct", z_tol_pct.is_some()),
        ("length_mm", length_mm.is_some()),
        ("sense", *sense),
    ]
    .into_iter()
    .filter_map(|(k, given)| given.then_some(k))
    .collect();
    if fields.is_empty() {
        return None;
    }
    if let Some(pr) = pair {
        let f0 = fields[0];
        let Subject::Pair { p: a, n: b } = &pr.subject else { return None };
        return err(
            "path.pair_member_field",
            format!(
                "{who}: {f0}= on half of the pair {a}/{b}; the pair's numbers are on {} (its line), and a Path on a pair net names stations only",
                pr.id
            ),
        )
        .map(|f| f.related(pr.at.clone()).items(fields.iter().map(|s| s.to_string())));
    }
    if let (Some(b), Some(_)) = (bus, length_mm) {
        return err(
            "path.bus_member_length",
            format!("{who}: length_mm= on {net}, a member of {}; a Bus holds the length budget of each of its members (Bus length_mm=)", b.id),
        )
        .map(|f| f.related(b.at.clone()));
    }
    if let Some(plane) = idx.plane(net) {
        if *sense {
            return err(
                "path.sense_on_plane",
                format!("{who}: a sense path on {net}, which is poured on {}; the pour joins its far pad, so it is not Kelvin", plane.layer),
            )
            .map(|f| f.related(plane.at.clone()));
        }
        if amps.is_some() {
            if idx.net(net).is_some_and(|n| n.kind == NetKind::Ground) {
                return err(
                    "path.return_path",
                    format!("{who}: {net} is poured on {}, and a Path with amps= on a poured ground is a return path, which is not built", plane.layer),
                )
                .map(|f| f.related(plane.at.clone()));
            }
            let copper = [
                ("vias", vias.is_some()),
                ("layers", layers.is_some()),
                ("vias_max", vias_max.is_some()),
                ("reference", reference.is_some()),
                ("z_se_ohm", z_se_ohm.is_some()),
                ("length_mm", length_mm.is_some()),
            ];
            if let Some((f0, _)) = copper.iter().find(|(_, given)| *given) {
                return err(
                    "path.pour_field",
                    format!("{who}: {f0}= describes the copper between two stations, and on the {net} pour ({}) that copper is the pour", plane.layer),
                )
                .map(|f| f.related(plane.at.clone()));
            }
        }
    }
    if *sense && amps.is_some() {
        return err(
            "path.sense_amps",
            format!("{who}: sense=True takes no amps=; a sense branch carries a measurement, not a load"),
        );
    }
    if temp_rise_c.is_some() && amps.is_none() {
        return err("path.rise_no_amps", format!("{who}: temp_rise_c= sizes a current, and this Path gives no amps="));
    }
    None
}

/// A link (two consecutive stations) carries one width: two Paths may not both name it.
fn links_twice(paths: &[P], facts: &mut Vec<Fact>) {
    let mut seen: BTreeMap<(Vec<String>, Vec<String>), &P> = BTreeMap::new();
    for p in paths {
        for i in 0..p.st.len() - 1 {
            let (a, b) = (p.st[i].clone(), p.st[i + 1].clone());
            let key = if a < b { (a, b) } else { (b, a) };
            match seen.get(&key) {
                Some(first) if !std::ptr::eq(*first, p) => facts.push(
                    on(
                        p.req,
                        Fact::error(
                            "path.link_twice",
                            format!(
                                "{}: the link {} -> {} is also {}'s; a link carries one width",
                                p.who(),
                                p.written[i],
                                p.written[i + 1],
                                first.who()
                            ),
                        ),
                    )
                    .related(first.req.at.clone()),
                ),
                Some(_) => {}
                None => {
                    seen.insert(key, p);
                }
            }
        }
    }
}

/// A sense path names every pad of its net: nothing is left to be the rail it leaves.
fn every_pad(idx: &Index, net: &str, p: &P, facts: &mut Vec<Fact>) {
    let all = idx.pads_on(net);
    let named: BTreeSet<&String> = p.st.iter().flatten().collect();
    if !all.is_empty() && all.iter().all(|x| named.contains(x)) {
        facts.push(on(
            p.req,
            Fact::error(
                "path.sense_every_pad",
                format!("{}: a sense path names every pad of {net}; a sense branch leaves a rail, and nothing is left to be the rail", p.who()),
            ),
        ));
    }
}

/// The declared links of a net form a tree: a link whose two stations other links already join closes a loop, and the
/// router lays one route between copper already joined, so that link's current would run in the others' copper.
fn cycles(net: &str, paths: &[P], facts: &mut Vec<Fact>) {
    let mut adj: BTreeMap<String, Vec<(String, Option<String>)>> = BTreeMap::new();
    let edge = |adj: &mut BTreeMap<String, Vec<(String, Option<String>)>>, a: &str, b: &str, what: Option<String>| {
        adj.entry(a.to_string()).or_default().push((b.to_string(), what.clone()));
        adj.entry(b.to_string()).or_default().push((a.to_string(), what));
    };
    let chain = |adj: &BTreeMap<String, Vec<(String, Option<String>)>>, a: &str, b: &str| -> Option<Vec<String>> {
        let mut prev: BTreeMap<String, Option<(String, Option<String>)>> = BTreeMap::from([(a.to_string(), None)]);
        let mut queue = std::collections::VecDeque::from([a.to_string()]);
        while let Some(u) = queue.pop_front() {
            if u == b {
                let mut out = Vec::new();
                let mut at = u;
                while let Some(Some((from, what))) = prev.get(&at).cloned() {
                    out.extend(what);
                    at = from;
                }
                out.reverse();
                return Some(out);
            }
            for (v, what) in adj.get(&u).into_iter().flatten() {
                if !prev.contains_key(v) {
                    prev.insert(v.clone(), Some((u.clone(), what.clone())));
                    queue.push_back(v.clone());
                }
            }
        }
        None
    };
    let mut done: BTreeSet<(Vec<String>, Vec<String>)> = BTreeSet::new();
    for p in paths {
        for s in &p.st {
            for x in &s[1..] {
                edge(&mut adj, &s[0], x, None);
            }
        }
        for i in 0..p.st.len() - 1 {
            let (sa, sb) = (p.st[i].clone(), p.st[i + 1].clone());
            let key = if sa < sb { (sa, sb) } else { (sb, sa) };
            if !done.insert(key) {
                continue; // a link named twice: path.link_twice states it
            }
            let what = format!("{} ({} -> {})", p.who(), p.written[i], p.written[i + 1]);
            let (a, b) = (&p.st[i][0], &p.st[i + 1][0]);
            if let Some(got) = chain(&adj, a, b) {
                let joined = if got.is_empty() { "one station".to_string() } else { got.join(" and ") };
                facts.push(on(
                    p.req,
                    Fact::error(
                        "path.cycle",
                        format!(
                            "{net}: {what} joins two stations that {joined} already join, so the declared links of {net} close a loop; the router lays one route between copper already joined, so this link would get no copper of its own and its current would run in the other links' copper"
                        ),
                    )
                    .items(got),
                ));
                continue;
            }
            edge(&mut adj, a, b, Some(what));
        }
    }
}

/// Why a sense path reads backwards, or None (net-path-physics §3.2): its far station is a pad of a two-pad part whose
/// other pad is a station of a Path carrying current on the other net; or its far station is where the net's current
/// enters or leaves (a connector's pad, a power pin); or another Path of the net names its last station and not its
/// first.
fn backwards(idx: &Index, net: &str, p: &P, paths: &[P]) -> Option<String> {
    let design = idx.design;
    let n = p.st.len();
    let (first_w, last_w) = (&p.written[0], &p.written[n - 1]);
    let far = &p.st[n - 1];
    if let [only] = far.as_slice() {
        let (r, num) = only.split_once('.')?;
        if let Some(inst) = idx.instance(r) {
            if let Some(part) = idx.part(&inst.part) {
                let pads: Vec<(&str, &str)> = part
                    .pins
                    .iter()
                    .flat_map(|pin| {
                        let bound = inst.pins.get(&pin.name).map_or("", String::as_str);
                        pin.pads.iter().map(move |x| (x.as_str(), bound))
                    })
                    .collect();
                if pads.len() == 2 {
                    if let Some((other_num, other)) = pads.iter().find(|(x, _)| *x != num) {
                        let other_pad = format!("{r}.{other_num}");
                        let carrier = design.spec.iter().find(|q| match (&q.subject, &q.body) {
                            (Subject::Path { net: qn, stations }, ReqBody::Path { amps: Some(_), .. }) => {
                                qn == other && stations.iter().any(|s| idx.station_pads(s).contains(&other_pad))
                            }
                            _ => false,
                        });
                        if let Some(q) = carrier {
                            return Some(format!(
                                "its far station {last_w} is a pad of {r}, whose other pad {other_pad} is a station of {}, which carries current on {other}, so it sits on the load; a sense Path starts where it leaves the rail",
                                q.id
                            ));
                        }
                    }
                }
            }
        }
    }
    for x in far {
        let Some((r, num)) = x.split_once('.') else { continue };
        let Some(inst) = idx.instance(r) else { continue };
        let Some(part) = idx.part(&inst.part) else { continue };
        let why = if part.device == pcbc_model::Device::Connector {
            Some(format!("a pad of connector {r}, where its current comes onto or off the board"))
        } else {
            part.pins
                .iter()
                .find(|pin| pin.pads.iter().any(|y| y == num) && matches!(pin.etype.as_str(), "power_in" | "power_out"))
                .map(|pin| format!("{r}'s {} pin, which its symbol types {}", pin.name, pin.etype))
        };
        if let Some(why) = why {
            return Some(format!(
                "its far station {last_w} is {why}; a sense Path's copper beyond its first station {first_w} reaches the rest of {net} only inside {first_w}, so {last_w}'s current would run in the sense trace"
            ));
        }
    }
    let first: BTreeSet<&String> = p.st[0].iter().collect();
    let last: BTreeSet<&String> = far.iter().collect();
    for q in paths.iter().filter(|q| !std::ptr::eq(*q, p)) {
        let names: BTreeSet<&String> = q.st.iter().flatten().collect();
        if !last.is_disjoint(&names) && first.is_disjoint(&names) {
            return Some(format!(
                "{} names {last_w}, this Path's last station, and not {first_w}, its first; a sense Path starts at the station it shares",
                q.who()
            ));
        }
    }
    None
}

/// Station groups: pad sets that share a pad are one station. Returns each pad set's group key (its sorted pads).
fn groups(paths: &[P]) -> BTreeMap<Vec<String>, Vec<String>> {
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    fn find(parent: &mut BTreeMap<String, String>, x: &str) -> String {
        let mut x = x.to_string();
        loop {
            let p = parent.entry(x.clone()).or_insert_with(|| x.clone()).clone();
            if p == x {
                return x;
            }
            x = p;
        }
    }
    for s in paths.iter().flat_map(|p| p.st.iter()) {
        for x in &s[1..] {
            let (ra, rb) = (find(&mut parent, &s[0]), find(&mut parent, x));
            if ra != rb {
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                parent.insert(hi, lo);
            }
        }
        find(&mut parent, &s[0]);
    }
    let mut members: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let keys: Vec<String> = parent.keys().cloned().collect();
    for x in keys {
        let root = find(&mut parent, &x);
        members.entry(root).or_default().push(x);
    }
    let mut out = BTreeMap::new();
    for s in paths.iter().flat_map(|p| p.st.iter()) {
        let root = find(&mut parent, &s[0]);
        let mut m = members[&root].clone();
        m.sort();
        out.insert(s.clone(), m);
    }
    out
}

/// At a station some Path enters, the Paths that leave it may not carry more than enter it (§3.3, §5). A Path enters
/// each station after its first and brings there only what it draws there; a Path with no amps= brings none.
fn balance(net: &str, paths: &[P], facts: &mut Vec<Fact>) {
    let group = groups(paths);
    #[derive(Default)]
    struct Row<'a, 'b> {
        names: Vec<String>,
        enter: Vec<(&'b P<'a>, usize)>,
        leave: Vec<&'b P<'a>>,
    }
    let mut stations: BTreeMap<Vec<String>, Row> = BTreeMap::new();
    for p in paths {
        for i in 1..p.st.len() {
            let row = stations.entry(group[&p.st[i]].clone()).or_default();
            row.names.push(p.written[i].to_string());
            row.enter.push((p, i));
        }
        if p.amps.is_some() {
            let row = stations.entry(group[&p.st[0]].clone()).or_default();
            row.names.push(p.written[0].to_string());
            row.leave.push(p);
        }
    }
    for row in stations.values() {
        if row.enter.is_empty() || row.leave.is_empty() {
            continue;
        }
        let a_in: f64 = row.enter.iter().map(|(p, i)| p.draw_at(*i)).sum();
        let a_out: f64 = row.leave.iter().map(|p| p.amps.unwrap_or(0.0)).sum();
        if a_out <= a_in + 1e-9 {
            continue;
        }
        let mut spell: Vec<String> = Vec::new();
        for n in &row.names {
            if !spell.contains(n) {
                spell.push(n.clone());
            }
        }
        let name = if spell.len() == 1 {
            spell[0].clone()
        } else {
            format!("{} (also written {}, which shares its pads)", spell[0], and(&spell[1..]))
        };
        let lv = row.leave.iter().map(|p| p.who().to_string()).collect::<Vec<_>>().join(" and ");
        let verb = if row.leave.len() > 1 { "leave" } else { "leaves" };
        let brought: Vec<String> = row
            .enter
            .iter()
            .map(|(p, i)| {
                if p.amps.is_none() {
                    format!("{} enters {} with no amps=, so its link {} -> {} is sized for no current and brings none", p.who(), p.written[*i], p.written[i - 1], p.written[*i])
                } else if *i < p.st.len() - 1 {
                    format!(
                        "{name} is a middle station of {}, which draws {} A there and sizes its link {} -> {} for {} A, the draws beyond that link",
                        p.who(),
                        g(p.draw_at(*i)),
                        p.written[i - 1],
                        p.written[*i],
                        g(p.link_amps(i - 1))
                    )
                } else {
                    format!("{} brings {} A to it", p.who(), g(p.draw_at(*i)))
                }
            })
            .collect();
        let first = row.leave[0];
        let mut f = on(
            first.req,
            Fact::error(
                "path.balance",
                format!(
                    "{net}: {lv} {verb} {name} with {} A; {}; currents at a station must balance, and an off-path branch carries none of a Path's",
                    g(a_out),
                    brought.join("; ")
                ),
            )
            .number("amps_out", pcbc_model::num::Quantity { value: a_out, unit: pcbc_model::Unit::A })
            .number("amps_in", pcbc_model::num::Quantity { value: a_in, unit: pcbc_model::Unit::A }),
        );
        for p in row.leave.iter().skip(1).copied().chain(row.enter.iter().map(|(p, _)| *p)) {
            if p.req.at != first.req.at {
                f = f.related(p.req.at.clone());
            }
        }
        facts.push(f);
    }
}
