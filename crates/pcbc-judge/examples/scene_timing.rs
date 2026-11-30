//! How long a KiCad board takes to become the judge's scene and its contact graphs, and to be judged with its links
//! inferred (docs/rust-architecture.md §25.17's 15 ms per corpus board for read, normalisation and the contact graph):
//! `cargo run --release -p pcbc-judge --example scene_timing -- <example.star> <board.kicad_pcb>…`. The circuit
//! (`examples/<name>/<name>.star`) gives the copper layers and the Paths. Each time is the median of 21 runs on text
//! already in memory: the read (`pcbc_kicad::pcb::read`), the normalisation (`pcbc_judge::read`), every net's contact
//! graph (`links::Graph::of`, on the judged scene), and the whole judgement (`Judge::inferred`: the scene, every
//! rule, the inference).

use pcbc_judge::judge::CELL;
use pcbc_judge::links::Graph;
use pcbc_judge::numbers::Numbers;
use pcbc_judge::{read, Judge};
use std::path::Path;
use std::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn time<T>(f: impl Fn() -> T) -> (f64, T) {
    let mut times = Vec::new();
    let mut out = None;
    for _ in 0..21 {
        let t = Instant::now();
        out = Some(f());
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    (median(times), out.expect("ran"))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let star = args.next().expect("a circuit");
    let design = pcbc_lang::load_board(Path::new(&star));
    let r = pcbc_check::check(&design);
    let c = pcbc_compile::compile(&design, &r.verdicts, &r.unresolved).expect("the circuit compiles");
    let n = Numbers::of(&design, Some(&c.compiled), &[]);
    for path in args {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let (t_read, k) = time(|| pcbc_kicad::pcb::read(&text, &path).expect("reads"));
        let (t_norm, rd) = time(|| read::read(&k, &n.copper));
        let j = Judge::inferred(n.clone(), &rd.board, rd.copper.clone(), CELL);
        let nets: Vec<String> = j.scene.by_net.keys().cloned().collect();
        let (t_graph, edges) = time(|| nets.iter().map(|net| Graph::of(&j, net).touches.len()).sum::<usize>());
        let (t_judge, _) = time(|| Judge::inferred(n.clone(), &rd.board, rd.copper.clone(), CELL));
        println!(
            "{path}: {} tracks, {} vias, {} fills, {} touches | read {t_read:.2} ms, normalise {t_norm:.2} ms, contact graphs {t_graph:.2} ms: {:.2} ms | judged with links inferred {t_judge:.2} ms",
            rd.copper.tracks.len(),
            rd.copper.vias.len(),
            rd.board.fills.len(),
            edges,
            t_read + t_norm + t_graph
        );
    }
}
