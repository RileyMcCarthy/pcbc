//! `schematic.core.star`'s lines checked against the circuit and resolved to sheet symbols and pins. A line that
//! names what the board does not have, or a relation no drawing can meet, is a fact on its line and locks nothing.

use crate::geom::Orient;
use crate::net::{Board, Kind};
use pcbc_model::sch::{FieldName, Mirror, PlaceAnchor, SchCore, SchLabel, SchPower, SchText, Side};
use pcbc_model::{Fact, Span};
use std::collections::{BTreeMap, BTreeSet};

/// A relation a core line fixes.
#[derive(Clone, Debug, PartialEq)]
pub enum Relation {
    /// Hang off (symbol, pin) by its own pin.
    To { parent: usize, pin: usize, own: usize, side: Option<Side>, gap: Option<f64> },
    /// Stand under a symbol.
    Below { target: usize },
    /// The region's anchor.
    Anchor,
}

#[derive(Clone, Debug)]
pub enum LabelForm {
    Stub { side: Side, stub: f64 },
}

#[derive(Default, Debug)]
pub struct Locks {
    pub pose: BTreeMap<usize, ((f64, f64), Orient, Span)>,
    /// `rotate=`/`mirror=` without `at=`: the turn the solved pose must take.
    pub turn: BTreeMap<usize, (Option<u32>, Option<Mirror>, Span)>,
    pub relation: BTreeMap<usize, (Relation, Span)>,
    pub text: BTreeMap<(usize, FieldName), SchText>,
    pub label: BTreeMap<(usize, usize), SchLabel>,
    pub power: BTreeMap<(usize, usize), SchPower>,
    /// Lines that resolved, by their line, for gen's `# locked:` notes.
    pub lines: BTreeSet<u32>,
}

fn at(f: Fact, s: &Span) -> Fact {
    f.at(Some(s.clone()))
}

fn boxed(f: Fact, s: &Span) -> Box<Fact> {
    Box::new(at(f, s))
}

/// The sheet symbol a key names, or the fact.
fn key_sym(board: &Board, key: &str, what: &str, line: &Span) -> Result<usize, Box<Fact>> {
    if let Some(s) = board.sym(key) {
        return Ok(s);
    }
    let (r, u) = key.split_once(':').unwrap_or((key, ""));
    match board.units_of.get(r) {
        Some(units) if !u.is_empty() => {
            let have: Vec<&str> = units.iter().map(|&s| board.syms[s].key.as_str()).collect();
            Err(boxed(
                Fact::error(
                    "sch.unknown",
                    if units.len() == 1 {
                        format!("{what}: {r} is one symbol (its part has one unit), and {key:?} names unit {u}")
                    } else {
                        format!("{what}: {r} has units {}, and no {key:?}", have.join(", "))
                    },
                ),
                line,
            ))
        }
        Some(units) => {
            let have: Vec<&str> = units.iter().map(|&s| board.syms[s].key.as_str()).collect();
            Err(boxed(
                Fact::error(
                    "sch.unknown",
                    format!(
                        "{what}: {r} is drawn as {} symbols ({}); name one, as REF:UNIT",
                        units.len(),
                        have.join(", ")
                    ),
                ),
                line,
            ))
        }
        None => Err(boxed(Fact::error("sch.unknown", format!("{what}: the board has no part {r}")), line)),
    }
}

/// `KEY.PIN` → (symbol, pin), or the fact.
fn pin_of(board: &Board, token: &str, what: &str, line: &Span) -> Result<(usize, usize), Box<Fact>> {
    let (key, pin) = token.split_once('.').unwrap_or((token, ""));
    let s = match board.sym(key) {
        Some(s) => s,
        None => {
            // A part of several units by its reference: the unit that draws the pin.
            if let Some(units) = board.units_of.get(key) {
                if let Some(found) = units.iter().find_map(|&u| board.syms[u].pin(pin).map(|p| (u, p))) {
                    return Ok(found);
                }
            }
            key_sym(board, key, what, line)?
        }
    };
    let sym = &board.syms[s];
    match sym.pin(pin) {
        Some(p) => Ok((s, p)),
        None => {
            // Another unit of the part draws it?
            if let Some(units) = board.units_of.get(&sym.reference) {
                if let Some(&u) = units.iter().find(|&&u| u != s && board.syms[u].pin(pin).is_some()) {
                    return Err(boxed(
                        Fact::error(
                            "sch.unknown",
                            format!("{what}: {} does not draw pin {pin}; {} does", sym.key, board.syms[u].key),
                        ),
                        line,
                    ));
                }
            }
            let mut have: Vec<String> = sym.pins.iter().enumerate().map(|(i, _)| sym.pin_token(i)).collect();
            have.dedup();
            Err(boxed(
                Fact::error(
                    "sch.unknown",
                    format!("{what}: {} has no pin {pin} (its pins: {})", sym.key, have.join(", ")),
                ),
                line,
            ))
        }
    }
}

fn pins_with_nets(board: &Board, s: usize) -> String {
    let sym = &board.syms[s];
    sym.pins
        .iter()
        .enumerate()
        .map(|(i, p)| {
            format!("{}={}", sym.pin_token(i), p.net.map_or("no net".to_string(), |n| board.net(n).name.clone()))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Resolve every line; `region_of` names each symbol's region (members are resolved first).
pub fn resolve(board: &Board, core: &SchCore, region_of: &BTreeMap<usize, String>) -> (Locks, Vec<Fact>) {
    let mut l = Locks::default();
    let mut facts = Vec::new();
    for n in &core.nets {
        if !board.net_index.contains_key(&n.net) {
            facts.push(at(
                Fact::error("sch.unknown", format!("SchNet({:?}): the board has no net {}", n.net, n.net)),
                &n.at,
            ));
        } else {
            l.lines.insert(n.at.line);
        }
    }
    for r in &core.regions {
        let what = format!("SchRegion({:?})", r.name);
        for m in &r.members {
            if board.sym(m).is_none() && !board.units_of.contains_key(m) {
                if let Err(f) = key_sym(board, m, &what, &r.at) {
                    facts.push(*f);
                }
            }
        }
    }
    // A member twice across regions.
    let mut home: BTreeMap<usize, &str> = BTreeMap::new();
    for r in &core.regions {
        for s in crate::regions::members_of(board, core, r) {
            if let Some(other) = home.insert(s, &r.name) {
                facts.push(at(
                    Fact::error(
                        "sch.duplicate",
                        format!("SchRegion({:?}): {} is already a member of SchRegion({other:?}); a symbol is in one region", r.name, board.syms[s].key),
                    ),
                    &r.at,
                ));
            }
        }
    }
    for p in &core.places {
        let what = format!("SchPlace({:?})", p.key);
        let s = match key_sym(board, &p.key, &what, &p.at) {
            Ok(s) => s,
            Err(f) => {
                facts.push(*f);
                continue;
            }
        };
        let orient = Orient::new(p.rotate.unwrap_or(0), p.mirror);
        let rel = match &p.anchor {
            PlaceAnchor::Pose { x, y } => {
                if !core.regions.iter().any(|r| crate::regions::members_of(board, core, r).contains(&s)) {
                    facts.push(at(
                        Fact::error(
                            "sch.frame",
                            format!("{what}: at= is a pose in its region's frame, and {} is in no SchRegion(members=) of schematic.core.star; gen writes the region the layout put it in", p.key),
                        ),
                        &p.at,
                    ));
                    continue;
                }
                l.pose.insert(s, ((*x, *y), orient, p.at.clone()));
                l.lines.insert(p.at.line);
                continue;
            }
            PlaceAnchor::Region => Relation::Anchor,
            PlaceAnchor::Below { target } => match key_sym(board, target, &format!("{what}: below="), &p.at) {
                Ok(t) => Relation::Below { target: t },
                Err(f) => {
                    facts.push(*f);
                    continue;
                }
            },
            PlaceAnchor::To { .. } | PlaceAnchor::Along { .. } => {
                let (target, pin, side, gap) = match &p.anchor {
                    PlaceAnchor::To { target, pin, side, gap } => (target, pin.clone(), side, gap),
                    PlaceAnchor::Along { target, side, gap } => (target, None, side, gap),
                    _ => continue,
                };
                let along = matches!(p.anchor, PlaceAnchor::Along { .. });
                let key = if along { "along" } else { "to" };
                let (t, tp) = match pin_of(board, target, &format!("{what}: {key}="), &p.at) {
                    Ok(x) => x,
                    Err(f) => {
                        facts.push(*f);
                        continue;
                    }
                };
                if t == s {
                    facts.push(at(
                        Fact::error("sch.relation", format!("{what}: {key}={target:?} is a pin of the part itself")),
                        &p.at,
                    ));
                    continue;
                }
                let Some(net) = board.syms[t].pins[tp].net else {
                    facts.push(at(
                        Fact::error(
                            "sch.relation",
                            format!("{what}: {key}={target:?} is a pin on no net; a part hangs at a pin of a net it has a pin on ({}'s pins: {})", p.key, pins_with_nets(board, s)),
                        ),
                        &p.at,
                    ));
                    continue;
                };
                let own = match &pin {
                    Some(own) => match board.syms[s].pin(own) {
                        Some(o) if board.syms[s].pins[o].net == Some(net) => o,
                        Some(o) => {
                            facts.push(at(
                                Fact::error(
                                    "sch.relation",
                                    format!(
                                        "{what}: {key}={target:?} is on net {}, and pin={own:?} names {}.{}, on {}; the hanging pin and its target are on one net ({}'s pins: {})",
                                        board.net(net).name,
                                        p.key,
                                        board.syms[s].pins[o].number,
                                        board.syms[s].pins[o].net.map_or("no net".to_string(), |n| format!("net {}", board.net(n).name)),
                                        p.key,
                                        pins_with_nets(board, s)
                                    ),
                                ),
                                &p.at,
                            ));
                            continue;
                        }
                        None => {
                            facts.push(at(
                                Fact::error("sch.unknown", format!("{what}: pin={own:?}: {} has no such pin", p.key)),
                                &p.at,
                            ));
                            continue;
                        }
                    },
                    None => match board.syms[s].pins.iter().position(|q| q.net == Some(net)) {
                        Some(o) => o,
                        None => {
                            facts.push(at(
                                Fact::error(
                                    "sch.relation",
                                    format!(
                                        "{what}: {key}={target:?} is on net {}, and no pin of {} is on it ({}'s pins: {})",
                                        board.net(net).name,
                                        p.key,
                                        p.key,
                                        pins_with_nets(board, s)
                                    ),
                                ),
                                &p.at,
                            ));
                            continue;
                        }
                    },
                };
                Relation::To { parent: t, pin: tp, own, side: *side, gap: *gap }
            }
        };
        // An attach stays in its region.
        let target = match &rel {
            Relation::To { parent, .. } => Some(*parent),
            Relation::Below { target } => Some(*target),
            Relation::Anchor => None,
        };
        if let Some(t) = target {
            let (mine, theirs) = (region_of.get(&s), region_of.get(&t));
            if mine != theirs {
                let name = |r: Option<&String>| r.map_or("no region".to_string(), |r| format!("SchRegion({r:?})"));
                facts.push(at(
                    Fact::error(
                        "sch.frame",
                        format!(
                            "{what} hangs off {}; {} is in {} and {} in {}; an attach stays in its region",
                            board.syms[t].key,
                            p.key,
                            name(mine),
                            board.syms[t].key,
                            name(theirs)
                        ),
                    ),
                    &p.at,
                ));
                continue;
            }
        }
        if p.rotate.is_some() || p.mirror.is_some() {
            l.turn.insert(s, (p.rotate, p.mirror, p.at.clone()));
        }
        l.relation.insert(s, (rel, p.at.clone()));
        l.lines.insert(p.at.line);
    }
    // Relation cycles.
    let parent = |s: usize, l: &Locks| match l.relation.get(&s).map(|r| &r.0) {
        Some(Relation::To { parent, .. }) => Some(*parent),
        Some(Relation::Below { target }) => Some(*target),
        _ => None,
    };
    let mut cyclic = BTreeSet::new();
    for &s in l.relation.keys() {
        let mut seen = vec![s];
        let mut cur = s;
        while let Some(t) = parent(cur, &l) {
            if let Some(i) = seen.iter().position(|&x| x == t) {
                let chain: Vec<&str> = seen[i..].iter().chain([&t]).map(|&x| board.syms[x].key.as_str()).collect();
                facts.push(at(
                    Fact::error(
                        "sch.relation",
                        format!(
                            "SchPlace({:?}): the attachments go round in a circle ({})",
                            board.syms[s].key,
                            chain.join(" -> ")
                        ),
                    ),
                    &l.relation[&s].1,
                ));
                cyclic.insert(s);
                break;
            }
            seen.push(t);
            cur = t;
        }
    }
    for s in cyclic {
        l.relation.remove(&s);
    }
    for t in &core.texts {
        let what = format!("SchText({:?}, {:?})", t.key, t.field.word());
        match key_sym(board, &t.key, &what, &t.at) {
            Ok(s) => {
                l.text.insert((s, t.field), t.clone());
                l.lines.insert(t.at.line);
            }
            Err(f) => facts.push(*f),
        }
    }
    for (lab, kind) in core
        .labels
        .iter()
        .map(|x| (x.pin.as_str(), (x.net.as_str(), &x.at, true)))
        .chain(core.powers.iter().map(|x| (x.pin.as_str(), (x.net.as_str(), &x.at, false))))
    {
        let (net, span, is_label) = kind;
        let what = format!("{}({net:?}, pin={lab:?})", if is_label { "SchLabel" } else { "SchPower" });
        let (s, p) = match pin_of(board, lab, &what, span) {
            Ok(x) => x,
            Err(f) => {
                facts.push(*f);
                continue;
            }
        };
        let Some(&n) = board.net_index.get(net) else {
            facts.push(at(Fact::error("sch.unknown", format!("{what}: the board has no net {net}")), span));
            continue;
        };
        if board.syms[s].pins[p].net != Some(n) {
            let got = board.syms[s].pins[p].net.map_or("no net".to_string(), |m| board.net(m).name.clone());
            facts.push(at(Fact::error("sch.relation", format!("{what}: {lab} is on {got}, not {net}")), span));
            continue;
        }
        let supply = board.net(n).kind != Kind::Signal;
        if is_label && supply {
            facts.push(at(
                Fact::error(
                    "sch.relation",
                    format!("{what}: {net} is a Power() or Ground() net, drawn with power symbols, not labels"),
                ),
                span,
            ));
            continue;
        }
        if !is_label && !supply {
            facts.push(at(
                Fact::error(
                    "sch.relation",
                    format!("{what}: {net} is a signal net, joined by wires and labels, not power symbols"),
                ),
                span,
            ));
            continue;
        }
        if is_label {
            if let Some(x) = core.labels.iter().find(|x| &x.at == span) {
                l.label.insert((s, p), x.clone());
            }
        } else if let Some(x) = core.powers.iter().find(|x| &x.at == span) {
            l.power.insert((s, p), x.clone());
        }
        l.lines.insert(span.line);
    }
    if let Some(sh) = &core.sheet {
        l.lines.insert(sh.at.line);
    }
    (l, facts)
}
