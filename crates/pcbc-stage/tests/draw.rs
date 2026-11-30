//! `pcbc draw` and `pcbc rip` on example copies (docs/rust-architecture.md §25): draw appends its lines to
//! layout.core.star under one route id and writes nothing when the copper breaks a rule (or with --dry); rip takes lines
//! back by id, route id, link or net, every other byte of the file kept; blinky is routed whole with the two commands.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);
const BUILD: &str = "test";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let (p, name) = (e.path(), e.file_name());
        if name == "layout" || name == "golden" {
            continue;
        }
        if p.is_dir() {
            copy(&p, &to.join(&name));
        } else {
            std::fs::copy(&p, to.join(&name)).unwrap();
        }
    }
}

fn example(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name);
    let dir =
        std::env::temp_dir().join(format!("pcbc-draw-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&root, &dir);
    dir.join(format!("{name}.star"))
}

fn core(board: &Path) -> String {
    std::fs::read_to_string(board.parent().unwrap().join("layout.core.star")).unwrap_or_default()
}

fn draw(board: &Path, net: &str, pts: &str, dry: bool) -> pcbc_stage::draw::DrawRun {
    let request = pcbc_judge::draw::Request {
        net: net.into(),
        polylines: pcbc_judge::draw::parse_pts(pts).unwrap(),
        ..Default::default()
    };
    pcbc_stage::draw::draw(board, BUILD, &pcbc_stage::draw::DrawArgs { request, dry })
}

fn rip(board: &Path, t: &[&str]) -> pcbc_stage::draw::RipRun {
    pcbc_stage::draw::rip(board, BUILD, &t.iter().map(|s| s.to_string()).collect::<Vec<_>>(), false)
}

/// Blinky routed with draw alone: LED pad to pad, GND's pad down a via to its B.Cu plane; then nothing is open and
/// the judge finds no error. Rip takes each route back by its route id or its net, and the file is the one it was,
/// byte for byte. Fails when draw writes nothing, writes elsewhere, or rip removes the wrong bytes.
#[test]
fn blinky_is_routed_by_draw_and_ripped_back() {
    let board = example("blinky");
    let t0 = core(&board);
    let led = draw(&board, "LED", "R1.2;D1.1", false);
    assert!(led.ok() && led.written, "{:#?}", led.facts);
    assert_eq!(led.route.as_deref(), Some("LED-1"));
    assert_eq!(core(&board), format!("{t0}{}\n", led.lines.join("\n")));
    assert!(led.open_before.iter().any(|o| o.net == "LED") && led.open_after.is_empty(), "{:#?}", led.open_after);
    let gnd = draw(&board, "GND", "D1.2;0.05,-1.2@B.Cu", false);
    assert!(gnd.ok() && gnd.written, "{:#?}", gnd.facts);
    assert_eq!(gnd.lines.len(), 2, "a track and its via: {:#?}", gnd.lines);
    assert!(gnd.open_before.iter().any(|o| o.net == "GND"), "the plane is a piece GND's pad does not reach");
    let j = pcbc_stage::copper::judge(&board, BUILD);
    assert!(
        j.ok() && j.open.is_empty(),
        "{:#?} {:#?}",
        j.open,
        j.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>()
    );
    // A second LED route takes the next id.
    let again = draw(&board, "LED", "R1.2;2.89,-1;1.55,-1;D1.1", true);
    assert_eq!(again.route.as_deref(), Some("LED-2"));
    assert!(!again.written && core(&board).matches("Track(").count() == 2, "--dry writes nothing");
    let r = rip(&board, &["LED-1"]);
    assert!(r.ok() && r.removed.len() == 1, "{:#?}", r.facts);
    assert!(r.open_after.iter().any(|o| o.net == "LED"));
    let r = rip(&board, &["GND"]);
    assert_eq!(r.removed.len(), 2);
    assert_eq!(core(&board), t0, "every other byte kept");
    let none = rip(&board, &["LED-9"]);
    assert!(none.facts.iter().any(|f| f.code == "rip.none") && !none.written);
}

/// Copper that breaks a rule is refused with the judge's facts and writes nothing: LED run onto GND's pad. Fails when
/// draw writes a refused drawing or refuses without saying what broke.
#[test]
fn a_refused_drawing_writes_nothing() {
    let board = example("blinky");
    let t0 = core(&board);
    let r = draw(&board, "LED", "R1.2;0.05,0", false);
    assert!(r.refused && !r.written, "{:#?}", r.facts);
    assert!(r.facts.iter().any(|f| f.code == "draw.refused"));
    assert!(r.facts.iter().any(|f| f.code == "judge.clearance" && f.message.contains("D1.2")), "{:#?}", r.facts);
    assert_eq!(core(&board), t0);
}

/// A link whose width compile does not derive (buck's SW: no temp_rise_c) has no width to lay: the line must write
/// one, so a drawing without --width is refused with the fact, and with one it is laid as written, its link inferred
/// from its end pads; rip takes it back by its link. Fails when an underived width is silently replaced.
#[test]
fn an_underived_width_must_be_written() {
    let board = example("buck");
    let t0 = core(&board);
    let r = draw(&board, "SW", "U1.SW;L1.1", false);
    assert!(r.refused && r.facts.iter().any(|f| f.code == "copper.width_unknown"), "{:#?}", r.facts);
    assert_eq!(core(&board), t0);
    let request = pcbc_judge::draw::Request {
        net: "SW".into(),
        // Up out of U1.SW between U1's rows, across, into L1.1 (straight across at y 1.1 would run over U1.GND).
        polylines: pcbc_judge::draw::parse_pts("U1.SW;0.3,0;-1.8,0;L1.1").unwrap(),
        width: Some(600_000),
        ..Default::default()
    };
    let r = pcbc_stage::draw::draw(&board, BUILD, &pcbc_stage::draw::DrawArgs { request, dry: false });
    assert!(r.written, "{:#?}", r.facts.iter().filter(|f| f.is_error()).collect::<Vec<_>>());
    assert_eq!(r.links, [Some("U1.SW->L1.1".to_string())]);
    assert!(r.closed.contains(&"U1.SW->L1.1".to_string()), "{:?}", r.closed);
    assert!(r.lines[0].contains("width=0.6") && r.lines[0].contains("link=\"U1.SW->L1.1\""), "{}", r.lines[0]);
    let back = rip(&board, &["U1.SW->L1.1"]);
    assert!(back.ok() && back.removed.len() == 1, "{:#?}", back.facts);
    assert_eq!(core(&board), t0);
}
