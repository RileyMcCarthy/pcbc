//! A Pair's two nets named so KiCad reads them as a differential pair (direction §0.7: "Pairs get KiCad-recognisable
//! names in the emitted files automatically, so KiCad's pair rules apply"; docs/rust-architecture.md §25). The sheet
//! prints the names this gives (its labels), the board carries the sheet's names, and every report maps them back to the
//! design's.
//!
//! KiCad reads a net as a pair member by its name's end (`DRC_ENGINE::MatchDpSuffix`, KiCad 10.0: from the last
//! character back, digits and `_` skipped, the first other character `+` or `P` makes it the positive member and `-` or
//! `N` the negative, its partner the same name with that character swapped). `pcbc-verify/tests/kat_rules.rs` pins the reading
//! on kicad-cli: a rule on `A.inDiffPair('*')` fires on the names this keeps or gives and not on others.

use crate::{Design, Fact, ReqBody, Subject};
use std::collections::{BTreeMap, BTreeSet};

/// KiCad's reading of a name as a pair member: whether it is the positive one, and its partner's name.
pub fn dp_member(name: &str) -> Option<(bool, String)> {
    let chars: Vec<char> = name.chars().collect();
    let mut i = chars.len();
    while i > 0 {
        let c = chars[i - 1];
        if c.is_ascii_digit() || c == '_' {
            i -= 1;
            continue;
        }
        let (pos, other) = match c {
            '+' => (true, '-'),
            '-' => (false, '+'),
            'P' => (true, 'N'),
            'N' => (false, 'P'),
            _ => return None,
        };
        let mut partner = chars.clone();
        partner[i - 1] = other;
        return Some((pos, partner.into_iter().collect()));
    }
    None
}

/// Two printed names KiCad reads as one pair, the first positive.
fn is_pair(p: &str, n: &str) -> bool {
    dp_member(p).is_some_and(|(pos, partner)| pos && partner == n)
}

/// The printed name of each Pair member whose design name KiCad would not read as that pair, by design name (every
/// other net prints its own name), and a fact for a Pair no free name can be given to.
///
/// A member keeps its name when the two already read as the pair (`USB_DP`/`USB_DN`). Otherwise both take the longest
/// prefix they share and `P`/`N` (`DPLUS`/`DMINUS` print `DP`/`DN`), or, with none shared or that name taken, the
/// positive's name and `_P`/`_N`.
pub fn pair_labels(design: &Design) -> (BTreeMap<String, String>, Vec<Fact>) {
    let mut out = BTreeMap::new();
    let mut facts = Vec::new();
    let mut taken: BTreeSet<String> = design.nets.iter().map(|n| n.name.clone()).collect();
    for r in crate::merged(&design.spec) {
        let (Subject::Pair { p, n }, ReqBody::Pair { .. }) = (&r.subject, &r.body) else { continue };
        if p == n || is_pair(p, n) {
            continue;
        }
        let common: String = p.chars().zip(n.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a).collect();
        let free = |a: &str, b: &str, taken: &BTreeSet<String>| {
            (!taken.contains(a) || a == p) && (!taken.contains(b) || b == n)
        };
        let mut pick = None;
        for base in [common.clone(), format!("{p}_")] {
            if base.is_empty() {
                continue;
            }
            let (a, b) = (format!("{base}P"), format!("{base}N"));
            if is_pair(&a, &b) && free(&a, &b, &taken) {
                pick = Some((a, b));
                break;
            }
        }
        match pick {
            Some((a, b)) => {
                taken.insert(a.clone());
                taken.insert(b.clone());
                out.insert(p.clone(), a);
                out.insert(n.clone(), b);
            }
            None => facts.push(
                Fact::error(
                    "pair.kicad_name",
                    format!("{}: no name KiCad reads as this pair is free for {p} and {n} (each candidate is another net's)", r.id),
                )
                .at(Some(r.at.clone()))
                .req(&r.id),
            ),
        }
    }
    (out, facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// KiCad's MatchDpSuffix, case by case (the KAT in pcbc-verify/tests/kat_rules.rs holds it against kicad-cli).
    #[test]
    fn kicad_reads_a_pair_by_its_last_letter() {
        assert_eq!(dp_member("/USB_DP"), Some((true, "/USB_DN".into())));
        assert_eq!(dp_member("/USB_DN"), Some((false, "/USB_DP".into())));
        assert_eq!(dp_member("D+"), Some((true, "D-".into())));
        assert_eq!(dp_member("CLK_P_1"), Some((true, "CLK_N_1".into())));
        assert_eq!(dp_member("TXN2"), Some((false, "TXP2".into())));
        assert_eq!(dp_member("DPLUS"), None);
        assert_eq!(dp_member("DM"), None);
        assert_eq!(dp_member("_12"), None);
        assert!(is_pair("A_P", "A_N") && !is_pair("A_N", "A_P") && !is_pair("A_P", "B_N"));
    }
}
