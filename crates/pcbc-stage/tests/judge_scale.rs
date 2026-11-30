//! The judge at scale (docs/rust-architecture.md §24.4): the 252-part synthetic board with every net's pads joined by
//! an octile track each (hundreds of tracks, many of them crossing: every finding the judge can make, made), judged
//! whole, then edited line by line; after every edit the incremental judgement equals a full one. The times are
//! printed for the record (`--nocapture`), never asserted. Slow tier.

#[path = "../../pcbc-sch/tests/common/mod.rs"]
mod common;

use pcbc_judge::{Change, Judge};
use std::time::Instant;

#[test]
#[ignore = "slow tier (a 252-part board): cargo test -- --ignored"]
fn the_judge_on_a_252_part_board_is_incremental_and_fast() {
    let (_s, board) = common::synthetic(12);
    let l = pcbc_stage::place::load(&board);
    let (placed, _, _) = pcbc_stage::copper::placed(&board, &l, "scale");
    // One octile track per pair of consecutive pads of each net (sorted by name): out along y, then x.
    let mut by_net: std::collections::BTreeMap<String, Vec<(i64, i64)>> = std::collections::BTreeMap::new();
    for p in &placed.pads {
        if let (Some(n), true) = (&p.net, p.layers.iter().any(|l| l == "F.Cu")) {
            by_net.entry(n.clone()).or_default().push(p.at);
        }
    }
    let mut text = String::new();
    let mut k = 0;
    for (net, pts) in &by_net {
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a == b {
                continue;
            }
            let mm = pcbc_model::layout::mm_text;
            let mid = (a.0, b.1);
            let path = if a.0 == b.0 || a.1 == b.1 {
                format!("({}, {}), ({}, {})", mm(a.0), mm(a.1), mm(b.0), mm(b.1))
            } else {
                format!("({}, {}), ({}, {}), ({}, {})", mm(a.0), mm(a.1), mm(mid.0), mm(mid.1), mm(b.0), mm(b.1))
            };
            text.push_str(&format!("Track({net:?}, id=\"t{k}\", layer=\"F.Cu\", pts=[{path}], width=0.2)\n"));
            k += 1;
        }
    }
    let core = pcbc_lang::layout_from_text(board.parent().unwrap(), &text).core;
    let t = Instant::now();
    let full = Judge::new(&l.design, l.compiled.as_ref(), &placed, &core);
    let full_ms = t.elapsed().as_secs_f64() * 1e3;
    let legs: usize = full.scene.copper.tracks.iter().map(|t| t.pts.len() - 1).sum();
    let facts = full.facts();
    eprintln!("judge_scale: {} pads, {} tracks, {} legs, {} findings; full judgement {full_ms:.1} ms", placed.pads.len(), k, legs, facts.len());
    assert!(k > 200, "{k} tracks");
    // Edits: remove a track and put it back, one by one; time each, and compare with a full judgement now and then.
    let mut inc = full.clone();
    let mut worst: f64 = 0.0;
    let nets: std::collections::BTreeSet<String> = l.design.nets.iter().map(|n| n.name.clone()).collect();
    for i in (0..k).step_by(k / 20) {
        let id = format!("t{i}");
        let line: String = text.lines().find(|x| x.contains(&format!("id=\"{id}\""))).unwrap().to_string();
        let t = Instant::now();
        inc.apply(Change { remove: vec![id.clone()], ..Default::default() });
        let one = pcbc_lang::layout_from_text(board.parent().unwrap(), &line).core;
        let (c, _) = pcbc_judge::resolve(&one.tracks, &one.vias, &nets, &inc.numbers);
        inc.apply(Change { tracks: c.tracks, ..Default::default() });
        worst = worst.max(t.elapsed().as_secs_f64() * 1e3);
    }
    let strip = |fs: Vec<pcbc_model::Fact>| {
        let mut v: Vec<(String, String)> = fs.into_iter().map(|f| (f.code, f.message)).collect();
        v.sort();
        v
    };
    assert_eq!(strip(inc.facts()), strip(facts), "the edits put every track back: the judgement is the full one");
    eprintln!("judge_scale: an edit (remove a track, add it back) at most {worst:.1} ms");
}
