//! The drawn regions as KiCad primitives on the sheet, the sheet's library, and `schematic.gen.star`: the lock lines
//! (each a valid `schematic.core.star` line) and the primitive lines the sheet is written from.

use crate::font::HJust;
use crate::geom::{add, near, q, Pt, Seg};
use crate::layout::{pin_geo, power_boxes, Drawing, How, Placed, Port, TextSpot};
use crate::net::{Board, Kind as NetKind};
use crate::pack::{Packed, TITLE_SIZE};
use crate::regions::Region;
use pcbc_kicad::sheet::{num, prim_line};
use pcbc_model::prim::{
    Prim, SheetField, SheetJunction, SheetLabel, SheetNoConnect, SheetRect, SheetSymbol, SheetText, SheetWire,
};
use pcbc_model::sch::{Mirror, SchCore, Side, Turn};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// A uuid named by what it names, so one board gives one file byte for byte.
pub fn uid(title: &str, key: &str) -> String {
    let h = Sha256::digest(format!("{title}\0{key}").as_bytes());
    let x: String = h.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-4{}-8{}-{}", &x[0..8], &x[8..12], &x[13..16], &x[17..20], &x[20..32])
}

fn just_words(j: HJust) -> Vec<String> {
    match j {
        HJust::Left => vec!["left".into()],
        HJust::Right => vec!["right".into()],
        HJust::Center => Vec::new(),
    }
}

fn flip(j: HJust) -> HJust {
    match j {
        HJust::Left => HJust::Right,
        HJust::Right => HJust::Left,
        HJust::Center => HJust::Center,
    }
}

/// The justification a field is written with so KiCad draws it as `seen`: KiCad keeps a field readable and swaps its
/// justification where the symbol's turn runs the text backwards (horizontal text on a symbol at 90 or 180 unless
/// mirrored `y`, or at 0/270 mirrored `y`; vertical text at 180 or 270 unless mirrored `x`, or at 0/90 mirrored `x`;
/// measured on `kicad-cli sch export svg` for every turn by the Python tree, docs/schematic-layout.md §2.6). The swap
/// is its own inverse.
pub fn file_just(seen: HJust, vertical: bool, rot: u32, mirror: Option<Mirror>) -> HJust {
    let r = rot % 360;
    let swap = if vertical {
        matches!(r, 180 | 270) != (mirror == Some(Mirror::X))
    } else {
        matches!(r, 90 | 180) != (mirror == Some(Mirror::Y))
    };
    if swap {
        flip(seen)
    } else {
        seen
    }
}

fn field(name: &str, value: &str, at: Pt, angle: f64, hide: bool, justify: Vec<String>) -> SheetField {
    SheetField { name: name.into(), value: value.into(), at: q(at), angle, hide, size: crate::font::SIZE, justify }
}

/// The field of a placed symbol as written: KiCad adds the symbol's turn to a field's angle.
fn sym_field(name: &str, value: &str, spot: &TextSpot, p: &Placed) -> SheetField {
    let vis = if spot.vertical { 90 } else { 0 };
    let angle = ((vis + 360 - p.orient.rot % 360) % 180) as f64;
    let j = file_just(spot.just, spot.vertical, p.orient.rot, p.orient.mirror);
    field(name, value, spot.at, angle, spot.hide, just_words(j))
}

pub struct Sheet {
    pub prims: Vec<Prim>,
    /// Each library symbol's text as the sheet names it (`pcbc:R`).
    pub sheet_libs: Vec<String>,
    /// Each library symbol's text as the project library names it (`R`).
    pub project_libs: Vec<String>,
    /// The lock lines of gen, with their comments.
    pub lock_lines: Vec<String>,
}

fn label_angle(runs: Side) -> (f64, Vec<String>) {
    match runs {
        Side::Right => (0.0, vec!["left".into(), "bottom".into()]),
        Side::Top => (90.0, vec!["left".into(), "bottom".into()]),
        Side::Left => (180.0, vec!["right".into(), "bottom".into()]),
        Side::Bottom => (270.0, vec!["right".into(), "bottom".into()]),
    }
}

fn lit(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn pt(p: Pt) -> String {
    format!("({}, {})", num(p.0), num(p.1))
}

/// A turned stub's keywords, after its `stub=`.
fn turn_kw(turn: &Option<Turn>) -> String {
    match turn {
        Some(t) => format!(", turn={}, run={}", lit(t.side.word()), num(t.mm)),
        None => String::new(),
    }
}

/// Everything the sheet draws, in sheet coordinates.
#[allow(clippy::too_many_arguments)]
pub fn emit(
    title: &str,
    board: &Board,
    core: &SchCore,
    regions: &[Region],
    drawings: &[Drawing],
    packed: &Packed,
    sheet_wire: f64,
) -> Sheet {
    let mut prims: Vec<Prim> = Vec::new();
    let mut wires_all: Vec<(Seg, u32)> = Vec::new();
    let mut pin_ends: Vec<Pt> = Vec::new();
    let mut power_pts: Vec<Pt> = Vec::new();
    let mut powers: Vec<(Pt, String, usize, f64, f64, Pt)> = Vec::new();
    let mut lock_lines: Vec<String> = Vec::new();
    let core_file = core.file.clone().unwrap_or_else(|| "schematic.core.star".into());
    // The sheet line and the nets' limits.
    let paper = packed.paper.word();
    let sheet_line = format!("SchSheet(paper={}, wire_mm={})", lit(paper), num(sheet_wire));
    lock_lines.push(match &core.sheet {
        Some(s) => format!("{sheet_line}  # locked: {core_file}:{}", s.at.line),
        None => sheet_line,
    });
    for n in &core.nets {
        if board.net_index.contains_key(&n.net) {
            lock_lines.push(format!(
                "SchNet({}, wire_mm={})  # locked: {core_file}:{}",
                lit(&n.net),
                num(n.wire_mm),
                n.at.line
            ));
        }
    }
    for (ri, (region, d)) in regions.iter().zip(drawings).enumerate() {
        let o = packed.origin[ri];
        let tr = |p: Pt| q(add(p, o));
        // The region line.
        let members: Vec<String> = match region.declared.map(|i| &core.regions[i]) {
            Some(line) if !line.name.starts_with(crate::regions::AUTO) => line.members.iter().map(|m| lit(m)).collect(),
            _ => region.members.iter().map(|&s| lit(&board.syms[s].key)).collect(),
        };
        let comment = match region.declared.map(|i| &core.regions[i]) {
            Some(line) => {
                format!("locked: {core_file}:{}; row {}, col {}: {}", line.at.line, region.row, region.col, region.note)
            }
            None => format!("inferred; row {}, col {}: {}", region.row, region.col, region.note),
        };
        // A cell the core names stays the lock (copied over the core's line, it is the same line); the origin it gave
        // is then a comment. Otherwise the origin is the line's.
        let cell = region.declared.map(|i| &core.regions[i]).filter(|l| l.row.is_some() || l.col.is_some());
        let place = match cell {
            Some(l) => {
                let mut v = Vec::new();
                if let Some(r) = l.row {
                    v.push(format!("row={r}"));
                }
                if let Some(c) = l.col {
                    v.push(format!("col={c}"));
                }
                v.join(", ")
            }
            None => format!("at={}", pt(o)),
        };
        let comment = if cell.is_some() { format!("{comment}; drawn at={}", pt(o)) } else { comment };
        lock_lines.push(format!(
            "SchRegion({}, title={}, members=({}{}), {place}, outline={})  # {comment}",
            lit(&region.name),
            lit(&region.title),
            members.join(", "),
            if members.len() == 1 { "," } else { "" },
            if region.outline { "True" } else { "False" }
        ));
        if region.outline {
            let f = packed.frame[ri];
            prims.push(Prim::Rect(SheetRect {
                start: q((f.x0, f.y0)),
                end: q((f.x1, f.y1)),
                width: 0.254,
                style: "dash".into(),
                uuid: uid(title, &format!("region:{}", region.name)),
            }));
            prims.push(Prim::Text(SheetText {
                text: region.title.clone(),
                at: q((f.x0 + 1.27, f.y0 + 1.27)),
                angle: 0.0,
                size: TITLE_SIZE,
                justify: vec!["left".into(), "top".into()],
                uuid: uid(title, &format!("title:{}", region.name)),
            }));
        }
        // Symbols, in placement order, each followed by its fields, labels and power symbols.
        let mut labels_at: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for l in &d.labels {
            let (sym, pin, line) = match &l.port {
                Port::Stub { sym, pin, side, stub, turn } => (
                    *sym,
                    *pin,
                    format!(
                        "SchLabel({}, pin={}, side={}, stub={}{})",
                        lit(&board.net(l.net).name),
                        lit(&board.pin_name(*sym, *pin)),
                        lit(side.word()),
                        num(*stub),
                        turn_kw(turn)
                    ),
                ),
                Port::Wire { sym, pin, offset } => (
                    *sym,
                    *pin,
                    format!(
                        "SchLabel({}, pin={}, at={}, side={})",
                        lit(&board.net(l.net).name),
                        lit(&board.pin_name(*sym, *pin)),
                        pt(*offset),
                        lit(l.runs.word())
                    ),
                ),
            };
            let _ = pin;
            let line = match l.locked {
                Some(n) => format!("{line}  # locked: {core_file}:{n}"),
                None => line,
            };
            labels_at.entry(sym).or_default().push(line);
        }
        for pw in d.powers.iter().filter(|p| !p.flag && !p.island) {
            if let Port::Stub { sym, pin, side, stub, turn } = &pw.port {
                let line = format!(
                    "SchPower({}, pin={}, side={}, stub={}{}, rotate={})",
                    lit(&board.net(pw.net).name),
                    lit(&board.pin_name(*sym, *pin)),
                    lit(side.word()),
                    num(*stub),
                    turn_kw(turn),
                    pw.rotate()
                );
                let line = match pw.locked {
                    Some(n) => format!("{line}  # locked: {core_file}:{n}"),
                    None => line,
                };
                labels_at.entry(*sym).or_default().push(line);
            }
        }
        for &s in &d.order {
            let p = &d.placed[&s];
            let sym = &board.syms[s];
            let note = match core.places.iter().find(|x| x.key == sym.key) {
                // A pose line, or a relation the core states (gen writes the pose; the core keeps the relation).
                Some(x) => format!("locked: {core_file}:{}", x.at.line),
                None => match d.how.get(&s) {
                    Some(How::Anchor) | None => "region anchor".to_string(),
                    Some(How::Below(t)) => {
                        format!("auto: SchPlace({}, below={})", lit(&sym.key), lit(&board.syms[*t].key))
                    }
                    Some(How::Hang { parent, pin, own }) | Some(How::Free { parent, pin, own }) => {
                        let net = board.syms[*parent].pins[*pin].net;
                        let first = sym.pins.iter().position(|x| x.net == net);
                        let pin_kw = if first == Some(*own) {
                            String::new()
                        } else {
                            format!(", pin={}", lit(&sym.pin_token(*own)))
                        };
                        let free =
                            if matches!(d.how.get(&s), Some(How::Free { .. })) { " (named at both ends)" } else { "" };
                        format!(
                            "auto: SchPlace({}, to={}{pin_kw}){free}",
                            lit(&sym.key),
                            lit(&board.pin_name(*parent, *pin))
                        )
                    }
                },
            };
            let pose = format!(
                "SchPlace({}, at={}, rotate={}, mirror={})",
                lit(&sym.key),
                pt(p.at),
                p.orient.rot,
                p.orient.mirror.map_or("None".to_string(), |m| lit(m.word()))
            );
            match core
                .places
                .iter()
                .find(|x| x.key == sym.key && !matches!(x.anchor, pcbc_model::sch::PlaceAnchor::Pose { .. }))
            {
                // The core states a relation: gen writes that line (copied over it, it is the same lock), the pose
                // it drew as a comment.
                Some(x) => lock_lines.push(format!("{}  # {note}; drawn {pose}", place_line(x))),
                None => lock_lines.push(format!("{pose}  # {note}")),
            }
            for (k, fname) in ["Reference", "Value"].iter().enumerate() {
                let t = &p.texts[k];
                let off = q((t.at.0 - p.at.0, t.at.1 - p.at.1));
                let just = match t.just {
                    HJust::Left => lit("left"),
                    HJust::Right => lit("right"),
                    HJust::Center => "None".to_string(),
                };
                let lock = core
                    .texts
                    .iter()
                    .find(|x| x.key == sym.key && x.field.word() == *fname)
                    .map_or(String::new(), |x| format!("  # locked: {core_file}:{}", x.at.line));
                lock_lines.push(format!(
                    "SchText({}, {}, at={}, rotate={}, justify={just}, hide={}){lock}",
                    lit(&sym.key),
                    lit(fname),
                    pt(off),
                    if t.vertical { 90 } else { 0 },
                    if t.hide { "True" } else { "False" }
                ));
            }
            if let Some(v) = labels_at.remove(&s) {
                lock_lines.extend(v);
            }
            // The symbol itself.
            let at = tr(p.at);
            let placed = Placed {
                at,
                orient: p.orient,
                texts: [
                    TextSpot { at: tr(p.texts[0].at), ..p.texts[0] },
                    TextSpot { at: tr(p.texts[1].at), ..p.texts[1] },
                ],
            };
            let lib = &board.libs[sym.lib];
            let fields = vec![
                sym_field("Reference", &sym.reference, &placed.texts[0], &placed),
                sym_field("Value", &sym.value, &placed.texts[1], &placed),
                field("Footprint", "", at, 0.0, true, Vec::new()),
                field("Datasheet", "", at, 0.0, true, Vec::new()),
                field("Description", "", at, 0.0, true, Vec::new()),
            ];
            let pins: Vec<(String, String)> = sym
                .pins
                .iter()
                .map(|x| (x.number.clone(), uid(title, &format!("pin:{}:{}", sym.key, x.number))))
                .collect();
            prims.push(Prim::Symbol(SheetSymbol {
                lib_id: lib.lib_id(),
                at,
                angle: p.orient.rot as f64,
                mirror: p.orient.mirror.map_or(String::new(), |m| m.word().to_string()),
                unit: sym.unit,
                in_bom: true,
                on_board: true,
                uuid: uid(title, &format!("sym:{}", sym.key)),
                fields,
                pins,
            }));
            for i in 0..sym.pins.len() {
                if sym.pins[i].net.is_some() {
                    pin_ends.push(q(pin_geo(sym, i, at, p.orient).end));
                }
            }
        }
        for (w, n) in &d.wires {
            let s = Seg::new(tr(w.a), tr(w.b));
            wires_all.push((s, *n));
        }
        for l in &d.labels {
            let at = tr(l.at);
            let (angle, justify) = label_angle(l.runs);
            prims.push(Prim::Label(SheetLabel {
                text: board.net(l.net).name.clone(),
                at,
                angle,
                size: crate::font::SIZE,
                justify,
                uuid: uid(title, &format!("label:{}:{},{}", board.net(l.net).name, num(at.0), num(at.1))),
            }));
        }
        for pw in &d.powers {
            let at = tr(pw.at);
            let name = if pw.flag { "PWR_FLAG".to_string() } else { board.net(pw.net).name.clone() };
            let (_, _, centre) = power_boxes(at, pw.points, &name, pw.ground, pw.flag);
            let rot = pw.rotate();
            let fangle = if matches!(rot, 90 | 270) { 90.0 } else { 0.0 };
            powers.push((at, name, pw.lib, rot as f64, fangle, centre));
            power_pts.push(at);
        }
        for nc in &d.ncs {
            let at = tr(*nc);
            prims.push(Prim::NoConnect(SheetNoConnect {
                at,
                uuid: uid(title, &format!("nc:{},{}", num(at.0), num(at.1))),
            }));
        }
    }
    // Power symbols and flags, numbered down the sheet.
    powers
        .sort_by(|a, b| (a.0 .1, a.0 .0, a.2).partial_cmp(&(b.0 .1, b.0 .0, b.2)).unwrap_or(std::cmp::Ordering::Equal));
    let (mut npwr, mut nflg) = (0, 0);
    for (at, name, lib, rot, fangle, centre) in powers {
        let flag = lib == board.flag_lib;
        let reference = if flag {
            nflg += 1;
            format!("#FLG{nflg:02}")
        } else {
            npwr += 1;
            format!("#PWR{npwr:02}")
        };
        let key = format!("{}:{}:{},{}", if flag { "flag" } else { "power" }, name, num(at.0), num(at.1));
        prims.push(Prim::Symbol(SheetSymbol {
            lib_id: board.libs[lib].lib_id(),
            at,
            angle: rot,
            mirror: String::new(),
            unit: 1,
            in_bom: true,
            on_board: true,
            uuid: uid(title, &key),
            fields: vec![
                field("Reference", &reference, at, 0.0, true, Vec::new()),
                field("Value", &name, centre, fangle, false, Vec::new()),
                field("Footprint", "", at, 0.0, true, Vec::new()),
                field("Datasheet", "", at, 0.0, true, Vec::new()),
                field("Description", "", at, 0.0, true, Vec::new()),
            ],
            pins: vec![("1".into(), uid(title, &format!("{key}:pin")))],
        }));
    }
    // Wires, and a junction wherever three ways meet.
    for (w, n) in &wires_all {
        prims.push(Prim::Wire(SheetWire {
            a: w.a,
            b: w.b,
            uuid: uid(title, &format!("wire:{}:{},{},{},{}", n, num(w.a.0), num(w.a.1), num(w.b.0), num(w.b.1))),
        }));
    }
    for p in junctions(&wires_all, &pin_ends, &power_pts) {
        prims.push(Prim::Junction(SheetJunction {
            at: p,
            uuid: uid(title, &format!("junction:{},{}", num(p.0), num(p.1))),
        }));
    }
    let mut seen = std::collections::BTreeSet::new();
    prims.retain(|p| seen.insert(p.uuid().to_string()));
    let sheet_libs: Vec<String> = board
        .libs
        .iter()
        .map(|l| {
            pcbc_kicad::parse(&l.def.text)
                .map(|n| pcbc_kicad::renamed_symbol(&n, &l.lib_id()).pretty(0))
                .unwrap_or_else(|_| l.def.text.clone())
        })
        .collect();
    let project_libs: Vec<String> = board.libs.iter().map(|l| l.def.text.clone()).collect();
    Sheet { prims, sheet_libs, project_libs, lock_lines }
}

/// A core `SchPlace` line, written back.
pub fn place_line(x: &pcbc_model::sch::SchPlace) -> String {
    use pcbc_model::sch::PlaceAnchor;
    let mut kw: Vec<String> = Vec::new();
    match &x.anchor {
        PlaceAnchor::Region => {}
        PlaceAnchor::Pose { x: px, y: py } => kw.push(format!("at={}", pt((*px, *py)))),
        PlaceAnchor::To { target, pin, side, gap } => {
            kw.push(format!("to={}", lit(target)));
            if let Some(p) = pin {
                kw.push(format!("pin={}", lit(p)));
            }
            if let Some(s) = side {
                kw.push(format!("side={}", lit(s.word())));
            }
            if let Some(g) = gap {
                kw.push(format!("gap={}", num(*g)));
            }
        }
        PlaceAnchor::Along { target, side, gap } => {
            kw.push(format!("along={}", lit(target)));
            if let Some(s) = side {
                kw.push(format!("side={}", lit(s.word())));
            }
            if let Some(g) = gap {
                kw.push(format!("gap={}", num(*g)));
            }
        }
        PlaceAnchor::Below { target } => kw.push(format!("below={}", lit(target))),
    }
    if let Some(r) = x.rotate {
        kw.push(format!("rotate={r}"));
    }
    if let Some(m) = x.mirror {
        kw.push(format!("mirror={}", lit(m.word())));
    }
    format!("SchPlace({}{})", lit(&x.key), kw.iter().map(|k| format!(", {k}")).collect::<String>())
}

/// Points where three or more ways meet (`bins::Meets`): wire ends, wire interiors (two ways), pin ends, power pins.
pub fn junctions(wires: &[(Seg, u32)], pins: &[Pt], powers: &[Pt]) -> Vec<Pt> {
    let meets = crate::bins::Meets::new(wires, pins, powers);
    let mut seen = crate::bins::Bins::default();
    let mut ends: Vec<Pt> = Vec::new();
    let mut out = Vec::new();
    for (w, _) in wires {
        for p in [w.a, w.b] {
            let dot = crate::geom::rect(p.0, p.1, p.0, p.1);
            if seen.near(&dot).into_iter().any(|i| near(ends[i], p)) {
                continue;
            }
            seen.insert(ends.len(), &dot);
            ends.push(p);
            if meets.ways(p) >= 3 {
                out.push(p);
            }
        }
    }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The text of `schematic.gen.star`.
pub fn gen_text(title: &str, vector: &str, sheet: &Sheet) -> String {
    let mut out = vec![
        format!("# schematic.gen.star - written by `pcbc sch` for {title}: the sheet as the layout drew it. BUILD OUTPUT."),
        "# Never edit it, and never read it as design input: it is rewritten on every run.".to_string(),
        "# To lock an object, copy its line into schematic.core.star beside the board file. A SchPlace with at= needs its".to_string(),
        "# SchRegion line too. A '# auto:' comment is itself a core line: the relation instead of the pose.".to_string(),
        "# The lines after '# The sheet' are the drawn sheet, one KiCad primitive per line: schematic.kicad_sch is written".to_string(),
        "# from them. They are build output, never locks; one copied into schematic.core.star is refused.".to_string(),
        format!("# readability: {vector}"),
    ];
    out.extend(sheet.lock_lines.iter().cloned());
    out.push(PRIMS_HEAD.to_string());
    for p in pcbc_kicad::sheet::sorted(&sheet.prims) {
        out.push(prim_line(p));
    }
    out.join("\n") + "\n"
}

pub const PRIMS_HEAD: &str = "# The sheet, primitive by primitive (what schematic.kicad_sch is written from):";

/// The primitive lines of a gen text, read back (the sheet is written from these).
pub fn gen_prims(text: &str) -> Result<Vec<Prim>, String> {
    let mut out = Vec::new();
    let mut on = false;
    for (i, line) in text.lines().enumerate() {
        if line == PRIMS_HEAD {
            on = true;
            continue;
        }
        if on && !line.trim().is_empty() {
            out.push(
                pcbc_kicad::sheet::parse_prim_line(line).map_err(|e| format!("schematic.gen.star:{}: {e}", i + 1))?,
            );
        }
    }
    Ok(out)
}

/// The kind of net, for callers outside.
pub fn is_supply(board: &Board, n: u32) -> bool {
    board.net(n).kind != NetKind::Signal
}
