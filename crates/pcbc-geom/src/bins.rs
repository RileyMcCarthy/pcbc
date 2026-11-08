//! A uniform-grid index of boxes in nm: which boxes lie near a query, in time that follows the neighbours, not the
//! board (docs/rust-architecture.md §18.8, §24.3: no all-pairs loops). The cell is an engine parameter that cannot
//! change an answer (a query returns exactly the boxes it overlaps); tests in both stages hold that.

use pcbc_model::layout::{Nm, Rect};
use std::collections::HashMap;

/// The default bin's side: 2 mm, about a small part's courtyard, so a query touches a handful of bins.
pub const CELL: Nm = 2_000_000;

/// Boxes by the bins they cover, each with a caller's id.
#[derive(Clone, Debug)]
pub struct Bins {
    cell: Nm,
    map: HashMap<(i64, i64), Vec<usize>>,
    rects: Vec<(usize, Rect)>,
}

impl Default for Bins {
    fn default() -> Bins {
        Bins::with_cell(CELL)
    }
}

impl Bins {
    /// An empty index whose bins are `cell` nm square (at least 1 nm).
    pub fn with_cell(cell: Nm) -> Bins {
        Bins { cell: cell.max(1), map: HashMap::new(), rects: Vec::new() }
    }

    fn cells(&self, r: &Rect) -> impl Iterator<Item = (i64, i64)> {
        let c = self.cell;
        let (x0, x1) = (r.x0.div_euclid(c), r.x1.div_euclid(c));
        let (y0, y1) = (r.y0.div_euclid(c), r.y1.div_euclid(c));
        (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
    }

    pub fn insert(&mut self, id: usize, r: Rect) {
        let k = self.rects.len();
        self.rects.push((id, r));
        let cells: Vec<(i64, i64)> = self.cells(&r).collect();
        for c in cells {
            self.map.entry(c).or_default().push(k);
        }
    }

    fn candidates(&self, r: &Rect) -> Vec<usize> {
        let mut ks: Vec<usize> = self.cells(r).filter_map(|c| self.map.get(&c)).flatten().copied().collect();
        ks.sort_unstable();
        ks.dedup();
        ks
    }

    /// Every (id, box) whose box shares area with `r`, each once, in insertion order.
    pub fn overlapping(&self, r: &Rect) -> Vec<(usize, Rect)> {
        self.candidates(r).into_iter().map(|k| self.rects[k]).filter(|(_, b)| b.overlaps(r)).collect()
    }

    /// Every (id, box) whose box shares a point with `r` (touching edges count), each once, in insertion order.
    pub fn touching(&self, r: &Rect) -> Vec<(usize, Rect)> {
        self.candidates(r).into_iter().map(|k| self.rects[k]).filter(|(_, b)| b.intersection(r).is_some()).collect()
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
        // Touching an edge shares no area, but it is touching.
        assert!(ids(Rect::new(1_000_000, 0, 2_000_000, 1_000_000)).is_empty());
        assert_eq!(b.touching(&Rect::new(1_000_000, 0, 2_000_000, 1_000_000)).len(), 1);
        assert_eq!(ids(Rect::new(-2_000_000, 100, -1_500_000, 200)), vec![9]);
        assert_eq!(b.extent(), Some(Rect::new(-3_000_000, 0, 9_000_000, 9_000_000)));
    }

    /// The cell changes no answer: every query on a random field gives the same ids at three cell sizes.
    #[test]
    fn the_cell_size_changes_no_answer() {
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % 20_000_000) as i64 - 10_000_000
        };
        let boxes: Vec<Rect> = (0..200).map(|_| {
            let (x, y) = (next(), next());
            Rect::new(x, y, x + next().abs() / 10, y + next().abs() / 10)
        }).collect();
        let index = |cell: Nm| {
            let mut b = Bins::with_cell(cell);
            for (i, r) in boxes.iter().enumerate() {
                b.insert(i, *r);
            }
            b
        };
        let (a, b, c) = (index(500_000), index(CELL), index(8_000_000));
        for _ in 0..200 {
            let (x, y) = (next(), next());
            let q = Rect::new(x, y, x + 3_000_000, y + 1_000_000);
            let ids = |b: &Bins| b.touching(&q).into_iter().map(|(i, _)| i).collect::<Vec<_>>();
            let brute: Vec<usize> = boxes.iter().enumerate().filter(|(_, r)| r.intersection(&q).is_some()).map(|(i, _)| i).collect();
            assert_eq!(ids(&a), brute);
            assert_eq!(ids(&b), brute);
            assert_eq!(ids(&c), brute);
        }
    }
}
