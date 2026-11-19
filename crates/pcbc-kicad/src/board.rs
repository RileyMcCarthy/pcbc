//! The placed board: `pcbc_model::layout::BoardPrim` values ⇄ `.kicad_pcb` text, and ⇄ the primitive lines of
//! `layout.gen.star` (direction §4: one value per KiCad primitive, every field explicit, lossless both ways). One writer
//! (`board_text`) writes every board pcbc makes; `decompile` reads one back into the same values and refuses any token
//! it has no field for (`Unmapped`), and a footprint whose body is not its library's.
//!
//! A footprint's body (pads, graphics, the library's own properties) is its library footprint's, copied with what
//! placing it changes: its library id `pcbc:<name>`, its layer, uuid, position and turn, its lock, the sheet symbol it
//! is (`path`), its Reference and Value, each pad's net and uuid, and every pad's and text's angle made the board's
//! (KiCad writes a pad's and a text's angle in board coordinates: its own plus the footprint's).

use crate::call::{args, as_bool, as_num, as_pt, as_str, as_words, Args, P, V};
use crate::sexp::{parse, Sexp};
use crate::sheet::Unmapped;
use pcbc_model::layout::{
    mm_text, nm, BoardCircle, BoardFootprint, BoardGroup, BoardHeader, BoardPoly, BoardPrim, BoardRect, BoardRuleArea,
    BoardSegment, BoardVia, BoardZone, KeepoutWord, Nm, RefText, SilkCut, Turn,
};
use std::collections::BTreeMap;

/// The sheet file a footprint's `sheetfile` names: the place stage hands KiCad the sheet under this name.
pub const SHEET_FILE: &str = "layout.kicad_sch";

/// A board coordinate as written: `mm_text` (at most 6 decimals, no trailing zeros).
fn n(v: Nm) -> String {
    mm_text(v)
}

fn atom(s: &str) -> Sexp {
    Sexp::Atom(s.to_string())
}

fn string(s: &str) -> Sexp {
    Sexp::Str(s.to_string())
}

fn list(items: Vec<Sexp>) -> Sexp {
    Sexp::List(items)
}

fn kv(head: &str, value: Sexp) -> Sexp {
    list(vec![atom(head), value])
}

/// A KiCad copper layer's id (F.Cu 0, B.Cu 2, In1.Cu 4, In2.Cu 6, ...).
fn copper_id(name: &str) -> Option<u32> {
    match name {
        "F.Cu" => Some(0),
        "B.Cu" => Some(2),
        _ => name.strip_prefix("In").and_then(|r| r.strip_suffix(".Cu")).and_then(|k| k.parse::<u32>().ok()).map(|k| 2 * k + 2),
    }
}

const USER_LAYERS: &[(u32, &str, &str, Option<&str>)] = &[
    (9, "F.Adhes", "user", Some("F.Adhesive")),
    (11, "B.Adhes", "user", Some("B.Adhesive")),
    (13, "F.Paste", "user", None),
    (15, "B.Paste", "user", None),
    (5, "F.SilkS", "user", Some("F.Silkscreen")),
    (7, "B.SilkS", "user", Some("B.Silkscreen")),
    (1, "F.Mask", "user", None),
    (3, "B.Mask", "user", None),
    (17, "Dwgs.User", "user", Some("User.Drawings")),
    (19, "Cmts.User", "user", Some("User.Comments")),
    (21, "Eco1.User", "user", Some("User.Eco1")),
    (23, "Eco2.User", "user", Some("User.Eco2")),
    (25, "Edge.Cuts", "user", None),
    (27, "Margin", "user", None),
    (31, "F.CrtYd", "user", Some("F.Courtyard")),
    (29, "B.CrtYd", "user", Some("B.Courtyard")),
    (35, "F.Fab", "user", None),
    (33, "B.Fab", "user", None),
];

fn turned(v: f64, by: u32) -> f64 {
    let a = (v + by as f64).rem_euclid(360.0);
    if (a - a.round()).abs() < 1e-9 {
        a.round()
    } else {
        a
    }
}

/// `(at x y [a])` with the footprint's turn added to its angle.
fn at_turned(node: &Sexp, by: u32) -> Sexp {
    let items = node.items();
    let x = items.get(1).cloned().unwrap_or(atom("0"));
    let y = items.get(2).cloned().unwrap_or(atom("0"));
    let a = items.get(3).and_then(Sexp::number).unwrap_or(0.0);
    let a = turned(a, by);
    let mut out = vec![atom("at"), x, y];
    if a != 0.0 {
        out.push(atom(&crate::sheet::num(a)));
    }
    list(out)
}

/// The footprint placed: its library text with what placing it changes (the module note).
pub fn footprint_sexp(fp: &BoardFootprint, library: &str) -> Result<Sexp, Unmapped> {
    let lib = parse(library).map_err(|e| Unmapped(format!("{}: {e}", fp.source)))?;
    if lib.head() != Some("footprint") {
        return Err(Unmapped(format!("{}: not a footprint", fp.source)));
    }
    let nets: BTreeMap<&str, &str> = fp.nets.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
    let mut at = vec![atom("at"), atom(&n(fp.at.0)), atom(&n(fp.at.1))];
    if fp.angle != 0 {
        at.push(atom(&fp.angle.to_string()));
    }
    let mut out = vec![atom("footprint"), string(&fp.lib_id), kv("layer", string("F.Cu")), kv("uuid", string(&fp.uuid)), list(at)];
    if fp.locked {
        out.push(kv("locked", atom("yes")));
    }
    if !fp.path.is_empty() {
        out.push(kv("path", string(&fp.path)));
        out.push(kv("sheetname", string("/")));
        out.push(kv("sheetfile", string(SHEET_FILE)));
    }
    // A library footprint with no Reference property gets one (the board's), and one with no Value gets one hidden on
    // F.Fab: KiCad names a footprint by them, and a hidden text prints nothing.
    if !lib.children("property").any(|p| p.arg(0) == Some("Reference")) {
        out.push(reference_property(fp, &[atom("property"), string("Reference"), string(&fp.reference)]));
    }
    if !lib.children("property").any(|p| p.arg(0) == Some("Value")) {
        out.push(hidden_property("Value", &fp.value));
    }
    // The part's BOM fields, as its symbol carries them: each replaces a library property of its name.
    for (name, value) in &fp.fields {
        out.push(hidden_property(name, value));
    }
    let mut pad_i = 0usize;
    let mut silk_i = 0u32;
    for (j, c) in lib.items().iter().skip(2).enumerate() {
        let c = &own_uuid(c, &fp.uuid, j);
        let head = c.head().unwrap_or_default();
        if is_silk_drawing(c) {
            let k = silk_i;
            silk_i += 1;
            if fp.omit.contains(&k) {
                continue;
            }
            if let Some(cut) = fp.cut.iter().find(|x| x.index == k) {
                out.extend(cut_lines(cut, &fp.uuid));
                continue;
            }
        }
        match head {
            "version" | "generator" | "generator_version" | "layer" | "uuid" | "at" | "locked" | "path" | "sheetname"
            | "sheetfile" => continue,
            "property" if fp.fields.iter().any(|(name, _)| c.arg(0) == Some(name.as_str())) => continue,
            "property" => {
                let mut items: Vec<Sexp> = c.items().to_vec();
                match c.arg(0) {
                    Some("Reference") => {
                        items[2] = string(&fp.reference);
                        out.push(reference_property(fp, &items));
                        continue;
                    }
                    Some("Value") => items[2] = string(&fp.value),
                    _ => {}
                }
                out.push(list(items.into_iter().map(|x| if x.head() == Some("at") { at_turned(&x, fp.angle) } else { x }).collect()));
            }
            // A part the sheet does not draw (a fiducial) is board-only, so KiCad's parity does not call it extra.
            "attr" if fp.path.is_empty() && !c.items().iter().any(|x| x.text() == Some("board_only")) => {
                let mut items = c.items().to_vec();
                items.push(atom("board_only"));
                out.push(list(items));
            }
            "fp_text" => {
                out.push(list(c.items().iter().map(|x| if x.head() == Some("at") { at_turned(x, fp.angle) } else { x.clone() }).collect()));
            }
            "pad" => {
                let mut items: Vec<Sexp> = Vec::new();
                let mut has_uuid = false;
                for x in c.items() {
                    match x.head() {
                        Some("at") => items.push(at_turned(x, fp.angle)),
                        Some("net") => {}
                        Some("uuid") => has_uuid = true,
                        _ => items.push(x.clone()),
                    }
                }
                if let Some(net) = c.arg(0).and_then(|num| nets.get(num)) {
                    items.push(kv("net", string(net)));
                }
                if !has_uuid {
                    let num = c.arg(0).unwrap_or_default();
                    items.push(kv("uuid", string(&pcbc_model::uid(&fp.uuid, &format!("pad:{num}:{pad_i}")))));
                }
                pad_i += 1;
                out.push(list(items));
            }
            _ => out.push(c.clone()),
        }
    }
    Ok(list(out))
}

/// A property the board adds to a library footprint: hidden, on F.Fab, at the footprint's origin.
fn hidden_property(name: &str, value: &str) -> Sexp {
    list(vec![
        atom("property"),
        string(name),
        string(value),
        list(vec![atom("at"), atom("0"), atom("0")]),
        kv("layer", string("F.Fab")),
        kv("hide", atom("yes")),
        list(vec![
            atom("effects"),
            list(vec![atom("font"), list(vec![atom("size"), atom("1"), atom("1")]), kv("thickness", atom("0.15"))]),
        ]),
    ])
}

/// A library item with its own uuid made this footprint's: KiCad's KIIDs are one per board item, so a library uuid
/// copied into two instances would be one id for two items (refutation round 4: node's SW_BOOT and SW_RST shared
/// their Reference's). The new id is named from the footprint's uuid and the item's place in the library text.
fn own_uuid(c: &Sexp, footprint_uuid: &str, j: usize) -> Sexp {
    if !c.items().iter().any(|x| x.head() == Some("uuid")) {
        return c.clone();
    }
    let head = c.head().unwrap_or_default();
    let id = pcbc_model::uid(footprint_uuid, &format!("{head}:{j}"));
    list(c.items().iter().map(|x| if x.head() == Some("uuid") { kv("uuid", string(&id)) } else { x.clone() }).collect())
}

/// A cut drawing's pieces, each an `fp_line` on F.SilkS with a uuid named from the footprint, the drawing and the piece.
fn cut_lines(cut: &SilkCut, footprint_uuid: &str) -> Vec<Sexp> {
    cut.pieces
        .iter()
        .enumerate()
        .map(|(n, (a, b))| {
            list(vec![
                atom("fp_line"),
                list(vec![atom("start"), atom(&self::n(a.0)), atom(&self::n(a.1))]),
                list(vec![atom("end"), atom(&self::n(b.0)), atom(&self::n(b.1))]),
                list(vec![atom("stroke"), kv("width", atom(&self::n(cut.width))), kv("type", atom("solid"))]),
                kv("layer", string("F.SilkS")),
                kv("uuid", string(&cut_uuid(footprint_uuid, cut.index, n))),
            ])
        })
        .collect()
}

fn cut_uuid(footprint_uuid: &str, index: u32, piece: usize) -> String {
    pcbc_model::uid(footprint_uuid, &format!("silk_cut:{index}:{piece}"))
}

/// A library `F.SilkS` drawing (the writer counts them for `omit`).
fn is_silk_drawing(c: &Sexp) -> bool {
    c.head().is_some_and(|h| crate::silk::DRAWINGS.contains(&h)) && c.child("layer").and_then(|l| l.arg(0)) == Some("F.SilkS")
}

/// The Reference field as the board prints it: the library property's own children kept (its uuid, its unlock), its
/// position the board's (in the footprint's frame, its angle the board's), on F.SilkS, centred, at the board's height
/// and stroke, hidden or not.
fn reference_property(fp: &BoardFootprint, items: &[Sexp]) -> Sexp {
    let r = &fp.ref_text;
    let turn = Turn::of_degrees(i64::from(fp.angle)).unwrap_or(Turn::R0);
    let local = turn.inverse().apply((r.at.0 - fp.at.0, r.at.1 - fp.at.1));
    let mut at = vec![atom("at"), atom(&n(local.0)), atom(&n(local.1))];
    if r.angle != 0 {
        at.push(atom(&r.angle.to_string()));
    }
    let mut out: Vec<Sexp> = items.iter().take(3).cloned().collect();
    out.push(list(at));
    out.push(kv("layer", string("F.SilkS")));
    if r.hide {
        out.push(kv("hide", atom("yes")));
    }
    for x in items.iter().skip(3) {
        if !matches!(x.head(), Some("at" | "layer" | "hide" | "effects")) {
            out.push(x.clone());
        }
    }
    out.push(list(vec![
        atom("effects"),
        list(vec![
            atom("font"),
            list(vec![atom("size"), atom(&n(r.size)), atom(&n(r.size))]),
            kv("thickness", atom(&n(r.thickness))),
        ]),
    ]));
    list(out)
}

fn filled(head: &str, geometry: Vec<Sexp>, layer: &str, uuid: &str) -> Sexp {
    let mut items = vec![atom(head)];
    items.extend(geometry);
    items.push(list(vec![atom("stroke"), kv("width", atom("0")), kv("type", atom("solid"))]));
    items.push(kv("fill", atom("yes")));
    items.push(kv("layer", string(layer)));
    items.push(kv("uuid", string(uuid)));
    list(items)
}

fn gr_circle(c: &BoardCircle) -> Sexp {
    filled(
        "gr_circle",
        vec![
            list(vec![atom("center"), atom(&n(c.center.0)), atom(&n(c.center.1))]),
            list(vec![atom("end"), atom(&n(c.center.0 + c.radius)), atom(&n(c.center.1))]),
        ],
        &c.layer,
        &c.uuid,
    )
}

fn gr_poly(p: &BoardPoly) -> Sexp {
    let pts = std::iter::once(atom("pts")).chain(p.pts.iter().map(|q| list(vec![atom("xy"), atom(&n(q.0)), atom(&n(q.1))]))).collect();
    filled("gr_poly", vec![list(pts)], &p.layer, &p.uuid)
}

fn rule_area(a: &BoardRuleArea) -> Sexp {
    let word = |w: KeepoutWord| list(vec![atom(w.word()), atom(if a.no.contains(&w) { "not_allowed" } else { "allowed" })]);
    let mut layers = vec![atom("layers")];
    layers.extend(a.layers.iter().map(|l| string(l)));
    list(vec![
        atom("zone"),
        kv("net", atom("0")),
        kv("net_name", string("")),
        list(layers),
        kv("uuid", string(&a.uuid)),
        kv("name", string(&a.name)),
        list(vec![atom("hatch"), atom("edge"), atom("0.5")]),
        list(vec![atom("connect_pads"), kv("clearance", atom("0"))]),
        kv("min_thickness", atom("0.25")),
        kv("filled_areas_thickness", atom("no")),
        list(vec![
            atom("keepout"),
            word(KeepoutWord::Tracks),
            word(KeepoutWord::Vias),
            word(KeepoutWord::Pads),
            word(KeepoutWord::Copperpour),
            word(KeepoutWord::Footprints),
        ]),
        list(vec![atom("placement"), kv("enabled", atom("no")), kv("sheetname", string(""))]),
        list(vec![atom("fill"), kv("thermal_gap", atom("0.5")), kv("thermal_bridge_width", atom("0.5"))]),
        list(vec![
            atom("polygon"),
            list(
                std::iter::once(atom("pts"))
                    .chain(a.pts.iter().map(|p| list(vec![atom("xy"), atom(&n(p.0)), atom(&n(p.1))])))
                    .collect(),
            ),
        ]),
    ])
}

fn edge_rect(r: &BoardRect) -> Sexp {
    list(vec![
        atom("gr_rect"),
        list(vec![atom("start"), atom(&n(r.start.0)), atom(&n(r.start.1))]),
        list(vec![atom("end"), atom(&n(r.end.0)), atom(&n(r.end.1))]),
        list(vec![atom("stroke"), kv("width", atom(&n(r.width))), kv("type", atom("default"))]),
        kv("fill", atom("no")),
        kv("layer", string(&r.layer)),
        kv("uuid", string(&r.uuid)),
    ])
}

fn xy(head: &str, p: (Nm, Nm)) -> Sexp {
    list(vec![atom(head), atom(&n(p.0)), atom(&n(p.1))])
}

fn locked(out: &mut Vec<Sexp>, on: bool) {
    if on {
        out.push(kv("locked", atom("yes")));
    }
}

/// `(segment (start) (end) (width) (layer) [(locked yes)] (net "NAME") (uuid))`.
fn segment(t: &BoardSegment) -> Sexp {
    // KiCad's own order (`kicad-cli pcb upgrade`, 10.0.6): the lock before the layer.
    let mut out = vec![atom("segment"), xy("start", t.start), xy("end", t.end), kv("width", atom(&n(t.width)))];
    locked(&mut out, t.locked);
    out.push(kv("layer", string(&t.layer)));
    out.push(kv("net", string(&t.net)));
    out.push(kv("uuid", string(&t.uuid)));
    list(out)
}

/// `(via (at) (size) (drill) (layers a b) [(locked yes)] (net "NAME") (uuid))`.
fn via(v: &BoardVia) -> Sexp {
    let mut out = vec![
        atom("via"),
        xy("at", v.at),
        kv("size", atom(&n(v.size))),
        kv("drill", atom(&n(v.drill))),
        list(vec![atom("layers"), string(&v.layers.0), string(&v.layers.1)]),
    ];
    locked(&mut out, v.locked);
    out.push(kv("net", string(&v.net)));
    out.push(kv("uuid", string(&v.uuid)));
    list(out)
}

/// A pour, solid to its net's pads (docs/rust-architecture.md §24.8 question 2), filled by KiCad (`--refill-zones`), in
/// KiCad's own field order (`kicad-cli pcb upgrade`, 10.0.6).
fn zone(z: &BoardZone) -> Sexp {
    list(vec![
        atom("zone"),
        kv("net", string(&z.net)),
        kv("layer", string(&z.layer)),
        kv("uuid", string(&z.uuid)),
        kv("name", string(&z.name)),
        list(vec![atom("hatch"), atom("edge"), atom("0.5")]),
        list(vec![atom("connect_pads"), atom("yes"), kv("clearance", atom(&n(z.clearance)))]),
        kv("min_thickness", atom(&n(z.min_thickness))),
        // Islands no pad joins are removed (KiCad's mode 0): copper that carries nothing is not left floating. The
        // thermal-relief numbers are left to KiCad: a solid connection uses none.
        list(vec![atom("fill"), kv("island_removal_mode", atom("0"))]),
        list(vec![
            atom("polygon"),
            list(std::iter::once(atom("pts")).chain(z.pts.iter().map(|p| xy("xy", *p))).collect()),
        ]),
    ])
}

/// `(group "name" (uuid) (members "uuid" …))`.
pub fn group(g: &BoardGroup) -> Sexp {
    list(vec![
        atom("group"),
        string(&g.name),
        kv("uuid", string(&g.uuid)),
        list(std::iter::once(atom("members")).chain(g.members.iter().map(|m| string(m))).collect()),
    ])
}

/// The board's primitives in the writer's order: footprints, rule areas, graphics, each kind by uuid.
pub fn sorted(prims: &[BoardPrim]) -> Vec<&BoardPrim> {
    let mut v: Vec<&BoardPrim> = prims.iter().collect();
    v.sort_by(|a, b| a.kind_rank().cmp(&b.kind_rank()).then(a.uuid().cmp(b.uuid())));
    v
}

/// The board text: the header, the nets, then every primitive. `library` gives a footprint's library text by its
/// source.
pub fn board_text(
    header: &BoardHeader,
    nets: &[String],
    prims: &[BoardPrim],
    library: &dyn Fn(&str) -> Option<String>,
) -> Result<String, Unmapped> {
    let mut items = vec![
        atom("kicad_pcb"),
        kv("version", atom(&header.version)),
        kv("generator", string("pcbc")),
        kv("generator_version", string("0.1")),
        list(vec![atom("general"), kv("thickness", atom(&crate::sheet::num(header.thickness_mm)))]),
        kv("paper", string("A4")),
        list(vec![atom("title_block"), kv("title", string(&header.title))]),
    ];
    let mut layers = vec![atom("layers")];
    for c in &header.copper {
        let id = copper_id(c).ok_or_else(|| Unmapped(format!("copper layer {c} has no KiCad id")))?;
        layers.push(list(vec![atom(&id.to_string()), string(c), atom("signal")]));
    }
    for (id, name, kind, alias) in USER_LAYERS {
        let mut l = vec![atom(&id.to_string()), string(name), atom(kind)];
        if let Some(a) = alias {
            l.push(string(a));
        }
        layers.push(list(l));
    }
    items.push(list(layers));
    let mut setup = vec![atom("setup")];
    if !header.stackup.is_empty() {
        let mut st = vec![atom("stackup")];
        for l in &header.stackup {
            let mut x = vec![atom("layer"), string(&l.name), kv("type", string(&l.kind)), kv("thickness", atom(&crate::sheet::num(l.thickness_mm)))];
            if let Some(m) = &l.material {
                x.push(kv("material", string(m)));
            }
            if let Some(e) = l.epsilon_r {
                x.push(kv("epsilon_r", atom(&crate::sheet::num(e))));
            }
            st.push(list(x));
        }
        setup.push(list(st));
    }
    items.push(list(setup.into_iter().chain([
        kv("pad_to_mask_clearance", atom("0")),
        kv("allow_soldermask_bridges_in_footprints", atom("no")),
        list(vec![atom("tenting"), kv("front", atom("yes")), kv("back", atom("yes"))]),
    ]).collect()));
    items.push(list(vec![atom("net"), atom("0"), string("")]));
    for (k, name) in nets.iter().enumerate() {
        items.push(list(vec![atom("net"), atom(&(k + 1).to_string()), string(name)]));
    }
    for p in sorted(prims) {
        items.push(match p {
            BoardPrim::Footprint(fp) => {
                let lib = library(&fp.source).ok_or_else(|| Unmapped(format!("{}: no library text", fp.source)))?;
                footprint_sexp(fp, &lib)?
            }
            BoardPrim::RuleArea(a) => rule_area(a),
            BoardPrim::Rect(r) => edge_rect(r),
            BoardPrim::Circle(c) => gr_circle(c),
            BoardPrim::Poly(p) => gr_poly(p),
            BoardPrim::Segment(t) => segment(t),
            BoardPrim::Via(v) => via(v),
            BoardPrim::Zone(z) => zone(z),
            BoardPrim::Group(g) => group(g),
        });
    }
    Ok(list(items).pretty(0) + "\n")
}

fn pt_nm(node: &Sexp) -> Result<(Nm, Nm), Unmapped> {
    let x = node.items().get(1).and_then(Sexp::number);
    let y = node.items().get(2).and_then(Sexp::number);
    match (x, y) {
        (Some(x), Some(y)) => Ok((nm(x), nm(y))),
        _ => Err(Unmapped(format!("{node}: not two numbers"))),
    }
}

/// A board read back into its header, nets and primitives. `library` maps a library id to (source, library text):
/// a footprint is read back only when its body is exactly its library's placed (`footprint_sexp`).
#[allow(clippy::type_complexity)]
pub fn decompile(
    text: &str,
    library: &dyn Fn(&str) -> Option<(String, String)>,
) -> Result<(BoardHeader, Vec<String>, Vec<BoardPrim>), Unmapped> {
    let b = parse(text).map_err(|e| Unmapped(format!("not an S-expression: {e}")))?;
    if b.head() != Some("kicad_pcb") {
        return Err(Unmapped("not a kicad_pcb".into()));
    }
    let mut header = BoardHeader { version: String::new(), title: String::new(), copper: Vec::new(), thickness_mm: 0.0, stackup: Vec::new() };
    let mut nets = Vec::new();
    let mut prims = Vec::new();
    for c in b.items().iter().skip(1) {
        match c.head().unwrap_or_default() {
            "version" => header.version = c.arg(0).unwrap_or_default().to_string(),
            "generator" | "generator_version" | "paper" => {}
            "setup" => {
                for l in c.child("stackup").map(|x| x.children("layer").collect::<Vec<_>>()).unwrap_or_default() {
                    let num = |h: &str| l.child(h).and_then(|x| x.items().get(1)).and_then(Sexp::number);
                    header.stackup.push(pcbc_model::layout::StackLayer {
                        name: l.arg(0).unwrap_or_default().to_string(),
                        kind: l.child("type").and_then(|x| x.arg(0)).unwrap_or_default().to_string(),
                        thickness_mm: num("thickness").unwrap_or(0.0),
                        material: l.child("material").and_then(|x| x.arg(0)).map(str::to_string),
                        epsilon_r: num("epsilon_r"),
                    });
                }
            }
            "general" => {
                header.thickness_mm = c.child("thickness").and_then(|t| t.items().get(1)).and_then(Sexp::number).unwrap_or(0.0)
            }
            "title_block" => header.title = c.child("title").and_then(|t| t.arg(0)).unwrap_or_default().to_string(),
            "layers" => {
                for l in c.items().iter().skip(1) {
                    let name = l.items().get(1).and_then(Sexp::text).unwrap_or_default();
                    if name.ends_with(".Cu") {
                        header.copper.push(name.to_string());
                    }
                }
            }
            "net" => {
                let name = c.arg(1).unwrap_or_default();
                if !name.is_empty() {
                    nets.push(name.to_string());
                }
            }
            "footprint" => {
                let lib_id = c.arg(0).unwrap_or_default().to_string();
                let (source, lib) =
                    library(&lib_id).ok_or_else(|| Unmapped(format!("footprint {lib_id}: no library footprint")))?;
                let at = c.child("at").ok_or_else(|| Unmapped(format!("footprint {lib_id}: no (at)")))?;
                let prop = |name: &str| {
                    c.children("property").find(|p| p.arg(0) == Some(name)).and_then(|p| p.arg(1)).unwrap_or_default().to_string()
                };
                let mut fp_nets = Vec::new();
                for p in c.children("pad") {
                    if let Some(net) = p.child("net").and_then(|x| x.arg(0)) {
                        let num = p.arg(0).unwrap_or_default().to_string();
                        // Pads sharing a number are one pin: its net once.
                        if !fp_nets.iter().any(|(k, _): &(String, String)| *k == num) {
                            fp_nets.push((num, net.to_string()));
                        }
                    }
                }
                let lib_tree = parse(&lib).map_err(|e| Unmapped(format!("{source}: {e}")))?;
                let pos = pt_nm(at)?;
                let angle = at.items().get(3).and_then(Sexp::number).unwrap_or(0.0).round() as u32;
                let ref_text = match c.children("property").find(|p| p.arg(0) == Some("Reference")) {
                    Some(p) => {
                        let rat = p.child("at").ok_or_else(|| Unmapped(format!("footprint {lib_id}: a Reference with no (at)")))?;
                        let local = pt_nm(rat)?;
                        let turn = Turn::of_degrees(i64::from(angle)).unwrap_or(Turn::R0);
                        let off = turn.apply(local);
                        let font = p.child("effects").and_then(|e| e.child("font"));
                        RefText {
                            at: (pos.0 + off.0, pos.1 + off.1),
                            angle: rat.items().get(3).and_then(Sexp::number).unwrap_or(0.0).round() as u32,
                            size: nm(font.and_then(|f| f.child("size")).and_then(|s| s.items().get(1)).and_then(Sexp::number).unwrap_or(0.0)),
                            thickness: nm(font.and_then(|f| f.child("thickness")).and_then(|s| s.items().get(1)).and_then(Sexp::number).unwrap_or(0.0)),
                            hide: p.child("hide").and_then(|h| h.arg(0)) == Some("yes"),
                        }
                    }
                    None => return Err(Unmapped(format!("footprint {lib_id}: no Reference field"))),
                };
                let mut omit = Vec::new();
                let mut k = 0u32;
                let fp_uuid = c.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string();
                let mut cut = Vec::new();
                let uuid_of = |x: &Sexp| x.child("uuid").and_then(|u| u.arg(0)).map(str::to_string);
                for (j, d) in lib_tree.items().iter().skip(2).enumerate() {
                    if is_silk_drawing(d) {
                        let d = own_uuid(d, &fp_uuid, j);
                        if !c.items().contains(&d) {
                            // Printed as pieces (each named from the drawing and its place), else left out.
                            let mut pieces = Vec::new();
                            let mut width = 0;
                            while let Some(x) = c.items().iter().find(|x| {
                                x.head() == Some("fp_line") && uuid_of(x) == Some(cut_uuid(&fp_uuid, k, pieces.len()))
                            }) {
                                let (Some(a), Some(b)) = (x.child("start"), x.child("end")) else { break };
                                width = nm(x.child("stroke").and_then(|s| s.child("width")).and_then(|w| w.items().get(1)).and_then(Sexp::number).unwrap_or(0.0));
                                pieces.push((pt_nm(a)?, pt_nm(b)?));
                            }
                            if pieces.is_empty() {
                                omit.push(k);
                            } else {
                                cut.push(SilkCut { index: k, width, pieces });
                            }
                        }
                        k += 1;
                    }
                }
                let fp = BoardFootprint {
                    lib_id: lib_id.clone(),
                    source,
                    reference: prop("Reference"),
                    value: prop("Value"),
                    // A BOM field is the board's when it is written as the board writes one (a library property of
                    // that name is the library's).
                    fields: pcbc_model::part::BOM_FIELDS
                        .iter()
                        .filter_map(|name| {
                            c.children("property")
                                .filter_map(|p| p.arg(1).map(|v| (p, v)))
                                .find(|(p, v)| p.arg(0) == Some(name) && **p == hidden_property(name, v))
                                .map(|(_, v)| (name.to_string(), v.to_string()))
                        })
                        .collect(),
                    at: pos,
                    angle,
                    locked: c.child("locked").and_then(|l| l.arg(0)) == Some("yes"),
                    uuid: c.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string(),
                    path: c.child("path").and_then(|u| u.arg(0)).unwrap_or_default().to_string(),
                    nets: fp_nets,
                    ref_text,
                    omit,
                    cut,
                };
                let want = footprint_sexp(&fp, &lib)?;
                if &want != c {
                    return Err(Unmapped(format!(
                        "footprint {} ({lib_id}): its body is not its library footprint placed",
                        fp.reference
                    )));
                }
                prims.push(BoardPrim::Footprint(fp));
            }
            "zone" if c.child("keepout").is_none() => {
                let get = |h: &str| c.child(h).ok_or_else(|| Unmapped(format!("zone: no ({h})")));
                let num = |h: &str| -> Result<Nm, Unmapped> {
                    Ok(nm(get(h)?.items().get(1).and_then(Sexp::number).ok_or_else(|| Unmapped(format!("zone: ({h}) is no number")))?))
                };
                let z = BoardZone {
                    net: get("net")?.arg(0).unwrap_or_default().to_string(),
                    layer: get("layer")?.arg(0).unwrap_or_default().to_string(),
                    name: get("name")?.arg(0).unwrap_or_default().to_string(),
                    clearance: nm(get("connect_pads")?.child("clearance").and_then(|x| x.items().get(1)).and_then(Sexp::number).unwrap_or(0.0)),
                    min_thickness: num("min_thickness")?,
                    pts: get("polygon")?.child("pts").map(|p| p.children("xy").map(pt_nm).collect::<Result<Vec<_>, _>>()).transpose()?.unwrap_or_default(),
                    uuid: get("uuid")?.arg(0).unwrap_or_default().to_string(),
                };
                if zone(&z) != *c {
                    return Err(Unmapped(format!("zone {}: a field pcbc does not carry", z.name)));
                }
                prims.push(BoardPrim::Zone(z));
            }
            "segment" => {
                let get = |h: &str| c.child(h).ok_or_else(|| Unmapped(format!("segment: no ({h})")));
                let t = BoardSegment {
                    start: pt_nm(get("start")?)?,
                    end: pt_nm(get("end")?)?,
                    width: nm(get("width")?.items().get(1).and_then(Sexp::number).unwrap_or(0.0)),
                    layer: get("layer")?.arg(0).unwrap_or_default().to_string(),
                    locked: c.child("locked").and_then(|l| l.arg(0)) == Some("yes"),
                    net: get("net")?.arg(0).unwrap_or_default().to_string(),
                    uuid: get("uuid")?.arg(0).unwrap_or_default().to_string(),
                };
                if segment(&t) != *c {
                    return Err(Unmapped("segment: a field pcbc does not carry".into()));
                }
                prims.push(BoardPrim::Segment(t));
            }
            "via" => {
                let get = |h: &str| c.child(h).ok_or_else(|| Unmapped(format!("via: no ({h})")));
                let layers = get("layers")?;
                let v = BoardVia {
                    at: pt_nm(get("at")?)?,
                    size: nm(get("size")?.items().get(1).and_then(Sexp::number).unwrap_or(0.0)),
                    drill: nm(get("drill")?.items().get(1).and_then(Sexp::number).unwrap_or(0.0)),
                    layers: (layers.arg(0).unwrap_or_default().to_string(), layers.arg(1).unwrap_or_default().to_string()),
                    locked: c.child("locked").and_then(|l| l.arg(0)) == Some("yes"),
                    net: get("net")?.arg(0).unwrap_or_default().to_string(),
                    uuid: get("uuid")?.arg(0).unwrap_or_default().to_string(),
                };
                if via(&v) != *c {
                    return Err(Unmapped("via: a field pcbc does not carry".into()));
                }
                prims.push(BoardPrim::Via(v));
            }
            "group" => {
                let g = BoardGroup {
                    name: c.arg(0).unwrap_or_default().to_string(),
                    uuid: c.child("uuid").and_then(|u| u.arg(0)).unwrap_or_default().to_string(),
                    members: c.child("members").map(|m| m.items().iter().skip(1).filter_map(Sexp::text).map(str::to_string).collect()).unwrap_or_default(),
                };
                if group(&g) != *c {
                    return Err(Unmapped(format!("group {}: a field pcbc does not carry", g.name)));
                }
                prims.push(BoardPrim::Group(g));
            }
            "zone" => {
                let ko = c.child("keepout").ok_or_else(|| Unmapped("a zone that is no rule area".into()))?;
                let no: Vec<KeepoutWord> = KeepoutWord::ALL
                    .into_iter()
                    .filter(|w| ko.child(w.word()).and_then(|x| x.arg(0)) == Some("not_allowed"))
                    .collect();
                let pts = c
                    .child("polygon")
                    .and_then(|p| p.child("pts"))
                    .map(|p| p.children("xy").map(pt_nm).collect::<Result<Vec<_>, _>>())
                    .transpose()?
                    .unwrap_or_default();
                let a = BoardRuleArea {
                    name: c.child("name").and_then(|x| x.arg(0)).unwrap_or_default().to_string(),
                    layers: c.child("layers").map(|l| l.items().iter().skip(1).filter_map(Sexp::text).map(str::to_string).collect()).unwrap_or_default(),
                    no,
                    pts,
                    uuid: c.child("uuid").and_then(|x| x.arg(0)).unwrap_or_default().to_string(),
                };
                if rule_area(&a) != *c {
                    return Err(Unmapped(format!("rule area {}: a field pcbc does not carry", a.name)));
                }
                prims.push(BoardPrim::RuleArea(a));
            }
            "gr_rect" => {
                let get = |h: &str| c.child(h).ok_or_else(|| Unmapped(format!("gr_rect: no ({h})")));
                let r = BoardRect {
                    start: pt_nm(get("start")?)?,
                    end: pt_nm(get("end")?)?,
                    width: nm(get("stroke")?.child("width").and_then(|w| w.items().get(1)).and_then(Sexp::number).unwrap_or(0.0)),
                    layer: get("layer")?.arg(0).unwrap_or_default().to_string(),
                    uuid: get("uuid")?.arg(0).unwrap_or_default().to_string(),
                };
                if edge_rect(&r) != *c {
                    return Err(Unmapped("gr_rect: a field pcbc does not carry".into()));
                }
                prims.push(BoardPrim::Rect(r));
            }
            "gr_circle" => {
                let get = |h: &str| c.child(h).ok_or_else(|| Unmapped(format!("gr_circle: no ({h})")));
                let center = pt_nm(get("center")?)?;
                let end = pt_nm(get("end")?)?;
                let g = BoardCircle {
                    center,
                    radius: end.0 - center.0,
                    layer: get("layer")?.arg(0).unwrap_or_default().to_string(),
                    uuid: get("uuid")?.arg(0).unwrap_or_default().to_string(),
                };
                if gr_circle(&g) != *c {
                    return Err(Unmapped("gr_circle: a field pcbc does not carry".into()));
                }
                prims.push(BoardPrim::Circle(g));
            }
            "gr_poly" => {
                let get = |h: &str| c.child(h).ok_or_else(|| Unmapped(format!("gr_poly: no ({h})")));
                let g = BoardPoly {
                    pts: get("pts")?.children("xy").map(pt_nm).collect::<Result<Vec<_>, _>>()?,
                    layer: get("layer")?.arg(0).unwrap_or_default().to_string(),
                    uuid: get("uuid")?.arg(0).unwrap_or_default().to_string(),
                };
                if gr_poly(&g) != *c {
                    return Err(Unmapped("gr_poly: a field pcbc does not carry".into()));
                }
                prims.push(BoardPrim::Poly(g));
            }
            other => return Err(Unmapped(format!("({other} …) is no primitive pcbc writes on a board"))),
        }
    }
    let mut ordered: Vec<BoardPrim> = sorted(&prims).into_iter().cloned().collect();
    ordered.dedup();
    Ok((header, nets, ordered))
}

fn pt_text(p: (Nm, Nm)) -> String {
    format!("({}, {})", n(p.0), n(p.1))
}

fn q(s: &str) -> String {
    Sexp::Str(s.to_string()).to_string()
}

/// One primitive as a gen line, every field explicit.
pub fn prim_line(p: &BoardPrim) -> String {
    match p {
        BoardPrim::Footprint(f) => format!(
            "Footprint({}, source={}, reference={}, value={}, fields=[{}], at={}, angle={}, locked={}, uuid={}, path={}, nets=[{}], ref_at={}, ref_angle={}, ref_size={}, ref_thickness={}, ref_hide={}, omit=[{}], cut=[{}])",
            q(&f.lib_id),
            q(&f.source),
            q(&f.reference),
            q(&f.value),
            f.fields.iter().map(|(k, v)| format!("({}, {})", q(k), q(v))).collect::<Vec<_>>().join(", "),
            pt_text(f.at),
            f.angle,
            if f.locked { "True" } else { "False" },
            q(&f.uuid),
            q(&f.path),
            f.nets.iter().map(|(p, n)| format!("({}, {})", q(p), q(n))).collect::<Vec<_>>().join(", "),
            pt_text(f.ref_text.at),
            f.ref_text.angle,
            n(f.ref_text.size),
            n(f.ref_text.thickness),
            if f.ref_text.hide { "True" } else { "False" },
            f.omit.iter().map(u32::to_string).collect::<Vec<_>>().join(", "),
            f.cut
                .iter()
                .map(|c| format!(
                    "({}, {}, [{}])",
                    c.index,
                    n(c.width),
                    c.pieces.iter().map(|(a, b)| format!("({}, {})", pt_text(*a), pt_text(*b))).collect::<Vec<_>>().join(", ")
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        BoardPrim::RuleArea(a) => format!(
            "RuleArea({}, layers=[{}], no=[{}], pts=[{}], uuid={})",
            q(&a.name),
            a.layers.iter().map(|l| q(l)).collect::<Vec<_>>().join(", "),
            a.no.iter().map(|w| q(w.word())).collect::<Vec<_>>().join(", "),
            a.pts.iter().map(|p| pt_text(*p)).collect::<Vec<_>>().join(", "),
            q(&a.uuid)
        ),
        BoardPrim::Circle(c) => format!(
            "GrCircle(center={}, radius={}, layer={}, uuid={})",
            pt_text(c.center),
            n(c.radius),
            q(&c.layer),
            q(&c.uuid)
        ),
        BoardPrim::Poly(p) => format!(
            "GrPoly(pts=[{}], layer={}, uuid={})",
            p.pts.iter().map(|x| pt_text(*x)).collect::<Vec<_>>().join(", "),
            q(&p.layer),
            q(&p.uuid)
        ),
        BoardPrim::Rect(r) => format!(
            "EdgeRect(start={}, end={}, width={}, layer={}, uuid={})",
            pt_text(r.start),
            pt_text(r.end),
            n(r.width),
            q(&r.layer),
            q(&r.uuid)
        ),
        BoardPrim::Segment(t) => format!(
            "Segment(start={}, end={}, width={}, layer={}, locked={}, net={}, uuid={})",
            pt_text(t.start),
            pt_text(t.end),
            n(t.width),
            q(&t.layer),
            if t.locked { "True" } else { "False" },
            q(&t.net),
            q(&t.uuid)
        ),
        BoardPrim::Via(v) => format!(
            "Via(at={}, size={}, drill={}, layers=[{}, {}], locked={}, net={}, uuid={})",
            pt_text(v.at),
            n(v.size),
            n(v.drill),
            q(&v.layers.0),
            q(&v.layers.1),
            if v.locked { "True" } else { "False" },
            q(&v.net),
            q(&v.uuid)
        ),
        BoardPrim::Zone(z) => format!(
            "Zone({}, layer={}, name={}, clearance={}, min_thickness={}, pts=[{}], uuid={})",
            q(&z.net),
            q(&z.layer),
            q(&z.name),
            n(z.clearance),
            n(z.min_thickness),
            z.pts.iter().map(|p| pt_text(*p)).collect::<Vec<_>>().join(", "),
            q(&z.uuid)
        ),
        BoardPrim::Group(g) => format!(
            "Group({}, members=[{}], uuid={})",
            q(&g.name),
            g.members.iter().map(|m| q(m)).collect::<Vec<_>>().join(", "),
            q(&g.uuid)
        ),
    }
}

/// The names a board primitive line may start with.
pub const PRIM_NAMES: &[&str] = &["Footprint", "RuleArea", "EdgeRect", "GrCircle", "GrPoly", "Segment", "Via", "Zone", "Group"];

fn pt_of(v: V, what: &str) -> Result<(Nm, Nm), Unmapped> {
    let (x, y) = as_pt(v, what)?;
    Ok((nm(x), nm(y)))
}

fn seq(v: V, what: &str) -> Result<Vec<V>, Unmapped> {
    match v {
        V::Seq(items) => Ok(items),
        _ => Err(Unmapped(format!("{what} is not a list"))),
    }
}

fn take(a: &mut Args, k: &str, i: Option<usize>) -> Result<V, Unmapped> {
    a.take(k, i)
}

/// A gen line written by `prim_line`, read back.
pub fn parse_prim_line(line: &str) -> Result<BoardPrim, Unmapped> {
    let mut p = P { s: line.trim().as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err("text after the primitive"));
    }
    let V::Call(name, _, _) = &v else { return Err(Unmapped("a gen primitive line is one call".into())) };
    let name = name.clone();
    let mut a = args(v, &name)?;
    let out = match name.as_str() {
        "Footprint" => {
            let pairs = |v: V, what: &str, first: &str, second: &str| -> Result<Vec<(String, String)>, Unmapped> {
                seq(v, what)?
                    .into_iter()
                    .map(|x| match x {
                        V::Seq(pair) if pair.len() == 2 => {
                            let mut it = pair.into_iter();
                            Ok((
                                as_str(it.next().unwrap_or(V::Bool(false)), first)?,
                                as_str(it.next().unwrap_or(V::Bool(false)), second)?,
                            ))
                        }
                        _ => Err(Unmapped(format!("a {what} entry is ({first}, {second})"))),
                    })
                    .collect()
            };
            let fields = pairs(take(&mut a, "fields", None)?, "fields", "name", "value")?;
            let nets = pairs(take(&mut a, "nets", None)?, "nets", "pad", "net")?;
            BoardPrim::Footprint(BoardFootprint {
                lib_id: as_str(take(&mut a, "lib_id", Some(0))?, "lib_id")?,
                source: as_str(take(&mut a, "source", None)?, "source")?,
                reference: as_str(take(&mut a, "reference", None)?, "reference")?,
                value: as_str(take(&mut a, "value", None)?, "value")?,
                fields,
                at: pt_of(take(&mut a, "at", None)?, "at")?,
                angle: as_num(take(&mut a, "angle", None)?, "angle")? as u32,
                locked: as_bool(take(&mut a, "locked", None)?, "locked")?,
                uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
                path: as_str(take(&mut a, "path", None)?, "path")?,
                nets,
                ref_text: RefText {
                    at: pt_of(take(&mut a, "ref_at", None)?, "ref_at")?,
                    angle: as_num(take(&mut a, "ref_angle", None)?, "ref_angle")? as u32,
                    size: nm(as_num(take(&mut a, "ref_size", None)?, "ref_size")?),
                    thickness: nm(as_num(take(&mut a, "ref_thickness", None)?, "ref_thickness")?),
                    hide: as_bool(take(&mut a, "ref_hide", None)?, "ref_hide")?,
                },
                omit: seq(take(&mut a, "omit", None)?, "omit")?
                    .into_iter()
                    .map(|x| as_num(x, "omit").map(|v| v as u32))
                    .collect::<Result<Vec<_>, _>>()?,
                cut: seq(take(&mut a, "cut", None)?, "cut")?
                    .into_iter()
                    .map(|x| {
                        let mut it = seq(x, "a cut")?.into_iter();
                        let (Some(k), Some(w), Some(ps), None) = (it.next(), it.next(), it.next(), it.next()) else {
                            return Err(Unmapped("a cut is (index, width, [(start, end), ...])".into()));
                        };
                        let pieces = seq(ps, "a cut's pieces")?
                            .into_iter()
                            .map(|p| {
                                let mut e = seq(p, "a piece")?.into_iter();
                                match (e.next(), e.next(), e.next()) {
                                    (Some(a), Some(b), None) => Ok((pt_of(a, "a piece's start")?, pt_of(b, "a piece's end")?)),
                                    _ => Err(Unmapped("a piece is (start, end)".into())),
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(SilkCut { index: as_num(k, "a cut's index")? as u32, width: nm(as_num(w, "a cut's width")?), pieces })
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            })
        }
        "RuleArea" => BoardPrim::RuleArea(BoardRuleArea {
            name: as_str(take(&mut a, "name", Some(0))?, "name")?,
            layers: as_words(take(&mut a, "layers", None)?, "layers")?,
            no: as_words(take(&mut a, "no", None)?, "no")?
                .iter()
                .map(|w| KeepoutWord::parse(w).ok_or_else(|| Unmapped(format!("no: {w:?} is no rule-area word"))))
                .collect::<Result<Vec<_>, _>>()?,
            pts: seq(take(&mut a, "pts", None)?, "pts")?.into_iter().map(|x| pt_of(x, "pts")).collect::<Result<Vec<_>, _>>()?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        "GrCircle" => BoardPrim::Circle(BoardCircle {
            center: pt_of(take(&mut a, "center", None)?, "center")?,
            radius: nm(as_num(take(&mut a, "radius", None)?, "radius")?),
            layer: as_str(take(&mut a, "layer", None)?, "layer")?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        "GrPoly" => BoardPrim::Poly(BoardPoly {
            pts: seq(take(&mut a, "pts", None)?, "pts")?.into_iter().map(|x| pt_of(x, "pts")).collect::<Result<Vec<_>, _>>()?,
            layer: as_str(take(&mut a, "layer", None)?, "layer")?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        "EdgeRect" => BoardPrim::Rect(BoardRect {
            start: pt_of(take(&mut a, "start", None)?, "start")?,
            end: pt_of(take(&mut a, "end", None)?, "end")?,
            width: nm(as_num(take(&mut a, "width", None)?, "width")?),
            layer: as_str(take(&mut a, "layer", None)?, "layer")?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        "Segment" => BoardPrim::Segment(BoardSegment {
            start: pt_of(take(&mut a, "start", None)?, "start")?,
            end: pt_of(take(&mut a, "end", None)?, "end")?,
            width: nm(as_num(take(&mut a, "width", None)?, "width")?),
            layer: as_str(take(&mut a, "layer", None)?, "layer")?,
            locked: as_bool(take(&mut a, "locked", None)?, "locked")?,
            net: as_str(take(&mut a, "net", None)?, "net")?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        "Via" => {
            let layers = as_words(take(&mut a, "layers", None)?, "layers")?;
            let [l0, l1] = <[String; 2]>::try_from(layers).map_err(|_| Unmapped("a via's layers are two".into()))?;
            BoardPrim::Via(BoardVia {
                at: pt_of(take(&mut a, "at", None)?, "at")?,
                size: nm(as_num(take(&mut a, "size", None)?, "size")?),
                drill: nm(as_num(take(&mut a, "drill", None)?, "drill")?),
                layers: (l0, l1),
                locked: as_bool(take(&mut a, "locked", None)?, "locked")?,
                net: as_str(take(&mut a, "net", None)?, "net")?,
                uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
            })
        }
        "Zone" => BoardPrim::Zone(BoardZone {
            net: as_str(take(&mut a, "net", Some(0))?, "net")?,
            layer: as_str(take(&mut a, "layer", None)?, "layer")?,
            name: as_str(take(&mut a, "name", None)?, "name")?,
            clearance: nm(as_num(take(&mut a, "clearance", None)?, "clearance")?),
            min_thickness: nm(as_num(take(&mut a, "min_thickness", None)?, "min_thickness")?),
            pts: seq(take(&mut a, "pts", None)?, "pts")?.into_iter().map(|x| pt_of(x, "pts")).collect::<Result<Vec<_>, _>>()?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        "Group" => BoardPrim::Group(BoardGroup {
            name: as_str(take(&mut a, "name", Some(0))?, "name")?,
            members: as_words(take(&mut a, "members", None)?, "members")?,
            uuid: as_str(take(&mut a, "uuid", None)?, "uuid")?,
        }),
        other => return Err(Unmapped(format!("{other}() is no board primitive"))),
    };
    a.done()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = r#"(footprint "R_0402" (version 20260206) (generator "kicad-footprint-generator") (layer "F.Cu")
        (property "Reference" "REF**" (at 0 -1.17 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
        (property "Value" "R_0402" (at 0 1.17 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
        (attr smd)
        (fp_line (start -0.153641 -0.38) (end 0.153641 -0.38) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
        (fp_line (start -0.153641 0.38) (end 0.153641 0.38) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
        (fp_rect (start -0.93 -0.47) (end 0.93 0.47) (stroke (width 0.05) (type solid)) (fill no) (layer "F.CrtYd"))
        (fp_text user "${REFERENCE}" (at 0 0 0) (layer "F.Fab") (effects (font (size 0.26 0.26) (thickness 0.04))))
        (pad "1" smd roundrect (at -0.51 0) (size 0.54 0.64) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25))
        (pad "2" smd roundrect (at 0.51 0 90) (size 0.54 0.64) (layers "F.Cu" "F.Mask" "F.Paste") (roundrect_rratio 0.25)))"#;

    fn sample() -> Vec<BoardPrim> {
        vec![
            BoardPrim::Footprint(BoardFootprint {
                lib_id: "pcbc:R_0402".into(),
                source: "@pcbc//footprints/R_0402.kicad_mod".into(),
                reference: "R1".into(),
                value: "1k".into(),
                fields: vec![("MPN".into(), "0402WGF1001TCE".into()), ("LCSC".into(), "C21190".into())],
                at: (8_950_000, 12_500_000),
                angle: 90,
                locked: true,
                uuid: "u-r1".into(),
                path: "/s-r1".into(),
                nets: vec![("1".into(), "VCC".into()), ("2".into(), "LED \"x\"".into())],
                ref_text: RefText { at: (8_950_000, 11_000_000), angle: 0, size: 1_000_000, thickness: 166_667, hide: false },
                omit: vec![1],
                cut: vec![SilkCut { index: 0, width: 150_000, pieces: vec![((-153_641, -380_000), (-50_000, -380_000)), ((60_000, -380_000), (153_641, -380_000))] }],
            }),
            BoardPrim::RuleArea(BoardRuleArea {
                name: "ANTENNA".into(),
                layers: vec!["F.Cu".into(), "B.Cu".into()],
                no: vec![KeepoutWord::Tracks, KeepoutWord::Footprints],
                pts: vec![(0, 0), (4_000_000, 0), (4_000_000, 15_000_000), (0, 15_000_000)],
                uuid: "u-k".into(),
            }),
            BoardPrim::Circle(BoardCircle { center: (1_000_000, 2_000_000), radius: 250_000, layer: "F.SilkS".into(), uuid: "u-c".into() }),
            BoardPrim::Poly(BoardPoly {
                pts: vec![(0, 0), (300_000, 0), (300_000, 1_000_000), (0, 1_000_000)],
                layer: "F.SilkS".into(),
                uuid: "u-p".into(),
            }),
            BoardPrim::Rect(BoardRect {
                start: (-50_000, 0),
                end: (20_000_000, 10_000_000),
                width: 50_000,
                layer: "Edge.Cuts".into(),
                uuid: "u-e".into(),
            }),
            BoardPrim::Segment(BoardSegment {
                start: (1_000_000, 1_000_000),
                end: (3_000_000, 3_000_000),
                width: 250_000,
                layer: "F.Cu".into(),
                locked: true,
                net: "VCC".into(),
                uuid: "u-s".into(),
            }),
            BoardPrim::Via(BoardVia {
                at: (3_000_000, 3_000_000),
                size: 600_000,
                drill: 300_000,
                layers: ("F.Cu".into(), "B.Cu".into()),
                locked: true,
                net: "VCC".into(),
                uuid: "u-v".into(),
            }),
            BoardPrim::Zone(BoardZone {
                net: "VCC".into(),
                layer: "B.Cu".into(),
                name: "VCC".into(),
                clearance: 100_000,
                min_thickness: 100_000,
                pts: vec![(0, 0), (20_000_000, 0), (20_000_000, 10_000_000), (0, 10_000_000)],
                uuid: "u-z".into(),
            }),
            BoardPrim::Group(BoardGroup { name: "pcbc:link:VCC:R1.1>R1.2".into(), uuid: "u-g".into(), members: vec!["u-s".into(), "u-v".into()] }),
        ]
    }

    fn lib(id: &str) -> Option<(String, String)> {
        (id == "pcbc:R_0402").then(|| ("@pcbc//footprints/R_0402.kicad_mod".to_string(), LIB.to_string()))
    }

    #[test]
    fn a_board_decompiles_to_the_primitives_it_was_written_from() {
        let header = BoardHeader {
            version: "20260206".into(),
            title: "t".into(),
            copper: vec!["F.Cu".into(), "B.Cu".into()],
            thickness_mm: 1.6,
            stackup: vec![
                pcbc_model::layout::StackLayer { name: "F.Cu".into(), kind: "copper".into(), thickness_mm: 0.035, material: None, epsilon_r: None },
                pcbc_model::layout::StackLayer { name: "dielectric 1".into(), kind: "core".into(), thickness_mm: 1.53, material: Some("FR4 core".into()), epsilon_r: Some(4.5) },
                pcbc_model::layout::StackLayer { name: "B.Cu".into(), kind: "copper".into(), thickness_mm: 0.035, material: None, epsilon_r: None },
            ],
        };
        let prims = sample();
        let nets = vec!["LED \"x\"".to_string(), "VCC".to_string()];
        let text = board_text(&header, &nets, &prims, &|_| Some(LIB.to_string())).unwrap();
        let (h, n2, back) = decompile(&text, &lib).unwrap();
        assert_eq!(h, header);
        assert_eq!(n2, nets);
        let want: Vec<BoardPrim> = sorted(&prims).into_iter().cloned().collect();
        assert_eq!(back, want);
        assert_eq!(board_text(&h, &n2, &back, &|_| Some(LIB.to_string())).unwrap(), text);
        // A pad's angle is the board's: pad 2's own 90 plus the footprint's 90.
        assert!(text.contains("(at 0.51 0 180)"), "{text}");
        assert!(text.contains("(at -0.51 0 90)"));
        assert!(text.contains("(net \"VCC\")"));
        // The left-out library drawing (#1, the second silk line) is not on the board; the first is.
        assert!(text.contains("(start -0.153641 -0.38)") && !text.contains("(start -0.153641 0.38)"), "{text}");
        // The reference prints where the board puts it: (8.95, 11) is (-1.5, 0) from the origin turned back by 90.
        assert!(text.contains("\"R1\"\n\t\t\t(at 1.5 0)") || text.contains("(at 1.5 0)"), "{text}");
        assert!(text.contains("(gr_circle") && text.contains("(gr_poly") && text.contains("(fill yes)"));
        // The part's BOM fields, which KiCad's parity holds to its symbol's.
        assert!(text.contains("(property \"MPN\" \"0402WGF1001TCE\"") && text.contains("(property \"LCSC\" \"C21190\""), "{text}");
    }

    /// Two instances of a library footprint whose items carry their own uuids get one uuid per board item (KiCad's
    /// KIIDs are unique per board), and the board still decompiles, a left-out drawing included. Fails when the writer
    /// copies the library's uuids.
    #[test]
    fn every_board_item_has_its_own_uuid() {
        let with_ids = LIB
            .replace("(effects (font (size 1 1) (thickness 0.15))))", "(effects (font (size 1 1) (thickness 0.15))) (uuid \"lib-prop\"))")
            .replace("(layer \"F.SilkS\"))", "(layer \"F.SilkS\") (uuid \"lib-silk\"))")
            .replace("(roundrect_rratio 0.25))", "(roundrect_rratio 0.25) (uuid \"lib-pad\"))");
        assert!(with_ids.matches("lib-silk").count() == 2 && with_ids.contains("lib-pad"));
        let mut prims = sample();
        let BoardPrim::Footprint(mut second) = prims[0].clone() else { panic!() };
        second.reference = "R2".into();
        second.uuid = "u-r2".into();
        second.path = "/s-r2".into();
        prims.push(BoardPrim::Footprint(second));
        let header = BoardHeader {
            version: "20260206".into(),
            title: "t".into(),
            copper: vec!["F.Cu".into(), "B.Cu".into()],
            thickness_mm: 1.6,
            stackup: vec![
                pcbc_model::layout::StackLayer { name: "F.Cu".into(), kind: "copper".into(), thickness_mm: 0.035, material: None, epsilon_r: None },
                pcbc_model::layout::StackLayer { name: "dielectric 1".into(), kind: "core".into(), thickness_mm: 1.53, material: Some("FR4 core".into()), epsilon_r: Some(4.5) },
                pcbc_model::layout::StackLayer { name: "B.Cu".into(), kind: "copper".into(), thickness_mm: 0.035, material: None, epsilon_r: None },
            ],
        };
        let nets = vec!["LED \"x\"".to_string(), "VCC".to_string()];
        let text = board_text(&header, &nets, &prims, &|_| Some(with_ids.clone())).unwrap();
        let ids: Vec<&str> = text.match_indices("(uuid \"").map(|(i, _)| &text[i + 7..i + 7 + text[i + 7..].find('"').unwrap()]).collect();
        let mut uniq = ids.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(ids.len(), uniq.len(), "{ids:?}");
        assert!(!text.contains("lib-"), "{text}");
        let lib2 = |id: &str| (id == "pcbc:R_0402").then(|| ("@pcbc//footprints/R_0402.kicad_mod".to_string(), with_ids.clone()));
        let (_, _, back) = decompile(&text, &lib2).unwrap();
        let want: Vec<BoardPrim> = sorted(&prims).into_iter().cloned().collect();
        assert_eq!(back, want);
    }

    #[test]
    fn a_gen_line_reads_back_to_its_primitive() {
        for p in sample() {
            let line = prim_line(&p);
            assert_eq!(parse_prim_line(&line).unwrap(), p, "{line}");
        }
    }

    #[test]
    fn a_footprint_whose_body_is_not_its_librarys_is_refused() {
        let header = BoardHeader {
            version: "20260206".into(),
            title: "t".into(),
            copper: vec!["F.Cu".into(), "B.Cu".into()],
            thickness_mm: 1.6,
            stackup: vec![
                pcbc_model::layout::StackLayer { name: "F.Cu".into(), kind: "copper".into(), thickness_mm: 0.035, material: None, epsilon_r: None },
                pcbc_model::layout::StackLayer { name: "dielectric 1".into(), kind: "core".into(), thickness_mm: 1.53, material: Some("FR4 core".into()), epsilon_r: Some(4.5) },
                pcbc_model::layout::StackLayer { name: "B.Cu".into(), kind: "copper".into(), thickness_mm: 0.035, material: None, epsilon_r: None },
            ],
        };
        let text = board_text(&header, &["VCC".into()], &sample()[..1], &|_| Some(LIB.to_string())).unwrap();
        let edited = text.replace("(size 0.54 0.64)", "(size 0.6 0.64)");
        assert!(decompile(&edited, &lib).unwrap_err().0.contains("not its library footprint"));
        let extra = text.replacen("(footprint", "(gr_circle (center 0 0) (end 1 0))\n\t(footprint", 1);
        assert!(decompile(&extra, &lib).is_err());
    }
}
