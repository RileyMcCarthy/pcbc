//! Parity (docs/rust-architecture.md §25.4): the spec against the KiCad files the model wrote. KiCad's own
//! sheet-to-board parity runs in full mode as well, but it cannot replace this: the model writes both sides.
//!
//! - Parts, by Reference: missing, extra (a pad on a net), board-only (no pad on any net) and whether the sheet or the
//!   footprint's `board_only` attribute says so; a Reference two footprints carry is `parity.duplicate_reference`, and
//!   no verdict reads such a board (`duplicated`).
//! - Each footprint against its proven part, pad by pad as multisets by number, every geometry field exactly in
//!   KiCad's own decimal units (`PadGeom::differences`); a back-side footprint through `PadGeom::flipped`. A pad's or a
//!   footprint's own overrides are listed, never judged.
//! - Nets as pad partitions: each spec pad on its spec net's board net, no two spec nets on one board net, a pin the
//!   spec leaves open on no net of two or more pads, and the board's names the spec's (or KiCad's root-sheet `/NAME`).
//! - Value, MPN and LCSC against the spec; the board's stackup against the fab profile, decimal-exact.

use crate::places;
use pcbc_kicad::pcb::{KFootprint, KPad, KicadBoard, PadGeom, Side};
use pcbc_kicad::{dec::Dec, sexp};
use pcbc_model::layout::mm;
use pcbc_model::{Design, Fact, FabProfile, Place, StackItem};
use std::collections::{BTreeMap, BTreeSet};

/// The references of every symbol the sheets place (power symbols, `#…`, are not parts): each placed symbol's
/// instance reference where it has one, else its Reference property. A sheet that does not parse names none (the
/// project reader reports it).
pub fn sheet_references<'a>(sheets: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for text in sheets {
        let Ok(root) = sexp::parse(text) else { continue };
        for sym in root.children("symbol").filter(|s| s.child("lib_id").is_some()) {
            let instance: Vec<&str> = sym
                .children("instances")
                .flat_map(|i| i.children("project"))
                .flat_map(|p| p.children("path"))
                .filter_map(|p| p.child("reference").and_then(|r| r.arg(0)))
                .collect();
            let property = sym.children("property").find(|p| p.arg(0) == Some("Reference")).and_then(|p| p.arg(1));
            let refs: Vec<&str> = if instance.is_empty() { property.into_iter().collect() } else { instance };
            out.extend(refs.into_iter().filter(|r| !r.starts_with('#') && !r.is_empty()).map(str::to_string));
        }
    }
    out
}

/// A net KiCad gives an unconnected pad (`unconnected-(U1-NC-Pad4)`), or none: the pad is on no net of two pads.
fn open_net(net: Option<&str>) -> bool {
    net.is_none_or(|n| n.is_empty() || n.starts_with("unconnected-("))
}

/// The spec's name of a board net: the name itself, or KiCad's root-sheet `/NAME` once stripped.
fn spec_name<'a>(board: &'a str, spec_nets: &BTreeSet<&str>) -> &'a str {
    if spec_nets.contains(board) {
        return board;
    }
    match board.strip_prefix('/') {
        Some(s) if spec_nets.contains(s) => s,
        _ => board,
    }
}

/// The references more than one footprint of the board carries, with those footprints. A pad's name (`U1.2`) then
/// names copper of two parts, so the spec's parts, pins and stations do not map onto the board.
pub fn duplicated(k: &KicadBoard) -> BTreeMap<&str, Vec<&KFootprint>> {
    let mut by: BTreeMap<&str, Vec<&KFootprint>> = BTreeMap::new();
    for f in &k.footprints {
        by.entry(f.reference.as_str()).or_default().push(f);
    }
    by.retain(|_, v| v.len() > 1);
    by
}

/// Every parity fact of the board against the spec. `sheet_refs` are the references the sheets place.
pub fn parity(design: &Design, k: &KicadBoard, sheet_refs: &BTreeSet<String>) -> Vec<Fact> {
    let mut out = Vec::new();
    for (r, fs) in duplicated(k) {
        let mut f = Fact::error(
            "parity.duplicate_reference",
            format!("{} footprints on {} carry the Reference {r} ({}): its pads' names name copper of several parts, so no requirement is judged on this board", fs.len(), k.file, fs.iter().map(|f| f.lib_id.as_str()).collect::<Vec<_>>().join(", ")),
        )
        .items([r.to_string()]);
        for fp in fs {
            f = f.place(places::footprint(k, fp));
        }
        out.push(f);
    }
    let by_ref: BTreeMap<&str, &KFootprint> = k.footprints.iter().map(|f| (f.reference.as_str(), f)).collect();
    let spec_refs: BTreeSet<&str> = design.instances.iter().map(|i| i.reference.as_str()).collect();
    parts(design, k, &by_ref, &spec_refs, sheet_refs, &mut out);
    for inst in &design.instances {
        let (Some(f), Some(part)) = (by_ref.get(inst.reference.as_str()), design.part(&inst.part)) else { continue };
        if let Some(fp) = &part.footprint {
            footprint(k, f, &fp.text, &fp.name, &mut out);
        }
        fields(k, f, inst.value.as_deref(), &part.mpn, part.lcsc.as_deref(), &mut out);
    }
    overrides(k, &mut out);
    nets(design, k, &by_ref, &mut out);
    if let Some(b) = &design.board {
        stackup(&b.fab, k, &mut out);
    }
    out
}

fn parts(
    design: &Design,
    k: &KicadBoard,
    by_ref: &BTreeMap<&str, &KFootprint>,
    spec_refs: &BTreeSet<&str>,
    sheet_refs: &BTreeSet<String>,
    out: &mut Vec<Fact>,
) {
    for inst in &design.instances {
        if !by_ref.contains_key(inst.reference.as_str()) {
            out.push(
                Fact::error("parity.part_missing", format!("{} ({}) is in the spec and has no footprint on {}", inst.reference, inst.part, k.file))
                    .at(Some(inst.at.clone()))
                    .items([inst.reference.clone()]),
            );
        }
    }
    for f in k.footprints.iter().filter(|f| !spec_refs.contains(f.reference.as_str())) {
        let on_net: Vec<String> = f.pads.iter().filter_map(|p| p.net.clone()).filter(|n| !open_net(Some(n))).collect();
        let place = places::footprint(k, f);
        if !on_net.is_empty() {
            out.push(
                Fact::error(
                    "parity.part_extra",
                    format!("{} ({}) is on {} with pads on {} and is not in the spec", f.reference, f.lib_id, k.file, on_net.iter().collect::<BTreeSet<_>>().into_iter().cloned().collect::<Vec<_>>().join(", ")),
                )
                .items([f.reference.clone()])
                .place(place),
            );
            continue;
        }
        out.push(
            Fact::note("parity.board_only", format!("{} ({}) is on {} with no pad on any net and is not in the spec: a board-only part, for fab hygiene", f.reference, f.lib_id, k.file))
                .items([f.reference.clone()])
                .place(place.clone()),
        );
        if !sheet_refs.contains(&f.reference) && !f.attrs.board_only {
            out.push(
                Fact::error(
                    "parity.board_only_attr",
                    format!("{} ({}) is on {} and on no sheet, and its footprint does not set board_only: the sheet and the board disagree on the part list", f.reference, f.lib_id, k.file),
                )
                .items([f.reference.clone()])
                .place(place),
            );
        }
    }
}

/// V2 on the board's own land (§25.8 V2): a footprint whose pads are not its proven part's (`parity.footprint`) is held,
/// pair by pair of its pads on two nets that share a copper side, to what compile holds the proven land to. A pair
/// under the fab's mask dam (the gap less each pad's mask opening past its copper on this board,
/// `KicadBoard::mask_margin`), or under the IPC-2221C spacing compile derived for its two nets on this part
/// (`Compiled::pin_spacing`), is `parity.pad_gap`, an error; a pair of SMD pads only under the fab's SMD pad-to-pad gap
/// is the same code as a warning (compile's `part.pad_gap_fab`). The gaps are the pads' copper in the footprint's frame
/// (`pcbc_model::Pad::gap`), a lower bound where a pad is held by a superset. A footprint equal to its proven part has
/// compile's gaps, which compile judges with the library's mask margins; the board may still open its mask wider (a
/// pad's or the footprint's `solder_mask_margin`, the board's `pad_to_mask_clearance`), so its dam is judged again with
/// the board's expansion where the library's passes. KiCad's `allow_soldermask_bridges` changes neither: the dam is
/// the fab's.
pub fn land(design: &Design, compiled: Option<&pcbc_model::compiled::Compiled>, k: &KicadBoard) -> Vec<Fact> {
    let Some(b) = &design.board else { return Vec::new() };
    let lim = &b.fab.limits;
    let spec_nets: BTreeSet<&str> = design.nets.iter().map(|n| n.name.as_str()).collect();
    let by_ref: BTreeMap<&str, &KFootprint> = k.footprints.iter().map(|f| (f.reference.as_str(), f)).collect();
    let mut out = Vec::new();
    for inst in &design.instances {
        let (Some(f), Some(part)) = (by_ref.get(inst.reference.as_str()), design.part(&inst.part)) else { continue };
        let Some(fp) = &part.footprint else { continue };
        let mut differs = Vec::new();
        footprint(k, f, &fp.text, &fp.name, &mut differs);
        let proven = differs.is_empty();
        let lib_margin = |n: &str| part.pads.iter().filter(|p| p.number == n).map(|p| p.mask_margin).fold(0.0, f64::max);
        let spacing = compiled.and_then(|c| c.pin_spacing.iter().find(|p| p.reference == inst.reference));
        let required = |a: &str, b: &str| -> Option<&pcbc_model::compiled::Derived> {
            spacing?.net_pairs.iter().find(|(x, y, _)| (x == a && y == b) || (x == b && y == a)).map(|(_, _, d)| d)
        };
        let side = |p: &KPad| -> Vec<char> {
            k.copper_of(&p.geom.layers).iter().map(|l| if l == "F.Cu" { 'F' } else if l == "B.Cu" { 'B' } else { 'I' }).collect()
        };
        let pads: Vec<(&KPad, &str)> = f
            .pads
            .iter()
            .filter(|p| p.geom.kind != pcbc_kicad::pcb::PadKind::NpThruHole)
            .filter_map(|p| p.net.as_deref().filter(|n| !open_net(Some(n))).map(|n| (p, spec_name(n, &spec_nets))))
            .collect();
        for (i, (pa, na)) in pads.iter().enumerate() {
            for (pb, nb) in &pads[i + 1..] {
                if na == nb || !side(pa).iter().any(|s| side(pb).contains(s)) {
                    continue;
                }
                let (gap, exact) = pa.copper.gap(&pb.copper);
                let gap = pcbc_model::num::round_to(gap, 6);
                let bound = if exact { "" } else { " (at least: a pad is held by a superset)" };
                let (ma, mb) = (mm(k.mask_margin(f, pa)), mm(k.mask_margin(f, pb)));
                let dam = pcbc_model::num::round_to(gap - ma - mb, 6);
                let under = |d: f64| d < lim.mask_bridge_min.value - 1e-9;
                let lib_dam = pcbc_model::num::round_to(gap - lib_margin(&pa.geom.number) - lib_margin(&pb.geom.number), 6);
                let bridges = if f.attrs.allow_soldermask_bridges { " (the footprint allows solder mask bridges, so KiCad's DRC does not report it)" } else { "" };
                let mut errors = Vec::new();
                if under(dam) && !(proven && under(lib_dam)) {
                    errors.push(format!("its mask dam {dam} mm (mask openings {ma} and {mb} mm past the copper on this board) is under the fab's {} mm ({}){bridges}", lim.mask_bridge_min.value, b.fab.name));
                }
                if !proven {
                    if let Some(d) = required(na, nb).filter(|d| gap < d.value - 1e-9) {
                        errors.push(format!("the {} mm IPC-2221C asks between {na} and {nb} on {} ({})", d.value, inst.reference, d.formula));
                    }
                }
                let smd = pa.geom.kind == pcbc_kicad::pcb::PadKind::Smd && pb.geom.kind == pcbc_kicad::pcb::PadKind::Smd;
                let fab_gap = !proven && smd && gap < lim.smd_pad_clearance.value - 1e-9;
                if errors.is_empty() && !fab_gap {
                    continue;
                }
                let (a, c) = (format!("{}.{}", f.reference, pa.geom.number), format!("{}.{}", f.reference, pb.geom.number));
                let whose = if proven { "its proven part's, with this board's mask expansion" } else { "not its proven part's" };
                let head = format!("{a} ({na}) and {c} ({nb}) are {gap} mm apart{bound} on {}'s land, {whose}", f.reference);
                let fact = if errors.is_empty() {
                    Fact::warning("parity.pad_gap", format!("{head}: SMD pads of two nets closer than the fab's {} mm ({})", lim.smd_pad_clearance.value, b.fab.name))
                } else {
                    Fact::error("parity.pad_gap", format!("{head}: {}", errors.join("; ")))
                };
                out.push(
                    fact.items([a, c])
                        .number("gap", pcbc_model::num::Quantity { value: gap, unit: pcbc_model::Unit::Mm })
                        .place(places::pad(k, f, pa))
                        .place(places::pad(k, f, pb)),
                );
            }
        }
    }
    out
}

/// A pad as a person names it: its number, or "an unnumbered pad" (a mounting hole's).
fn pad_name(reference: &str, number: &str) -> String {
    if number.is_empty() {
        format!("{reference}'s unnumbered pad")
    } else {
        format!("{reference}.{number}")
    }
}

/// The footprint's pads against its proven part's, as multisets by number, exactly: one fact for the numbers only one
/// side has, and one per pad whose geometry differs from every pad of its number in the part.
fn footprint(k: &KicadBoard, f: &KFootprint, text: &str, name: &str, out: &mut Vec<Fact>) {
    let lib = match pcbc_kicad::pcb::library_pads(text) {
        Ok(p) => p,
        Err(e) => {
            out.push(Fact::error("kicad.malformed", format!("the proven footprint {name}: {e}")).items([name.to_string()]));
            return;
        }
    };
    let count = |numbers: Vec<&str>| -> BTreeMap<String, usize> {
        let mut m = BTreeMap::new();
        for n in numbers {
            *m.entry(n.to_string()).or_default() += 1;
        }
        m
    };
    let (on_board, in_part) = (count(f.pads.iter().map(|p| p.geom.number.as_str()).collect()), count(lib.iter().map(|p| p.number.as_str()).collect()));
    let only = |a: &BTreeMap<String, usize>, b: &BTreeMap<String, usize>| -> Vec<String> {
        a.iter()
            .filter(|(n, c)| b.get(*n).copied().unwrap_or(0) < **c)
            .map(|(n, c)| {
                let extra = c - b.get(n).copied().unwrap_or(0);
                let n = if n.is_empty() { "unnumbered".to_string() } else { n.clone() };
                if extra > 1 { format!("{n} x{extra}") } else { n }
            })
            .collect()
    };
    let (board_only, part_only) = (only(&on_board, &in_part), only(&in_part, &on_board));
    if !board_only.is_empty() || !part_only.is_empty() {
        out.push(
            Fact::error(
                "parity.footprint",
                format!(
                    "{}'s pads are not {name}'s: only on the board {}; only in the proven part {}",
                    f.reference,
                    if board_only.is_empty() { "none".into() } else { board_only.join(", ") },
                    if part_only.is_empty() { "none".into() } else { part_only.join(", ") }
                ),
            )
            .items(std::iter::once(f.reference.clone()).chain(board_only).chain(part_only))
            .place(places::footprint(k, f)),
        );
    }
    let mut unmatched: Vec<&PadGeom> = lib.iter().collect();
    let mut stray: Vec<(PadGeom, &KPad)> = Vec::new();
    for p in &f.pads {
        let g = if f.side == Side::Back { p.geom.flipped(&k.copper) } else { p.geom.clone() };
        match unmatched.iter().position(|l| l.differences(&g).is_empty()) {
            Some(i) => {
                unmatched.remove(i);
            }
            None => stray.push((g, p)),
        }
    }
    for (g, p) in stray {
        let Some(i) = (0..unmatched.len()).filter(|i| unmatched[*i].number == g.number).min_by_key(|i| unmatched[*i].differences(&g).len()) else {
            continue;
        };
        let d = unmatched.remove(i).differences(&g);
        let fields: Vec<String> = d.iter().map(|x| format!("{} is {} on the board and {} in the proven part", x.field, x.other, x.this)).collect();
        let pad = pad_name(&f.reference, &g.number);
        out.push(
            Fact::error("parity.footprint", format!("{pad} differs from its pad in {name}: {}", fields.join("; ")))
                .items(std::iter::once(pad).chain(d.iter().map(|x| x.field.clone())))
                .place(places::pad(k, f, p)),
        );
    }
}

/// A property of the footprint, by a key read without case.
fn property<'a>(f: &'a KFootprint, key: &str) -> Option<&'a str> {
    f.properties.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

fn fields(k: &KicadBoard, f: &KFootprint, value: Option<&str>, mpn: &str, lcsc: Option<&str>, out: &mut Vec<Fact>) {
    let mut differ = |field: &str, board: &str, spec: &str| {
        if board != spec {
            out.push(
                Fact::warning(
                    "parity.field",
                    format!("{}'s {field} is {board:?} on {} and {spec:?} in the spec: the BOM is written from the spec", f.reference, k.file),
                )
                .items([f.reference.clone(), field.to_string()])
                .place(places::footprint(k, f)),
            );
        }
    };
    if let Some(v) = value {
        differ("Value", &f.value, v);
    }
    if let Some(b) = property(f, "MPN").filter(|_| !mpn.is_empty()) {
        differ("MPN", b, mpn);
    }
    if let (Some(b), Some(s)) = (property(f, "LCSC"), lcsc) {
        differ("LCSC", b, s);
    }
}

/// The settings an override sets, each as `field value`.
fn set(o: &pcbc_kicad::pcb::Overrides) -> Vec<String> {
    let d = |v: Option<i64>| v.map(|x| Dec::from_nm(x).to_string());
    [
        ("clearance", d(o.clearance)),
        ("solder_mask_margin", d(o.solder_mask_margin)),
        ("solder_paste_margin", d(o.solder_paste_margin)),
        ("solder_paste_margin_ratio", o.solder_paste_margin_ratio.as_ref().map(Dec::to_string)),
        ("zone_connect", o.zone_connect.map(|z| z.to_string())),
        ("thermal_bridge_width", d(o.thermal_bridge_width)),
        ("thermal_bridge_angle", o.thermal_bridge_angle.as_ref().map(|a| a.to_string())),
        ("thermal_gap", d(o.thermal_gap)),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.map(|v| format!("{k} {v}")))
    .collect()
}

/// Every pad's and footprint's own overrides: a board may set them, so they are listed, not judged. The fact's items
/// are the pad (or footprint) and each setting it overrides.
fn overrides(k: &KicadBoard, out: &mut Vec<Fact>) {
    for f in &k.footprints {
        if !f.overrides.is_empty() {
            let s = set(&f.overrides);
            out.push(
                Fact::note("parity.pad_override", format!("{} sets for its pads: {}", f.reference, s.join(", ")))
                    .items(std::iter::once(f.reference.clone()).chain(s))
                    .place(places::footprint(k, f)),
            );
        }
        for p in f.pads.iter().filter(|p| !p.overrides.is_empty()) {
            let s = set(&p.overrides);
            out.push(
                Fact::note("parity.pad_override", format!("{}.{} sets: {}", f.reference, p.geom.number, s.join(", ")))
                    .items(std::iter::once(format!("{}.{}", f.reference, p.geom.number)).chain(s))
                    .place(places::pad(k, f, p)),
            );
        }
    }
}

/// The spec's net of every pad of every part it places (`None`: a pin the spec leaves open).
fn spec_pads(design: &Design) -> BTreeMap<(String, String), Option<String>> {
    let mut out = BTreeMap::new();
    for inst in &design.instances {
        let Some(part) = design.part(&inst.part) else { continue };
        for pin in &part.pins {
            let net = inst.pins.get(&pin.name).cloned();
            for pad in &pin.pads {
                out.insert((inst.reference.clone(), pad.clone()), net.clone());
            }
        }
    }
    out
}

/// A spec net's pads by the board net each is on (None: on no net).
type ByBoardNet<'a> = BTreeMap<Option<&'a str>, Vec<&'a (String, String)>>;

fn nets(design: &Design, k: &KicadBoard, by_ref: &BTreeMap<&str, &KFootprint>, out: &mut Vec<Fact>) {
    let spec = spec_pads(design);
    let spec_nets: BTreeSet<&str> = design.nets.iter().map(|n| n.name.as_str()).collect();
    // The board's net of each spec pad, and where it stands. A number several pads carry (U1.49) is one pad of the
    // spec: its pads are on the net most of them are on, and each pad on another is `parity.pad_net` itself.
    let mut board: BTreeMap<(String, String), (Option<String>, Place)> = BTreeMap::new();
    for (r, n) in spec.keys() {
        let Some(f) = by_ref.get(r.as_str()) else { continue };
        let pads: Vec<(Option<String>, Place)> =
            f.pads.iter().filter(|p| &p.geom.number == n).map(|p| (p.net.clone().filter(|x| !open_net(Some(x))), places::pad(k, f, p))).collect();
        let mut count: BTreeMap<&Option<String>, usize> = BTreeMap::new();
        for (net, _) in &pads {
            *count.entry(net).or_default() += 1;
        }
        let Some(main) = count.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(n, _)| (*n).clone()) else { continue };
        for (net, place) in pads.iter().filter(|(net, _)| *net != main) {
            let on = |x: &Option<String>| x.as_ref().map_or("no net".to_string(), |x| format!("net {x:?}"));
            out.push(
                Fact::error("parity.pad_net", format!("a pad of {r}.{n} is on {} of {}, and its other pads on {}", on(net), k.file, on(&main)))
                    .items([format!("{r}.{n}")])
                    .place(place.clone()),
            );
        }
        let place = pads.iter().find(|(net, _)| *net == main).map(|(_, p)| p.clone()).expect("the main net is some pad's");
        board.insert((r.clone(), n.clone()), (main, place));
    }
    // Pads per board net, counted over the whole board (an open pin's net counts its other pads).
    let mut on_board: BTreeMap<&str, usize> = BTreeMap::new();
    for f in &k.footprints {
        for p in &f.pads {
            if let Some(n) = p.net.as_deref().filter(|n| !open_net(Some(n))) {
                *on_board.entry(n).or_default() += 1;
            }
        }
    }
    let name = |pad: &(String, String)| format!("{}.{}", pad.0, pad.1);
    // Each spec net's board net: the one most of its pads are on.
    let mut groups: BTreeMap<&str, ByBoardNet> = BTreeMap::new();
    for (pad, net) in &spec {
        let (Some(net), Some((b, _))) = (net, board.get(pad)) else { continue };
        groups.entry(net.as_str()).or_default().entry(b.as_deref()).or_default().push(pad);
    }
    let mut owner: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (net, by_board) in &groups {
        let main = by_board
            .iter()
            .filter(|(b, _)| b.is_some())
            .max_by(|a, b| a.1.len().cmp(&b.1.len()).then(b.0.cmp(a.0)))
            .and_then(|(b, _)| *b);
        let Some(main) = main else {
            let pads: Vec<String> = by_board.values().flatten().map(|p| name(p)).collect();
            out.push(
                Fact::error("parity.pad_net", format!("{net}'s pads {} are on no net of {}", pads.join(", "), k.file))
                    .items(pads.clone())
                    .subject(pcbc_model::Subject::Net { net: net.to_string() }),
            );
            continue;
        };
        owner.entry(main).or_default().push(net);
        if spec_name(main, &spec_nets) != *net {
            out.push(
                Fact::error("parity.net_name", format!("{net} is named {main:?} on {}: neither {net:?} nor \"/{net}\", and the compiled rules key on names", k.file))
                    .items([net.to_string(), main.to_string()])
                    .subject(pcbc_model::Subject::Net { net: net.to_string() }),
            );
        }
        for (b, pads) in by_board.iter().filter(|(b, _)| **b != Some(main)) {
            let on = b.map_or("no net".to_string(), |x| format!("net {x:?}"));
            if pads.len() >= 2 && b.is_some() {
                let names: Vec<String> = pads.iter().map(|p| name(p)).collect();
                let mut f = Fact::error("parity.net_split", format!("{net} is split on {}: {} are on {on}, apart from its other pads on {main:?}", k.file, names.join(", ")))
                    .items(names)
                    .subject(pcbc_model::Subject::Net { net: net.to_string() });
                for p in pads {
                    f = f.place(board[*p].1.clone());
                }
                out.push(f);
            } else {
                for p in pads {
                    out.push(
                        Fact::error("parity.pad_net", format!("{} is on {on} of {} and on {net} in the spec", name(p), k.file))
                            .items([name(p)])
                            .place(board[*p].1.clone()),
                    );
                }
            }
        }
    }
    for (b, nets) in owner.iter().filter(|(_, n)| n.len() > 1) {
        out.push(
            Fact::error("parity.net_merged", format!("{} are one net {b:?} on {}", nets.join(", "), k.file))
                .items(nets.iter().map(|n| n.to_string())),
        );
    }
    // A pin the spec leaves open, on a net of two pads or more.
    for (pad, net) in &spec {
        if net.is_some() {
            continue;
        }
        let Some((Some(b), place)) = board.get(pad) else { continue };
        if on_board.get(b.as_str()).copied().unwrap_or(0) >= 2 {
            out.push(
                Fact::error("parity.open_pin", format!("{} is left open by the spec and is on net {b:?} with other pads on {}", name(pad), k.file))
                    .items([name(pad)])
                    .place(place.clone()),
            );
        }
    }
}

/// A profile number of mm as KiCad's exact decimal (the profile writes at most six decimals).
fn dec_mm(v: f64) -> Dec {
    Dec::from_nm(pcbc_model::layout::nm(v))
}

fn stackup(fab: &FabProfile, k: &KicadBoard, out: &mut Vec<Fact>) {
    let Some(s) = &k.stackup else {
        out.push(
            Fact::warning(
                "parity.no_stackup",
                format!("{} writes no stackup: KiCad reads its own defaults; impedance and IPC-2152 read the fab profile {}'s stack either way", k.file, fab.name),
            )
            .items([k.file.clone()]),
        );
        return;
    };
    let mut differ = |what: String, board: String, profile: String| {
        if board != profile {
            out.push(
                Fact::error("parity.stackup", format!("{}'s stackup gives {what} {board}; the fab profile {} gives {profile}", k.file, fab.name))
                    .items([what]),
            );
        }
    };
    let coppers: Vec<(&str, f64)> = fab
        .stack
        .iter()
        .filter_map(|i| match i {
            StackItem::Copper { layer, thickness } => Some((layer.as_str(), thickness.value)),
            StackItem::Dielectric { .. } => None,
        })
        .collect();
    differ("copper layers".into(), k.copper.join(", "), coppers.iter().map(|c| c.0).collect::<Vec<_>>().join(", "));
    let board_copper: Vec<&pcbc_kicad::pcb::StackLayer> = s.layers.iter().filter(|l| l.kind == "copper").collect();
    for (name, t) in &coppers {
        let b = board_copper.iter().find(|l| l.name == *name).and_then(|l| l.thickness).map(Dec::from_nm);
        differ(format!("{name} copper thickness (mm)"), b.map_or("none".into(), |d| d.to_string()), dec_mm(*t).to_string());
    }
    // The dielectrics in order, by thickness and Dk.
    let board_d: Vec<(String, String)> = s
        .layers
        .iter()
        .filter(|l| l.kind == "core" || l.kind == "prepreg")
        .map(|l| (l.thickness.map_or("none".into(), |t| Dec::from_nm(t).to_string()), l.epsilon_r.as_ref().map_or("none".into(), |e| e.to_string())))
        .collect();
    let fab_d: Vec<(String, String)> = fab
        .stack
        .iter()
        .filter_map(|i| match i {
            StackItem::Dielectric { thickness, dk, .. } => {
                Some((dec_mm(thickness.value).to_string(), Dec::parse(&format!("{}", dk.value)).map_or_else(|_| format!("{}", dk.value), |d| d.to_string())))
            }
            StackItem::Copper { .. } => None,
        })
        .collect();
    let text = |d: &[(String, String)]| d.iter().map(|(t, e)| format!("{t} mm at Dk {e}")).collect::<Vec<_>>().join(", ");
    differ("dielectrics".into(), text(&board_d), text(&fab_d));
    let total: f64 = fab
        .stack
        .iter()
        .map(|i| match i {
            StackItem::Copper { thickness, .. } | StackItem::Dielectric { thickness, .. } => thickness.value,
        })
        .sum();
    differ("finished thickness (mm)".into(), Dec::from_nm(k.thickness).to_string(), dec_mm(total).to_string());
}
