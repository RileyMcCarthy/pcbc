//! The route stage and `pcbc judge` on an example copy (docs/rust-architecture.md §24.7): a link drawn as a core line
//! is joined and carried by the routed board in its group; the placement is reused across copper edits and recomputed
//! when a placement decision changes; with KiCad, the routed board's rules are read (the canary), the drawn link is no
//! unconnected item, and KiCad's clearance findings name the nets the judge's do; gen's decision lines are a fixed
//! point.

use pcbc_model::{Property, Stage, Status};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static N: AtomicUsize = AtomicUsize::new(0);
const BUILD: &str = "test";

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        let name = e.file_name();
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

/// A fresh copy of an example; its board file.
fn example(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name);
    let dir = std::env::temp_dir().join(format!("pcbc-route-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    copy(&root, &dir);
    dir.join(format!("{name}.star"))
}

fn mm(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// buck's switch-node link drawn from U1.SW to L1.1: down the first pad's axis, then across into the second's.
fn draw_sw(board: &Path) -> String {
    let run = pcbc_stage::copper::judge(board, BUILD);
    let o = run.open.iter().find(|o| o.link.as_deref() == Some("U1.SW->L1.1")).expect("the SW link is open");
    let (a, b) = (o.from[0].at, o.to[0].at);
    let pts = if a.0 == b.0 || a.1 == b.1 {
        format!("({}, {}), ({}, {})", mm(a.0), mm(a.1), mm(b.0), mm(b.1))
    } else {
        format!("({}, {}), ({}, {}), ({}, {})", mm(a.0), mm(a.1), mm(a.0), mm(b.1), mm(b.0), mm(b.1))
    };
    let line = format!("Track(\"SW\", id=\"SW-1\", layer=\"F.Cu\", pts=[{pts}], width=0.6, link=\"U1.SW->L1.1\")\n");
    let core = board.parent().unwrap().join("layout.core.star");
    let mut text = std::fs::read_to_string(&core).unwrap();
    text.push_str(&line);
    std::fs::write(&core, text).unwrap();
    line
}

#[test]
fn a_drawn_link_is_joined_and_the_routed_board_carries_it_in_its_group() {
    let board = example("buck");
    draw_sw(&board);
    let run = pcbc_stage::copper::judge(&board, BUILD);
    assert_eq!(run.placement.as_ref().unwrap().source, "reused", "a copper edit keeps the placement");
    assert!(!run.open.iter().any(|o| o.link.as_deref() == Some("U1.SW->L1.1")), "{:#?}", run.open);
    let r = pcbc_stage::copper::run(&board, &pcbc_stage::copper::Options { kicad: false }, "0", BUILD);
    assert!(!r.facts.iter().any(|f| f.code == "route.generator"), "{:#?}", r.facts.iter().filter(|f| f.code.starts_with("route")).collect::<Vec<_>>());
    let dir = board.parent().unwrap().join("layout/buck/routed");
    let gen = std::fs::read_to_string(dir.join("layout.gen.star")).unwrap();
    let pcb = std::fs::read_to_string(dir.join("layout.kicad_pcb")).unwrap();
    assert!(gen.lines().any(|l| l.starts_with("Segment(") && l.contains("width=0.6")), "{gen}");
    assert!(gen.lines().any(|l| l.starts_with("Zone(\"GND\", layer=\"B.Cu\"")), "the GND plane as a zone: {gen}");
    assert!(pcb.contains("(group \"pcbc:link:SW:U1.SW>L1.1\""), "the link's group");
    assert!(pcb.contains("(stackup"), "the profile's stack");
    let dru = std::fs::read_to_string(dir.join("layout.kicad_dru")).unwrap();
    assert!(dru.contains("pcbc_canary") && dru.contains("track_angles") && dru.contains("via_dangling"), "{dru}");
    let topo = r.verdicts.iter().find(|v| v.req == "Path(SW:U1.SW>L1.1)" && v.property == Property::Topology).unwrap();
    assert_eq!(topo.stage, Stage::Route, "{topo:?}");
    assert_ne!(topo.status, Status::NotChecked, "{topo:?}");
    let other = r.verdicts.iter().find(|v| v.req == "Path(VIN:J_IN.1>C_IN2.1>C_IN1.1>U1.VIN)" && v.property == Property::Topology).unwrap();
    assert_eq!(other.status, Status::Fail, "an open Path fails its topology: {other:?}");
}

#[test]
fn the_placement_is_reused_until_a_placement_decision_changes() {
    let board = example("blinky");
    let core = board.parent().unwrap().join("layout.core.star");
    let first = pcbc_stage::copper::judge(&board, BUILD);
    let second = pcbc_stage::copper::judge(&board, BUILD);
    assert_eq!((first.placement.unwrap().source.as_str(), second.placement.unwrap().source.as_str()), ("recomputed", "reused"));
    // A copper line above every other line moves their spans and changes no placement.
    let text = std::fs::read_to_string(&core).unwrap_or_default();
    std::fs::write(&core, format!("Track(\"LED\", id=\"x\", layer=\"F.Cu\", pts=[(1, 1), (2, 1)])\n{text}")).unwrap();
    assert_eq!(pcbc_stage::copper::judge(&board, BUILD).placement.unwrap().source, "reused");
    // A placement decision does.
    std::fs::write(&core, format!("{}Place(\"R1\", at=(5, 5))\n", std::fs::read_to_string(&core).unwrap())).unwrap();
    assert_eq!(pcbc_stage::copper::judge(&board, BUILD).placement.unwrap().source, "recomputed");
}

/// With KiCad: the rules are read (the canary), the drawn link is no unconnected item, and KiCad's clearance and short
/// findings name exactly the nets the judge's clearance findings name (a short is a clearance of 0 to the judge).
#[test]
#[ignore = "slow tier (kicad-cli)"]
fn kicad_reads_the_rules_and_agrees_with_the_judge() {
    pcbc_ext::KicadCli::find_pinned().unwrap_or_else(|f| panic!("the slow tier needs the pinned kicad-cli: [{}] {}", f.code, f.message));
    let board = example("buck");
    draw_sw(&board);
    // A second, deliberate clearance breach: SW copper beside U1's VIN pad.
    let core = board.parent().unwrap().join("layout.core.star");
    let run = pcbc_stage::copper::judge(&board, BUILD);
    let vin = run.open.iter().find(|o| o.link.as_deref() == Some("C_IN1.1->U1.VIN")).unwrap().to[0].at;
    std::fs::write(
        &core,
        format!(
            "{}Track(\"SW\", id=\"SW-2\", layer=\"F.Cu\", pts=[({}, {}), ({}, {})], width=0.2)\n",
            std::fs::read_to_string(&core).unwrap(),
            mm(vin.0 + 0.6),
            mm(vin.1 - 1.0),
            mm(vin.0 + 0.6),
            mm(vin.1 + 1.0)
        ),
    )
    .unwrap();
    let r = pcbc_stage::copper::run(&board, &pcbc_stage::copper::Options { kicad: true }, "0", BUILD);
    assert!(!r.facts.iter().any(|f| f.code == "route.rules_dropped"), "KiCad read the rules");
    assert!(r.kicad.checked);
    let unconnected: Vec<&pcbc_model::Fact> = r.facts.iter().filter(|f| f.code == "route.unconnected").collect();
    assert!(!unconnected.iter().any(|f| f.message.contains("[SW] of U1") && f.message.contains("[SW] of L1")), "{unconnected:#?}");
    let kicad_nets: std::collections::BTreeSet<String> = r
        .facts
        .iter()
        .filter(|f| f.code == "route.drc" && (f.message.contains("DRC clearance") || f.message.contains("DRC shorting_items")))
        .flat_map(|f| f.items.iter().filter_map(|i| Some(i[i.find('[')? + 1..i.find(']')?].trim_start_matches('/').to_string())).collect::<Vec<_>>())
        .collect();
    let judge = pcbc_stage::copper::judge(&board, BUILD).judge.unwrap();
    let judge_nets = judge.clearance_nets();
    assert!(!judge_nets.is_empty(), "the deliberate breach is found");
    assert_eq!(
        kicad_nets,
        judge_nets,
        "{:#?}",
        r.facts.iter().filter(|f| (f.code == "route.drc" && f.message.contains("clearance")) || f.code == "judge.clearance").map(|f| &f.message).collect::<Vec<_>>()
    );
}

/// gen's decision lines pasted into the core route the board the same (the copper half is the identity in step 5).
#[test]
#[ignore = "slow tier (the placement twice)"]
fn the_route_gen_is_a_fixed_point() {
    let board = example("buck");
    draw_sw(&board);
    let opts = pcbc_stage::copper::Options { kicad: false };
    pcbc_stage::copper::run(&board, &opts, "0", BUILD);
    let dir = board.parent().unwrap();
    let gen = std::fs::read_to_string(dir.join("layout/buck/routed/layout.gen.star")).unwrap();
    let decisions: String = gen.lines().take_while(|l| !l.starts_with("# The board")).filter(|l| !l.starts_with('#')).map(|l| format!("{l}\n")).collect();
    let core = dir.join("layout.core.star");
    let copper: String = std::fs::read_to_string(&core).unwrap().lines().filter(|l| l.starts_with("Track(") || l.starts_with("Via(")).map(|l| format!("{l}\n")).collect();
    std::fs::write(&core, format!("{decisions}{copper}")).unwrap();
    pcbc_stage::copper::run(&board, &opts, "0", BUILD);
    let again = std::fs::read_to_string(dir.join("layout/buck/routed/layout.gen.star")).unwrap();
    // Pasted, a draft's line is a lock, which the board locks (§18.7): the lock is the one field that may change.
    let prims = |g: &str| g.lines().skip_while(|l| !l.starts_with("# The board")).map(|l| l.replace("locked=True", "locked=False")).collect::<Vec<_>>();
    assert_eq!(prims(&again), prims(&gen));
}
