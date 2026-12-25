//! The compiled rules (§25.9.3, §34.4.2, §34.5), in the order KiCad reads them (the last matching rule wins between
//! rules of one constraint): the canary first (`crate::canary`), then the fab's rules (placement's: edge, silk,
//! courtyards, holes, pads of two parts), a part's own pins at their voltage (V2), then the net rules (the fab's pad
//! clearance, clearance per class pair and side, keep-aways, angles, dangling vias, the via's holes), then, in the
//! arbiter's run only, the rules on pcbc's link groups (layers, vias, length). No width rule goes on a model's link: V4
//! holds each piece of a link to the width its current needs with the plane under that piece and passes its necks
//! (§25.8 V4), which no group-wide minimum states.
//!
//! Every rule is named for what it holds, its constraint and its source, `pcbc <what>: <constraint> [<source>]`,
//! because KiCad prints the name verbatim in each marker (§34.2): `pcbc Rail(VIN) to Net(GND): clearance>=0.2mm
//! [IPC-2221C …]`.
//!
//! The rules live in one delimited block of the project's `.kicad_dru` (§34.5): `# pcbc begin <sha12>` … `# pcbc end`,
//! last in the file, `<sha12>` the first 12 hex digits of the sha-256 of the text between the two lines. Every byte
//! outside the block is the owner's and is kept. Two variants: `RulesFor::Project` needs no group and is what
//! `pcbc compile --write-rules` writes into the project, each rule followed by what keeps it from lowering anything
//! the owner's project holds (`Owner`: his classes, his board minimum, his own rules), with the fab's copper floor as a
//! rule of its own; `RulesFor::Run` adds the group rules for the groups the run copy holds, whose `.kicad_dru` is
//! `(version 1)` and the block alone, and whose classes and minimums are pcbc's.

use crate::canary::Canary;
use crate::verify::Spec;
use pcbc_judge::dru;
use pcbc_kicad::dru::{rule_text, Rule};
use pcbc_kicad::{Dec, KicadBoard, Sexp};
use pcbc_model::{sha256, Fact, Subject};
use std::collections::BTreeSet;

/// Which rules file.
#[derive(Clone, Copy, Debug)]
pub enum RulesFor<'a> {
    /// The rules that need no group, for the owner's project with what it holds of its own (`Owner`).
    Project(&'a Owner),
    /// The Project rules and the rules on the run copy's groups (their names). The run copy states every class, every
    /// minimum and every rule whole, so nothing of the owner's stands in it.
    Run(&'a BTreeSet<String>),
}

/// What the owner's project holds that a compiled rule must not lower (§34.5): his net classes' clearances, his board
/// minimum clearance where he set it above the fab's floor, and his own rules outside the block.
#[derive(Clone, Debug, Default)]
pub struct Owner {
    pub classes: Vec<crate::project::OwnerClass>,
    /// `crate::project::owner_minimum`.
    pub minimum: Option<f64>,
    pub rules: Vec<OwnerRule>,
}

impl Owner {
    /// What a project holds: its `.kicad_pro`'s text and its `.kicad_dru`'s (None: it has none), for `design`'s fab.
    pub fn of(pro: &str, dru: Option<&str>, design: &pcbc_model::Design) -> Owner {
        Owner {
            classes: crate::project::owner_classes(pro),
            minimum: crate::project::owner_minimum(pro, design),
            rules: dru.map(owner_rules).unwrap_or_default(),
        }
    }
}

/// One constraint of a rule the owner wrote outside the block, as KiCad reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerRule {
    pub name: String,
    /// The constraint's keyword (`clearance`, `edge_clearance`, …).
    pub keyword: String,
    /// The constraint as he wrote it, its numbers in their exact decimals (`clearance (min 0.6mm)`).
    pub constraint: String,
    /// Its `(min …)` in mm: KiCad reads a length in mm, mil or in and refuses the file for any other unit or none
    /// (measured on the pin, §34.5). None when it states no minimum.
    pub min_mm: Option<f64>,
    /// `(layer …)`: None for every layer.
    pub layer: Option<String>,
    /// The condition as KiCad's expression parser reads it; empty for every item.
    pub condition: String,
    /// `(severity …)`: None for KiCad's default, an error.
    pub severity: Option<String>,
}

impl OwnerRule {
    /// A violation of it is an error, KiCad's default.
    fn is_error(&self) -> bool {
        self.severity.as_deref().is_none_or(|s| s == "error")
    }
}

/// A length of a rule in mm: KiCad's three units (measured on the pin: `600um`, `600000nm`, `0.06cm` and a bare `0.6`
/// each fail the file).
fn length_mm(s: &str) -> Option<f64> {
    let (v, per) = [("mm", 1.0), ("mil", 0.0254), ("in", 25.4)].into_iter().find_map(|(u, f)| s.strip_suffix(u).map(|v| (v, f)))?;
    Dec::parse(v).ok().map(|d| d.to_string().parse::<f64>().unwrap_or(f64::NAN) * per).filter(|x| x.is_finite())
}

/// The owner's rules in a rules file: every constraint of every rule outside the block, in file order. Text that is not
/// rules (KiCad then drops the whole file, which the canary's absence reports) holds none pcbc can read.
pub fn owner_rules(text: &str) -> Vec<OwnerRule> {
    // KiCad's reader keeps a backslash before a character it gives no escape meaning, so a condition's `\'` reaches
    // its expression parser as written; pcbc's s-expression reader drops that backslash. The pair is held aside while
    // the text is read and put back in the condition.
    const HELD: &str = "\u{E000}";
    let owner = split(text).owner();
    let body: String = owner.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n").replace("\\'", HELD);
    let Ok(tree) = pcbc_kicad::parse(&format!("(rules\n{body}\n)")) else { return Vec::new() };
    let mut out = Vec::new();
    for r in tree.children("rule") {
        let text = |head: &str| r.child(head).and_then(|c| c.arg(0)).map(|t| t.replace(HELD, "\\'"));
        for c in r.children("constraint") {
            let items = &c.items()[1..];
            out.push(OwnerRule {
                name: r.arg(0).unwrap_or_default().replace(HELD, "\\'"),
                keyword: c.arg(0).unwrap_or_default().to_string(),
                constraint: items.iter().map(flat).collect::<Vec<_>>().join(" "),
                min_mm: c.child("min").and_then(|m| m.arg(0)).and_then(length_mm),
                layer: text("layer"),
                condition: text("condition").unwrap_or_default(),
                severity: text("severity"),
            });
        }
    }
    out
}

/// A condition with its items `A` and `B` swapped: `A.` and `B.` outside a quoted literal exchanged.
fn swapped(c: &str) -> String {
    let chars: Vec<char> = c.chars().collect();
    let mut out = String::with_capacity(c.len());
    let mut literal = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if literal {
            out.push(ch);
            if ch == '\\' {
                if let Some(&next) = chars.get(i + 1) {
                    out.push(next);
                    i += 1;
                }
            } else if ch == '\'' {
                literal = false;
            }
        } else if (ch == 'A' || ch == 'B') && chars.get(i + 1) == Some(&'.') && (i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '.')) {
            out.push(if ch == 'A' { 'B' } else { 'A' });
        } else {
            literal = ch == '\'';
            out.push(ch);
        }
        i += 1;
    }
    out
}

/// A condition as KiCad matches a rule on two items: either way round (measured on the pin, §34.5:
/// `A.NetName == 'VIN' && B.NetName == 'GND'` and its swap flag the same 21 pairs). A conjunction of two conditions
/// matches both only when each is stated both ways.
fn either_way(c: &str) -> String {
    let s = swapped(c);
    if s == c {
        format!("({c})")
    } else {
        format!("(({c}) || ({s}))")
    }
}

/// The terms that hold where none of `rules` matches; None when one matches every item (it has no condition). A rule on
/// one layer is left out: KiCad's layer clause is no expression term, so where it governs is not stated, and the rule
/// restated after it holds there too (never lower than his, perhaps above).
fn where_none(rules: &[&OwnerRule]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for o in rules.iter().filter(|o| o.layer.is_none()) {
        if o.condition.is_empty() {
            return None;
        }
        out.push(format!("!{}", either_way(&o.condition)));
    }
    Some(out)
}

/// What the owner's project holds two items to where no rule matches them, as KiCad's implicit rules state it (the pin's
/// `DRC_ENGINE::loadImplicitRules`): each (clearance, what, the terms on the items it holds), ascending, so that among
/// those matching a pair the last, the greatest, is KiCad's. His board minimum holds every item. A class holds the items
/// of the nets it governs: a net takes every class its patterns and assignments give it (KiCad's `hasNetclass`), and of
/// those the one of least priority that states a clearance governs it, so no class of less priority holds the net. A
/// class whose differential pair gap is under its clearance holds a coupled pair of its nets at the gap.
fn held_by_project(owner: &Owner) -> Vec<(f64, String, Vec<String>)> {
    let quoted = |n: &str| n.replace('\\', "\\\\").replace('\'', "\\'");
    let mut by_priority: Vec<&crate::project::OwnerClass> = owner.classes.iter().collect();
    by_priority.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.name.cmp(&b.name)));
    let mut out: Vec<(f64, String, Vec<String>)> = owner.minimum.into_iter().map(|m| (m, "board minimum clearance".to_string(), Vec::new())).collect();
    for (i, c) in by_priority.iter().enumerate() {
        let governs = |side: &str| {
            let mut t = vec![format!("{side}.hasNetclass('{}')", quoted(&c.name))];
            t.extend(by_priority[..i].iter().map(|b| format!("!{side}.hasNetclass('{}')", quoted(&b.name))));
            t.join(" && ")
        };
        let held = format!("(({}) || ({}))", governs("A"), governs("B"));
        match c.pair_gap_mm {
            None => out.push((c.clearance_mm, format!("net class {}", c.name), vec![held])),
            Some(gap) => {
                out.push((c.clearance_mm, format!("net class {}", c.name), vec![held.clone(), "!AB.isCoupledDiffPair()".into()]));
                out.push((gap, format!("net class {}'s differential pair gap", c.name), vec![held, "AB.isCoupledDiffPair()".into()]));
            }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out
}

/// The minimum of a compiled rule's constraint, mm (pcbc writes every length in mm).
fn min_of(constraint: &str) -> Option<f64> {
    let rest = &constraint[constraint.find("(min ")? + 5..];
    rest[..rest.find("mm)")?].parse().ok()
}

/// A rule in the owner's project, with what keeps it from lowering what his project holds (§34.5). KiCad holds two items
/// to the last matching rule of a constraint and, where none matches, to the larger of their classes' clearances; a
/// rule that matches replaces both, lower or higher (measured on the pin: a rule at 0.13 mm left a 0.14 mm gap
/// unflagged on a net whose class asks 0.15 mm, and the block's 0.127 mm pad rule unflagged 15 pad gaps under the
/// owner's own 0.6 mm rule on VIN). So after the rule come, each matching only items the rule matches:
///
/// - for `clearance`, one rule per number his project holds items to that asks more (`held_by_project`: his board
///   minimum, which a rule replaces too, measured; his classes, each on the nets it governs; a class's pair gap), in
///   ascending order, each only where no rule of his of the constraint matches;
/// - one rule per rule of his of the constraint that asks more and is an error, in his order, holding the items it
///   matches at his constraint where no later rule of his of the constraint matches.
///
/// The last matching rule wins, so each item is held to the larger of the physics and what his project held it to. A
/// rule of his at warning or ignore is not restated: KiCad takes one rule per pair, and the physics' error comes first.
/// A clearance of 0 mm, which only relaxes, is not written into his project.
fn with_owner(r: Rule, owner: &Owner) -> Vec<Rule> {
    let keyword = r.constraint.split_whitespace().next().unwrap_or_default().to_string();
    let Some(min) = min_of(&r.constraint) else { return vec![r] };
    if keyword == "clearance" && min <= 0.0 {
        return Vec::new();
    }
    let his: Vec<&OwnerRule> = owner.rules.iter().filter(|o| o.keyword == keyword).collect();
    let base = r.name.split_once(':').map_or(r.name.as_str(), |(w, _)| w).to_string();
    let within = |terms: Vec<String>| -> String {
        let mut all = if r.condition.is_empty() { Vec::new() } else { vec![format!("({})", r.condition)] };
        all.extend(terms);
        all.join(" && ")
    };
    let mut out = vec![r.clone()];
    if keyword == "clearance" {
        if let Some(none) = where_none(&his) {
            for (mm, what, mut terms) in held_by_project(owner).into_iter().filter(|(mm, _, _)| *mm > min + 1e-9) {
                terms.extend(none.iter().cloned());
                out.push(Rule {
                    name: format!("{base} in the owner's {what}: clearance>={mm}mm [the owner's {what}, which this rule would otherwise lower]"),
                    constraint: format!("clearance (min {mm}mm)"),
                    layer: r.layer.clone(),
                    condition: within(terms),
                    source: format!("the owner's {what}"),
                    severity: None,
                });
            }
        }
    }
    for (i, o) in his.iter().enumerate() {
        if !o.is_error() || o.min_mm.is_none_or(|m| m <= min + 1e-9) {
            continue;
        }
        let Some(none) = where_none(&his[i + 1..]) else { continue };
        let mut terms = Vec::new();
        if !o.condition.is_empty() {
            terms.push(either_way(&o.condition));
        }
        terms.extend(none);
        out.push(Rule {
            name: format!("{base} in the owner's rule {}: {} [the owner's rule {}, which this rule would otherwise lower]", o.name, constraint_words(&o.constraint), o.name),
            constraint: o.constraint.clone(),
            layer: r.layer.clone().or_else(|| o.layer.clone()),
            condition: within(terms),
            source: format!("the owner's rule {}", o.name),
            severity: None,
        });
    }
    out
}

/// Rules as the owner's project takes them: each followed by what keeps it from lowering his classes, his board
/// minimum and his rules (`with_owner`), in order.
pub fn for_owner(rules: Vec<Rule>, owner: &Owner) -> Vec<Rule> {
    rules.into_iter().flat_map(|r| with_owner(r, owner)).collect()
}

/// A constraint as a name states it: its keyword, then each `(min X)` as `>=X` and `(max X)` as `<=X`; an assertion's
/// expression left out (`assertion`).
fn constraint_words(c: &str) -> String {
    let keyword = c.split_whitespace().next().unwrap_or_default();
    if keyword == "assertion" {
        return keyword.to_string();
    }
    let mut out = keyword.to_string();
    for (word, sign) in [("(min ", ">="), ("(max ", "<=")] {
        if let Some(i) = c.find(word) {
            let rest = &c[i + word.len()..];
            out.push_str(sign);
            out.push_str(&rest[..rest.find(')').unwrap_or(rest.len())]);
        }
    }
    out
}

/// The rule named `pcbc <what>: <constraint>[ on <layer>] [<source>]`, its source on one line.
fn named(what: &str, r: Rule) -> Rule {
    let layer = r.layer.as_ref().map(|l| format!(" on {l}")).unwrap_or_default();
    let source = r.source.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("; ");
    Rule { name: format!("pcbc {what}: {}{layer} [{source}]", constraint_words(&r.constraint)), ..r }
}

/// A net as a name states it: the statement that writes its fields (`Rail(VIN)`, `Net(SW)`), else the net.
fn net_words(spec: &Spec, net: &str) -> String {
    spec.design
        .spec
        .iter()
        .find(|r| matches!(&r.subject, Subject::Net { net: n } | Subject::Rail { net: n } if n == net))
        .map_or_else(|| net.to_string(), |r| r.id.clone())
}

/// The compiled rules for the board `k` (its least reference holds the canary; its Under areas are counted in it). A
/// net is named as KiCad names it, which is the sheet's name (§32.2.3).
pub fn compiled(spec: &Spec, k: &KicadBoard, which: RulesFor<'_>) -> Vec<Rule> {
    let areas = crate::under::areas(&spec.design, k);
    let mut out = vec![Canary::of(spec, &areas).rule(&crate::verify::canary_reference(k))];
    let fab = spec.design.board.as_ref().map_or_else(String::new, |b| format!("fab {}", b.fab.name));
    for r in pcbc_place::placement_rules(&spec.design) {
        let what = format!("{fab} {}", r.name.replace('_', " "));
        out.push(named(&what, r));
    }
    out.extend(pads_of_one_part(spec));
    let n = &spec.numbers;
    let f = &n.fab;
    out.push(named(&format!("{fab} pad to track"), dru::copper_to_pad(f.pad_track, &f.source("pad_track"))));
    // In the owner's project neither the board minimum nor the classes are pcbc's, and a rule of his replaces both
    // (measured on the pin, §34.5), so the block states the fab's copper floor itself; the run copy states both.
    if let RulesFor::Project(_) = which {
        out.push(named(&format!("{fab} copper to copper"), dru::copper_to_copper(f.clearance_min, &f.source("clearance_min"))));
    }
    let multi = n.copper.len() > 2;
    for (a, b, inner, outer) in n.class_pairs() {
        let sides: Vec<(&str, &Option<pcbc_judge::numbers::Clear>)> = if multi { vec![("outer", &outer), ("inner", &inner)] } else { vec![("outer", &outer)] };
        let words = |nets: &[String]| nets.iter().map(|x| net_words(spec, x)).collect::<Vec<_>>().join(", ");
        let what = format!("{} to {}", words(&a), words(&b));
        for (side, c) in sides {
            let Some(c) = c else { continue };
            let layer = multi.then_some(side);
            if c.mm > f.clearance_min {
                out.push(named(&what, dru::clearance("", &a, &b, c.mm, layer, false, &c.why)));
            }
            if c.mm > f.pad_track {
                out.push(named(&format!("{what} pads"), dru::clearance("", &a, &b, c.mm, layer, true, &c.why)));
            }
        }
    }
    for (a, b, v, req) in n.keep_aways() {
        let cite = spec.design.spec.iter().find(|r| r.id == req).and_then(|r| r.cite.clone()).unwrap_or_default();
        out.push(named(&req, dru::clearance("", std::slice::from_ref(&a), std::slice::from_ref(&b), v, None, false, &cite)));
        out.push(named(&format!("{req} pads"), dru::clearance("", &[a], &[b], v, None, true, &cite)));
    }
    let angles = spec.loaded.angles.as_ref().and_then(|a| a.source.clone());
    let angle_source = match angles {
        Some(s) => format!("Angles(extra=): {s}"),
        None => "every leg exactly horizontal, vertical or 45 degrees on integer nm (owner, direction §0.7)".to_string(),
    };
    out.push(named("track angles", pcbc_kicad::dru::Rule { source: angle_source, ..dru::angles(&n.directions) }));
    out.push(named("vias joined", dru::via_dangling()));
    out.push(named(&format!("{fab} via hole"), dru::via_hole(f.via_hole, &f.source("via_hole"))));
    out.push(named(&format!("{fab} via hole to hole"), dru::via_hole_to_hole(f.via_hole_to_hole, &f.source("via_hole_to_hole"))));
    match which {
        RulesFor::Run(groups) => out.extend(dru::group_rules(n, &|g| groups.contains(g)).into_iter().map(|r| {
            let what = r.name.clone();
            named(&what, r)
        })),
        RulesFor::Project(owner) => out = for_owner(out, owner),
    }
    out
}

/// Pads of one part on two nets at IPC-2221C Table 6-1's component-lead spacing for the voltage between those nets
/// (compile's `part.pin_spacing` numbers, §25.8 V2), one rule per net pair. They follow placement's rule for a part's
/// own pads (no fab number, 0 mm), and KiCad's last matching rule wins, so a net pair with a derived spacing is held to
/// it and KiCad's DRC flags the pads compile does.
pub fn pads_of_one_part(spec: &Spec) -> Vec<Rule> {
    let Some(c) = &spec.compiled else { return Vec::new() };
    let mut pairs: std::collections::BTreeMap<(String, String), &pcbc_model::compiled::Derived> = std::collections::BTreeMap::new();
    for p in &c.pin_spacing {
        for (a, b, d) in &p.net_pairs {
            let key = if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
            let e = pairs.entry(key).or_insert(d);
            if d.value > e.value {
                *e = d;
            }
        }
    }
    pairs
        .into_iter()
        .filter(|(_, d)| d.value > 0.0)
        .map(|((a, b), d)| {
            let (ka, kb) = (&a, &b);
            named(
                &format!("pins of one part on {a} and {b}"),
                Rule {
                    name: String::new(),
                    constraint: format!("clearance (min {}mm)", d.value),
                    layer: None,
                    condition: format!(
                        "A.Type == 'Pad' && B.Type == 'Pad' && A.Reference == B.Reference && ((A.NetName == '{ka}' && B.NetName == '{kb}') || (A.NetName == '{kb}' && B.NetName == '{ka}'))"
                    ),
                    source: d.formula.clone(),
                    severity: None,
                },
            )
        })
        .collect()
}

/// The first line of the block, before its sha.
pub const BEGIN: &str = "# pcbc begin ";
/// The last line of the block.
pub const END: &str = "# pcbc end";

/// The text between the block's two lines: each rule, a blank line between.
fn inner(rules: &[Rule]) -> String {
    rules.iter().map(rule_text).collect::<Vec<_>>().join("\n")
}

/// The first 12 hex digits of the sha-256 of a block's inner text.
fn short(text: &str) -> String {
    sha256(text.as_bytes())[..12].to_string()
}

/// The block holding `rules`, with its two lines.
pub fn block(rules: &[Rule]) -> String {
    let text = inner(rules);
    format!("{BEGIN}{}\n{text}{END}\n", short(&text))
}

/// The arbiter's run copy's rules file: the block alone.
pub fn run_file(rules: &[Rule]) -> String {
    format!("(version 1)\n{}", block(rules))
}

/// A rules file split at pcbc's block. The block runs from the first `# pcbc begin <sha12>` line to the first
/// `# pcbc end` line after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Split<'a> {
    /// No block: the text is the owner's whole.
    None(&'a str),
    /// The block (its begin line's sha, its inner text) and the owner's bytes before and after it.
    Block { before: &'a str, sha: &'a str, body: &'a str, after: &'a str },
    /// A begin line with no end line after it: where the block ends, and so where the owner's text resumes, is not
    /// known. The owner's bytes before it.
    Open { before: &'a str },
}

impl Split<'_> {
    /// The owner's text that is known: all of it but the block (only what stands before an open block).
    pub fn owner(&self) -> String {
        match self {
            Split::None(t) => (*t).to_string(),
            Split::Block { before, after, .. } => format!("{before}{after}"),
            Split::Open { before } => (*before).to_string(),
        }
    }
}

/// Split a rules file at its block.
pub fn split(text: &str) -> Split<'_> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let l = line.trim_end_matches(['\n', '\r']);
        if let Some(sha) = l.strip_prefix(BEGIN).filter(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
            let body = &text[at + line.len()..];
            let mut end = 0;
            for l2 in body.split_inclusive('\n') {
                if l2.trim_end_matches(['\n', '\r']) == END {
                    return Split::Block { before: &text[..at], sha, body: &body[..end], after: &body[end + l2.len()..] };
                }
                end += l2.len();
            }
            return Split::Open { before: &text[..at] };
        }
        at += line.len();
    }
    Split::None(text)
}

/// What a project's block is, against its own sha and the sha compile last wrote (`.pcbc/rules.last`, None when
/// unknown, as in a fresh clone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockState {
    /// No block: compile has not written the file.
    Absent,
    /// The block compile wrote last (or, with no record of the last write, one whose text is its own sha's).
    Intact,
    /// Changed outside pcbc: its text is not its own sha's (a hand edit), or its sha is not the last write's (a Board
    /// Setup OK that wrote back an older block).
    Changed(String),
    /// Its end line is gone, so its extent is not known: writing the file would take every owner rule after its begin
    /// line with it.
    Open,
}

/// The state of `text`'s block.
pub fn state(text: &str, last: Option<&str>) -> BlockState {
    let (sha, body) = match split(text) {
        Split::None(_) => return BlockState::Absent,
        Split::Open { .. } => return BlockState::Open,
        Split::Block { sha, body, .. } => (sha, body),
    };
    if short(body) != sha {
        return BlockState::Changed(format!("the text inside it is not the text its begin line's sha {sha} was written for (an edit inside the block)"));
    }
    match last {
        Some(l) if l != sha => BlockState::Changed(format!("it is block {sha}, and compile last wrote block {l} (a block written back over the last one, as a Board Setup OK writes the text it read)")),
        _ => BlockState::Intact,
    }
}

/// The rules file with `block` in place of its own, every byte outside the old block kept and the block last; a file
/// with no block gains it at its end, and no file is `(version 1)` and the block. None for a file whose block is open
/// (`BlockState::Open`): its owner's bytes after the begin line are not known, so no file keeps them.
pub fn into_file(text: Option<&str>, block: &str) -> Option<String> {
    let Some(text) = text else { return Some(format!("(version 1)\n{block}")) };
    let mut out = match split(text) {
        Split::Open { .. } => return None,
        s => s.owner(),
    };
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(block);
    Some(out)
}

/// The names of the rules outside the block: the owner's own, which pcbc never edits.
pub fn outside(text: &str) -> Vec<String> {
    rules_of(&split(text).owner()).map(|v| v.into_iter().map(|t| t.0).collect()).unwrap_or_default()
}

/// One rule as drift compares it: (name, constraint, layer, condition, severity), each in a normal form.
pub type Tuple = (String, String, String, String, String);

/// A word of a rule, normalised: a length (`0.20mm`) as its exact decimal (`0.2mm`).
fn word(s: &str) -> String {
    for unit in ["mm", "mil", "um", "deg"] {
        if let Some(v) = s.strip_suffix(unit) {
            if let Ok(d) = Dec::parse(v) {
                return format!("{d}{unit}");
            }
        }
    }
    match Dec::parse(s) {
        Ok(d) => d.to_string(),
        Err(_) => s.to_string(),
    }
}

fn flat(e: &Sexp) -> String {
    match e {
        Sexp::List(items) => format!("({})", items.iter().map(flat).collect::<Vec<_>>().join(" ")),
        Sexp::Atom(a) => word(a),
        Sexp::Str(s) => format!("{s:?}"),
    }
}

/// Every rule of rules text (a file, or a part of one), as tuples in file order; `Err` when the text is not rules.
pub fn rules_of(text: &str) -> Result<Vec<Tuple>, String> {
    let body: String = text.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n");
    let tree = pcbc_kicad::parse(&format!("(rules\n{body}\n)")).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for r in tree.children("rule") {
        let one = |head: &str| -> String {
            r.children(head).map(|c| c.items()[1..].iter().map(flat).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" ")
        };
        let severity = match one("severity") {
            s if s.is_empty() => "error".to_string(),
            s => s,
        };
        let name = r.arg(0).unwrap_or_default().to_string();
        out.push((name, one("constraint"), one("layer"), r.child("condition").and_then(|c| c.arg(0)).unwrap_or_default().to_string(), severity));
    }
    Ok(out)
}

fn show(t: &Tuple) -> String {
    let mut s = format!("{:?} (constraint {})", t.0, t.1);
    if !t.2.is_empty() {
        s.push_str(&format!(" (layer {})", t.2));
    }
    if !t.3.is_empty() {
        s.push_str(&format!(" (condition {:?})", t.3));
    }
    format!("{s} (severity {})", t.4)
}

/// `arbiter.rules_differ` when the project's pcbc block (None: it has no rules file) differs from the block compiled for
/// it: no block, or the rules only in the project's block and only compiled. The owner's rules outside the block are
/// his, and no difference (`outside` lists them).
pub fn drift(project: Option<&str>, compiled: &[Rule], file: &str) -> Option<Fact> {
    let ours: BTreeSet<Tuple> = rules_of(&inner(compiled)).expect("pcbc's own rules parse").into_iter().collect();
    let found = project.map(split);
    if let Some(Split::Open { .. }) = found {
        return Some(
            Fact::warning("arbiter.rules_differ", format!("{file}'s pcbc block has a begin line and no `{END}` line after it: where the block ends is not known"))
                .items([file.to_string()]),
        );
    }
    let Some(Split::Block { body, .. }) = found else {
        return Some(
            Fact::warning(
                "arbiter.rules_differ",
                format!("{file} holds no pcbc block: KiCad's editor checks none of the {} rules pcbc compiles for it (the arbiter's copy writes them)", ours.len()),
            )
            .items([file.to_string()]),
        );
    };
    let theirs: BTreeSet<Tuple> = match rules_of(body) {
        Ok(t) => t.into_iter().collect(),
        Err(e) => {
            return Some(
                Fact::warning(
                    "arbiter.rules_differ",
                    format!("{file}'s pcbc block is not rules KiCad reads ({e}); KiCad's editor drops the file whole, and the arbiter's copy replaces it"),
                )
                .items([file.to_string()]),
            )
        }
    };
    if theirs == ours {
        return None;
    }
    let only_project: Vec<String> = theirs.difference(&ours).map(show).collect();
    let only_compiled: Vec<String> = ours.difference(&theirs).map(show).collect();
    let list = |v: &[String]| if v.is_empty() { "none".to_string() } else { v.join("; ") };
    Some(
        Fact::warning(
            "arbiter.rules_differ",
            format!(
                "{file}'s pcbc block differs from the rules pcbc compiles: {} only in the block: {}; {} only compiled: {}",
                only_project.len(),
                list(&only_project),
                only_compiled.len(),
                list(&only_compiled)
            ),
        )
        .items([file.to_string()]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, min: &str) -> Rule {
        Rule { name: name.into(), constraint: format!("clearance (min {min})"), layer: None, condition: "A.NetName == 'SW'".into(), source: String::new(), severity: None }
    }

    /// A rule's text reads as one tuple whatever its spacing, comments and number spelling; a severity is part of it.
    #[test]
    fn a_rule_reads_as_one_tuple_whatever_its_spelling() {
        let a = "(version 1)\n# one\n(rule \"x\"\n\t(constraint clearance (min 0.20mm))\n\t(condition \"A.NetName == 'SW'\"))\n";
        let b = "(version 1)\n(rule x (severity error) (constraint clearance (min 0.2mm)) (condition \"A.NetName == 'SW'\"))\n";
        assert_eq!(rules_of(a).unwrap(), rules_of(b).unwrap());
        let c = "(version 1)\n(rule x (severity warning) (constraint clearance (min 0.2mm)) (condition \"A.NetName == 'SW'\"))\n";
        assert_ne!(rules_of(a).unwrap(), rules_of(c).unwrap());
    }

    /// A name states what the rule holds, its constraint and its source, on one line.
    #[test]
    fn a_rule_is_named_for_what_it_holds_and_its_source() {
        let r = named("Rail(VIN) to Net(GND)", Rule { source: "IPC-2221C\nTable 6-1".into(), layer: Some("outer".into()), ..rule("", "0.2mm") });
        assert_eq!(r.name, "pcbc Rail(VIN) to Net(GND): clearance>=0.2mm on outer [IPC-2221C; Table 6-1]");
        assert_eq!(constraint_words("track_width (min 0.4mm) (max 0.5mm)"), "track_width>=0.4mm<=0.5mm");
        assert_eq!(constraint_words("assertion \"A.X == 1\""), "assertion");
        assert_eq!(constraint_words("via_dangling"), "via_dangling");
    }

    /// The block is the text between its two lines, its sha the first 12 digits of that text's sha-256 (computed here
    /// from the text); a file gains it last, every byte of the owner's kept, and a block written again replaces itself.
    #[test]
    fn the_block_goes_last_and_keeps_every_byte_outside_it() {
        let rules = [rule("pcbc a", "0.2mm")];
        let b = block(&rules);
        let body = rule_text(&rules[0]);
        assert_eq!(b, format!("# pcbc begin {}\n{body}# pcbc end\n", &sha256(body.as_bytes())[..12]));
        assert_eq!(into_file(None, &b).unwrap(), format!("(version 1)\n{b}"));
        let owner = "(version 1)\n# mine\n(rule \"owner\" (constraint clearance (min 1mm)))";
        let once = into_file(Some(owner), &b).unwrap();
        assert_eq!(once, format!("{owner}\n{b}"));
        assert_eq!(state(&once, None), BlockState::Intact);
        let b2 = block(&[rule("pcbc a", "0.3mm")]);
        assert_eq!(into_file(Some(&once), &b2).unwrap(), format!("{owner}\n{b2}"));
        // A rule the owner adds after the block stays his, byte for byte, and the block moves last again.
        let after = format!("{once}(rule \"later\" (constraint clearance (min 2mm)))\n");
        assert_eq!(into_file(Some(&after), &b2).unwrap(), format!("{owner}\n(rule \"later\" (constraint clearance (min 2mm)))\n{b2}"));
        assert_eq!(outside(&after), ["owner", "later"]);
    }

    /// A hand edit inside the block, and a block written back over a later one, are changed; with no record of the
    /// last write a block whose text is its own sha's is intact.
    #[test]
    fn a_changed_block_is_known_by_its_sha_and_the_last_write() {
        let old = block(&[rule("pcbc a", "0.2mm")]);
        let new = block(&[rule("pcbc a", "0.3mm")]);
        let sha = |b: &str| b[BEGIN.len()..BEGIN.len() + 12].to_string();
        let file = into_file(None, &new).unwrap();
        assert_eq!(state(&file, Some(&sha(&new))), BlockState::Intact);
        assert_eq!(state(&file, None), BlockState::Intact);
        assert!(matches!(state(&into_file(None, &old).unwrap(), Some(&sha(&new))), BlockState::Changed(_)));
        let edited = file.replace("0.3mm", "0.1mm");
        assert!(matches!(state(&edited, Some(&sha(&new))), BlockState::Changed(_)));
        assert!(matches!(state(&edited, None), BlockState::Changed(_)));
        assert_eq!(state("(version 1)\n", None), BlockState::Absent);
    }

    /// Drift compares the block alone: the owner's rules outside it are no difference; a rule only compiled is.
    #[test]
    fn drift_compares_the_block_alone() {
        let rules = [rule("pcbc a", "0.2mm")];
        let owner = "(version 1)\n(rule \"owner\" (constraint clearance (min 1mm)))\n";
        assert!(drift(Some(&into_file(Some(owner), &block(&rules)).unwrap()), &rules, "x.kicad_dru").is_none());
        let f = drift(Some(owner), &rules, "x.kicad_dru").unwrap();
        assert!(f.message.contains("holds no pcbc block"), "{}", f.message);
        let more = [rule("pcbc a", "0.2mm"), rule("pcbc b", "0.5mm")];
        let f = drift(Some(&into_file(Some(owner), &block(&rules)).unwrap()), &more, "x.kicad_dru").unwrap();
        assert!(f.message.contains("0 only in the block") && f.message.contains("1 only compiled"), "{}", f.message);
    }

    fn class(name: &str, clearance_mm: f64, priority: i64) -> crate::project::OwnerClass {
        crate::project::OwnerClass { name: name.into(), clearance_mm, pair_gap_mm: None, priority }
    }

    /// In the owner's project a clearance rule is followed by one rule per number his project holds items to that asks
    /// more, ascending: his board minimum on every item, each class on the nets it governs (no class of less priority
    /// taken), a class's pair gap on its coupled pairs; so each item is held to the largest of the rule and what his
    /// project held it to. A 0 mm rule, which only relaxes, is not written; other constraints, and a rule as strict as
    /// every class, stand as compiled. Known answers by hand.
    #[test]
    fn a_clearance_rule_never_lowers_an_owner_class() {
        let owner = Owner { classes: vec![class("Power", 0.2, 0), class("USB", 0.155, 1), class("Default", 0.1, i64::from(i32::MAX))], minimum: None, rules: Vec::new() };
        let r = with_owner(named("x", rule("", "0.13mm")), &owner);
        assert_eq!(r.len(), 3);
        assert_eq!(
            (r[1].constraint.as_str(), r[1].condition.as_str()),
            ("clearance (min 0.155mm)", "(A.NetName == 'SW') && ((A.hasNetclass('USB') && !A.hasNetclass('Power')) || (B.hasNetclass('USB') && !B.hasNetclass('Power')))")
        );
        assert_eq!((r[2].constraint.as_str(), r[2].condition.as_str()), ("clearance (min 0.2mm)", "(A.NetName == 'SW') && ((A.hasNetclass('Power')) || (B.hasNetclass('Power')))"));
        assert_eq!(r[2].name, "pcbc x in the owner's net class Power: clearance>=0.2mm [the owner's net class Power, which this rule would otherwise lower]");
        // Default, of the greatest priority, governs only a net that takes no other class.
        let low = with_owner(named("x", rule("", "0.05mm")), &owner);
        assert_eq!(
            low[1].condition,
            "(A.NetName == 'SW') && ((A.hasNetclass('Default') && !A.hasNetclass('Power') && !A.hasNetclass('USB')) || (B.hasNetclass('Default') && !B.hasNetclass('Power') && !B.hasNetclass('USB')))"
        );
        let with_minimum = Owner { minimum: Some(0.18), ..owner.clone() };
        let r = with_owner(named("x", rule("", "0.13mm")), &with_minimum);
        assert_eq!(r.iter().map(|x| x.constraint.as_str()).collect::<Vec<_>>(), ["clearance (min 0.13mm)", "clearance (min 0.155mm)", "clearance (min 0.18mm)", "clearance (min 0.2mm)"]);
        assert_eq!((r[2].name.as_str(), r[2].condition.as_str()), ("pcbc x in the owner's board minimum clearance: clearance>=0.18mm [the owner's board minimum clearance, which this rule would otherwise lower]", "(A.NetName == 'SW')"));
        // A pair gap under the class's clearance holds the class's coupled pairs at the gap, the rest at the clearance.
        let paired = Owner { classes: vec![crate::project::OwnerClass { pair_gap_mm: Some(0.127), ..class("USB", 0.155, 1) }], minimum: None, rules: Vec::new() };
        let r = with_owner(named("x", rule("", "0.1mm")), &paired);
        let usb = "((A.hasNetclass('USB')) || (B.hasNetclass('USB')))";
        assert_eq!(
            r[1..].iter().map(|x| (x.constraint.as_str(), x.condition.clone())).collect::<Vec<_>>(),
            [
                ("clearance (min 0.127mm)", format!("(A.NetName == 'SW') && {usb} && AB.isCoupledDiffPair()")),
                ("clearance (min 0.155mm)", format!("(A.NetName == 'SW') && {usb} && !AB.isCoupledDiffPair()")),
            ]
        );
        assert_eq!(with_owner(named("x", rule("", "0.13mm")), &paired).len(), 2, "the gap asks less than the rule");
        assert!(with_owner(rule("z", "0mm"), &owner).is_empty());
        assert_eq!(with_owner(rule("y", "0.2mm"), &owner).len(), 1);
        let edge = Rule { constraint: "edge_clearance (min 0.3mm)".into(), ..rule("e", "0") };
        assert_eq!(with_owner(edge.clone(), &owner), [edge]);
    }

    /// The owner's own rules: each constraint read with its minimum in mm (KiCad's mm, mil and in); one of his that asks
    /// more and is an error is restated after the compiled rule on the items both match, where no later rule of his of
    /// that constraint matches; one that asks less, or warns, is not, but still stands in the way of his classes and
    /// earlier rules on the items it matches; one with no condition matches every item. Known answers by hand.
    #[test]
    fn a_compiled_rule_never_lowers_an_owner_rule() {
        let text = "(version 1)\n\
            (rule \"owner VIN wide\" (constraint clearance (min 0.6mm)) (condition \"A.NetName == 'VIN' && B.Type == 'Pad'\"))\n\
            (rule \"owner J1 pads\" (constraint clearance (min 0.1mm)) (condition \"A.Reference == 'J1'\"))\n\
            (rule \"owner warn\" (severity warning) (constraint clearance (min 1mm)) (condition \"A.NetName == 'X'\"))\n\
            (rule \"owner edge\" (constraint edge_clearance (min 24mil)))\n\
            (rule \"owner top\" (layer \"F.Cu\") (constraint clearance (min 0.5in)) (condition \"A.NetName == 'Y'\"))\n";
        let rules = owner_rules(text);
        assert_eq!(rules.iter().map(|o| (o.name.as_str(), o.keyword.as_str(), o.min_mm)).collect::<Vec<_>>(), [
            ("owner VIN wide", "clearance", Some(0.6)),
            ("owner J1 pads", "clearance", Some(0.1)),
            ("owner warn", "clearance", Some(1.0)),
            ("owner edge", "edge_clearance", Some(24.0 * 0.0254)),
            ("owner top", "clearance", Some(12.7)),
        ]);
        assert_eq!(rules[4].layer.as_deref(), Some("F.Cu"));
        let owner = Owner { classes: vec![class("Power", 0.2, 0)], minimum: None, rules };
        let pads = Rule { condition: "A.Type == 'Pad' || B.Type == 'Pad'".into(), ..rule("", "0.127mm") };
        let r = with_owner(named("pad to track", pads), &owner);
        let not_later = "!((A.Reference == 'J1') || (B.Reference == 'J1')) && !((A.NetName == 'X') || (B.NetName == 'X'))";
        assert_eq!(r.len(), 4, "{r:#?}");
        assert_eq!(
            r[1].condition,
            format!("(A.Type == 'Pad' || B.Type == 'Pad') && ((A.hasNetclass('Power')) || (B.hasNetclass('Power'))) && !((A.NetName == 'VIN' && B.Type == 'Pad') || (B.NetName == 'VIN' && A.Type == 'Pad')) && {not_later}")
        );
        assert_eq!(
            (r[2].name.as_str(), r[2].constraint.as_str(), r[2].condition.clone()),
            (
                "pcbc pad to track in the owner's rule owner VIN wide: clearance>=0.6mm [the owner's rule owner VIN wide, which this rule would otherwise lower]",
                "clearance (min 0.6mm)",
                format!("(A.Type == 'Pad' || B.Type == 'Pad') && ((A.NetName == 'VIN' && B.Type == 'Pad') || (B.NetName == 'VIN' && A.Type == 'Pad')) && {not_later}")
            )
        );
        assert_eq!((r[3].layer.as_deref(), r[3].constraint.as_str()), (Some("F.Cu"), "clearance (min 0.5in)"));
        let edge = Rule { constraint: "edge_clearance (min 0.5mm)".into(), condition: String::new(), ..rule("", "0") };
        let e = with_owner(named("edge", edge.clone()), &owner);
        assert_eq!((e.len(), e[1].constraint.as_str(), e[1].condition.as_str()), (2, "edge_clearance (min 24mil)", ""));
        assert_eq!(e[1].name, "pcbc edge in the owner's rule owner edge: edge_clearance>=24mil [the owner's rule owner edge, which this rule would otherwise lower]");
        assert_eq!(with_owner(Rule { constraint: "edge_clearance (min 0.7mm)".into(), ..edge }, &owner).len(), 1);
        // A later rule of his with no condition governs every item: nothing before it is restated.
        let every = Owner { rules: owner_rules(&format!("{text}(rule \"owner all\" (constraint clearance (min 0.01mm)))\n")), ..owner };
        assert_eq!(with_owner(named("x", rule("", "0.13mm")), &every).len(), 1);
    }

    /// KiCad matches a rule on two items either way round, so a condition joined to another is stated both ways; `A.`
    /// and `B.` inside a quoted literal stay, and a condition the same both ways is stated once.
    #[test]
    fn a_condition_is_matched_either_way_round() {
        assert_eq!(swapped("A.NetName == 'A.B' && B.Type == 'Pad'"), "B.NetName == 'A.B' && A.Type == 'Pad'");
        assert_eq!(swapped("A.NetName == 'x\\'A.y' || DATA.x"), "B.NetName == 'x\\'A.y' || DATA.x");
        assert_eq!(either_way("A.NetName == 'VIN'"), "((A.NetName == 'VIN') || (B.NetName == 'VIN'))");
        assert_eq!(either_way("A.Reference == B.Reference"), "((A.Reference == B.Reference) || (B.Reference == A.Reference))");
        assert_eq!(either_way("x == 1"), "(x == 1)");
    }

    /// A condition's `\'` reaches KiCad's expression parser as written, so the owner's is restated as written.
    #[test]
    fn an_owner_condition_is_restated_as_written() {
        let o = owner_rules("(version 1)\n(rule \"o\" (constraint clearance (min 1mm)) (condition \"A.NetName == 'O\\'Brien'\"))\n");
        assert_eq!(o[0].condition, "A.NetName == 'O\\'Brien'");
        let r = with_owner(named("x", rule("", "0.13mm")), &Owner { rules: o, ..Owner::default() });
        assert!(rule_text(&r[1]).contains("(A.NetName == 'O\\'Brien') || (B.NetName == 'O\\'Brien')"), "{}", rule_text(&r[1]));
    }

    /// A begin line with no end line: where the block ends is not known, so no file is written over it and only the
    /// owner's rules before it are known his.
    #[test]
    fn a_block_with_no_end_line_is_open() {
        let text = "(version 1)\n(rule \"a\" (constraint clearance (min 1mm)))\n# pcbc begin 0123456789ab\n(rule \"pcbc x\" (constraint clearance (min 0.2mm)))\n(rule \"mine\" (constraint clearance (min 2mm)))\n";
        assert_eq!(state(text, None), BlockState::Open);
        assert_eq!(into_file(Some(text), &block(&[rule("pcbc a", "0.2mm")])), None);
        assert_eq!(outside(text), ["a"]);
        let f = drift(Some(text), &[rule("pcbc a", "0.2mm")], "x.kicad_dru").unwrap();
        assert!(f.message.contains("no `# pcbc end` line"), "{}", f.message);
    }
}
