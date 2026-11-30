//! A net's span (docs/rust-architecture.md §25.8 V3): the farthest two of its pad centres, straight line, compared on
//! exact squared nanometres. Place holds a placement to it and verify judges a board by it, so both read one function.

use crate::exact::Pt;

/// The farthest pair: the indices of its two points (the earlier first) and its squared length in nm².
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Farthest {
    pub a: usize,
    pub b: usize,
    pub d2: i128,
}

impl Farthest {
    /// Its length in nm (a report: the comparison is `d2`'s).
    pub fn nm(&self) -> f64 {
        (self.d2 as f64).sqrt()
    }

    /// Its length in mm (a report).
    pub fn mm(&self) -> f64 {
        self.nm() / 1e6
    }

    /// Its length is at most `limit` nm, exactly (a limit written in mm with at most six decimals is a whole nm).
    pub fn within(&self, limit: i64) -> bool {
        self.d2 <= i128::from(limit) * i128::from(limit)
    }
}

fn d2(a: Pt, b: Pt) -> i128 {
    let (dx, dy) = (i128::from(b.0) - i128::from(a.0), i128::from(b.1) - i128::from(a.1));
    dx * dx + dy * dy
}

/// The farthest two of `pts`, the first such pair in index order when several tie; none for fewer than two points.
pub fn farthest(pts: &[Pt]) -> Option<Farthest> {
    let mut best: Option<Farthest> = None;
    for (i, a) in pts.iter().enumerate() {
        for (j, b) in pts.iter().enumerate().skip(i + 1) {
            let d = d2(*a, *b);
            if best.is_none_or(|f| d > f.d2) {
                best = Some(Farthest { a: i, b: j, d2: d });
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3-4-5 triangle in mm: the hypotenuse, exactly, and the first of two equal pairs.
    #[test]
    fn the_farthest_pair_is_exact_and_the_first_of_equals() {
        let f = farthest(&[(0, 0), (3_000_000, 0), (0, 4_000_000)]).unwrap();
        assert_eq!((f.a, f.b, f.d2), (1, 2, 25_000_000_000_000));
        assert_eq!(f.mm(), 5.0);
        let sq = farthest(&[(0, 0), (1, 0), (1, 1), (0, 1)]).unwrap();
        assert_eq!((sq.a, sq.b), (0, 2));
        assert!(farthest(&[(5, 5)]).is_none());
    }

    /// One nanometre over a limit is over it: 6 mm against pads 6 mm + 1 nm apart.
    #[test]
    fn a_nanometre_over_is_over() {
        let at = farthest(&[(0, 0), (6_000_000, 0)]).unwrap();
        assert!(at.within(6_000_000));
        let over = farthest(&[(0, 0), (6_000_001, 0)]).unwrap();
        assert!(!over.within(6_000_000));
        let diag = farthest(&[(0, 0), (3, 4)]).unwrap();
        assert!(diag.within(5) && !diag.within(4));
    }
}
