//! Committed goldens (owner, 2026-10-19): each example's `schematic.gen.star` and `layout.gen.star`, as `pcbc sch` and
//! `pcbc place` write them without KiCad, are kept under `examples/<board>/golden/`. The test regenerates both from
//! copies of the examples and fails naming every changed line; `PCBC_UPDATE_GOLDENS=1 cargo test -p pcbc-stage --test
//! goldens` rewrites them (the explicit update switch), and the diff is then reviewed like any other.

#[path = "../../pcbc-sch/tests/common/mod.rs"]
mod common;

use common::{example, root};

const EXAMPLES: [&str; 4] = ["blinky", "buck", "c3_usb", "node"];
const FILES: [&str; 2] = ["schematic.gen.star", "layout.gen.star"];

/// The changed lines between two texts: a longest-common-subsequence line diff, each line numbered in its own text
/// (`-` the golden's, `+` the new one's).
fn changed_lines(old: &str, new: &str) -> Vec<String> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let (n, m) = (a.len(), b.len());
    let mut lcs = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push(format!("+ {}: {}", j + 1, b[j]));
            j += 1;
        } else {
            out.push(format!("- {}: {}", i + 1, a[i]));
            i += 1;
        }
    }
    out
}

/// Each example's gen files, written by the two stages (no KiCad) into a copy.
fn regenerate(name: &str) -> Vec<(String, String)> {
    let (_s, board) = example(name);
    let sch = pcbc_stage::sch::run(&board, &pcbc_stage::sch::Options { kicad: false }, "0", "golden");
    assert!(sch.ok(), "{name}: pcbc sch: {:#?}", sch.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    let place = pcbc_stage::place::run(&board, &pcbc_stage::place::Options { kicad: false }, "0", "golden");
    assert!(place.ok(), "{name}: pcbc place: {:#?}", place.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    let dir = board.parent().unwrap().join("layout").join(name);
    vec![
        (FILES[0].to_string(), std::fs::read_to_string(dir.join(FILES[0])).unwrap()),
        (FILES[1].to_string(), std::fs::read_to_string(dir.join("placed").join(FILES[1])).unwrap()),
    ]
}

#[test]
fn the_examples_gen_files_are_their_goldens() {
    let update = std::env::var("PCBC_UPDATE_GOLDENS").is_ok_and(|v| v == "1");
    let mut failures = Vec::new();
    for name in EXAMPLES {
        for (file, text) in regenerate(name) {
            let golden = root().join("examples").join(name).join("golden").join(&file);
            if update {
                std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
                std::fs::write(&golden, &text).unwrap();
                continue;
            }
            let want = std::fs::read_to_string(&golden)
                .unwrap_or_else(|_| panic!("{}: no golden; PCBC_UPDATE_GOLDENS=1 writes it", golden.display()));
            let changed = changed_lines(&want, &text);
            if !changed.is_empty() {
                let shown: Vec<&String> = changed.iter().take(40).collect();
                failures.push(format!(
                    "examples/{name}/golden/{file}: {} line(s) changed{}\n{}",
                    changed.len(),
                    if changed.len() > shown.len() { " (the first 40)" } else { "" },
                    shown.iter().map(|s| format!("    {s}")).collect::<Vec<_>>().join("\n")
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}\n(PCBC_UPDATE_GOLDENS=1 rewrites the goldens)", failures.join("\n"));
}

/// The diff names each changed line by its number in its own text.
#[test]
fn a_changed_line_is_named_by_its_number() {
    let d = changed_lines("a\nb\nc\n", "a\nB\nc\nd\n");
    assert_eq!(d, vec!["+ 2: B", "- 2: b", "+ 4: d"]);
}
