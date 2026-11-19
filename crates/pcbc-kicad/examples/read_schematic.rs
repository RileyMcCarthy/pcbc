//! Read KiCad projects' schematics and report what the reader holds and how long the read takes:
//! `cargo run --release -p pcbc-kicad --example read_schematic -- <project directory>…`. Each directory holds one
//! `.kicad_pro`; its root sheet is the one of its stem and every other `.kicad_sch` in it is a sub-sheet. The time is
//! the median of 21 reads of the files already in memory (the parse, the graph, the names).

use pcbc_kicad::files::{KicadProject, ProjectFile};
use pcbc_kicad::schematic;
use std::path::Path;
use std::time::Instant;

fn file(dir: &Path, name: &str) -> ProjectFile {
    let bytes = std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{}/{name}: {e}", dir.display()));
    ProjectFile { name: name.into(), sha: String::new(), bytes }
}

fn main() {
    for arg in std::env::args().skip(1) {
        let dir = Path::new(&arg);
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        let Some(pro) = names.iter().find(|n| n.ends_with(".kicad_pro")) else {
            println!("{arg}: no .kicad_pro");
            continue;
        };
        let stem = pro.trim_end_matches(".kicad_pro").to_string();
        let root = format!("{stem}.kicad_sch");
        let project = KicadProject {
            dir: dir.to_path_buf(),
            pro: file(dir, pro),
            pcb: None,
            sch: file(dir, &root),
            sheets: names.iter().filter(|n| n.ends_with(".kicad_sch") && **n != root).map(|n| file(dir, n)).collect(),
            dru: None,
            stem,
        };
        let mut times = Vec::new();
        let mut read = None;
        for _ in 0..21 {
            let t = Instant::now();
            let s = schematic::read(&project);
            times.push(t.elapsed().as_secs_f64() * 1e3);
            read = Some(s);
        }
        times.sort_by(f64::total_cmp);
        match read.unwrap() {
            Ok(s) => {
                let pins: usize = s.parts.values().map(|p| p.pins.len()).sum();
                println!(
                    "{arg}: {} instances, {} parts, {} pins, {} nets, {} facts; median {:.3} ms (min {:.3}, max {:.3})",
                    s.instances.len(),
                    s.parts.len(),
                    pins,
                    s.nets.len(),
                    s.facts.len(),
                    times[10],
                    times[0],
                    times[20]
                );
            }
            Err(f) => println!("{arg}: {}", f.message),
        }
    }
}
