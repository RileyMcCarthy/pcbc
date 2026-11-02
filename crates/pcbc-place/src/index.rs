//! A uniform-grid index of boxes in nm: which boxes lie near a query, in time that follows the neighbours, not the
//! board. Every legality question placement asks goes through one (docs/rust-architecture.md §18.8: no all-pairs
//! loops).

use pcbc_model::layout::{Nm, Rect};
use std::collections::HashMap;

/// A bin's side: 2 mm, about a small part's courtyard, so a query touches a handful of bins.
pub const CELL: Nm = 2_000_000;

fn cells(r: &Rect) -> impl Iterator<Item = (i64, i64)> {
    let (x0, x1) = (r.x0.div_euclid(CELL), r.x1.div_euclid(CELL));
    let (y0, y1) = (r.y0.div_euclid(CELL), r.y1.div_euclid(CELL));
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

/// Boxes by the bins they cover, each with a caller's id.
#[derive(Clone, Debug, Default)]
pub struct Bins {
    map: HashMap<(i64, i64), Vec<usize>>,
    rects: Vec<(usize, Rect)>,
}

impl Bins {
    pub fn insert(&mut self, id: usize, r: Rect) {
        let k = self.rects.len();
        self.rects.push((id, r));
        for c in cells(&r) {
            self.map.entry(c).or_default().push(k);
        }
    }

    /// Every (id, box) whose box shares area with `r`, each once, in insertion order.
    pub fn overlapping(&self, r: &Rect) -> Vec<(usize, Rect)> {
        let mut ks: Vec<usize> = cells(r).filter_map(|c| self.map.get(&c)).flatten().copied().collect();
        ks.sort_unstable();
        ks.dedup();
        ks.into_iter().map(|k| self.rects[k]).filter(|(_, b)| b.overlaps(r)).collect()
    }

    /// The box of everything indexed, when anything is.
    pub fn extent(&self) -> Option<Rect> {
        self.rects.iter().map(|(_, r)| *r).reduce(|a, b| a.union(&b))
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_finds_exactly_the_boxes_it_overlaps() {
        let mut b = Bins::default();
        b.insert(7, Rect::new(0, 0, 1_000_000, 1_000_000));
        b.insert(8, Rect::new(5_000_000, 5_000_000, 9_000_000, 9_000_000));
        b.insert(9, Rect::new(-3_000_000, 0, -1_000_000, 500_000));
        let ids = |r: Rect| b.overlapping(&r).into_iter().map(|(i, _)| i).collect::<Vec<_>>();
        assert_eq!(ids(Rect::new(500_000, 500_000, 6_000_000, 6_000_000)), vec![7, 8]);
        // Touching an edge shares no area.
        assert!(ids(Rect::new(1_000_000, 0, 2_000_000, 1_000_000)).is_empty());
        assert_eq!(ids(Rect::new(-2_000_000, 100, -1_500_000, 200)), vec![9]);
        assert_eq!(b.extent(), Some(Rect::new(-3_000_000, 0, 9_000_000, 9_000_000)));
    }
}
