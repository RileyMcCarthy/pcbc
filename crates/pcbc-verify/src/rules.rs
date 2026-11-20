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
//! `pcbc compile --write-rules` writes into the project; `RulesFor::Run` adds the group rules for the groups the run
//! copy holds, whose `.kicad_dru` is `(version 1)` and the block alone.

use crate::canary::Canary;
use crate::full::Spec;
use pcbc_judge::dru;
use pcbc_kicad::dru::{rule_text, Rule};
use pcbc_kicad::{Dec, KicadBoard, Sexp};
use pcbc_model::{sha256, Fact, Subject};
use std::collections::BTreeSet;

/// Which rules file.
#[derive(Clone, Copy, Debug)]
pub enum RulesFor<'a> {
    /// The rules that need no group, for the owner's project with its own net classes (`project::owner_classes`).
    Project(&'a [crate::project::OwnerClass]),
    /// The Project rules and the rules on the run copy's groups (their names). The run copy states every class whole,
    /// so no owner class stands in it.
    Run(&'a BTreeSet<String>),
}

/// A `clearance` rule in the owner's project, with what keeps it from lowering his own classes. KiCad holds two items
/// to the larger of their classes' clearances, but a custom rule that matches them replaces that number, lower or
/// higher (measured on the pin, §34.5: a rule at 0.13 mm left a 0.14 mm gap unflagged on a net whose class asks
/// 0.15 mm). So after the rule comes one rule for each of his classes that asks more, in ascending order, holding the
/// items of that class (`hasNetclass`, which reads every class a net takes, measured on the pin) at his number: the last
/// matching rule wins, so each item is held to the larger of the physics and his class. A rule of 0 mm, which only
/// relaxes, is not written into his project. Leaving his items out of the rule instead would let a laxer rule of his
/// own govern them (measured: c3_usb limits-r1's J1 pads at 0.1 mm passed).
fn with_owner_classes(r: Rule, owner: &[crate::project::OwnerClass]) -> Vec<Rule> {
    let Some(min) = r.constraint.strip_prefix("clearance (min ").and_then(|t| t.strip_suffix("mm)")).and_then(|t| t.parse::<f64>().ok()) else {
        return vec![r];
    };
    if min <= 0.0 {
        return Vec::new();
    }
    let mut stricter: Vec<&crate::project::OwnerClass> = owner.iter().filter(|c| c.clearance_mm > min + 1e-9).collect();
    stricter.sort_by(|a, b| a.clearance_mm.total_cmp(&b.clearance_mm).then_with(|| a.name.cmp(&b.name)));
    let mut out = Vec::new();
    for c in stricter {
        let n = c.name.replace('\\', "\\\\").replace('\'', "\\'");
        let theirs = format!("(A.hasNetclass('{n}') || B.hasNetclass('{n}'))");
        let condition = if r.condition.is_empty() { theirs } else { format!("{} && {theirs}", r.condition) };
        let base = r.name.split_once(':').map_or(r.name.as_str(), |(w, _)| w);
        out.push(Rule {
            name: format!("{base} in the owner's class {}: clearance>={}mm [the owner's net class {}, which this rule would otherwise lower]", c.name, c.clearance_mm, c.name),
            constraint: format!("clearance (min {}mm)", c.clearance_mm),
            condition,
            source: format!("the owner's net class {}", c.name),
            ..r.clone()
        });
    }
    out.insert(0, r);
    out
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
    let mut out = vec![Canary::of(spec, &areas).rule(&crate::full::canary_reference(k))];
    let fab = spec.design.board.as_ref().map_or_else(String::new, |b| format!("fab {}", b.fab.name));
    for r in pcbc_place::placement_rules(&spec.design) {
        let what = format!("{fab} {}", r.name.replace('_', " "));
        out.push(named(&what, r));
    }
    out.extend(pads_of_one_part(spec));
    let n = &spec.numbers;
    let f = &n.fab;
    out.push(named(&format!("{fab} pad to track"), dru::copper_to_pad(f.pad_track, &f.source("pad_track"))));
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
        RulesFor::Project(owner) => out = out.into_iter().flat_map(|r| with_owner_classes(r, owner)).collect(),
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

/// A rules file split at pcbc's block: the owner's bytes before and after it, and the block (its begin line's sha, its
/// inner text). The block runs from the first `# pcbc begin <sha12>` line to the first `# pcbc end` line after it, or to
/// the file's end when none follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split<'a> {
    pub before: &'a str,
    pub block: Option<(&'a str, &'a str)>,
    pub after: &'a str,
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
                    return Split { before: &text[..at], block: Some((sha, &body[..end])), after: &body[end + l2.len()..] };
                }
                end += l2.len();
            }
            return Split { before: &text[..at], block: Some((sha, body)), after: "" };
        }
        at += line.len();
    }
    Split { before: text, block: None, after: "" }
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
}

/// The state of `text`'s block.
pub fn state(text: &str, last: Option<&str>) -> BlockState {
    let Some((sha, body)) = split(text).block else { return BlockState::Absent };
    if short(body) != sha {
        return BlockState::Changed(format!("the text inside it is not the text its begin line's sha {sha} was written for (an edit inside the block)"));
    }
    match last {
        Some(l) if l != sha => BlockState::Changed(format!("it is block {sha}, and compile last wrote block {l} (a block written back over the last one, as a Board Setup OK writes the text it read)")),
        _ => BlockState::Intact,
    }
}

/// The rules file with `block` in place of its own, every byte outside the old block kept and the block last; a file
/// with no block gains it at its end, and no file is `(version 1)` and the block.
pub fn into_file(text: Option<&str>, block: &str) -> String {
    let Some(text) = text else { return format!("(version 1)\n{block}") };
    let s = split(text);
    let mut out = format!("{}{}", s.before, s.after);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(block);
    out
}

/// The names of the rules outside the block: the owner's own, which pcbc never edits.
pub fn outside(text: &str) -> Vec<String> {
    let s = split(text);
    let owner = format!("{}{}", s.before, s.after);
    rules_of(&owner).map(|v| v.into_iter().map(|t| t.0).collect()).unwrap_or_default()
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
    let Some((_, body)) = project.and_then(|t| split(t).block) else {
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
        assert_eq!(into_file(None, &b), format!("(version 1)\n{b}"));
        let owner = "(version 1)\n# mine\n(rule \"owner\" (constraint clearance (min 1mm)))";
        let once = into_file(Some(owner), &b);
        assert_eq!(once, format!("{owner}\n{b}"));
        assert_eq!(state(&once, None), BlockState::Intact);
        let b2 = block(&[rule("pcbc a", "0.3mm")]);
        assert_eq!(into_file(Some(&once), &b2), format!("{owner}\n{b2}"));
        // A rule the owner adds after the block stays his, byte for byte, and the block moves last again.
        let after = format!("{once}(rule \"later\" (constraint clearance (min 2mm)))\n");
        assert_eq!(into_file(Some(&after), &b2), format!("{owner}\n(rule \"later\" (constraint clearance (min 2mm)))\n{b2}"));
        assert_eq!(outside(&after), ["owner", "later"]);
    }

    /// A hand edit inside the block, and a block written back over a later one, are changed; with no record of the
    /// last write a block whose text is its own sha's is intact.
    #[test]
    fn a_changed_block_is_known_by_its_sha_and_the_last_write() {
        let old = block(&[rule("pcbc a", "0.2mm")]);
        let new = block(&[rule("pcbc a", "0.3mm")]);
        let sha = |b: &str| b[BEGIN.len()..BEGIN.len() + 12].to_string();
        let file = into_file(None, &new);
        assert_eq!(state(&file, Some(&sha(&new))), BlockState::Intact);
        assert_eq!(state(&file, None), BlockState::Intact);
        assert!(matches!(state(&into_file(None, &old), Some(&sha(&new))), BlockState::Changed(_)));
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
        assert!(drift(Some(&into_file(Some(owner), &block(&rules))), &rules, "x.kicad_dru").is_none());
        let f = drift(Some(owner), &rules, "x.kicad_dru").unwrap();
        assert!(f.message.contains("holds no pcbc block"), "{}", f.message);
        let more = [rule("pcbc a", "0.2mm"), rule("pcbc b", "0.5mm")];
        let f = drift(Some(&into_file(Some(owner), &block(&rules))), &more, "x.kicad_dru").unwrap();
        assert!(f.message.contains("0 only in the block") && f.message.contains("1 only compiled"), "{}", f.message);
    }

    /// In the owner's project a clearance rule is followed by one rule per class of his that asks more, ascending, so
    /// each item is held to the larger of the two; a 0 mm rule, which only relaxes, is not written; other constraints,
    /// and a rule as strict as every class, stand as compiled.
    #[test]
    fn a_clearance_rule_never_lowers_an_owner_class() {
        use crate::project::OwnerClass;
        let owner = [OwnerClass { name: "Power".into(), clearance_mm: 0.2 }, OwnerClass { name: "USB".into(), clearance_mm: 0.155 }, OwnerClass { name: "Default".into(), clearance_mm: 0.1 }];
        let r = with_owner_classes(named("x", rule("", "0.13mm")), &owner);
        assert_eq!(r.len(), 3);
        assert_eq!((r[1].constraint.as_str(), r[1].condition.as_str()), ("clearance (min 0.155mm)", "A.NetName == 'SW' && (A.hasNetclass('USB') || B.hasNetclass('USB'))"));
        assert_eq!((r[2].constraint.as_str(), r[2].condition.as_str()), ("clearance (min 0.2mm)", "A.NetName == 'SW' && (A.hasNetclass('Power') || B.hasNetclass('Power'))"));
        assert_eq!(r[2].name, "pcbc x in the owner's class Power: clearance>=0.2mm [the owner's net class Power, which this rule would otherwise lower]");
        assert!(with_owner_classes(rule("z", "0mm"), &owner).is_empty());
        assert_eq!(with_owner_classes(rule("y", "0.2mm"), &owner).len(), 1);
        let edge = Rule { constraint: "edge_clearance (min 0.3mm)".into(), ..rule("e", "0") };
        assert_eq!(with_owner_classes(edge.clone(), &owner), [edge]);
    }
}
