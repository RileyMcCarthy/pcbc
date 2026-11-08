//! The copper's KiCad rules (docs/rust-architecture.md §24.5), written in `pcbc route`'s `.kicad_dru` after the
//! placement's, each with its citation above it and no severity clause (an error, docs/kicad-kat.md 10). Only rules
//! with a known-answer test are written (the KAT is `pcbc-stage/tests/kat.rs`): per-link width and layers through the
//! link's group (`memberOfGroup`, KAT 2b and 3a; `fromTo` scopes neither, KAT 2), clearance per class pair through net
//! names, 0/45/90 as one assertion (KAT 3c), a Path's vias and length through its links' groups (KAT 1b, 8), dangling
//! vias (KAT 4), the via's hole numbers.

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

/// `A.NetName == 'x' || …` over KiCad's names of `nets`, for side `a` (`A` or `B`).
fn names(side: &str, nets: &[String], kicad: &dyn Fn(&str) -> String) -> String {
    let v: Vec<String> = nets.iter().map(|n| format!("{side}.NetName == '{}'", quote(&kicad(n)))).collect();
    if v.len() == 1 {
        v[0].clone()
    } else {
        format!("({})", v.join(" || "))
    }
}

fn mmn(v: Nm) -> String {
    mm(layout::mm(v))
}

const NOT_TWO_PADS: &str = "!(A.Type == 'Pad' && B.Type == 'Pad')";
const WITH_A_PAD: &str = "(A.Type == 'Pad' || B.Type == 'Pad')";
const NO_PAD: &str = "A.Type != 'Pad' && B.Type != 'Pad'";

/// The copper rules of a board, in the order KiCad reads them (the last matching rule wins).
pub fn rules(n: &Numbers, kicad: &dyn Fn(&str) -> String) -> Vec<Rule> {
    let mut out = Vec::new();
    let f = &n.fab;
    let rule = |name: String, constraint: String, layer: Option<&str>, condition: String, source: String| Rule {
        name,
        constraint,
        layer: layer.map(str::to_string),
        condition,
        source,
    };
    // Pad to track or via (pads of two parts are placement's, a part's own pins compile's).
    out.push(rule(
        "copper_to_pad".into(),
        format!("clearance (min {})", mmn(f.pad_track)),
        None,
        format!("{WITH_A_PAD} && {NOT_TWO_PADS}"),
        "the fab profile's pad-to-track clearance".into(),
    ));
    // Clearance per class pair, on each side, where it is more than the fab's floor.
    let multi = n.copper.len() > 2;
    for (k, (a, b, inner, outer)) in n.class_pairs().iter().enumerate() {
        let nets = if a == b {
            format!("{} && {}", names("A", a, kicad), names("B", a, kicad))
        } else {
            format!("(({} && {}) || ({} && {}))", names("A", a, kicad), names("B", b, kicad), names("A", b, kicad), names("B", a, kicad))
        };
        let sides: Vec<(&str, &Option<crate::numbers::Clear>)> = if multi { vec![("outer", outer), ("inner", inner)] } else { vec![("outer", outer)] };
        for (side, c) in sides {
            let Some(c) = c else { continue };
            let layer = multi.then_some(side);
            if c.mm > f.clearance_min {
                out.push(rule(format!("class_{k}_{side}"), format!("clearance (min {})", mmn(c.mm)), layer, format!("{nets} && {NO_PAD}"), c.why.clone()));
            }
            if c.mm > f.pad_track {
                out.push(rule(
                    format!("class_{k}_{side}_pad"),
                    format!("clearance (min {})", mmn(c.mm)),
                    layer,
                    format!("{nets} && {WITH_A_PAD} && {NOT_TWO_PADS}"),
                    c.why.clone(),
                ));
            }
        }
    }
    for (a, b, v, req) in n.keep_aways() {
        let nets = format!(
            "(({} && {}) || ({} && {}))",
            names("A", std::slice::from_ref(&a), kicad),
            names("B", std::slice::from_ref(&b), kicad),
            names("A", std::slice::from_ref(&b), kicad),
            names("B", std::slice::from_ref(&a), kicad)
        );
        out.push(rule(format!("keep_away_{a}_{b}"), format!("clearance (min {})", mmn(v)), None, format!("{nets} && {NOT_TWO_PADS}"), req));
    }
    // Every leg 0/45/90 on integer nm (direction §0.7), or a declared direction: one assertion (KAT 3c).
    let dx = "(A.End_X - A.Start_X)";
    let dy = "(A.End_Y - A.Start_Y)";
    let mut terms = vec![
        "A.End_X == A.Start_X".to_string(),
        "A.End_Y == A.Start_Y".to_string(),
        format!("{dx} * {dx} == {dy} * {dy}"),
    ];
    for (p, q) in &n.directions {
        terms.push(format!("{dx} * {q} == {dy} * {p}"));
    }
    out.push(rule(
        "track_angles".into(),
        format!("assertion \"{}\"", terms.join(" || ")),
        None,
        "A.Type == 'Track'".into(),
        "every leg exactly horizontal, vertical or 45 degrees on integer nm (owner, direction §0.7), or a declared Angles() direction".into(),
    ));
    // Each link's width per layer and its layers, through its group.
    for l in &n.links {
        let g = group(&l.net, &l.key);
        for (layer, w) in &l.widths {
            let Some(min) = w.min else { continue };
            let max = w.max.map(|m| format!(" (max {})", mmn(m))).unwrap_or_default();
            out.push(rule(
                format!("width {g} {layer}"),
                format!("track_width (min {}){max}", mmn(min)),
                None,
                format!("A.memberOfGroup('{}') && A.Layer == '{layer}'", quote(&g)),
                w.why.clone(),
            ));
        }
        if l.widths.len() < n.copper.len() && !l.widths.is_empty() {
            let allowed: Vec<String> = l.widths.keys().map(|x| format!("A.Layer == '{x}'")).collect();
            for grp in [g.clone(), neck_group(&l.net, &l.key)] {
                out.push(rule(
                    format!("layers {grp}"),
                    format!("assertion \"{}\"", allowed.join(" || ")),
                    None,
                    format!("A.Type == 'Track' && A.memberOfGroup('{}')", quote(&grp)),
                    format!("the layers {} allows", n.paths[l.path].req),
                ));
            }
        }
    }
    // A Path's vias and length, through its links' groups.
    for p in &n.paths {
        let groups: Vec<String> = p
            .links
            .iter()
            .flat_map(|k| [group(&n.links[*k].net, &n.links[*k].key), neck_group(&n.links[*k].net, &n.links[*k].key)])
            .map(|g| format!("A.memberOfGroup('{}')", quote(&g)))
            .collect();
        if groups.is_empty() {
            continue;
        }
        let cond = groups.join(" || ");
        let max = if !p.vias_allowed { Some(0) } else { p.vias_max };
        if let Some(m) = max {
            out.push(rule(format!("vias {}", p.req), format!("via_count (max {m})"), None, cond.clone(), format!("{}: vias_max / vias", p.req)));
        }
        if let Some(len) = p.length_mm {
            out.push(rule(format!("length {}", p.req), format!("length (max {})", mm(len)), None, cond, format!("{}: length_mm", p.req)));
        }
    }
    out.push(rule(
        "vias_joined".into(),
        "via_dangling".into(),
        None,
        "A.Type == 'Via'".into(),
        "a via joined on fewer than two layers carries nothing (docs/kicad-kat.md 4)".into(),
    ));
    out.push(rule(
        "via_hole".into(),
        format!("hole_clearance (min {})", mmn(f.via_hole)),
        None,
        "A.Type == 'Via'".into(),
        "the fab profile's via hole to copper".into(),
    ));
    out.push(rule(
        "via_hole_to_hole".into(),
        format!("hole_to_hole (min {})", mmn(f.via_hole_to_hole)),
        None,
        "A.Type == 'Via' && B.Type == 'Via'".into(),
        "the fab profile's via hole to hole".into(),
    ));
    out
}
