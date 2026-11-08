//! `pcbc draw` and `pcbc rip` (docs/rust-architecture.md §25): the AI's copper edits, each a fresh process judged in
//! milliseconds. Draw lays the AI's polylines as `pcbc_judge::draw` snaps them, has the judge re-judge only what they
//! touch, and refuses only what the snapped copper breaks (a fact the board did not have before, other than an open
//! link: an unfinished route is the AI's to-do list, never a refusal). Its lines are appended to `layout.core.star`,
//! one per line, under one route id (`NET-k.1`, `NET-k.2`, …). Rip removes copper lines by id, route id, link or net,
//! every other byte of the file kept. Neither writes anything on a refusal or with `--dry`.

use crate::copper::{placed, PlacementSource};
use crate::place::load;
use pcbc_judge::draw::{route_id, Move, Request};
use pcbc_judge::{Change, Judge, Open};
use pcbc_model::Fact;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn core_path(board: &Path) -> PathBuf {
    board.parent().unwrap_or(Path::new(".")).join(pcbc_lang::LAYOUT_CORE_FILE)
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// The board loaded, placed (the cache reused when its key holds) and judged: the facts that stop it, else the judge.
struct Board {
    judge: Judge,
    core_text: String,
    taken: BTreeSet<String>,
    placement: PlacementSource,
    ms: BTreeMap<String, f64>,
}

fn open_board(board: &Path, build: &str, facts: &mut Vec<Fact>) -> Option<Board> {
    let t = Instant::now();
    let l = load(board);
    let mut ms_ = BTreeMap::from([("load".to_string(), ms(t))]);
    if l.stopped {
        facts.extend(l.facts.iter().filter(|f| f.is_error()).cloned());
        facts.push(Fact::error(
            "route.not_routed",
            "the circuit does not load clean (the errors above): no copper is drawn or ripped",
        ));
        return None;
    }
    let path = core_path(board);
    let core_text = std::fs::read_to_string(&path).unwrap_or_default();
    if let Err(e) = pcbc_lang::edit::copper_statements(&core_text) {
        facts.push(Fact::error(
            "draw.core",
            format!("{} does not parse ({e}): nothing is written into it", pcbc_lang::LAYOUT_CORE_FILE),
        ));
        return None;
    }
    let (placed, source, pf) = placed(board, &l, build);
    facts.extend(pf);
    ms_.insert("placement".into(), source.ms);
    let t = Instant::now();
    let judge = Judge::new(&l.design, l.compiled.as_ref(), &placed, &l.layout.core);
    ms_.insert("judge".into(), ms(t));
    let taken = l
        .layout
        .core
        .tracks
        .iter()
        .map(|t| t.id.clone())
        .chain(l.layout.core.vias.iter().map(|v| v.id.clone()))
        .collect();
    Some(Board { judge, core_text, taken, placement: source, ms: ms_ })
}

/// What `pcbc draw` is asked.
#[derive(Clone, Debug, Default)]
pub struct DrawArgs {
    pub request: Request,
    /// Judge and report; write nothing.
    pub dry: bool,
}

/// One `pcbc draw`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct DrawRun {
    /// Draw's own facts (every move, stub, corner, via and link), then the judge's new findings on the copper.
    pub facts: Vec<Fact>,
    /// The copper was refused (or the request could not be read): nothing was written.
    pub refused: bool,
    pub written: bool,
    /// The route id the lines carry (`NET-k`); `pcbc rip` takes it back whole.
    pub route: Option<String>,
    pub lines: Vec<String>,
    pub moves: Vec<Move>,
    /// Each polyline's link (None: the net's off-path copper).
    pub links: Vec<Option<String>>,
    /// The net's open items before and after (the after as if written, under --dry).
    pub open_before: Vec<Open>,
    pub open_after: Vec<Open>,
    /// Links the copper joined.
    pub closed: Vec<String>,
    pub placement: Option<PlacementSource>,
    /// Milliseconds: load, placement, judge (the whole board), draw (the geometry), apply (the incremental judgement),
    /// write.
    pub ms: BTreeMap<String, f64>,
}

impl DrawRun {
    pub fn ok(&self) -> bool {
        !self.refused && !self.facts.iter().any(Fact::is_error)
    }
}

fn open_of(j: &Judge, net: &str) -> Vec<Open> {
    j.open().into_iter().filter(|o| o.net == net).collect()
}

/// Draw the AI's polylines on `board`'s copper and write them into its `layout.core.star` unless they break a rule.
pub fn draw(board: &Path, build: &str, args: &DrawArgs) -> DrawRun {
    let mut run = DrawRun::default();
    let Some(mut b) = open_board(board, build, &mut run.facts) else {
        run.refused = true;
        return run;
    };
    run.placement = Some(b.placement.clone());
    run.ms = b.ms.clone();
    let req = &args.request;
    let id = route_id(&req.net, &b.taken);
    let first_line = b.core_text.lines().count() as u32 + 1;
    let t = Instant::now();
    let drawn = pcbc_judge::draw::draw(&b.judge, req, &id, first_line);
    run.ms.insert("draw".into(), ms(t));
    let mut drawn = match drawn {
        Ok(d) => d,
        Err(f) => {
            run.facts = f;
            run.refused = true;
            return run;
        }
    };
    run.facts.append(&mut drawn.facts);
    run.moves = std::mem::take(&mut drawn.moves);
    run.links = std::mem::take(&mut drawn.links);
    run.lines = drawn.lines.clone();
    run.route = Some(id);
    run.open_before = open_of(&b.judge, &req.net);
    // The copper as the judge lays it (an omitted width is the link's compiled one), judged against the board.
    let t = Instant::now();
    let laid = pcbc_judge::draw::lay(&mut b.judge, &drawn);
    run.ms.insert("apply".into(), ms(t));
    run.facts.extend(laid.notes);
    let broke = laid.broke;
    run.open_after = open_of(&b.judge, &req.net);
    let still: BTreeSet<Option<String>> = run.open_after.iter().map(|o| o.link.clone()).collect();
    run.closed = run
        .open_before
        .iter()
        .filter(|o| o.link.is_some() && !still.contains(&o.link))
        .filter_map(|o| o.link.clone())
        .collect();
    if !broke.is_empty() {
        run.facts.push(Fact::error(
            "draw.refused",
            format!(
                "the snapped copper of {} breaks {} rule(s) the board kept before (the facts below); nothing is written",
                run.route.as_deref().unwrap_or_default(),
                broke.len()
            ),
        ));
        run.facts.extend(broke);
        run.refused = true;
        return run;
    }
    if !args.dry {
        let t = Instant::now();
        let text = pcbc_lang::edit::append_lines(&b.core_text, &run.lines);
        match std::fs::write(core_path(board), text) {
            Ok(()) => run.written = true,
            Err(e) => {
                run.facts.push(Fact::error("stage.write", format!("writing {}: {e}", core_path(board).display())))
            }
        }
        run.ms.insert("write".into(), ms(t));
    }
    run
}

/// One `pcbc rip`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct RipRun {
    pub facts: Vec<Fact>,
    /// The lines removed: id, line number, text.
    pub removed: Vec<(String, usize, String)>,
    pub written: bool,
    /// The open items of the nets the lines were on, before and after.
    pub open_before: Vec<Open>,
    pub open_after: Vec<Open>,
    pub placement: Option<PlacementSource>,
    pub ms: BTreeMap<String, f64>,
}

impl RipRun {
    pub fn ok(&self) -> bool {
        !self.facts.iter().any(Fact::is_error)
    }
}

/// Remove copper lines from `board`'s `layout.core.star`: each target is a line's id, a route id (`LED-1` takes
/// `LED-1.1`, `LED-1.2`, …), a link's key (every line with that `link=`) or a net (every copper line on it). A target
/// naming nothing removes nothing (`rip.none`).
pub fn rip(board: &Path, build: &str, targets: &[String], dry: bool) -> RipRun {
    let mut run = RipRun::default();
    let Some(mut b) = open_board(board, build, &mut run.facts) else { return run };
    run.placement = Some(b.placement.clone());
    run.ms = b.ms.clone();
    let st = pcbc_lang::edit::copper_statements(&b.core_text).unwrap_or_default();
    let mut pick: BTreeSet<usize> = BTreeSet::new();
    for t in targets {
        let dot = format!("{t}.");
        let hits: Vec<usize> = (0..st.len())
            .filter(|k| {
                let s = &st[*k];
                let id = s.id.as_deref().unwrap_or_default();
                id == t
                    || id.starts_with(&dot)
                    || s.link.as_deref() == Some(t.as_str())
                    || s.net.as_deref() == Some(t.as_str())
            })
            .collect();
        if hits.is_empty() {
            run.facts.push(Fact::error(
                "rip.none",
                format!(
                    "{t} is no copper line's id, route id, link or net in {}: nothing is removed",
                    pcbc_lang::LAYOUT_CORE_FILE
                ),
            ));
        }
        pick.extend(hits);
    }
    if run.facts.iter().any(Fact::is_error) {
        return run;
    }
    let chosen: Vec<&pcbc_lang::edit::CopperStatement> = pick.iter().map(|k| &st[*k]).collect();
    let nets: BTreeSet<String> = chosen.iter().filter_map(|s| s.net.clone()).collect();
    run.open_before = b.judge.open().into_iter().filter(|o| nets.contains(&o.net)).collect();
    for s in &chosen {
        let id = s.id.clone().unwrap_or_default();
        let text = b.core_text[s.start..s.end].to_string();
        run.facts.push(
            Fact::note("rip.removed", format!("{id} ({}:{}) removed", pcbc_lang::LAYOUT_CORE_FILE, s.line))
                .items([id.clone()]),
        );
        run.removed.push((id, s.line, text));
    }
    let t = Instant::now();
    b.judge.apply(Change { remove: run.removed.iter().map(|r| r.0.clone()).collect(), ..Default::default() });
    run.ms.insert("apply".into(), ms(t));
    run.open_after = b.judge.open().into_iter().filter(|o| nets.contains(&o.net)).collect();
    if !dry {
        let text = pcbc_lang::edit::remove_statements(&b.core_text, &chosen);
        match std::fs::write(core_path(board), text) {
            Ok(()) => run.written = true,
            Err(e) => {
                run.facts.push(Fact::error("stage.write", format!("writing {}: {e}", core_path(board).display())))
            }
        }
    }
    run
}
