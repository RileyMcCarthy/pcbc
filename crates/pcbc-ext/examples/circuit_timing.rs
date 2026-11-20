//! The circuit's cost, a miss and a hit (docs/rust-architecture.md §32.6): for each project directory given, its
//! project file and sheets are copied into a fresh workspace, read once (a miss: KiCad's export, run by the kicad-cli
//! `circuit::kicad` finds), then read 21 times from the cache (hits). Printed per project: the miss, and the hits'
//! median, with and without the project read (`project::read`: the walk to every sheet and each file's sha-256).
//!
//! `cargo run --release -p pcbc-ext --example circuit_timing -- <project dir> …`

use pcbc_ext::{circuit, project, Workspace};
use std::time::Instant;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn main() {
    let cli = circuit::kicad().unwrap_or_else(|f| panic!("{}: {}", f.code, f.message));
    for dir in std::env::args().skip(1) {
        let ws = Workspace::new("circuit-timing").unwrap();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let f = e.file_name().to_string_lossy().into_owned();
            if f.ends_with(".kicad_sch") || f.ends_with(".kicad_pro") {
                ws.write(&f, &std::fs::read(e.path()).unwrap()).unwrap();
            }
        }
        let t = Instant::now();
        let (p, _) = project::read(ws.path()).unwrap();
        let miss = circuit::read(&p, &cli).unwrap();
        let miss_ms = ms(t);
        assert!(!miss.cached);
        let (mut with_read, mut alone) = (Vec::new(), Vec::new());
        for _ in 0..21 {
            let t = Instant::now();
            let (p, _) = project::read(ws.path()).unwrap();
            let read_ms = ms(t);
            let t = Instant::now();
            let hit = circuit::read(&p, &cli).unwrap();
            let hit_ms = ms(t);
            assert!(hit.cached && hit.circuit == miss.circuit);
            with_read.push(read_ms + hit_ms);
            alone.push(hit_ms);
        }
        println!(
            "{dir}: kicad {} parts {} nets {}: miss {miss_ms:.0} ms; hit median {:.3} ms with the project read, {:.3} ms without",
            miss.circuit.kicad,
            miss.circuit.parts.len(),
            miss.circuit.nets.len(),
            median(with_read),
            median(alone)
        );
    }
}
