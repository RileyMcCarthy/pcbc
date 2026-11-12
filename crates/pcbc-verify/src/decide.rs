//! The decision rule (docs/rust-architecture.md §25.7). Every method gives an interval [lo, hi] for its measure; a
//! method calls pass when the whole interval meets the limit, fail when the whole interval breaks it, and nothing when
//! the interval straddles it. A verdict passes when a method calls pass and none calls fail, fails when a method calls
//! fail and none calls pass, and is not checked otherwise: with `verify.methods_disagree` (an error, so `ok` is false)
//! when two methods call opposite ways, or `verify.within_uncertainty` naming the method that would decide when none
//! calls at all. A method that cannot decide does not weaken one that can: an exact pass is a pass beside a raster
//! whose cell straddles the limit.

use pcbc_model::{Fact, Status};

/// Which side of the limit a property keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    /// The measure must be at most this (a span, an inductance).
    AtMost(f64),
    /// The measure must be at least this (a width, a current).
    AtLeast(f64),
}

/// What one method says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Pass,
    Fail,
    /// Its interval straddles the limit.
    Undecided,
}

/// One method's interval against the limit.
pub fn call(lo: f64, hi: f64, limit: Limit) -> Call {
    match limit {
        Limit::AtMost(l) if hi <= l => Call::Pass,
        Limit::AtMost(l) if lo > l => Call::Fail,
        Limit::AtLeast(l) if lo >= l => Call::Pass,
        Limit::AtLeast(l) if hi < l => Call::Fail,
        _ => Call::Undecided,
    }
}

/// One method's call, by the method's name (its algorithm and source, as the verdict's checker names it).
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub method: String,
    pub call: Call,
}

impl Said {
    pub fn new(method: impl Into<String>, call: Call) -> Said {
        Said { method: method.into(), call }
    }
}

/// The verdict the methods give, and the fact a not-checked verdict carries. `req` is the requirement's id,
/// `property` its property word, and `deciding` the method that would decide when none does.
pub fn decide(said: &[Said], req: &str, property: &str, deciding: &str) -> (Status, Option<Fact>) {
    let names = |c: Call| -> Vec<String> { said.iter().filter(|s| s.call == c).map(|s| s.method.clone()).collect() };
    let (pass, fail) = (names(Call::Pass), names(Call::Fail));
    match (pass.is_empty(), fail.is_empty()) {
        (false, false) => (
            Status::NotChecked,
            Some(
                Fact::error(
                    "verify.methods_disagree",
                    format!("{req} {property}: {} passes it and {} fails it", pass.join(", "), fail.join(", ")),
                )
                .req(req)
                .items(pass.into_iter().chain(fail)),
            ),
        ),
        (true, false) => (Status::Fail, None),
        (false, true) => (Status::Pass, None),
        (true, true) => (
            Status::NotChecked,
            Some(
                Fact::warning(
                    "verify.within_uncertainty",
                    format!(
                        "{req} {property}: {} cannot tell it from its limit; {deciding} would decide",
                        if said.is_empty() { "no method".to_string() } else { said.iter().map(|s| s.method.as_str()).collect::<Vec<_>>().join(", ") }
                    ),
                )
                .req(req)
                .items([deciding.to_string()]),
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A raster's ±0.01 mm cell around 0.79 mm against a 0.7814 mm width straddles it: no call, and alone the
    /// verdict is not checked, naming the method that would decide.
    #[test]
    fn a_straddling_interval_is_not_checked() {
        assert_eq!(call(0.78, 0.80, Limit::AtLeast(0.7814)), Call::Undecided);
        assert_eq!(call(0.7815, 0.80, Limit::AtLeast(0.7814)), Call::Pass);
        assert_eq!(call(0.70, 0.7813, Limit::AtLeast(0.7814)), Call::Fail);
        // At the limit is within it; a nanometre past is not.
        assert_eq!(call(6.0, 6.0, Limit::AtMost(6.0)), Call::Pass);
        assert_eq!(call(5.999_999, 6.000_001, Limit::AtMost(6.0)), Call::Undecided);
        let (status, fact) = decide(&[Said::new("raster 0.01 mm", Call::Undecided)], "Path(SW:U1.SW>L1.1)", "current", "exact item cores");
        assert_eq!(status, Status::NotChecked);
        let f = fact.unwrap();
        assert_eq!((f.code.as_str(), f.severity), ("verify.within_uncertainty", pcbc_model::Severity::Warning));
        assert_eq!(f.items, ["exact item cores"]);
        // An exact call is not weakened by a raster that cannot decide.
        let (status, fact) = decide(
            &[Said::new("exact", Call::Pass), Said::new("raster", Call::Undecided)],
            "r",
            "current",
            "x",
        );
        assert_eq!((status, fact), (Status::Pass, None));
        assert_eq!(decide(&[Said::new("exact", Call::Fail), Said::new("raster", Call::Undecided)], "r", "current", "x").0, Status::Fail);
        assert_eq!(decide(&[], "r", "current", "x").0, Status::NotChecked);
    }

    /// One method surely passing and another surely failing is never a verdict: not checked, and an error fact names
    /// both, so the run is not ok.
    #[test]
    fn methods_that_disagree_are_an_error() {
        let (status, fact) = decide(
            &[Said::new("exact item cores", Call::Pass), Said::new("raster 0.01 mm", Call::Fail)],
            "Path(5V:L1.2>C_OUT1.1>J_OUT.1)",
            "current",
            "x",
        );
        assert_eq!(status, Status::NotChecked);
        let f = fact.unwrap();
        assert_eq!(f.code, "verify.methods_disagree");
        assert!(f.is_error());
        assert_eq!(f.items, ["exact item cores", "raster 0.01 mm"]);
        assert_eq!(f.req.as_deref(), Some("Path(5V:L1.2>C_OUT1.1>J_OUT.1)"));
    }
}
