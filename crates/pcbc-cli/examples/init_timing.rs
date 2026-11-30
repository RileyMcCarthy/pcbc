//! What `pcbc spec init` costs (docs/rust-architecture.md §32.18 M3: init ≤ 20 ms per corpus sheet): for each project
//! directory given, its project file and sheets are copied into a fresh workspace and their circuit exported once (the
//! miss, not counted). Then, 21 times each, the median of: init alone on the read circuit and library
//! (`pcbc_check::init::init`); the part library's load (`pcbc_lang::load_library` on `<library dir>`); and the whole
//! command on a cache hit, the file write aside (the project walk, the cached circuit, the library, init).
//!
//! `cargo run --release -p pcbc-cli --example init_timing -- <library dir> <project dir> …`

use pcbc_check::init::{init, Fab};
use pcbc_ext::{circuit, project, Workspace};
use std::path::Path;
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
    let mut args = std::env::args().skip(1);
    let library_dir = args.next().expect("a library directory, then project directories");
    for dir in args {
        let ws = Workspace::new("init-timing").unwrap();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let f = e.file_name().to_string_lossy().into_owned();
            if f.ends_with(".kicad_sch") || f.ends_with(".kicad_pro") {
                ws.write(&f, &std::fs::read(e.path()).unwrap()).unwrap();
            }
        }
        let first = circuit::read(&project::read(ws.path()).unwrap().0, &cli).unwrap();
        assert!(!first.cached);
        let library = pcbc_lang::load_library(Path::new(&library_dir));
        let (mut alone, mut loads, mut whole) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..21 {
            let t = Instant::now();
            let i = init(&first.circuit, &library, &Fab::Gap);
            alone.push(ms(t));
            assert!(!i.text.is_empty());
            let t = Instant::now();
            let lib = pcbc_lang::load_library(Path::new(&library_dir));
            loads.push(ms(t));
            assert_eq!(lib.parts.len(), library.parts.len());
            let t = Instant::now();
            let (p, _) = project::read(ws.path()).unwrap();
            let hit = circuit::read(&p, &cli).unwrap();
            let lib = pcbc_lang::load_library(Path::new(&library_dir));
            let i = init(&hit.circuit, &lib, &Fab::Gap);
            whole.push(ms(t));
            assert!(hit.cached && !i.nets.is_empty());
        }
        println!(
            "{dir}: parts {} nets {}: init {:.3} ms; library ({} entries) {:.2} ms; the command on a hit {:.2} ms",
            first.circuit.parts.len(),
            first.circuit.nets.len(),
            median(alone),
            library.parts.len(),
            median(loads),
            median(whole)
        );
    }
}
