//! The copper (docs/rust-architecture.md §24.7): `judge` (everything the judge can say about the board's copper, the
//! placement reused when nothing it reads has changed) and `run`, the route stage (the board placed, its copper judged,
//! the routed board written with its copper, planes and groups and the generated rules, KiCad's DRC with the zones
//! filled and schematic parity, the copper verdicts, the files replaced whole). In step 5 there is no router search:
//! the copper is the AI's (`layout.core.star`), and generated copper is empty.

use crate::place::{fiducial_land, judge_files, load, BoardJudge, BoardReport, Judged, Loaded};
use pcbc_ext::KicadCli;
use pcbc_judge::{Judge, Open};
use pcbc_model::layout::{BoardGroup, BoardPrim, BoardSegment, BoardVia, BoardZone, LayoutCore, BOARD_VERSION};
use pcbc_model::placed::PlacedBoard;
use pcbc_model::{Fact, Stamp, Verdict};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Where the placement came from, and how long it took.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct PlacementSource {
    /// `reused` (the cache's key matched) or `recomputed`.
    pub source: String,
    pub ms: f64,
}

#[derive(Serialize, Deserialize)]
struct Cache {
    key: String,
    placed: PlacedBoard,
}

fn cache_path(board: &Path, title: &str) -> PathBuf {
    board.parent().unwrap_or(Path::new(".")).join("layout").join(title).join(".pcbc").join("placement.json")
}

/// Drop every span from a decision's JSON: a placement does not change when a line moves (a copper line added above).
fn unspanned(v: serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(m) => serde_json::Value::Object(
            m.into_iter()
                .filter(|(k, x)| !(k == "at" && x.get("file").is_some() && x.get("line").is_some()))
                .map(|(k, x)| (k, unspanned(x)))
                .collect(),
        ),
        serde_json::Value::Array(a) => serde_json::Value::Array(a.into_iter().map(unspanned).collect()),
        other => other,
    }
}

/// What a placement reads: the build, every file the design read, the core's placement decisions (not its copper,
/// and not where its lines stand), the fiducial land.
pub fn placement_key(l: &Loaded, build: &str) -> String {
    let core = LayoutCore { tracks: Vec::new(), vias: Vec::new(), angles: None, file: None, ..l.layout.core.clone() };
    let decisions = unspanned(serde_json::to_value(&core).unwrap_or_default());
    let land = fiducial_land(&l.design).map(|f| f.text).unwrap_or_default();
    let text = format!(
        "{build}\n{}\n{}\n{}\n",
        serde_json::to_string(&l.design.reads).unwrap_or_default(),
        serde_json::to_string(&decisions).unwrap_or_default(),
        pcbc_model::sha256(land.as_bytes())
    );
    pcbc_model::sha256(text.as_bytes())
}

fn place_input<'a>(l: &'a Loaded, net_names: Option<BTreeMap<String, String>>) -> pcbc_place::Input<'a> {
    pcbc_place::Input {
        design: &l.design,
        compiled: l.compiled.as_ref(),
        verdicts: &l.verdicts,
        core: &l.layout.core,
        title: &l.title,
        fiducial_land: fiducial_land(&l.design),
        net_names,
        objective: None,
    }
}

/// The placed board: the cache's when its key matches, else placed now (and cached).
pub fn placed(board: &Path, l: &Loaded, build: &str) -> (PlacedBoard, PlacementSource, Vec<Fact>) {
    let t = Instant::now();
    let key = placement_key(l, build);
    let path = cache_path(board, &l.title);
    if let Some(c) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Cache>(&b).ok()) {
        if c.key == key {
            return (c.placed, PlacementSource { source: "reused".into(), ms: t.elapsed().as_secs_f64() * 1e3 }, Vec::new());
        }
    }
    let out = pcbc_place::place(&place_input(l, None));
    let facts: Vec<Fact> = out.facts.iter().filter(|f| f.is_error()).cloned().collect();
    write_cache(&path, &key, &out.placed);
    (out.placed, PlacementSource { source: "recomputed".into(), ms: t.elapsed().as_secs_f64() * 1e3 }, facts)
}

fn write_cache(path: &Path, key: &str, placed: &PlacedBoard) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_vec(&Cache { key: key.to_string(), placed: placed.clone() }) {
        let _ = std::fs::write(path, text);
    }
}

/// `pcbc judge`'s answer.
pub struct JudgeRun {
    pub facts: Vec<Fact>,
    pub open: Vec<Open>,
    pub placement: Option<PlacementSource>,
    /// Milliseconds: load (check and compile), placement, judge.
    pub ms: BTreeMap<String, f64>,
    pub judge: Option<Judge>,
}

impl JudgeRun {
    pub fn ok(&self) -> bool {
        !self.facts.iter().any(Fact::is_error)
    }
}

/// Everything the judge can say about the board's copper.
pub fn judge(board: &Path, build: &str) -> JudgeRun {
    let t = Instant::now();
    let l = load(board);
    let mut ms = BTreeMap::from([("load".to_string(), t.elapsed().as_secs_f64() * 1e3)]);
    let mut facts = l.facts.clone();
    if l.stopped {
        facts.push(Fact::error("route.not_routed", "the circuit does not load clean (the errors above): no copper is judged"));
        return JudgeRun { facts, open: Vec::new(), placement: None, ms, judge: None };
    }
    let (placed, source, pf) = placed(board, &l, build);
    facts.extend(pf);
    ms.insert("placement".into(), source.ms);
    let t = Instant::now();
    let j = Judge::new(&l.design, l.compiled.as_ref(), &placed, &l.layout.core);
    ms.insert("judge".into(), t.elapsed().as_secs_f64() * 1e3);
    facts.extend(j.facts());
    pcbc_check::sort_facts(&mut facts);
    JudgeRun { facts, open: j.open(), placement: Some(source), ms, judge: Some(j) }
}

/// What the route stage is asked to do.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Have KiCad fill and judge the routed board (`--no-kicad` turns it off).
    pub kicad: bool,
}

impl Options {
    pub fn stamp(&self) -> BTreeMap<String, String> {
        BTreeMap::from([("kicad".to_string(), if self.kicad { "yes" } else { "no" }.to_string())])
    }
}

/// One run of the route stage.
pub struct RouteRun {
    pub facts: Vec<Fact>,
    pub verdicts: Vec<Verdict>,
    pub open: Vec<Open>,
    pub kicad: BoardReport,
    pub files: Vec<String>,
    pub stamp: Stamp,
    /// Track and Via lines judged, and the copper primitives written.
    pub copper: BTreeMap<String, usize>,
}

impl RouteRun {
    pub fn ok(&self) -> bool {
        !self.facts.iter().any(Fact::is_error)
    }
}

/// The copper as board primitives: one segment per leg, one via per Via, one zone per Plane over the outline, one
/// group per link (its full-width copper and vias; its pad necks in a group of their own, kept out of its width rule).
pub fn copper_prims(j: &Judge, title: &str, design: &pcbc_model::Design, kicad: &dyn Fn(&str) -> String) -> Vec<BoardPrim> {
    let mut out = Vec::new();
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let necks: BTreeSet<String> = j.facts().iter().filter(|f| f.code == "judge.neck").flat_map(|f| f.items.clone()).collect();
    let n = &j.numbers;
    let group_of = |link: Option<usize>, id: &str| -> Option<String> {
        let l = &n.links[link?];
        Some(if necks.contains(id) { pcbc_judge::dru::neck_group(&l.net, &l.key) } else { pcbc_judge::dru::group(&l.net, &l.key) })
    };
    for t in &j.scene.copper.tracks {
        for k in 0..t.pts.len() - 1 {
            let uuid = pcbc_model::uid(title, &format!("seg:{}:{k}", t.id));
            if let Some(g) = group_of(t.link, &t.id) {
                groups.entry(g).or_default().push(uuid.clone());
            }
            out.push(BoardPrim::Segment(BoardSegment {
                start: t.pts[k],
                end: t.pts[k + 1],
                width: t.width,
                layer: n.copper[t.layer].clone(),
                locked: true,
                net: kicad(&t.net),
                uuid,
            }));
        }
    }
    for v in &j.scene.copper.vias {
        let uuid = pcbc_model::uid(title, &format!("via:{}", v.id));
        if let Some(g) = group_of(v.link, &v.id) {
            groups.entry(g).or_default().push(uuid.clone());
        }
        out.push(BoardPrim::Via(BoardVia {
            at: v.at_nm,
            size: v.diameter,
            drill: v.drill,
            layers: (n.copper.first().cloned().unwrap_or_default(), n.copper.last().cloned().unwrap_or_default()),
            locked: true,
            net: kicad(&v.net),
            uuid,
        }));
    }
    if let (Some(o), Some(b)) = (j.scene.board.outline, &design.board) {
        for p in &design.planes {
            out.push(BoardPrim::Zone(BoardZone {
                net: kicad(&p.net),
                layer: p.layer.clone(),
                name: p.net.clone(),
                clearance: pcbc_model::layout::nm(b.fab.limits.clearance_min.value),
                min_thickness: pcbc_model::layout::nm(b.fab.limits.pour_min.value),
                pts: vec![(o.x0, o.y0), (o.x1, o.y0), (o.x1, o.y1), (o.x0, o.y1)],
                uuid: pcbc_model::uid(title, &format!("zone:{}:{}", p.net, p.layer)),
            }));
        }
    }
    for (name, members) in groups {
        out.push(BoardPrim::Group(BoardGroup { uuid: pcbc_model::uid(title, &format!("group:{name}")), name, members }));
    }
    out
}

/// The route stage's gen: the placement's decision lines (a fixed point when pasted, §18.7), the generated copper
/// (none: no engine in step 5), then the routed board primitive by primitive.
fn gen_text(title: &str, place_gen: &str, copper_lines: (usize, usize), prims: &[BoardPrim]) -> String {
    let mut out = String::new();
    out.push_str(&format!("# layout.gen.star - written by `pcbc route` for {title}: the placement and the copper. BUILD OUTPUT.\n"));
    out.push_str("# Never edit it, and never read it as design input: it is rewritten on every run.\n");
    out.push_str("# To lock a decision, copy its line into layout.core.star beside the board file: any set of these lines\n");
    out.push_str("# pasted there routes the board the same. A '# auto' line is the generator's draft.\n");
    out.push_str(&format!(
        "# Copper: {} Track and {} Via line(s) of layout.core.star; generated copper: none (no router or pattern engine in step 5).\n",
        copper_lines.0, copper_lines.1
    ));
    for line in place_gen.lines().take_while(|l| !l.starts_with("# The board")) {
        if !line.starts_with('#') || line.starts_with("# Ref(") || line.starts_with("# not placed") {
            if !line.starts_with('#') {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    out.push_str("# The board, primitive by primitive (what layout.kicad_pcb is written from):\n");
    for p in pcbc_kicad::board::sorted(prims) {
        out.push_str(&pcbc_kicad::board::prim_line(p));
        out.push('\n');
    }
    out
}

/// Route `board` (place it, judge its copper, write the routed board, have KiCad fill and judge it) and replace its
/// files under `layout/<board>/routed/` whole.
pub fn run(board: &Path, opts: &Options, version: &str, build: &str) -> RouteRun {
    run_with(board, opts, version, build, None)
}

/// `run`, with a stand-in judge for KiCad (a test).
pub fn run_with(board: &Path, opts: &Options, version: &str, build: &str, judge_with: Option<&dyn BoardJudge>) -> RouteRun {
    let l = load(board);
    let mut facts = l.facts.clone();
    let mut reads = l.design.reads.clone();
    reads.extend(l.layout.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    reads.extend(l.sch.reads.iter().map(|(k, v)| (k.clone(), v.clone())));
    let out_dir = board.parent().unwrap_or(Path::new(".")).join("layout").join(&l.title).join("routed");
    let mut run = RouteRun {
        facts: Vec::new(),
        verdicts: l.verdicts.clone(),
        open: Vec::new(),
        kicad: BoardReport::default(),
        files: Vec::new(),
        stamp: Stamp::new("route", version, build, &reads, BTreeMap::new(), opts.stamp()),
        copper: BTreeMap::new(),
    };
    let mut tools = BTreeMap::new();
    if l.stopped {
        facts.push(Fact::error("route.not_routed", "the circuit does not load clean (the errors above): nothing is routed"));
    } else {
        let sheet = l.sch.power.as_ref().map(|p| {
            pcbc_sch::draw(&pcbc_sch::Inputs { design: &l.design, core: &l.sch.core, power: [&p.ground, &p.supply, &p.flag], title: &l.title })
        });
        let names = sheet.as_ref().map(|s| pcbc_sch::kicad_net_names(&s.prims));
        let out = pcbc_place::place(&place_input(&l, names.clone()));
        facts.extend(out.facts.iter().cloned());
        write_cache(&cache_path(board, &l.title), &placement_key(&l, build), &{
            let mut p = out.placed.clone();
            p.net_names.clear();
            p
        });
        let j = Judge::new(&l.design, l.compiled.as_ref(), &out.placed, &l.layout.core);
        facts.extend(j.facts());
        run.open = j.open();
        let names = names.unwrap_or_default();
        let kicad_net = |n: &str| names.get(n).cloned().unwrap_or_else(|| n.to_string());
        let copper = copper_prims(&j, &l.title, &l.design, &kicad_net);
        run.copper.insert("tracks".into(), j.scene.copper.tracks.len());
        run.copper.insert("vias".into(), j.scene.copper.vias.len());
        run.copper.insert("primitives".into(), copper.len());
        let mut prims = out.prims.clone();
        prims.extend(copper);
        let gen = gen_text(&l.title, &out.gen, (l.layout.core.tracks.len(), l.layout.core.vias.len()), &prims);
        let board_text = write_board(&l, &out, &gen, &mut facts);
        let fab_name = l.design.board.as_ref().map(|b| b.fab.name.clone()).unwrap_or_default();
        let mut rules = pcbc_place::placement_rules(&l.design);
        rules.extend(pcbc_judge::dru::rules(&j.numbers, &kicad_net));
        let dru = pcbc_kicad::dru::dru_text(
            &format!(
                "Written by `pcbc route` for {} from the fab profile {fab_name} and the compiled requirements: the rules placement and copper own. BUILD OUTPUT.",
                l.title
            ),
            &rules,
        );
        let mut kicad = pcbc_judge::verdicts::Kicad::default();
        if opts.kicad {
            let cli = match judge_with {
                Some(_) => None,
                None => match KicadCli::find() {
                    Ok(c) => Some(c),
                    Err(f) => {
                        facts.push(*f);
                        None
                    }
                },
            };
            let judge: Option<&dyn BoardJudge> = judge_with.or(cli.as_ref().map(|c| c as &dyn BoardJudge));
            if let Some(jj) = judge {
                let mut files = crate::place::board_files(&out, sheet.as_ref());
                for (name, bytes) in files.iter_mut() {
                    if name == "layout.kicad_pcb" {
                        *bytes = board_text.clone().into_bytes();
                    } else if name == "layout.kicad_dru" {
                        *bytes = dru.clone().into_bytes();
                    }
                }
                let (kf, report, t) = judge_files(&files, &prims, sheet.is_some(), jj, Judged::Route);
                kicad.ran = report.checked;
                kicad.unconnected = report.unconnected;
                let back: BTreeMap<String, String> = names.iter().map(|(k, v)| (v.clone(), k.clone())).collect();
                for f in kf.iter().filter(|f| f.code == "route.drc" && f.message.contains("KiCad DRC clearance")) {
                    for item in &f.items {
                        if let (Some(a), Some(b)) = (item.find('['), item.find(']')) {
                            let n = &item[a + 1..b];
                            kicad.clearance_nets.insert(back.get(n).cloned().unwrap_or_else(|| n.to_string()));
                        }
                    }
                }
                facts.extend(kf);
                run.kicad = report;
                tools = t;
            }
        }
        let mut verdicts = out.verdicts.clone();
        pcbc_judge::verdicts::refine(&mut verdicts, &l.design, &j, &kicad);
        run.verdicts = verdicts;
        let written: Vec<(&str, &[u8])> = vec![
            ("layout.gen.star", gen.as_bytes()),
            ("layout.kicad_pcb", board_text.as_bytes()),
            ("layout.kicad_dru", dru.as_bytes()),
            ("layout.kicad_pro", out.project.as_bytes()),
        ];
        if let Err(e) = std::fs::create_dir_all(&out_dir) {
            facts.push(Fact::error("stage.write", format!("creating {}: {e}", out_dir.display())));
        } else {
            match crate::files::replace_whole(&out_dir, "route", &written) {
                Ok(paths) => run.files = paths.iter().map(|p| p.display().to_string()).collect(),
                Err(f) => facts.push(*f),
            }
            if !facts.iter().any(Fact::is_error) {
                if let Err(f) = crate::files::keep_ok(&out_dir, "route", &written) {
                    facts.push(*f);
                }
            }
        }
    }
    pcbc_check::sort_facts(&mut facts);
    run.facts = facts;
    run.stamp = Stamp::new("route", version, build, &reads, BTreeMap::new(), opts.stamp()).with_tools(tools);
    run
}

/// The routed board, written from gen's primitive lines read back and decompiled to them (`route.generator` if not).
fn write_board(l: &Loaded, out: &pcbc_place::Output, gen: &str, facts: &mut Vec<Fact>) -> String {
    let Some(b) = &l.design.board else { return String::new() };
    let fab = &b.fab;
    let copper: Vec<String> = fab.copper_layers().into_iter().map(str::to_string).collect();
    let thickness: f64 = fab
        .stack
        .iter()
        .map(|s| match s {
            pcbc_model::StackItem::Copper { thickness, .. } | pcbc_model::StackItem::Dielectric { thickness, .. } => thickness.value,
        })
        .sum();
    let header = pcbc_model::layout::BoardHeader {
        version: BOARD_VERSION.into(),
        title: l.title.clone(),
        copper,
        thickness_mm: pcbc_model::num::round_to(thickness, 4),
    };
    // Every net on the board by KiCad's name, from the placed board's footprints and the copper.
    let back = pcbc_place::emit::gen_prims(gen);
    let back = match back {
        Ok(p) => p,
        Err(e) => {
            facts.push(Fact::error("route.generator", format!("layout.gen.star's primitive lines do not read back: {e}")));
            return String::new();
        }
    };
    let mut nets: BTreeSet<String> = BTreeSet::new();
    for p in &back {
        match p {
            BoardPrim::Footprint(f) => nets.extend(f.nets.iter().map(|(_, n)| n.clone())),
            BoardPrim::Segment(s) => {
                nets.insert(s.net.clone());
            }
            BoardPrim::Via(v) => {
                nets.insert(v.net.clone());
            }
            BoardPrim::Zone(z) => {
                nets.insert(z.net.clone());
            }
            _ => {}
        }
    }
    let nets: Vec<String> = nets.into_iter().collect();
    let libs = &out.library;
    let by_id: BTreeMap<String, (String, String)> = back
        .iter()
        .filter_map(|p| match p {
            BoardPrim::Footprint(f) => Some((f.lib_id.clone(), (f.source.clone(), libs.get(&f.source).cloned().unwrap_or_default()))),
            _ => None,
        })
        .collect();
    match pcbc_kicad::board::board_text(&header, &nets, &back, &|s| libs.get(s).cloned()) {
        Err(e) => {
            facts.push(Fact::error("route.generator", format!("the board is not written from gen: {e}")));
            String::new()
        }
        Ok(text) => {
            match pcbc_kicad::board::decompile(&text, &|id| by_id.get(id).cloned()) {
                Ok((_, _, again)) => {
                    let want: Vec<BoardPrim> = pcbc_kicad::board::sorted(&back).into_iter().cloned().collect();
                    if again != want {
                        facts.push(Fact::error("route.generator", "the routed board does not decompile to gen's primitives"));
                    }
                }
                Err(e) => facts.push(Fact::error("route.generator", format!("the routed board does not decompile: {e}"))),
            }
            text
        }
    }
}

/// The open items as `pcbc judge --json` prints them, and the facts they come with: unchanged, a seam for `draw`.
pub fn open_json(open: &[Open]) -> serde_json::Value {
    serde_json::to_value(open).unwrap_or_default()
}
