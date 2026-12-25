//! Parity (docs/rust-architecture.md §32.7): the board against the circuit, KiCad's export of the sheet, as KiCad's own
//! `--schematic-parity` compares them, so verify holds the two to each other (`differs`, `verify.parity_differs`). The
//! board's footprints are matched to the sheet's symbols by Reference, as KiCad matches them.
//!
//! - Each symbol (a part, or a mechanical symbol with no pin): its footprint missing (`parity.part_missing`); the
//!   footprint's `lib_id`, Value and DNP and BOM flags against the symbol's (`parity.footprint_field`, `parity.value`,
//!   `parity.attributes`); the symbol's other fields against the footprint's (`parity.field`, a warning, one per
//!   footprint); its path against the symbol's uuid path (`parity.footprint_path`, a warning KiCad does not give).
//! - Pad by pad: each numbered pad's net against the circuit's net of the pin of its number (`parity.pad_net`: on
//!   another net, on none where the sheet gives one, or on one where the sheet has no pin of that number), and each
//!   pin whose number no pad carries (`parity.pin_without_pad`).
//! - A footprint no symbol draws: extra with a pad on a net (`parity.part_extra`), else a board-only part
//!   (`parity.board_only`), refused without KiCad's `board_only` attribute (`parity.board_only_attr`). A Reference two
//!   footprints carry is `parity.duplicate_reference`, and no verdict reads such a board (`duplicated`).
//! - Each footprint of a BOM part against its bound entry's proven land, pad by pad as multisets by number, every
//!   geometry field exactly in KiCad's own decimal units (`PadGeom::differences`); a back-side footprint through
//!   `PadGeom::flipped`. A pad's or a footprint's own overrides are listed, never judged.
//! - The board's stackup against the fab profile, decimal-exact.

use crate::places;
use pcbc_kicad::circuit::Circuit;
use pcbc_kicad::dec::Dec;
use pcbc_kicad::pcb::{KFootprint, KPad, KicadBoard, PadGeom, PadKind, Side};
use pcbc_model::layout::mm;
use pcbc_model::{Design, Fact, FabProfile, PartDef, Place, StackItem};
use std::collections::{BTreeMap, BTreeSet};

/// The fields KiCad's parity does not compare as fields: the Reference matches, and the Value and Footprint have rules
/// of their own.
const NOT_FIELDS: [&str; 3] = ["Reference", "Value", "Footprint"];

/// A footprint's field as KiCad's parity reads it (the pin's probes, `tests/fixtures/parity/`): every footprint has a
/// Datasheet and a Description, empty where the board writes none (`datasheet_absent`, `description_absent`), and a
/// Datasheet written `~` is empty (`datasheet_tilde`); any other field is its text, `~` included (`description_tilde`,
/// `mpn_tilde`), and absent where the board writes none.
fn footprint_field<'f>(f: &'f KFootprint, name: &str) -> Option<&'f str> {
    match (name, f.properties.get(name).map(String::as_str)) {
        ("Datasheet", Some("~")) | ("Datasheet" | "Description", None) => Some(""),
        (_, v) => v,
    }
}

/// A footprint KiCad's parity does not read: its `board_only` attribute says no sheet draws it.
fn board_only(f: &KFootprint) -> bool {
    f.attrs.board_only
}

/// A pad's net, or none: the empty name is no net.
fn net_of(p: &KPad) -> Option<&str> {
    p.net.as_deref().filter(|n| !n.is_empty())
}

/// The references more than one footprint of the board carries, with those footprints (board-only footprints aside,
/// as KiCad counts them). A pad's name (`U1.2`) then names copper of two parts, so the circuit's parts, pins and
/// stations do not map onto the board.
pub fn duplicated(k: &KicadBoard) -> BTreeMap<&str, Vec<&KFootprint>> {
    let mut by: BTreeMap<&str, Vec<&KFootprint>> = BTreeMap::new();
    for f in k.footprints.iter().filter(|f| !board_only(f)) {
        by.entry(f.reference.as_str()).or_default().push(f);
    }
    by.retain(|_, v| v.len() > 1);
    by
}

/// A sheet symbol as parity reads it: a part's or a mechanical symbol's reference, Value, Footprint, fields, flags,
/// path, pins by number with their nets, and its place on the sheet.
struct Symbol<'c> {
    reference: &'c str,
    value: &'c str,
    footprint: &'c str,
    fields: &'c BTreeMap<String, String>,
    dnp: bool,
    in_bom: bool,
    uuid_path: &'c str,
    /// Each pin number and the net KiCad puts it on.
    pins: BTreeMap<&'c str, &'c str>,
    loc: &'c Place,
}

fn symbols(circuit: &Circuit) -> Vec<Symbol<'_>> {
    let mut out: Vec<Symbol> = circuit
        .parts
        .values()
        .map(|p| Symbol {
            reference: &p.reference,
            value: &p.value,
            footprint: &p.footprint,
            fields: &p.fields,
            dnp: p.dnp,
            in_bom: p.in_bom,
            uuid_path: &p.uuid_path,
            pins: p.pins.iter().map(|x| (x.number.as_str(), x.net.as_str())).collect(),
            loc: &p.loc,
        })
        .collect();
    out.extend(circuit.mechanical.iter().map(|m| Symbol {
        reference: &m.reference,
        value: &m.value,
        footprint: &m.footprint,
        fields: &m.fields,
        dnp: m.dnp,
        in_bom: m.in_bom,
        uuid_path: &m.uuid_path,
        pins: BTreeMap::new(),
        loc: &m.loc,
    }));
    out.sort_by(|a, b| a.reference.cmp(b.reference));
    out
}

/// The entry each BOM part of the circuit binds to (§32.3.2), DNP parts included: their lands are on the board and V2
/// proves them. A part that binds none is not here: its land is not checked, and its `part.unbound` or
/// `part.ambiguous` says why.
pub fn bound<'l>(circuit: &Circuit, library: &'l pcbc_model::Library) -> BTreeMap<String, &'l PartDef> {
    circuit
        .parts
        .values()
        .filter(|p| p.in_bom)
        .filter_map(|p| pcbc_check::assemble::bind(p, library).ok().map(|d| (p.reference.clone(), d)))
        .collect()
}

/// Every parity fact of the board against the circuit, and of each bound part's footprint against its entry.
pub fn parity(design: &Design, circuit: &Circuit, bound: &BTreeMap<String, &PartDef>, k: &KicadBoard) -> Vec<Fact> {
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
    let mut by_ref: BTreeMap<&str, &KFootprint> = BTreeMap::new();
    for f in k.footprints.iter().filter(|f| !board_only(f)) {
        by_ref.entry(f.reference.as_str()).or_insert(f);
    }
    let symbols = symbols(circuit);
    for s in &symbols {
        match by_ref.get(s.reference) {
            None => out.push(
                Fact::error("parity.part_missing", format!("{} ({}) is on the sheet and has no footprint on {}", s.reference, s.value, k.file))
                    .items([s.reference.to_string()])
                    .place(s.loc.clone()),
            ),
            Some(f) => symbol(k, s, f, &mut out),
        }
    }
    let drawn: BTreeSet<&str> = symbols.iter().map(|s| s.reference).collect();
    extra(k, &drawn, &mut out);
    for (reference, def) in bound {
        if let (Some(f), Some(fp)) = (by_ref.get(reference.as_str()), &def.footprint) {
            footprint(k, f, &fp.text, &fp.name, &mut out);
        }
    }
    overrides(k, &mut out);
    if let Some(b) = &design.board {
        stackup(&b.fab, k, &mut out);
    }
    out
}

/// One symbol against the footprint of its Reference.
fn symbol(k: &KicadBoard, s: &Symbol<'_>, f: &KFootprint, out: &mut Vec<Fact>) {
    let r = &f.reference;
    let place = places::footprint(k, f);
    let on = |x: Fact| x.items([r.clone()]).place(place.clone()).place(s.loc.clone());
    if f.lib_id != s.footprint {
        out.push(on(Fact::error("parity.footprint_field", format!("{r}'s footprint on {} is {:?}; its symbol's Footprint field is {:?}", k.file, f.lib_id, s.footprint))));
    }
    if f.value != s.value {
        out.push(on(Fact::error("parity.value", format!("{r}'s Value on {} is {:?}; its symbol's is {:?}", k.file, f.value, s.value))));
    }
    for (what, board, sheet) in [("DNP", f.attrs.dnp, s.dnp), ("exclude from BOM", f.attrs.exclude_from_bom, !s.in_bom)] {
        if board != sheet {
            let says = |x: bool| if x { "set" } else { "not set" };
            out.push(on(Fact::error("parity.attributes", format!("{r}'s {what} flag is {} on {} and {} on its symbol", says(board), k.file, says(sheet)))));
        }
    }
    let differ: Vec<String> = s
        .fields
        .iter()
        .filter(|(name, _)| !NOT_FIELDS.contains(&name.as_str()))
        .filter_map(|(name, sheet)| match footprint_field(f, name) {
            None => Some(format!("{name} is missing from the footprint")),
            Some(board) if board != sheet => Some(format!("{name} is {board:?} on the footprint and {sheet:?} on the symbol")),
            Some(_) => None,
        })
        .collect();
    if !differ.is_empty() {
        out.push(on(Fact::warning("parity.field", format!("{r}'s fields on {} are not its symbol's: {}", k.file, differ.join("; ")))));
    }
    if f.path.as_deref() != Some(s.uuid_path) {
        out.push(on(Fact::warning(
            "parity.footprint_path",
            format!(
                "{r}'s path on {} is {}; its symbol's is {}: KiCad matches it by its Reference, and its next update from the schematic relinks or replaces it",
                k.file,
                f.path.as_deref().map_or("none".to_string(), |p| format!("{p:?}")),
                s.uuid_path
            ),
        )));
    }
    let numbered = |p: &&KPad| p.geom.kind != PadKind::NpThruHole && !p.geom.number.is_empty();
    for p in f.pads.iter().filter(numbered) {
        let n = p.geom.number.as_str();
        let words = match (s.pins.get(n), net_of(p)) {
            (Some(sheet), Some(board)) if board != *sheet => format!("{r}.{n} is on {board:?} on {}; the sheet puts pin {n} on {sheet:?}", k.file),
            (Some(sheet), None) => format!("{r}.{n} is on no net on {}; the sheet puts pin {n} on {sheet:?}", k.file),
            (None, Some(board)) => format!("{r}.{n} is on {board:?} on {}; {r}'s symbol has no pin {n}", k.file),
            _ => continue,
        };
        out.push(Fact::error("parity.pad_net", words).items([format!("{r}.{n}")]).place(places::pad(k, f, p)));
    }
    let pads: BTreeSet<&str> = f.pads.iter().map(|p| p.geom.number.as_str()).collect();
    for (n, net) in s.pins.iter().filter(|(n, _)| !pads.contains(*n)) {
        out.push(
            Fact::error("parity.pin_without_pad", format!("pin {n} of {r} (on {net:?}) has no pad on {r}'s footprint on {}", k.file))
                .items([format!("{r}.{n}")])
                .place(place.clone())
                .place(s.loc.clone()),
        );
    }
}

/// Footprints no symbol draws: extra with a pad on a net, else board-only parts, refused without the attribute.
fn extra(k: &KicadBoard, drawn: &BTreeSet<&str>, out: &mut Vec<Fact>) {
    for f in k.footprints.iter().filter(|f| !drawn.contains(f.reference.as_str())) {
        let place = places::footprint(k, f);
        let on_net: BTreeSet<&str> = f.pads.iter().filter_map(net_of).collect();
        if !on_net.is_empty() && !board_only(f) {
            out.push(
                Fact::error(
                    "parity.part_extra",
                    format!("{} ({}) is on {} with pads on {} and no symbol of the sheet draws it", f.reference, f.lib_id, k.file, on_net.into_iter().collect::<Vec<_>>().join(", ")),
                )
                .items([f.reference.clone()])
                .place(place),
            );
            continue;
        }
        out.push(
            Fact::note("parity.board_only", format!("{} ({}) is on {} and no symbol of the sheet draws it: a board-only part, for fab hygiene", f.reference, f.lib_id, k.file))
                .items([f.reference.clone()])
                .place(place.clone()),
        );
        if !board_only(f) {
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

/// V2 on the board's own land (§25.8 V2): a footprint whose pads are not its bound entry's proven land
/// (`parity.footprint`) is held, pair by pair of its pads on two nets that share a copper side, to what compile holds
/// the proven land to. A pair under the fab's mask dam (the gap less each pad's mask opening past its copper on this
/// board, `KicadBoard::mask_margin`), or under the IPC-2221C spacing compile derived for its two nets on this part
/// (`Compiled::pin_spacing`, fitted parts only), is `parity.pad_gap`, an error; a pair of SMD pads only under the fab's
/// SMD pad-to-pad gap is the same code as a warning (compile's `part.pad_gap_fab`). The gaps are the pads' copper in
/// the footprint's frame (`pcbc_model::Pad::gap`), a lower bound where a pad is held by a superset. A footprint equal
/// to its proven land has compile's gaps, which compile judges with the library's mask margins; the board may still
/// open its mask wider (a pad's or the footprint's `solder_mask_margin`, the board's `pad_to_mask_clearance`), so its
/// dam is judged again with the board's expansion where the library's passes. KiCad's `allow_soldermask_bridges`
/// changes neither: the dam is the fab's. A part that binds no entry has no land to hold its footprint to.
pub fn land(design: &Design, compiled: Option<&pcbc_model::compiled::Compiled>, bound: &BTreeMap<String, &PartDef>, k: &KicadBoard) -> Vec<Fact> {
    let Some(b) = &design.board else { return Vec::new() };
    let lim = &b.fab.limits;
    let mut by_ref: BTreeMap<&str, &KFootprint> = BTreeMap::new();
    for f in k.footprints.iter().filter(|f| !board_only(f)) {
        by_ref.entry(f.reference.as_str()).or_insert(f);
    }
    let mut out = Vec::new();
    for (reference, part) in bound {
        let Some(f) = by_ref.get(reference.as_str()) else { continue };
        let Some(fp) = &part.footprint else { continue };
        let mut differs = Vec::new();
        footprint(k, f, &fp.text, &fp.name, &mut differs);
        let proven = differs.is_empty();
        let lib_margin = |n: &str| part.pads.iter().filter(|p| p.number == n).map(|p| p.mask_margin).fold(0.0, f64::max);
        let spacing = compiled.and_then(|c| c.pin_spacing.iter().find(|p| &p.reference == reference));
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
            .filter_map(|p| net_of(p).filter(|n| !n.starts_with("unconnected-(")).map(|n| (p, n)))
            .collect();
        for (i, (pa, na)) in pads.iter().enumerate() {
            for (pb, nb) in &pads[i + 1..] {
                if na == nb || !side(pa).iter().any(|s| side(pb).contains(s)) {
                    continue;
                }
                let (gap, exact) = pa.copper.gap(&pb.copper);
                let gap = pcbc_model::num::round_to(gap, 6);
                let at_least = if exact { "" } else { " (at least: a pad is held by a superset)" };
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
                        errors.push(format!("the {} mm IPC-2221C asks between {na} and {nb} on {reference} ({})", d.value, d.formula));
                    }
                }
                let smd = pa.geom.kind == pcbc_kicad::pcb::PadKind::Smd && pb.geom.kind == pcbc_kicad::pcb::PadKind::Smd;
                let fab_gap = !proven && smd && gap < lim.smd_pad_clearance.value - 1e-9;
                if errors.is_empty() && !fab_gap {
                    continue;
                }
                let (a, c) = (format!("{}.{}", f.reference, pa.geom.number), format!("{}.{}", f.reference, pb.geom.number));
                let whose = if proven { "its proven part's, with this board's mask expansion" } else { "not its proven part's" };
                let head = format!("{a} ({na}) and {c} ({nb}) are {gap} mm apart{at_least} on {}'s land, {whose}", f.reference);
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

/// The pad a KiCad parity item names (`Pad 5 [EN] of U1 on F.Cu`, `PTH pad 1 [VIN] of J_IN`): its Reference and number.
fn pad_item(item: &str) -> Option<(&str, &str)> {
    let rest = item.strip_prefix("Pad ").or_else(|| item.split_once(" pad ").map(|(_, r)| r))?;
    let (number, rest) = rest.split_once(" [")?;
    let reference = rest.rsplit_once("] of ")?.1.split(' ').next()?;
    Some((reference, number))
}

/// What one parity finding stands on: a pad (`U1.5`) for the pad codes, else a Reference.
fn subject_reference(on: &str, code: &str) -> String {
    match code {
        "parity.pad_net" | "parity.pin_without_pad" => on.rsplit_once('.').map_or(on, |(r, _)| r).to_string(),
        _ => on.to_string(),
    }
}

/// The pcbc code a finding of KiCad's schematic parity is (§32.7's map), by its type and message, and what it stands
/// on: the pad (`U1.5`) for `parity.pad_net` and `parity.pin_without_pad`, else the Reference; None for a finding the
/// map does not hold. `parity.part_extra` and `parity.board_only_attr` are KiCad's one `extra_footprint` (the second is
/// extra with no pad on a net), so both are the class `parity.part_extra` here.
pub fn kicad_code(f: &crate::kicad::Finding) -> Option<(String, &'static str)> {
    let d = f.description.as_str();
    let code = match (f.kind.as_str(), d) {
        ("net_conflict", _) if d.starts_with("Pad net (") || d.starts_with("Pad missing net given by schematic") || d == "No corresponding pin found in schematic" => {
            "parity.pad_net"
        }
        ("net_conflict", _) if d.starts_with("No pad found for pin ") => "parity.pin_without_pad",
        ("footprint_symbol_mismatch", _) if d.contains(" doesn't match footprint given by symbol (") => "parity.footprint_field",
        ("footprint_symbol_mismatch", _) if d.starts_with("Footprint attributes don't match symbol") => "parity.attributes",
        ("footprint_symbol_mismatch", _) if d.starts_with("Value (") && d.contains(") doesn't match symbol value (") => "parity.value",
        ("footprint_symbol_field_mismatch", _) => "parity.field",
        ("missing_footprint", _) => "parity.part_missing",
        ("extra_footprint", _) => "parity.part_extra",
        ("duplicate_footprints", _) => "parity.duplicate_reference",
        _ => return None,
    };
    let footprint = || f.items.iter().find_map(|(item, _, _)| item.strip_prefix("Footprint ").map(str::to_string));
    let on = match code {
        "parity.part_missing" => d.strip_prefix("Missing footprint ").and_then(|r| r.split(' ').next()).map(str::to_string),
        "parity.pad_net" => f.items.iter().find_map(|(item, _, _)| pad_item(item)).map(|(r, n)| format!("{r}.{n}")),
        "parity.pin_without_pad" => {
            let pin = d.strip_prefix("No pad found for pin ")?.split(' ').next()?;
            footprint().map(|r| format!("{r}.{pin}"))
        }
        _ => footprint(),
    }?;
    Some((on, code))
}

/// The class a fact of pcbc's parity stands in, and what it stands on (its first item: a pad for the pad codes, else a
/// Reference), for the codes KiCad's parity also reports: the footprint-only codes (`parity.footprint_path`,
/// `parity.footprint`, `parity.pad_gap`, the overrides, the stackup) and a board-only part KiCad does not read are not
/// compared.
fn pcbc_class(f: &Fact) -> Option<(String, &'static str)> {
    let code = match f.code.as_str() {
        "parity.pad_net" => "parity.pad_net",
        "parity.pin_without_pad" => "parity.pin_without_pad",
        "parity.footprint_field" => "parity.footprint_field",
        "parity.attributes" => "parity.attributes",
        "parity.value" => "parity.value",
        "parity.field" => "parity.field",
        "parity.part_missing" => "parity.part_missing",
        "parity.part_extra" | "parity.board_only_attr" => "parity.part_extra",
        "parity.duplicate_reference" => "parity.duplicate_reference",
        _ => return None,
    };
    Some((f.items.first()?.clone(), code))
}

/// `verify.parity_differs` (E): KiCad's parity and pcbc's held to each other through §32.7's map finding by finding:
/// for each (pad or Reference, pcbc code) the two report a different number of times, one fact naming what each said;
/// and one for each KiCad finding the map does not hold. Two methods disagreeing is never resolved for either: the run
/// fails until they agree.
pub fn differs(pcbc: &[Fact], kicad: &[crate::kicad::Finding]) -> Vec<Fact> {
    let mut theirs: BTreeMap<(String, &str), Vec<&crate::kicad::Finding>> = BTreeMap::new();
    let mut out = Vec::new();
    for k in kicad {
        match kicad_code(k) {
            Some(key) => theirs.entry(key).or_default().push(k),
            None => out.push(
                Fact::error("verify.parity_differs", format!("KiCad's parity reports {} and pcbc's parity has no code for it (§32.7's map holds none)", k.words()))
                    .items(k.items.iter().filter_map(|(_, _, u)| u.clone())),
            ),
        }
    }
    let mut ours: BTreeMap<(String, &str), Vec<&Fact>> = BTreeMap::new();
    for f in pcbc {
        if let Some(key) = pcbc_class(f) {
            ours.entry(key).or_default().push(f);
        }
    }
    let keys: BTreeSet<&(String, &str)> = theirs.keys().chain(ours.keys()).collect();
    for key in keys {
        let (on, code) = key;
        let (fs, ks) = (ours.get(key).map_or(&[][..], Vec::as_slice), theirs.get(key).map_or(&[][..], Vec::as_slice));
        if fs.len() == ks.len() {
            continue;
        }
        let said = |n: usize, what: String| if n == 0 { "nothing of it".to_string() } else { format!("{n} ({what})") };
        let reference = subject_reference(on, code);
        out.push(
            Fact::error(
                "verify.parity_differs",
                format!(
                    "on {on}, pcbc's parity reports [{code}] {} and KiCad's parity reports {}",
                    said(fs.len(), fs.iter().map(|f| f.message.as_str()).collect::<Vec<_>>().join("; ")),
                    said(ks.len(), ks.iter().map(|k| k.words()).collect::<Vec<_>>().join("; "))
                ),
            )
            .items([on.clone(), code.to_string()])
            .subject(pcbc_model::Subject::Part { reference }),
        );
    }
    out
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
