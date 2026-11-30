//! The place stage on the 252-part synthetic board (twelve sensor channels on the node example's parts), every part a
//! draft: nothing placed illegally, every origin on the grid, no two keeps sharing area, every part whose orientation
//! matters marked. Slow tier (`cargo test -- --ignored`): a big board.

#[path = "../../pcbc-sch/tests/common/mod.rs"]
mod common;

#[test]
#[ignore = "slow tier (a 252-part board): cargo test -- --ignored"]
fn a_252_part_board_places_every_part_legally_and_marks_every_part_that_needs_it() {
    let (_s, board) = common::synthetic(12);
    let run = pcbc_stage::place::run(&board, &pcbc_stage::place::Options { kicad: false }, "0", "big");
    let errors: Vec<String> =
        run.facts.iter().filter(|f| f.is_error()).map(|f| format!("[{}] {}", f.code, f.message)).collect();
    assert!(errors.is_empty(), "{errors:#?}");
    let rec = run.record.expect("a record");
    assert!(rec.parts.len() >= 252, "{}", rec.parts.len());
    let boxes: Vec<(String, (f64, f64, f64, f64))> =
        rec.parts.iter().map(|p| (p.reference.clone(), p.courtyard.expect("placed"))).collect();
    for p in &rec.parts {
        let (x, y) = p.at.unwrap();
        let on = |v: f64| ((v * 1e6).round() as i64).rem_euclid(50_000) == 0;
        assert!(on(x) && on(y), "{} at ({x}, {y})", p.reference);
    }
    for i in 0..boxes.len() {
        for j in i + 1..boxes.len() {
            let (a, b) = (boxes[i].1, boxes[j].1);
            assert!(!(a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3), "{} and {} share area", boxes[i].0, boxes[j].0);
        }
    }
    for m in rec.marks.iter().filter(|m| m.need == "required") {
        assert_ne!(m.by, "none", "{} has no mark", m.reference);
    }
}
