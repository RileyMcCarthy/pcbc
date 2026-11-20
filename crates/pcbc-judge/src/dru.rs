//! The copper's KiCad rules (docs/rust-architecture.md §24.5), written in `pcbc route`'s `.kicad_dru` after the
//! placement's, each with its citation above it and no severity clause (an error, docs/kicad-kat.md 10). Only rules
//! with a known-answer test are written; each rule's text comes from one function here, which the KAT
//! (`pcbc-stage/tests/kat.rs`) calls too, so the text KiCad was proven on is the text pcbc writes: per-link width and
//! layers through the link's group (`memberOfGroup`; `fromTo` scopes neither, KAT 2), clearance per class pair through
//! net names and the layer's side, 0/45/90 as one assertion (KAT 3c), a Path's vias and length through its links'
//! groups, dangling vias (KAT 4), the via's hole numbers.

use crate::numbers::Numbers;
use pcbc_kicad::dru::{mm, Rule};
use pcbc_model::copper::LinkKey;
use pcbc_model::layout::{self, Nm};

/// A link's group on the board: its full-width copper and vias (`memberOfGroup` names it).
pub fn group(net: &str, key: &LinkKey) -> String {
    format!("pcbc:link:{net}:{}>{}", key.from, key.to)
}

/// A link's pad necks' group: kept out of the link's width rule (a neck is narrower by right, direction §5b).
pub fn neck_group(net: &str, key: &LinkKey) -> String {
    format!("pcbc:neck:{net}:{}>{}", key.from, key.to)
}

fn quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// `A.NetName == 'x' || …` over `nets` (KiCad's names), for side `a` (`A` or `B`).
fn names(side: &str, nets: &[String]) -> String {
    let v: Vec<String> = nets.iter().map(|n| format!("{side}.NetName == '{}'", quote(n))).collect();
    if v.len() == 1 {
        v[0].clone()
    } else {
        format!("({})", v.join(" || "))
    }
}

fn mmn(v: Nm) -> String {
    mm(layout::mm(v))
}

fn rule(name: String, constraint: String, layer: Option<&str>, condition: String, source: String) -> Rule {
    Rule { name, constraint, layer: layer.map(str::to_string), condition, source, severity: None }
}

const NOT_TWO_PADS: &str = "!(A.Type == 'Pad' && B.Type == 'Pad')";
const WITH_A_PAD: &str = "(A.Type == 'Pad' || B.Type == 'Pad')";
const NO_PAD: &str = "A.Type != 'Pad' && B.Type != 'Pad'";

/// Pad to track or via at the fab's floor (pads of two parts are placement's rule, a part's own pins compile's).
pub fn copper_to_pad(v: Nm, source: &str) -> Rule {
    rule("copper_to_pad".into(), format!("clearance (min {})", mmn(v)), None, format!("{WITH_A_PAD} && {NOT_TWO_PADS}"), source.into())
}

/// Copper to copper, no pad on either side, at the fab's floor.
pub fn copper_to_copper(v: Nm, source: &str) -> Rule {
    rule("copper_to_copper".into(), format!("clearance (min {})", mmn(v)), None, NO_PAD.into(), source.into())
}

/// The clearance between nets of `a` and nets of `b` (KiCad's names; one set for a class with itself) on `side`
/// (`outer`, `inner`, or None for every layer): `pads` false for copper and copper, true for copper and a pad.
pub fn clearance(name: &str, a: &[String], b: &[String], v: Nm, side: Option<&str>, pads: bool, source: &str) -> Rule {
    let nets = if a == b {
        format!("{} && {}", names("A", a), names("B", a))
    } else {
        format!("(({} && {}) || ({} && {}))", names("A", a), names("B", b), names("A", b), names("B", a))
    };
    let kinds = if pads { format!("{WITH_A_PAD} && {NOT_TWO_PADS}") } else { NO_PAD.to_string() };
    rule(name.into(), format!("clearance (min {})", mmn(v)), side, format!("{nets} && {kinds}"), source.into())
}

/// Every leg exactly horizontal, vertical or 45 degrees on integer nm (owner, direction §0.7), or parallel to a declared
/// direction (a, b): one assertion (KAT 3c: arithmetic on the ends in nm).
pub fn angles(directions: &[(i64, i64)]) -> Rule {
    let dx = "(A.End_X - A.Start_X)";
    let dy = "(A.End_Y - A.Start_Y)";
    let mut terms = vec!["A.End_X == A.Start_X".to_string(), "A.End_Y == A.Start_Y".to_string(), format!("{dx} * {dx} == {dy} * {dy}")];
    for (p, q) in directions {
        terms.push(format!("{dx} * {q} == {dy} * {p}"));
    }
    rule(
        "track_angles".into(),
        format!("assertion \"{}\"", terms.join(" || ")),
        None,
        "A.Type == 'Track'".into(),
        "every leg exactly horizontal, vertical or 45 degrees on integer nm (owner, direction §0.7), or a declared Angles() direction".into(),
    )
}

/// A group's tracks on `layer` at least `min` (and at most `max`) wide.
pub fn width(group: &str, layer: &str, min: Nm, max: Option<Nm>, source: &str) -> Rule {
    let max = max.map(|m| format!(" (max {})", mmn(m))).unwrap_or_default();
    rule(
        format!("width {group} {layer}"),
        format!("track_width (min {}){max}", mmn(min)),
        None,
        format!("A.memberOfGroup('{}') && A.Layer == '{layer}'", quote(group)),
        source.into(),
    )
}

/// A group's tracks only on `allowed` layers.
pub fn layers(group: &str, allowed: &[String], source: &str) -> Rule {
    let terms: Vec<String> = allowed.iter().map(|x| format!("A.Layer == '{x}'")).collect();
    rule(
        format!("layers {group}"),
        format!("assertion \"{}\"", terms.join(" || ")),
        None,
        format!("A.Type == 'Track' && A.memberOfGroup('{}')", quote(group)),
        source.into(),
    )
}

fn any_group(groups: &[String]) -> String {
    groups.iter().map(|g| format!("A.memberOfGroup('{}')", quote(g))).collect::<Vec<_>>().join(" || ")
}

/// At most `max` vias on the copper of `groups`.
pub fn via_count(name: &str, groups: &[String], max: u32, source: &str) -> Rule {
    rule(format!("vias {name}"), format!("via_count (max {max})"), None, any_group(groups), source.into())
}

/// The copper of `groups` at most `max_mm` long (KAT 1b: `length` sums the group's copper per net).
pub fn length(name: &str, groups: &[String], max_mm: f64, source: &str) -> Rule {
    rule(format!("length {name}"), format!("length (max {})", mm(max_mm)), None, any_group(groups), source.into())
}

/// A via joined on fewer than two layers (KAT 4): an error only with the clause (without it KiCad keeps its built-in
/// warning, measured 2026-11-07).
pub fn via_dangling() -> Rule {
    Rule {
        severity: Some("error".into()),
        ..rule(
            "vias_joined".into(),
            "via_dangling".into(),
            None,
            "A.Type == 'Via'".into(),
            "a via joined on fewer than two layers carries nothing (docs/kicad-kat.md 4)".into(),
        )
    }
}

/// A via's hole to other nets' copper.
pub fn via_hole(v: Nm, source: &str) -> Rule {
    rule("via_hole".into(), format!("hole_clearance (min {})", mmn(v)), None, "A.Type == 'Via'".into(), source.into())
}

/// A via's hole to another via's.
pub fn via_hole_to_hole(v: Nm, source: &str) -> Rule {
    rule("via_hole_to_hole".into(), format!("hole_to_hole (min {})", mmn(v)), None, "A.Type == 'Via' && B.Type == 'Via'".into(), source.into())
}

/// The copper rules of a board, in the order KiCad reads them (the last matching rule wins): the net rules, then the
/// rules on every link's group. `kicad` gives KiCad's name for a net.
pub fn rules(n: &Numbers, kicad: &dyn Fn(&str) -> String) -> Vec<Rule> {
    let mut out = net_rules(n, kicad);
    out.extend(width_rules(n, &|_| true));
    out.extend(group_rules(n, &|_| true));
    out
}

/// The rules that name nets and item kinds only (no group): the fab's pad clearance, clearance per class pair and
/// side, keep-aways, the leg angles, dangling vias and the via's hole numbers. They hold on any board, with or without
/// pcbc's groups.
pub fn net_rules(n: &Numbers, kicad: &dyn Fn(&str) -> String) -> Vec<Rule> {
    let mut out = Vec::new();
    let f = &n.fab;
    let k = |v: &[String]| v.iter().map(|x| kicad(x)).collect::<Vec<_>>();
    out.push(copper_to_pad(f.pad_track, "the fab profile's pad-to-track clearance"));
    // Clearance per class pair, on each side, where it is more than the fab's floor.
    let multi = n.copper.len() > 2;
    for (i, (a, b, inner, outer)) in n.class_pairs().iter().enumerate() {
        let sides: Vec<(&str, &Option<crate::numbers::Clear>)> = if multi { vec![("outer", outer), ("inner", inner)] } else { vec![("outer", outer)] };
        for (side, c) in sides {
            let Some(c) = c else { continue };
            let layer = multi.then_some(side);
            if c.mm > f.clearance_min {
                out.push(clearance(&format!("class_{i}_{side}"), &k(a), &k(b), c.mm, layer, false, &c.why));
            }
            if c.mm > f.pad_track {
                out.push(clearance(&format!("class_{i}_{side}_pad"), &k(a), &k(b), c.mm, layer, true, &c.why));
            }
        }
    }
    for (a, b, v, req) in n.keep_aways() {
        for pads in [false, true] {
            let name = format!("keep_away {a} {b}{}", if pads { " pad" } else { "" });
            out.push(clearance(&name, &[kicad(&a)], &[kicad(&b)], v, None, pads, &req));
        }
    }
    out.push(angles(&n.directions));
    out.push(via_dangling());
    out.push(via_hole(f.via_hole, "the fab profile's via hole to copper"));
    out.push(via_hole_to_hole(f.via_hole_to_hole, "the fab profile's via hole to hole"));
    out
}

/// Each link's width per layer on its group (its necks in their own group), for the groups `present` says the board
/// holds: pcbc's own copper, whose links are drawn at compile's widths.
pub fn width_rules(n: &Numbers, present: &dyn Fn(&str) -> bool) -> Vec<Rule> {
    let mut out = Vec::new();
    for l in &n.links {
        let g = group(&l.net, &l.key);
        if present(&g) {
            for (layer, w) in &l.widths {
                if let Some(min) = w.min {
                    out.push(width(&g, layer, min, w.max, &w.why));
                }
            }
        }
    }
    out
}

/// The rules on the links' groups (`memberOfGroup`) that hold on whatever copper carries a link: its layers, each
/// Path's vias and length, for the groups `present` says the board holds.
pub fn group_rules(n: &Numbers, present: &dyn Fn(&str) -> bool) -> Vec<Rule> {
    let mut out = Vec::new();
    for l in &n.links {
        let g = group(&l.net, &l.key);
        if l.widths.len() < n.copper.len() && !l.widths.is_empty() {
            let allowed: Vec<String> = l.widths.keys().cloned().collect();
            for grp in [g.clone(), neck_group(&l.net, &l.key)].into_iter().filter(|x| present(x)) {
                out.push(layers(&grp, &allowed, &format!("the layers {} allows", n.paths[l.path].req)));
            }
        }
    }
    for p in &n.paths {
        let groups: Vec<String> = p
            .links
            .iter()
            .flat_map(|k| [group(&n.links[*k].net, &n.links[*k].key), neck_group(&n.links[*k].net, &n.links[*k].key)])
            .filter(|g| present(g))
            .collect();
        if groups.is_empty() {
            continue;
        }
        let max = if !p.vias_allowed { Some(0) } else { p.vias_max };
        if let Some(m) = max {
            out.push(via_count(&p.req, &groups, m, &format!("{}: vias_max= / vias=", p.req)));
        }
        if let Some(len) = p.length_mm {
            out.push(length(&p.req, &groups, len, &format!("{}: length_mm=", p.req)));
        }
    }
    out
}
