//! Read KiCad boards and report what the reader holds, the facts it found (grouped by code, severity and field) and
//! how long the read takes: `cargo run --release -p pcbc-kicad --example read_board -- <board.kicad_pcb>…`.
//! The time is the median of 21 reads of the text already in memory (parse, spans, the board, its outline). With
//! `PCBC_DUMP_DIR` set, each board as read is also written there in its Debug form, named by its path with `/` as
//! `__` and `.debug` added, for comparing two saves of one board (stage N's `cmp_dump.py`).

use pcbc_kicad::pcb;
use std::collections::BTreeMap;
use std::time::Instant;

fn main() {
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let mut times = Vec::new();
        let mut board = None;
        for _ in 0..21 {
            let t = Instant::now();
            let b = pcb::read(&text, &name);
            times.push(t.elapsed().as_secs_f64() * 1e3);
            board = Some(b);
        }
        times.sort_by(f64::total_cmp);
        let b = match board.unwrap() {
            Ok(b) => b,
            Err(f) => {
                println!("{path}: {f}");
                continue;
            }
        };
        if let Ok(dir) = std::env::var("PCBC_DUMP_DIR") {
            let file =
                std::path::Path::new(&dir).join(format!("{}.debug", path.trim_start_matches('/').replace('/', "__")));
            std::fs::write(&file, format!("{b:#?}\n")).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        }
        let pads: usize = b.footprints.iter().map(|f| f.pads.len()).sum();
        let fill_pts: usize = b.zones.iter().flat_map(|z| &z.fills).map(|f| f.pts.len()).sum();
        println!(
            "{path}: version {} | {} bytes | {} copper layers | {} footprints, {pads} pads, {} tracks, {} vias, {} zones ({} saved fills, {fill_pts} fill vertices), {} groups, {} outline loops, {} nets | read {:.2} ms (median of 21; min {:.2}, max {:.2})",
            b.version,
            text.len(),
            b.copper.len(),
            b.footprints.len(),
            b.tracks.len(),
            b.vias.len(),
            b.zones.len(),
            b.zones.iter().map(|z| z.fills.len()).sum::<usize>(),
            b.groups.len(),
            b.outline.len(),
            b.nets.len(),
            times[10],
            times[0],
            times[20],
        );
        let mut grouped: BTreeMap<(String, String, String), (usize, u32)> = BTreeMap::new();
        for f in &b.facts {
            let field = f.items.get(1).cloned().unwrap_or_default();
            let e = grouped
                .entry((f.code.clone(), format!("{:?}", f.severity), field))
                .or_insert((0, f.at.as_ref().map_or(0, |s| s.line)));
            e.0 += 1;
        }
        for ((code, sev, field), (n, line)) in grouped {
            println!("  {sev} {code} {field}: {n} (first at line {line})");
        }
    }
}
