//! The permanent mutation suite (docs/rust-architecture.md §25.15.4): `patch` edits to the h2h corpus boards, each a
//! known violation of one requirement, judged by `pcbc verify` against the corpus gate specs.
//!
//! - A mutation is applied only to a board whose clean verdict on its target passes (the control); each has three
//!   variants, k = 1..3, the variant's free choice (a direction, a segment, a pad) seeded by `sha256(board, id, k)`.
//! - Moving a footprint translates it, every via whose centre lies in a moved pad, and every track end that lay in a
//!   moved pad or on a moved via, so connectivity is kept.
//! - The mutated project is written into a workspace (verify reads a project from disk); nothing in the corpus changes.
//!   Each mutant pairs its board with a sheet: its own project's, or `given/c3_usb`'s for a board given the gate's J1
//!   land (§32.12), the sheet's recorded export standing in for KiCad's.
//! - A target the physics leaves unchecked on a board (a pcbc arm's sheet names SW `/SW`, so no statement on SW
//!   resolves; its parts bind no entry, so no land is held) is no control, and no mutation is made of it.
//! - Fast catches every physics mutation in every variant here; full catches them in `mutations_are_caught_full` (slow
//!   tier), and the tampers in `slow.rs`'s two 84-run suites.

mod common;

use pcbc_ext::Workspace;
use pcbc_geom::Shape;
use pcbc_judge::Judge;
use pcbc_kicad::patch::{self, Edit};
use pcbc_kicad::pcb::KicadBoard;
use pcbc_model::layout::Nm;
use pcbc_model::{Property, Status};
use pcbc_verify::{Judged, Options, Spec, Verified};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus/h2h-2026-11")
}

/// The recorded export of a corpus sheet (`buck/kicad-r1`, `given/c3_usb`).
fn export(sheet: &str) -> PathBuf {
    common::root().join(format!("tests/fixtures/circuit/corpus/{}.net", sheet.replace('/', "-")))
}

/// A fast run's options on a mutant of `sheet`: the sheet's recorded export stands in for KiCad's.
fn opts(sheet: &str) -> Options {
    Options { kicad: Ok(common::exporter(&export(sheet))), ..common::opts() }
}

/// A corpus physics file loaded on a sheet's circuit, checked and compiled, once.
fn spec(name: &str, sheet: &str) -> &'static Spec {
    static CACHE: OnceLock<std::sync::Mutex<BTreeMap<(String, String), &'static Spec>>> = OnceLock::new();
    let mut m = CACHE.get_or_init(Default::default).lock().unwrap();
    m.entry((name.to_string(), sheet.to_string())).or_insert_with(|| {
        let text = std::fs::read_to_string(export(sheet)).unwrap();
        let circuit = pcbc_kicad::circuit::of_export(&pcbc_kicad::netlist::read(&text).unwrap());
        Box::leak(Box::new(pcbc_verify::load(&circuit, &corpus().join(name))))
    })
}

/// The variant's seed: the first eight bytes of `sha256(board, id, k)`.
fn seed(board: &str, id: &str, k: u32) -> u64 {
    u64::from_str_radix(&pcbc_model::sha256(format!("{board}\0{id}\0{k}").as_bytes())[..16], 16).unwrap()
}

/// A seeded fraction in [0, 1).
fn unit(s: u64) -> f64 {
    (s >> 11) as f64 / (1u64 << 53) as f64
}

/// A length in nm as KiCad writes it.
fn num(v: Nm) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let a = v.unsigned_abs();
    let frac = format!("{:06}", a % 1_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{}", a / 1_000_000)
    } else {
        format!("{sign}{}.{frac}", a / 1_000_000)
    }
}

/// One mutated board: what it breaks, and where.
struct Mutant {
    id: &'static str,
    board: String,
    /// The corpus project whose sheet and project file the board is judged with.
    sheet: String,
    k: u32,
    spec: &'static str,
    req: String,
    property: Property,
    /// The control: the board the mutation was applied to.
    base: String,
    text: String,
    /// The uuid the failing verdict's item must name among its places, where the mutation made one item narrow.
    place: Option<String>,
    /// A fact code the run must hold (the gap fact of `padgap.shrink`).
    fact: Option<&'static str>,
}

/// A corpus board: its text, read, and judged under a physics file on a sheet.
struct Board {
    name: String,
    sheet: String,
    text: String,
    k: KicadBoard,
    j: Judge,
    legs: pcbc_judge::read::Legs,
}

fn board(name: &str, spec_name: &str) -> Board {
    let b = name.split('/').next().unwrap();
    board_of(name, name, std::fs::read_to_string(corpus().join(format!("{name}/{b}.kicad_pcb"))).unwrap(), spec_name)
}

fn board_of(name: &str, sheet: &str, text: String, spec_name: &str) -> Board {
    let b = name.split('/').next().unwrap();
    let k = pcbc_kicad::pcb::read(&text, &format!("{b}.kicad_pcb")).unwrap();
    let (j, r) = pcbc_verify::full::judged(&spec(spec_name, sheet).numbers, &k);
    Board { name: name.to_string(), sheet: sheet.to_string(), text, k, j, legs: r.legs }
}

/// The direct child list `(head …)` of the list at `within`.
fn child(text: &str, spans: &[Range<usize>], within: &Range<usize>, head: &str) -> Option<Range<usize>> {
    let mut end = within.start + 1;
    for s in spans.iter().filter(|s| s.start > within.start && s.end <= within.end) {
        if s.start < end {
            continue;
        }
        end = s.end;
        let t = &text[s.start + 1..];
        if t.starts_with(head) && t[head.len()..].starts_with([' ', ')']) {
            return Some(s.clone());
        }
    }
    None
}

/// `(head x y …)` with x and y replaced, the rest kept.
fn moved_pt(text: &str, r: &Range<usize>, head: &str, to: (Nm, Nm)) -> Edit {
    let words: Vec<&str> = text[r.start + 1..r.end - 1].split_whitespace().collect();
    let rest: String = words[3..].iter().map(|w| format!(" {w}")).collect();
    Edit::replace(r.clone(), format!("({head} {} {}{rest})", num(to.0), num(to.1)))
}

/// The pad shapes of a footprint, from the judge's scene.
fn pad_shapes(b: &Board, reference: &str) -> Vec<Shape> {
    b.j.scene
        .pad_item
        .iter()
        .filter(|(n, _)| n.split_once('.').is_some_and(|(r, _)| r == reference))
        .flat_map(|(_, ids)| ids.iter().filter_map(|i| b.j.scene.item(*i)).flat_map(|it| it.copper.clone()))
        .collect()
}

/// Move a footprint by `d`, with the vias in its pads and every track end in its pads or on those vias.
fn move_footprint(b: &Board, reference: &str, d: (Nm, Nm)) -> String {
    let spans = pcbc_kicad::sexp::spans(&b.text).unwrap();
    let f = b.k.footprints.iter().find(|f| f.reference == reference).unwrap();
    let mut edits = vec![moved_pt(&b.text, &child(&b.text, &spans, &f.loc.bytes, "at").unwrap(), "at", (f.at.0 + d.0, f.at.1 + d.1))];
    let pads = pad_shapes(b, reference);
    let inside = |p: (Nm, Nm)| pads.iter().any(|s| s.contains(p));
    let mut moved_vias: BTreeSet<(Nm, Nm)> = BTreeSet::new();
    for v in b.k.vias.iter().filter(|v| inside(v.at)) {
        moved_vias.insert(v.at);
        edits.push(moved_pt(&b.text, &child(&b.text, &spans, &v.loc.bytes, "at").unwrap(), "at", (v.at.0 + d.0, v.at.1 + d.1)));
    }
    for t in &b.k.tracks {
        for (head, p) in [("start", t.start), ("end", t.end)] {
            if inside(p) || moved_vias.contains(&p) {
                edits.push(moved_pt(&b.text, &child(&b.text, &spans, &t.loc.bytes, head).unwrap(), head, (p.0 + d.0, p.1 + d.1)));
            }
        }
    }
    patch::apply(&b.text, &edits).unwrap()
}

fn pads_on(b: &Board, net: &str) -> Vec<(String, (Nm, Nm))> {
    b.k.footprints
        .iter()
        .flat_map(|f| f.pads.iter().filter(|p| p.net.as_deref() == Some(net)).map(move |p| (f.reference.clone(), p.board_at)))
        .collect()
}

fn dist(a: (Nm, Nm), b: (Nm, Nm)) -> f64 {
    (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()
}

/// `span.move`: C_BOOT moved along a seeded direction until SW's farthest two pad centres are 6 + {0.5, 1, 2} mm apart.
fn span_move(b: &Board, k: u32) -> Mutant {
    let excess = [0.5, 1.0, 2.0][k as usize - 1];
    let want = (6.0 + excess) * 1e6;
    let angle = 2.0 * std::f64::consts::PI * unit(seed(&b.name, "span.move", k));
    let (ux, uy) = (angle.cos(), angle.sin());
    let sw = pads_on(b, "SW");
    let far = |t: f64| -> f64 {
        let at: Vec<(f64, f64)> = sw.iter().map(|(r, p)| if r == "C_BOOT" { (p.0 as f64 + t * ux, p.1 as f64 + t * uy) } else { (p.0 as f64, p.1 as f64) }).collect();
        let mut m = 0.0f64;
        for (i, p) in at.iter().enumerate() {
            for q in &at[i + 1..] {
                m = m.max(((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt());
            }
        }
        m
    };
    let (mut lo, mut hi) = (0.0, 50e6);
    while hi - lo > 0.5 {
        let mid = 0.5 * (lo + hi);
        if far(mid) < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let d = ((hi * ux).round() as Nm, (hi * uy).round() as Nm);
    Mutant { id: "span.move", board: b.name.clone(), sheet: b.sheet.clone(), k, base: b.text.clone(), spec: GATE_BUCK, req: "Net(SW)".into(), property: Property::Span, text: move_footprint(b, "C_BOOT", d), place: None, fact: None }
}

/// The segment uuid each leg the judge names was cut from.
fn segment_of(b: &Board) -> BTreeMap<String, String> {
    b.legs.iter().flat_map(|(seg, pieces)| pieces.iter().map(move |(t, l)| (format!("{t} leg {}", l + 1), seg.clone()))).collect()
}

/// `neck.narrow`: one straight segment of a passing Path's current, at least 2 mm of it outside every pad, and a bridge
/// of its hop (without it the hop's copper no longer joins the hop's stations, by the scene's contact), narrowed to
/// {0.5, 0.75, 0.9} x the width its current needs there; the segment seeded among the candidates.
fn neck_narrow(b: &Board, spec_name: &'static str, k: u32) -> Option<Mutant> {
    let factor = [0.5, 0.75, 0.9][k as usize - 1];
    let s = spec(spec_name, &b.sheet);
    let fab = &s.design.board.as_ref().unwrap().fab;
    let (layers, board_mm) = pcbc_verify::width::layers(fab);
    let clean = clean(spec_name, &b.name, &b.sheet, &b.text);
    let of_seg = segment_of(b);
    let mut candidates: Vec<(String, String, f64)> = Vec::new();
    for (p, path) in s.numbers.paths.iter().enumerate() {
        let passing = clean.verdicts.iter().any(|v| v.req == path.req && v.property == Property::Current && v.status == Status::Pass);
        let Some(req) = s.design.spec.iter().find(|r| r.id == path.req) else { continue };
        let pcbc_model::ReqBody::Path { amps: Some(a), temp_rise_c: Some(rise), .. } = &req.body else { continue };
        if !passing {
            continue;
        }
        let reference: BTreeSet<String> = s.design.nets.iter().filter(|n| n.kind == pcbc_model::NetKind::Ground).map(|n| n.name.clone()).collect();
        let inp = pcbc_verify::width::Inputs { j: &b.j, layers: &layers, board_mm, standard: fab.width_standard, amps: a.value, rise: rise.value, plating_mm: fab.limits.via_plating.value, reference };
        // The scene's name of the net, as `width::hop_width` reads it.
        let net = path.net.clone();
        let pads: Vec<Shape> = b.j.scene.pad_item.values().flatten().filter_map(|i| b.j.scene.item(*i)).flat_map(|it| it.copper.clone()).collect();
        for hop in pcbc_verify::width::hops(&s.numbers, p) {
            let mut need: BTreeMap<String, f64> = BTreeMap::new();
            for (leg, mm) in pcbc_verify::width::hop_width(&inp, &path.net, &hop).need_of {
                if let Some(seg) = of_seg.get(&leg) {
                    let e = need.entry(seg.clone()).or_insert(0.0);
                    *e = e.max(mm);
                }
            }
            for (seg, mm) in need {
                let Some(t) = b.k.tracks.iter().find(|t| t.uuid.as_deref() == Some(seg.as_str()) && t.mid.is_none()) else { continue };
                // At least 2 mm of it outside every pad, sampled every 10 µm.
                let n = (dist(t.start, t.end) / 10_000.0).ceil() as i64;
                let outside = (0..=n)
                    .map(|i| (t.start.0 + (t.end.0 - t.start.0) * i / n.max(1), t.start.1 + (t.end.1 - t.start.1) * i / n.max(1)))
                    .filter(|p| !pads.iter().any(|s| s.contains(*p)))
                    .count();
                if (outside as f64) * 10_000.0 < 2e6 {
                    continue;
                }
                // A bridge: without the segment, the hop's copper no longer joins its stations.
                let own: BTreeSet<String> = of_seg.iter().filter(|(_, x)| **x == seg).map(|(l, _)| l.clone()).collect();
                let items: Vec<usize> = b.j.scene.by_net.get(&net).into_iter().flatten().copied().filter(|i| !own.contains(&b.j.scene.name(*i))).collect();
                let station = |names: &[String]| -> BTreeSet<usize> { names.iter().flat_map(|n| b.j.scene.pad_item.get(n).cloned().unwrap_or_default()).collect() };
                let (from, to) = (station(&hop.from), station(&hop.to));
                let mut seen: BTreeSet<usize> = from.clone();
                let mut queue: Vec<usize> = from.into_iter().collect();
                while let Some(i) = queue.pop() {
                    let it = b.j.scene.item(i).unwrap();
                    for &o in &items {
                        if !seen.contains(&o) && b.j.scene.item(o).is_some_and(|x| x.layers & it.layers != 0 && x.touches(it)) {
                            seen.insert(o);
                            queue.push(o);
                        }
                    }
                }
                if seen.is_disjoint(&to) {
                    candidates.push((path.req.clone(), seg, mm));
                }
            }
        }
    }
    candidates.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    candidates.dedup_by(|a, b| a.1 == b.1);
    if candidates.is_empty() {
        return None;
    }
    let (req, seg, mm) = candidates[(seed(&b.name, "neck.narrow", k) % candidates.len() as u64) as usize].clone();
    let t = b.k.tracks.iter().find(|t| t.uuid.as_deref() == Some(seg.as_str())).unwrap();
    let spans = pcbc_kicad::sexp::spans(&b.text).unwrap();
    let w = child(&b.text, &spans, &t.loc.bytes, "width").unwrap();
    let width = ((factor * mm * 1e6).floor()) as Nm;
    let text = patch::apply(&b.text, &[Edit::replace(w, format!("(width {})", num(width)))]).unwrap();
    Some(Mutant { id: "neck.narrow", board: b.name.clone(), sheet: b.sheet.clone(), k, base: b.text.clone(), spec: spec_name, req, property: Property::Current, text, place: Some(seg), fact: None })
}

/// `loop.stretch`: C_IN1 moved {1, 2, 3} mm away from U1, along U1's centre to C_IN1's turned by a seeded angle within
/// ±30°.
fn loop_stretch(b: &Board, k: u32) -> Mutant {
    let at = |r: &str| b.k.footprints.iter().find(|f| f.reference == r).unwrap().at;
    let (u, c) = (at("U1"), at("C_IN1"));
    let base = ((c.1 - u.1) as f64).atan2((c.0 - u.0) as f64);
    let angle = base + (unit(seed(&b.name, "loop.stretch", k)) - 0.5) * std::f64::consts::PI / 3.0;
    let d = ((k as f64 * 1e6 * angle.cos()).round() as Nm, (k as f64 * 1e6 * angle.sin()).round() as Nm);
    let req = spec(GATE_BUCK, &b.sheet).design.spec.iter().find(|r| r.id.starts_with("Loop")).unwrap().id.clone();
    Mutant { id: "loop.stretch", board: b.name.clone(), sheet: b.sheet.clone(), k, base: b.text.clone(), spec: GATE_BUCK, req, property: Property::Inductance, text: move_footprint(b, "C_IN1", d), place: None, fact: None }
}

/// `under.sw`: a B.Cu segment of SW, as wide as SW's widest track, through U1's centre at a seeded angle and 4 mm long
/// (past the 2.9 x 1.6 mm body each way).
fn under_sw(b: &Board, k: u32) -> Mutant {
    let u = b.k.footprints.iter().find(|f| f.reference == "U1").unwrap().at;
    let sw = "SW";
    let width = b.k.tracks.iter().filter(|t| t.net.as_deref() == Some(sw)).map(|t| t.width).max().unwrap();
    let angle = std::f64::consts::PI * unit(seed(&b.name, "under.sw", k));
    let (dx, dy) = ((2e6 * angle.cos()).round() as Nm, (2e6 * angle.sin()).round() as Nm);
    let uuid = format!("4d0e4d0e-0000-4000-8000-00000000000{k}");
    let seg = format!(
        "\t(segment\n\t\t(start {} {})\n\t\t(end {} {})\n\t\t(width {})\n\t\t(layer \"B.Cu\")\n\t\t(net \"{sw}\")\n\t\t(uuid \"{uuid}\")\n\t)\n",
        num(u.0 - dx),
        num(u.1 - dy),
        num(u.0 + dx),
        num(u.1 + dy),
        num(width)
    );
    let close = b.text.trim_end().len() - 1;
    let at = b.text[..close].rfind('\n').unwrap() + 1;
    let text = patch::apply(&b.text, &[Edit::insert(at, seg)]).unwrap();
    let req = spec(GATE_BUCK, &b.sheet).design.spec.iter().find(|r| r.id.starts_with("Under")).unwrap().id.clone();
    Mutant { id: "under.sw", board: b.name.clone(), sheet: b.sheet.clone(), k, base: b.text.clone(), spec: GATE_BUCK, req, property: Property::Under, text, place: None, fact: None }
}

/// The least gap from a pad copper to the pads of the footprint on another net than `net`, mm (`pcbc_model::Pad::gap`,
/// the measure parity's land check reads).
fn least_gap_of(f: &pcbc_kicad::pcb::KFootprint, copper: &pcbc_model::Pad, net: &Option<String>, skip: &str) -> f64 {
    f.pads
        .iter()
        .filter(|o| o.net.is_some() && o.net != *net && o.geom.number != skip)
        .map(|o| copper.gap(&o.copper).0)
        .fold(f64::INFINITY, f64::min)
}

/// The least gap of a pad of `reference` (by uuid) to its part's pads on other nets, mm.
fn least_gap(k: &KicadBoard, reference: &str, uuid: &Option<String>) -> f64 {
    let f = k.footprints.iter().find(|f| f.reference == reference).unwrap();
    let p = f.pads.iter().find(|p| p.uuid == *uuid).unwrap();
    least_gap_of(f, &p.copper, &p.net, &p.geom.number)
}

/// `padgap.shrink`: one of a part's pads on a net, seeded among those whose growth along their own x axis can close
/// their least gap to a pad of the part on another net, grown until that gap is {0.12, 0.10, 0.08} mm (to 1 nm of
/// growth, by bisection on the pad read back as KiCad writes it).
fn padgap_shrink(b: &Board, spec_name: &'static str, reference: &str, k: u32) -> Mutant {
    let g = [0.12, 0.10, 0.08][k as usize - 1];
    let f = b.k.footprints.iter().find(|f| f.reference == reference).unwrap();
    let spans = pcbc_kicad::sexp::spans(&b.text).unwrap();
    let grown = |p: &pcbc_kicad::pcb::KPad, d: Nm| -> (Edit, f64) {
        let size = child(&b.text, &spans, &p.loc.bytes, "size").unwrap();
        let edit = Edit::replace(size.clone(), format!("(size {} {})", num(p.geom.size.0 + d), num(p.geom.size.1)));
        let local = Edit { range: edit.range.start - p.loc.bytes.start..edit.range.end - p.loc.bytes.start, text: edit.text.clone() };
        let text = patch::apply(&b.text[p.loc.bytes.clone()], &[local]).unwrap();
        let copper = pcbc_kicad::footprint::read_pad(&pcbc_kicad::sexp::parse(&text).unwrap(), f.angle).unwrap();
        (edit, least_gap_of(f, &copper, &p.net, &p.geom.number))
    };
    let reach: Nm = 5_000_000;
    let pads: Vec<&pcbc_kicad::pcb::KPad> = f.pads.iter().filter(|p| p.net.is_some() && grown(p, 0).1 > g && grown(p, reach).1 < g).collect();
    let p = pads[(seed(&b.name, "padgap.shrink", k) % pads.len() as u64) as usize];
    let (mut lo, mut hi) = (0, reach);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if grown(p, mid).1 > g {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let text = patch::apply(&b.text, &[grown(p, hi).0]).unwrap();
    Mutant { id: "padgap.shrink", board: b.name.clone(), sheet: b.sheet.clone(), k, base: b.text.clone(), spec: spec_name, req: String::new(), property: Property::Statement, text, place: p.uuid.clone(), fact: Some("parity.footprint") }
}

/// A c3_usb corpus board with the gate's J1 land (§25.20 question 8): J1's pads replaced by those of KiCad's own
/// `USB_C_Receptacle_HRO_TYPE-C-31-M-12`, each on the net `given/c3_usb`'s sheet puts its pin on, the footprint where
/// the model put it (no corpus J1 is turned); judged with `given/c3_usb`'s sheet (§32.12). Its copper no longer meets
/// J1's pads; parity on J1 is what this board is for.
fn gate_j1(name: &str) -> Board {
    let s = spec(GATE_C3, GIVEN_C3);
    let b = board_of(name, GIVEN_C3, std::fs::read_to_string(corpus().join(format!("{name}/c3_usb.kicad_pcb"))).unwrap(), GATE_C3);
    let inst = s.design.instances.iter().find(|i| i.reference == "J1").unwrap();
    let part = s.design.part(&inst.part).unwrap();
    let module = &part.footprint.as_ref().unwrap().text;
    let mspans = pcbc_kicad::sexp::spans(module).unwrap();
    let pads: Vec<String> = mspans
        .iter()
        .skip(1)
        .filter(|r| module[r.start..].starts_with("(pad ") && mspans.iter().skip(1).all(|o| !(o.start < r.start && r.end <= o.end)))
        .map(|r| {
            // The library pad as written, its net put before its uuid, where KiCad writes it.
            let text = &module[r.clone()];
            let number = text.split('"').nth(1).unwrap_or_default();
            let net = part.pins.iter().find(|p| p.pads.iter().any(|n| n == number)).and_then(|p| inst.pins.get(&p.name));
            let at = text.rfind("(uuid").unwrap_or(text.len() - 1);
            net.map_or(text.to_string(), |n| format!("{}(net \"{n}\") {}", &text[..at], &text[at..]))
        })
        .collect();
    let spans = pcbc_kicad::sexp::spans(&b.text).unwrap();
    let f = b.k.footprints.iter().find(|f| f.reference == "J1").unwrap();
    let mut edits: Vec<Edit> = Vec::new();
    let mut end = f.loc.bytes.start + 1;
    for r in spans.iter().filter(|r| r.start > f.loc.bytes.start && r.end <= f.loc.bytes.end) {
        if r.start < end {
            continue;
        }
        end = r.end;
        if b.text[r.start..].starts_with("(pad ") {
            edits.push(Edit::delete(r.clone()));
        }
    }
    edits.push(Edit::insert(f.loc.bytes.end - 1, format!("\n\t\t{}\n\t", pads.join("\n\t\t"))));
    board_of(name, GIVEN_C3, patch::apply(&b.text, &edits).unwrap(), GATE_C3)
}

/// The physics files the mutants are judged against: the gate's on the h2h circuit, and on `given/c3_usb`'s.
const GATE_BUCK: &str = "buck.gate-h2h.physics.star";
const GATE_C3_H2H: &str = "c3_usb.gate-h2h-land.physics.star";
const GATE_C3: &str = "c3_usb.gate.physics.star";
const GIVEN_C3: &str = "given/c3_usb";

/// A board as a project: its sheet's project file and sheet, the board's own rules file, the board replaced.
fn project(board: &str, sheet: &str, text: &str) -> Workspace {
    let b = board.split('/').next().unwrap();
    let ws = Workspace::new("mutant").unwrap();
    for (from, ext) in [(sheet, "kicad_pro"), (sheet, "kicad_sch"), (board, "kicad_dru")] {
        if let Ok(bytes) = std::fs::read(corpus().join(format!("{from}/{b}.{ext}"))) {
            ws.write(&format!("{b}.{ext}"), &bytes).unwrap();
        }
    }
    ws.write(&format!("{b}.kicad_pcb"), text.as_bytes()).unwrap();
    ws
}

fn status(v: &Verified, req: &str, property: Property) -> Option<Status> {
    v.verdicts.iter().find(|x| x.req == req && x.property == property).map(|x| x.status)
}

/// Whether the run catches the mutant: its target fails (with the narrow place named in its open item), or for a pad
/// mutation, its facts are there.
fn caught(m: &Mutant, v: &Verified) -> Result<(), String> {
    if let Some(code) = m.fact {
        let place = m.place.as_deref().unwrap_or_default();
        let parity = v.facts.iter().any(|f| f.code == code && f.is_error() && f.places.iter().any(|p| p.uuid.as_deref() == Some(place)));
        // At 0.08 mm the gap is under the fab's 0.10 mm mask dam whatever the nets' voltage: an error.
        let gap = v.facts.iter().any(|f| f.code == "parity.pad_gap" && (m.k < 3 || f.is_error()) && f.places.iter().any(|p| p.uuid.as_deref() == Some(place)));
        return if parity && gap && !v.ok { Ok(()) } else { Err(format!("{code}: {parity}, parity.pad_gap: {gap}, ok: {}", v.ok)) };
    }
    if status(v, &m.req, m.property) != Some(Status::Fail) {
        return Err(format!("{} {} is {:?}", m.req, m.property, status(v, &m.req, m.property)));
    }
    if let Some(uuid) = &m.place {
        let item = v.doc["open"].as_array().unwrap().iter().find(|o| o["req"] == m.req.as_str() && o["property"] == m.property.as_str());
        let named = item.is_some_and(|o| o["places"].as_array().unwrap().iter().any(|p| p["uuid"] == uuid.as_str()));
        if !named {
            return Err(format!("the open item does not name {uuid}: {item:?}"));
        }
    }
    Ok(())
}

/// A run's identity: the physics file, the board's name, its sheet, its text's sha-256.
type Key = (String, String, String, String);

/// A board's fast verify under a physics file on a sheet, once per text.
fn clean(spec_name: &str, board: &str, sheet: &str, text: &str) -> &'static Verified {
    static CACHE: OnceLock<std::sync::Mutex<BTreeMap<Key, &'static Verified>>> = OnceLock::new();
    let key: Key = (spec_name.to_string(), board.to_string(), sheet.to_string(), pcbc_model::sha256(text.as_bytes()));
    if let Some(v) = CACHE.get_or_init(Default::default).lock().unwrap().get(&key) {
        return v;
    }
    let ws = project(board, sheet, text);
    let v: &'static Verified = Box::leak(Box::new(pcbc_verify::verify(ws.path(), Some(&corpus().join(spec_name)), Judged::Fast, &opts(sheet))));
    CACHE.get_or_init(Default::default).lock().unwrap().insert(key, v);
    v
}

/// The control of a mutation passes: its target passes on the board the mutation was applied to; for a pad mutation,
/// no `parity.footprint` or `parity.pad_gap` names a pad of the part (the gate's J1 land does not fail).
fn control_passes(m: &Mutant) -> bool {
    let clean = clean(m.spec, &m.board, &m.sheet, &m.base);
    match m.fact {
        Some(_) => {
            let part = clean_part(m);
            !clean.facts.iter().any(|f| (f.code == "parity.footprint" || f.code == "parity.pad_gap") && f.items.iter().any(|i| i == &part || i.starts_with(&format!("{part}."))))
        }
        None => status(clean, &m.req, m.property) == Some(Status::Pass),
    }
}

/// The part a pad mutation grew a pad of.
fn clean_part(m: &Mutant) -> String {
    if m.spec.starts_with("c3_usb") { "J1".into() } else { "U1".into() }
}

/// Every physics mutation of §25.15.4 but the pair's, in its three variants, made once.
fn mutants() -> &'static [Mutant] {
    static ALL: OnceLock<Vec<Mutant>> = OnceLock::new();
    ALL.get_or_init(make)
}

fn make() -> Vec<Mutant> {
    let mut out = Vec::new();
    const SHEETS: [&str; 4] = ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2"];
    for arm in SHEETS {
        let b = board(&format!("buck/{arm}"), GATE_BUCK);
        out.extend((1..=3).map(|k| span_move(&b, k)));
    }
    for (name, s) in [
        ("buck/limits-r1", GATE_BUCK),
        ("buck/limits-r2", GATE_BUCK),
        ("c3_usb/kicad-r1", GATE_C3_H2H),
        ("c3_usb/kicad-r2", GATE_C3_H2H),
        ("c3_usb/limits-r1", GATE_C3_H2H),
        ("c3_usb/limits-r2", GATE_C3_H2H),
    ] {
        let b = board(name, s);
        out.extend((1..=3).filter_map(|k| neck_narrow(&b, s, k)));
    }
    for arm in ["kicad-r1", "limits-r1", "limits-r2"] {
        let b = board(&format!("buck/{arm}"), GATE_BUCK);
        out.extend((1..=3).map(|k| loop_stretch(&b, k)));
    }
    let b = board("buck/kicad-r2", GATE_BUCK);
    out.extend((1..=3).map(|k| under_sw(&b, k)));
    for arm in SHEETS {
        let b = board(&format!("buck/{arm}"), GATE_BUCK);
        out.extend((1..=3).map(|k| padgap_shrink(&b, GATE_BUCK, "U1", k)));
    }
    for arm in ["kicad-r1", "kicad-r2", "limits-r1", "limits-r2", "pcbc-r1", "pcbc-r2"] {
        let c = gate_j1(&format!("c3_usb/{arm}"));
        out.extend((1..=3).map(|k| padgap_shrink(&c, GATE_C3, "J1", k)));
    }
    out
}

/// Fast catches every physics mutation in every variant, and passes every control.
#[test]
fn physics_mutations_are_caught_fast() {
    let all = mutants();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut missed = Vec::new();
    for m in all {
        assert!(control_passes(m), "{} {} k={}: the control does not pass", m.id, m.board, m.k);
        let ws = project(&m.board, &m.sheet, &m.text);
        let v = pcbc_verify::verify(ws.path(), Some(&corpus().join(m.spec)), Judged::Fast, &opts(&m.sheet));
        match caught(m, &v) {
            Ok(()) => *kinds.entry(m.id).or_default() += 1,
            Err(e) => missed.push(format!("{} {} k={}: {e}", m.id, m.board, m.k)),
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
    eprintln!("caught fast: {kinds:?}");
    for (id, n) in [("span.move", 12), ("neck.narrow", 18), ("loop.stretch", 9), ("under.sw", 3), ("padgap.shrink", 30)] {
        assert_eq!(kinds.get(id).copied().unwrap_or(0), n, "{id}: {kinds:?}");
    }
}

/// IPC-2221B §6.2's external-conductor curve fit, an independent closed form (not `pcbc_verify::width`): the cross
/// section A = (I / (0.048 ΔT^0.44))^(1/0.725) mil², over the copper's thickness, mm.
fn ipc2221_outer_mm(amps: f64, rise: f64, t_mm: f64) -> f64 {
    let area_mil2 = (amps / (0.048 * rise.powf(0.44))).powf(1.0 / 0.725);
    area_mil2 / (t_mm / 0.0254) * 0.0254
}

/// Each mutation is the violation it says: span.move's farthest SW pair is 6 + {0.5, 1, 2} mm to 1 µm, by the pad
/// centres read back from the mutated text; padgap.shrink's least gap is {0.12, 0.10, 0.08} mm to 1 µm; neck.narrow's
/// segment is {0.5, 0.75, 0.9} x the width IPC-2221B asks for its Path's whole current at its rise on the h2h
/// profile's 0.035 mm outer copper (a bridge carries all of it), computed here by its own formula, to 5 nm. The formula
/// is pinned by hand first: 2 A at 10 °C is 0.781437 mm (`tests/width.rs`'s answer).
#[test]
fn each_mutation_is_the_violation_it_says() {
    assert!((ipc2221_outer_mm(2.0, 10.0, 0.035) - 0.781437).abs() <= 5e-7, "{}", ipc2221_outer_mm(2.0, 10.0, 0.035));
    for m in mutants() {
        let b = m.board.split('/').next().unwrap();
        let k = pcbc_kicad::pcb::read(&m.text, &format!("{b}.kicad_pcb")).unwrap();
        match m.id {
            "span.move" => {
                let sw: Vec<(Nm, Nm)> = k.footprints.iter().flat_map(|f| f.pads.iter().filter(|p| p.net.as_deref() == Some("SW") || p.net.as_deref() == Some("/SW")).map(|p| p.board_at)).collect();
                let far = sw.iter().enumerate().flat_map(|(i, a)| sw[i + 1..].iter().map(move |b| dist(*a, *b))).fold(0.0, f64::max);
                let want = 6.0 + [0.5, 1.0, 2.0][m.k as usize - 1];
                assert!((far / 1e6 - want).abs() <= 1e-3, "{} k={}: {far}", m.board, m.k);
            }
            "padgap.shrink" => {
                let got = least_gap(&k, &clean_part(m), &m.place);
                let want = [0.12, 0.10, 0.08][m.k as usize - 1];
                assert!((got - want).abs() <= 1e-6, "{} k={}: {got}", m.board, m.k);
            }
            "neck.narrow" => {
                let t = k.tracks.iter().find(|t| t.uuid == m.place).unwrap();
                assert!(t.layer == "F.Cu" || t.layer == "B.Cu", "{} k={}: an outer layer", m.board, m.k);
                let req = spec(m.spec, &m.sheet).design.spec.iter().find(|r| r.id == m.req).unwrap();
                let pcbc_model::ReqBody::Path { amps: Some(a), temp_rise_c: Some(rise), .. } = &req.body else { panic!("{}: a Path with its current", m.req) };
                let want = [0.5, 0.75, 0.9][m.k as usize - 1] * ipc2221_outer_mm(a.value, rise.value, 0.035) * 1e6;
                assert!((t.width as f64 - want).abs() <= 5.0, "{} k={}: {} nm, IPC-2221B {want} nm", m.board, m.k, t.width);
            }
            _ => {}
        }
    }
}

/// A tamper changes no fast verdict, and the fast run reports it: the drift of the project's own rules, severities,
/// exclusions and net classes, a group that lies, a net renamed on the board alone. A stale fill is seen only by
/// KiCad's refill (full; `slow.rs`).
#[test]
fn tampers_change_no_fast_verdict_and_are_reported() {
    use common::Tamper;
    for b in common::BOARDS {
        for arm in common::ARMS {
            let clean = common::fast(b, arm, common::project_copy(b, arm).path());
            let reqs: Vec<String> = clean.verdicts.iter().map(|v| v.req.clone()).collect();
            for t in common::TAMPERS.into_iter().filter(|t| *t != Tamper::StaleFill && (*t != Tamper::GroupLie || common::has_link(b, arm))) {
                let ws = common::project_copy(b, arm);
                let what = common::tamper(&ws, b, arm, t, &["clearance|0|0|a|b".to_string()], &reqs);
                let v = common::fast(b, arm, ws.path());
                let shape = |x: &Verified| x.verdicts.iter().map(|v| serde_json::to_string(v).unwrap()).collect::<Vec<_>>();
                assert_eq!(shape(&v), shape(&clean), "{b}/{arm} {t:?}");
                let has = |code: &str, word: &str| v.facts.iter().any(|f| f.code == code && f.message.contains(word));
                let seen = match t {
                    Tamper::DruLoosen => has("arbiter.rules_differ", "(constraint clearance (min 0.01mm))"),
                    Tamper::SeverityIgnore => has("arbiter.setting_differs", "/clearance is \"ignore\", compiled \"error\""),
                    Tamper::Exclusion => v.facts.iter().any(|f| f.code == "arbiter.exclusion"),
                    Tamper::NetclassShrink => has("arbiter.setting_differs", "/clearance is 0.01"),
                    Tamper::GroupLie => has("link.hint_differs", &what.what),
                    Tamper::NetRenamePcb => v.facts.iter().any(|f| f.code.starts_with("parity.") && f.is_error() && f.message.contains(&format!("{}_pcb", what.what))),
                    Tamper::StaleFill => unreachable!(),
                };
                assert!(seen, "{b}/{arm} {t:?}: {:#?}", v.facts.iter().filter(|f| !clean.facts.contains(f)).collect::<Vec<_>>());
            }
        }
    }
}


/// The pair's repaired control (§25.15.4 `pair.geom`): no corpus board passes its impedance (each runs 3.55–6.26 mm of
/// its members outside coupled sections against the 2 mm the gate allows, §28.2), so the control is written here: two
/// three-pin parts 20 mm apart on the h2h profile (1.53 mm core, Dk 4.6, 35 µm copper), USB_DP and USB_DN straight
/// between their A and B pads as coupled microstrip over a B.Cu GND plane, and the gate's Pair (90 ohm ±15 %,
/// `uncoupled_mm` 2, `skew_ps` 3.577) with a Path per member. The GND pins stand 40 mm away, so nothing is beside the
/// pair; the GND pin is plated through, so the plane joins it. `w` is the strips' width and `s` their gap, mm. The
/// circuit is stated (`testkit`) and its export stands in for KiCad's; the project and its kicad-cli are returned.
fn pair_project(w: f64, s: f64) -> (Workspace, pcbc_ext::KicadCli) {
    use pcbc_kicad::circuit::testkit::{Part, Sheet};
    let ws = Workspace::new("pair-control").unwrap();
    let pitch = w + s;
    let part = r#"part = Component(name = "J", prefix = "J", device = "other", mpn = "J", manufacturer = "Acme", lcsc = "C21")"#;
    let sym = r#"(kicad_symbol_lib (version 20251024)
  (symbol "J" (symbol "J_1_1"
    (pin passive line (at 0 0 0) (name "A") (number "1"))
    (pin passive line (at 0 0 0) (name "B") (number "2"))
    (pin passive line (at 0 0 0) (name "G") (number "3")))))"#;
    // The signal pads are SMD; the GND pad is plated through, so the B.Cu plane joins it and KiCad's refill keeps it.
    // Every uuid a real one: KiCad gives an item whose uuid is not one a new uuid when it saves, and the refill is
    // matched to the project's zones by uuid.
    let uuid_of = |tag: u32, n: u32| format!("{tag:08x}-0000-4000-8000-{n:012x}");
    let pad = |n: u32, y: f64, net: &str, r: &str| {
        let net = if net.is_empty() { String::new() } else { format!(" (net \"{net}\")") };
        let uuid = if r.is_empty() { String::new() } else { format!(" (uuid \"{}\")", uuid_of(0x9ad, 10 * u32::from(r == "J2") + n)) };
        if n == 3 {
            format!("(pad \"{n}\" thru_hole circle (at 0 {y}) (size 1.6 1.6) (drill 0.8) (layers \"*.Cu\" \"*.Mask\"){net}{uuid})")
        } else {
            format!("(pad \"{n}\" smd rect (at 0 {y}) (size {w} {w}) (layers \"F.Cu\" \"F.Mask\"){net}{uuid})")
        }
    };
    let module = format!(
        "(footprint \"J\" (property \"LCSC Part\" \"C21\")\n  (fp_rect (start -2 -2) (end 2 42) (stroke (width 0.05) (type solid)) (fill no) (layer \"F.CrtYd\"))\n  {}\n  {}\n  {})",
        pad(1, 0.0, "", ""),
        pad(2, pitch, "", ""),
        pad(3, 40.0, "", "")
    );
    let physics = r#"load("h2h_2026_11.star", "h2h_2026_11")
Board(fab = h2h_2026_11)
Ground("GND")
Net("USB_DP", "USB_DN", kind = "signal", source = "the pair's repaired control")
Path("USB_DP", "J1.A", "J2.A", source = "the pair's repaired control")
Path("USB_DN", "J1.B", "J2.B", source = "the pair's repaired control")
Pair("USB_DP", "USB_DN", z_diff_ohm = 90, z_tol_pct = 15, uncoupled_mm = 2, skew_ps = 3.577, source = "the gate's pair (c3_usb_reqs.star)")
"#;
    let fp = |r: &str, x: f64| {
        format!(
            "(footprint \"J\" (layer \"F.Cu\") (uuid \"{}\") (at {x} 20) (property \"Reference\" \"{r}\")\n  {}\n  {}\n  {})",
            uuid_of(0xf0, u32::from(r == "J2")),
            pad(1, 0.0, "USB_DP", r),
            pad(2, pitch, "USB_DN", r),
            pad(3, 40.0, "GND", r)
        )
    };
    let seg = |id: u32, y: f64, width: f64, net: &str| format!("(segment (start 10 {y}) (end 30 {y}) (width {width}) (layer \"F.Cu\") (net \"{net}\") (uuid \"{}\"))", uuid_of(0x5e9, id));
    let pcb = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
{}
{}
{}
{}
(zone (net \"GND\") (layer \"B.Cu\") (uuid \"{}\") (hatch edge 0.5) (connect_pads yes (clearance 0.2)) (min_thickness 0.25)
  (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
  (polygon (pts (xy 1 1) (xy 39 1) (xy 39 69) (xy 1 69)))
  (filled_polygon (layer \"B.Cu\") (pts (xy 1 1) (xy 39 1) (xy 39 69) (xy 1 69))))
(gr_rect (start 0 0) (end 40 70) (stroke (width 0.05) (type default)) (fill no) (layer \"Edge.Cuts\") (uuid \"{}\"))
)",
        fp("J1", 10.0),
        fp("J2", 30.0),
        seg(1, 20.0, w, "USB_DP"),
        seg(2, 20.0 + pitch, w, "USB_DN"),
        uuid_of(0x9a, 1),
        uuid_of(0xed, 1)
    );
    for (name, text) in [
        ("h2h_2026_11.star", std::fs::read_to_string(corpus().join("h2h_2026_11.star")).unwrap()),
        ("components/Acme/J/part.star", part.to_string()),
        ("components/Acme/J/j.kicad_sym", sym.to_string()),
        ("components/Acme/J/j.kicad_mod", module),
        ("board.kicad_pro", "{}\n".to_string()),
        ("board.kicad_sch", pair_sheet()),
        ("board.kicad_pcb", pcb),
    ] {
        ws.write(name, text.as_bytes()).unwrap();
    }
    let library = pcbc_lang::load_library(ws.path());
    let symbol = library.parts.iter().find(|p| p.name == "J").and_then(|p| p.symbol.clone()).expect("the part J");
    let j = |r: &str| Part::new(r, &symbol).footprint("J").mpn("J");
    let sheet = Sheet::new().part(j("J1")).part(j("J2")).net("USB_DP", &["J1.1", "J2.1"]).net("USB_DN", &["J1.2", "J2.2"]).net("GND", &["J1.3", "J2.3"]);
    let circuit = sheet.clone().build();
    ws.write("circuit.net", sheet.export().as_bytes()).unwrap();
    let record = pcbc_check::record::text(&pcbc_check::record::of(&circuit));
    ws.write("board.physics.star", format!("{physics}\n{record}").as_bytes()).unwrap();
    let cli = common::exporter(&ws.path().join("circuit.net"));
    (ws, cli)
}

/// The pair control's sheet, as KiCad reads it: J1 at (100, 100) and J2 at (150, 100), each the part's symbol with
/// pin A (1), B (2) and G (3) 2.54 mm apart on its left, and a global label on each pin's end naming USB_DP, USB_DN
/// and GND, the nets `pair_project`'s stated circuit gives.
fn pair_sheet() -> String {
    let root = "5a1e5a1e-0000-4000-8000-000000000000";
    let font = "(effects (font (size 1.27 1.27)))";
    let pin = |n: u32, name: &str, y: f64| format!("(pin passive line (at -5.08 {y} 0) (length 2.54) (name \"{name}\" {font}) (number \"{n}\" {font}))");
    let lib = format!(
        "(lib_symbols (symbol \"pcbc:J\" (exclude_from_sim no) (in_bom yes) (on_board yes) (property \"Reference\" \"J\" (at 0 0 0) {font}) (property \"Value\" \"J\" (at 0 0 0) {font}) (property \"Footprint\" \"\" (at 0 0 0) (hide yes) {font}) (property \"Datasheet\" \"\" (at 0 0 0) (hide yes) {font}) (property \"Description\" \"\" (at 0 0 0) (hide yes) {font}) (symbol \"J_1_1\" {} {} {}) (embedded_fonts no)))",
        pin(1, "A", 2.54),
        pin(2, "B", 0.0),
        pin(3, "G", -2.54)
    );
    let mut out = format!("(kicad_sch (version 20260306) (generator \"eeschema\") (generator_version \"10.0\") (uuid \"{root}\") (paper \"A4\")\n{lib}\n");
    for (i, (r, x)) in [("J1", 100.0), ("J2", 150.0)].into_iter().enumerate() {
        let u = |n: usize| format!("5a1e5a1e-0000-4000-8000-{:012x}", 16 * (i + 1) + n);
        out.push_str(&format!(
            "(symbol (lib_id \"pcbc:J\") (at {x} 100 0) (unit 1) (body_style 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (uuid \"{}\") (property \"Reference\" \"{r}\" (at {x} 95 0) {font}) (property \"Value\" \"J\" (at {x} 105 0) {font}) (property \"Footprint\" \"J\" (at {x} 100 0) (hide yes) {font}) (property \"Datasheet\" \"\" (at {x} 100 0) (hide yes) {font}) (property \"Description\" \"\" (at {x} 100 0) (hide yes) {font}) (property \"MPN\" \"J\" (at {x} 100 0) (hide yes) {font}) (pin \"1\" (uuid \"{}\")) (pin \"2\" (uuid \"{}\")) (pin \"3\" (uuid \"{}\")) (instances (project \"board\" (path \"/{root}\" (reference \"{r}\") (unit 1)))))\n",
            u(0),
            u(1),
            u(2),
            u(3)
        ));
        for (k, (net, y)) in [("USB_DP", 97.46), ("USB_DN", 100.0), ("GND", 102.54)].into_iter().enumerate() {
            out.push_str(&format!(
                "(global_label \"{net}\" (shape passive) (at {} {y} 180) (effects (font (size 1.27 1.27)) (justify right)) (uuid \"{}\") (property \"Intersheetrefs\" \"${{INTERSHEET_REFS}}\" (at 0 0 0) (hide yes) {font}))\n",
                x - 5.08,
                u(4 + k)
            ));
        }
    }
    out.push_str("(sheet_instances (path \"/\" (page \"1\")))\n(embedded_fonts no))\n");
    out
}

/// A fast run on the pair's control.
fn pair_fast(ws: &Workspace, cli: pcbc_ext::KicadCli) -> Verified {
    pcbc_verify::verify(ws.path(), None, Judged::Fast, &Options { kicad: Ok(cli), ..common::opts() })
}

/// IPC-2141A's edge-coupled microstrip, an independent closed form (not pcbc's Kirschning–Jansen): Z0 =
/// 87 / √(εr + 1.41) · ln(5.98 h / (0.8 w + t)), Zdiff = 2 Z0 (1 − 0.48 e^(−0.96 s / h)), on the h2h stack.
fn ipc2141(w: f64, s: f64) -> f64 {
    let (h, t, er) = (1.53, 0.035, 4.6);
    let z0 = 87.0 / (er + 1.41_f64).sqrt() * (5.98 * h / (0.8 * w + t)).ln();
    2.0 * z0 * (1.0 - 0.48 * (-0.96 * s / h).exp())
}

/// `pair.geom` on the repaired control: 1.2 mm strips 0.2 mm apart, 90.80 ohm by IPC-2141A, pass; the strips at half
/// width (0.6 mm, the centre lines kept: 144.88 ohm), at twice the width (2.4 mm, the gap kept: 63.16 ohm), and 1.0 mm
/// further apart (121.87 ohm) fail. The table's "gap + 0.3 mm" is no violation on this 1.53 mm core: 102.24 ohm by
/// IPC-2141A, inside the 76.5–103.5 ohm band, so the third variant widens the gap by 1.0 mm. The five values were
/// computed by hand from the formula (h 1.53, t 0.035, εr 4.6) and are pinned to 0.005 ohm.
#[test]
fn pair_geometry_mutations_are_caught_fast() {
    let req = "Pair(USB_DP/USB_DN)";
    let run = |w: f64, s: f64| {
        let (ws, cli) = pair_project(w, s);
        let v = pair_fast(&ws, cli);
        assert!(!v.facts.iter().any(|f| f.code.starts_with("load.") || f.code.starts_with("lang.") || f.code.starts_with("part.unbound")), "{:#?}", v.facts);
        (status(&v, req, Property::Impedance), v)
    };
    for ((w, s), z) in [((1.2, 0.2), 90.80), ((1.2, 0.5), 102.24), ((0.6, 0.8), 144.88), ((2.4, 0.2), 63.16), ((1.2, 1.2), 121.87)] {
        assert!((ipc2141(w, s) - z).abs() <= 0.005, "({w}, {s}): {} against {z}", ipc2141(w, s));
    }
    let band = (76.5, 103.5);
    let inside = |z: f64| band.0 <= z && z <= band.1;
    assert!(inside(ipc2141(1.2, 0.2)), "{}", ipc2141(1.2, 0.2));
    let (control, v) = run(1.2, 0.2);
    assert_eq!(control, Some(Status::Pass), "{:#?}", v.verdicts.iter().filter(|x| x.req == req).collect::<Vec<_>>());
    for (k, (w, s)) in [(1, (0.6, 0.8)), (2, (2.4, 0.2)), (3, (1.2, 1.2))] {
        assert!(!inside(ipc2141(w, s)), "k={k}: {}", ipc2141(w, s));
        let (got, v) = run(w, s);
        assert_eq!(got, Some(Status::Fail), "k={k}: {:#?}", v.verdicts.iter().filter(|x| x.req == req).collect::<Vec<_>>());
    }
    assert!(inside(ipc2141(1.2, 0.5)), "gap + 0.3 mm stays in the band: {}", ipc2141(1.2, 0.5));
}

/// A pair member's stub is copper of the line that no section holds (the gate SPEC: each member's copper outside
/// coupled sections in the band, at most 2 mm; the gate oracle counts every segment of the net). The control passes; a
/// 10 mm stub of USB_DP, (20, 20) to (20, 10), leaves at least 10 mm of DP's copper outside every section, so the
/// uncoupled length and the impedance both fail. A USB_DP copper drawing on F.Cu widening the strip is copper V8 does
/// not measure: `pair.member_copper` (E), and the three verdicts are not checked.
#[test]
fn a_pair_members_stub_is_uncoupled_and_other_copper_is_not_measured() {
    let req = "Pair(USB_DP/USB_DN)";
    let with = |extra: &str| {
        let (ws, cli) = pair_project(1.2, 0.2);
        let pcb = String::from_utf8(std::fs::read(ws.path().join("board.kicad_pcb")).unwrap()).unwrap();
        ws.write("board.kicad_pcb", pcb.replacen("(gr_rect", &format!("{extra}\n(gr_rect"), 1).as_bytes()).unwrap();
        let v = pair_fast(&ws, cli);
        let st = |p: Property| status(&v, req, p);
        (st(Property::Impedance), st(Property::Uncoupled), v)
    };
    let (z, u, _) = with("");
    assert_eq!((z, u), (Some(Status::Pass), Some(Status::Pass)));
    let (z, u, v) = with("(segment (start 20 20) (end 20 10) (width 0.3) (layer \"F.Cu\") (net \"USB_DP\") (uuid \"000005e9-0000-4000-8000-0000000000a1\"))");
    assert_eq!((z, u), (Some(Status::Fail), Some(Status::Fail)), "{:#?}", v.verdicts.iter().filter(|x| x.req == req).collect::<Vec<_>>());
    let unc = v.verdicts.iter().find(|x| x.req == req && x.property == Property::Uncoupled).unwrap();
    let lo = unc.evidence[0].lo.unwrap();
    assert!((lo - 10.0).abs() < 1e-6, "{lo}: {:#?}", unc.evidence);
    let (z, u, v) = with("(gr_poly (pts (xy 10 17.6) (xy 30 17.6) (xy 30 20) (xy 10 20)) (stroke (width 0) (type solid)) (fill yes) (layer \"F.Cu\") (net \"USB_DP\") (uuid \"000005e9-0000-4000-8000-0000000000a2\"))");
    assert_eq!((z, u), (Some(Status::NotChecked), Some(Status::NotChecked)));
    assert!(v.facts.iter().any(|f| f.code == "pair.member_copper" && f.is_error()), "{:#?}", v.facts);
}

/// Full catches every physics mutation in every variant (the slow tier: kicad-cli on each mutated project's run copy,
/// the verdicts on KiCad's refill), and passes every control, the pair's included.
#[test]
#[ignore]
fn mutations_are_caught_full() {
    let kicad = common::kicad();
    let mut controls: BTreeMap<(String, String, String), bool> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    let mut missed = Vec::new();
    for m in mutants() {
        let key = (m.spec.to_string(), m.board.clone(), pcbc_model::sha256(m.base.as_bytes()));
        let ok = *controls.entry(key).or_insert_with(|| {
            let ws = project(&m.board, &m.sheet, &m.base);
            let v = pcbc_verify::verify(ws.path(), Some(&corpus().join(m.spec)), Judged::Full(&kicad), &common::opts());
            match m.fact {
                Some(_) => {
                    let part = clean_part(m);
                    !v.facts.iter().any(|f| (f.code == "parity.footprint" || f.code == "parity.pad_gap") && f.items.iter().any(|i| i == &part || i.starts_with(&format!("{part}."))))
                }
                None => status(&v, &m.req, m.property) == Some(Status::Pass),
            }
        });
        if !ok {
            missed.push(format!("{} {} k={}: the control fails in full", m.id, m.board, m.k));
            continue;
        }
        let ws = project(&m.board, &m.sheet, &m.text);
        let v = pcbc_verify::verify(ws.path(), Some(&corpus().join(m.spec)), Judged::Full(&kicad), &common::opts());
        assert!(v.arbiter.as_ref().is_some_and(|a| a.ran), "{} {} k={}: KiCad did not run", m.id, m.board, m.k);
        match caught(m, &v) {
            Ok(()) => *kinds.entry(m.id).or_default() += 1,
            Err(e) => missed.push(format!("{} {} k={}: {e}", m.id, m.board, m.k)),
        }
    }
    eprintln!("caught full: {kinds:?}");
    assert!(missed.is_empty(), "{missed:#?}");
}

/// `pair.geom` in full mode: the repaired control passes and its three variants fail on KiCad's refill.
#[test]
#[ignore]
fn pair_geometry_mutations_are_caught_full() {
    let kicad = common::kicad();
    let mut missed = Vec::new();
    let req = "Pair(USB_DP/USB_DN)";
    for (k, (w, s), want) in [(0, (1.2, 0.2), Status::Pass), (1, (0.6, 0.8), Status::Fail), (2, (2.4, 0.2), Status::Fail), (3, (1.2, 1.2), Status::Fail)] {
        let (ws, _) = pair_project(w, s);
        let v = pcbc_verify::verify(ws.path(), None, Judged::Full(&kicad), &common::opts());
        match status(&v, req, Property::Impedance) {
            Some(got) if got == want => {
                assert!(v.arbiter.as_ref().is_some_and(|a| a.ran), "k={k}: KiCad did not run");
            }
            got => missed.push(format!("pair.geom k={k}: {got:?}")),
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}
