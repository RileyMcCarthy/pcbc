//! The raster: copper painted on a grid of square cells by their centres, each cell's local width from a Euclidean
//! distance transform, and the widest route through it (docs/rust-architecture.md §25.8 V4's second method, the h2h
//! re-measure's own method). A cell is copper when its centre is (exact predicates on integer nm); its width is twice
//! its centre's distance to the nearest centre of a cell that is not copper, less one cell, so a track of width w reads
//! within one cell of w whatever its direction. Its interval is ± one cell (§25.7).

use pcbc_geom::{Polygon, Shape};
use pcbc_model::layout::{Nm, Rect};

/// Copper on every layer, on one grid.
pub struct Raster {
    pub x0: Nm,
    pub y0: Nm,
    pub cell: Nm,
    pub w: usize,
    pub h: usize,
    pub copper: Vec<Vec<bool>>,
}

/// A cell: its layer and its index on the layer's grid.
pub type Cell = (usize, usize);

impl Raster {
    /// A grid over `r` grown by two cells, `layers` deep.
    pub fn new(r: &Rect, cell: Nm, layers: usize) -> Raster {
        let (x0, y0) = (r.x0 - 2 * cell, r.y0 - 2 * cell);
        let w = ((r.x1 - x0) / cell + 3) as usize;
        let h = ((r.y1 - y0) / cell + 3) as usize;
        Raster { x0, y0, cell, w, h, copper: vec![vec![false; w * h]; layers] }
    }

    /// A cell's centre.
    pub fn centre(&self, i: usize) -> (Nm, Nm) {
        let (ix, iy) = ((i % self.w) as Nm, (i / self.w) as Nm);
        (self.x0 + ix * self.cell + self.cell / 2, self.y0 + iy * self.cell + self.cell / 2)
    }

    /// The cells whose centres lie in `r`.
    fn span(&self, r: &Rect) -> (usize, usize, usize, usize) {
        let lo = |v: Nm, o: Nm, n: usize| (((v - o - self.cell / 2) as f64 / self.cell as f64).ceil().max(0.0) as usize).min(n);
        let hi = |v: Nm, o: Nm, n: usize| ((((v - o - self.cell / 2) as f64 / self.cell as f64).floor() + 1.0).max(0.0) as usize).min(n);
        (lo(r.x0, self.x0, self.w), hi(r.x1, self.x0, self.w), lo(r.y0, self.y0, self.h), hi(r.y1, self.y0, self.h))
    }

    /// The cells whose centres a shape holds. A shape is a convex core swept by its radius, so it is convex and the
    /// cells it holds on a row are one run: the run's ends are found in floating point (`row_span`), the cells clear of
    /// them by `MARGIN` are taken, and only the cells within `MARGIN` of an end are decided by the exact predicate.
    pub fn cells_of(&self, s: &Shape) -> Vec<usize> {
        let (x0, x1, y0, y1) = self.span(&s.bbox());
        let pieces = pieces(s);
        let mut out = Vec::new();
        for iy in y0..y1 {
            let y = self.y0 + iy as Nm * self.cell + self.cell / 2;
            let Some((lo, hi)) = row_span(&pieces, y as f64) else { continue };
            let cx = |ix: usize| (self.x0 + ix as Nm * self.cell + self.cell / 2) as f64;
            let first = (((lo - MARGIN) - cx(0)) / self.cell as f64).ceil().max(x0 as f64) as usize;
            let last = (((hi + MARGIN) - cx(0)) / self.cell as f64).floor().min(x1 as f64 - 1.0);
            if last < first as f64 {
                continue;
            }
            for ix in first..=last as usize {
                let i = iy * self.w + ix;
                let x = cx(ix);
                if (x >= lo + MARGIN && x <= hi - MARGIN) || s.contains(self.centre(i)) {
                    out.push(i);
                }
            }
        }
        out
    }

    pub fn paint(&mut self, layer: usize, s: &Shape) {
        for i in self.cells_of(s) {
            self.copper[layer][i] = true;
        }
    }

    /// The cells of a region read even-odd, by scan line through the cells' centres.
    pub fn region_cells(&self, p: &Polygon) -> Vec<usize> {
        let (_, _, y0, y1) = self.span(&p.bbox());
        let mut out = Vec::new();
        for iy in y0..y1 {
            let y = self.y0 + iy as Nm * self.cell + self.cell / 2;
            let mut xs: Vec<f64> = Vec::new();
            for ring in p.rings() {
                for k in 0..ring.len() {
                    let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                    if (a.1 > y) != (b.1 > y) {
                        xs.push(a.0 as f64 + (y - a.1) as f64 * (b.0 - a.0) as f64 / (b.1 - a.1) as f64);
                    }
                }
            }
            xs.sort_by(f64::total_cmp);
            for pair in xs.chunks(2) {
                let [a, b] = pair else { continue };
                let first = ((a - (self.x0 + self.cell / 2) as f64) / self.cell as f64).ceil().max(0.0) as usize;
                let last = ((b - (self.x0 + self.cell / 2) as f64) / self.cell as f64).floor();
                if last < 0.0 {
                    continue;
                }
                for ix in first..=(last as usize).min(self.w - 1) {
                    out.push(iy * self.w + ix);
                }
            }
        }
        out
    }

    pub fn paint_region(&mut self, layer: usize, p: &Polygon) {
        for i in self.region_cells(p) {
            self.copper[layer][i] = true;
        }
    }

    /// The copper area of a layer, mm².
    pub fn area_mm2(&self, layer: usize) -> f64 {
        let c = self.cell as f64 / 1e6;
        self.copper[layer].iter().filter(|x| **x).count() as f64 * c * c
    }

    /// Each copper cell's local width on a layer, nm (zero off copper).
    pub fn widths(&self, layer: usize) -> Vec<f64> {
        let d2 = edt(&self.copper[layer], self.w, self.h);
        let c = self.cell as f64;
        d2.iter().zip(&self.copper[layer]).map(|(d, on)| if *on { 2.0 * (*d as f64).sqrt() * c - c } else { 0.0 }).collect()
    }
}

/// How far, nm, a cell centre must stand inside a run's floating-point ends to be taken without the exact predicate:
/// coordinates on a board are under 2^31 nm, so the ends' rounding is under a millionth of a nanometre.
const MARGIN: f64 = 2.0;

/// A shape as the convex pieces whose union it is, in floating point: the core itself (a polygon, or a segment), each
/// edge swept by the radius (a rectangle), and each vertex's disc, as (polygon, disc centre and radius).
enum Piece {
    Poly(Vec<(f64, f64)>),
    Disc((f64, f64), f64),
}

fn pieces(s: &Shape) -> Vec<Piece> {
    let pts: Vec<(f64, f64)> = s.core.points().iter().map(|p| (p.0 as f64, p.1 as f64)).collect();
    let r = s.r as f64;
    let mut out: Vec<Piece> = pts.iter().map(|p| Piece::Disc(*p, r)).collect();
    if pts.len() >= 2 {
        out.push(Piece::Poly(pts.clone()));
    }
    let edges = if pts.len() >= 3 { pts.len() } else { pts.len().saturating_sub(1) };
    for k in 0..edges {
        let (a, b) = (pts[k], pts[(k + 1) % pts.len()]);
        let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if l > 0.0 && r > 0.0 {
            let n = (-(b.1 - a.1) / l * r, (b.0 - a.0) / l * r);
            out.push(Piece::Poly(vec![(a.0 + n.0, a.1 + n.1), (b.0 + n.0, b.1 + n.1), (b.0 - n.0, b.1 - n.1), (a.0 - n.0, a.1 - n.1)]));
        }
    }
    out
}

/// The x extent of the pieces on the line at `y`: the union of convex pieces of a convex shape is one run.
fn row_span(pieces: &[Piece], y: f64) -> Option<(f64, f64)> {
    let mut run: Option<(f64, f64)> = None;
    let mut add = |lo: f64, hi: f64| run = Some(run.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))));
    for p in pieces {
        match p {
            Piece::Disc(c, r) => {
                let d = r * r - (y - c.1).powi(2);
                if d >= 0.0 {
                    add(c.0 - d.sqrt(), c.0 + d.sqrt());
                }
            }
            Piece::Poly(v) => {
                for k in 0..v.len() {
                    let (a, b) = (v[k], v[(k + 1) % v.len()]);
                    if (a.1 - y) * (b.1 - y) <= 0.0 {
                        if a.1 == b.1 {
                            add(a.0.min(b.0), a.0.max(b.0));
                        } else {
                            let x = a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1);
                            add(x, x);
                        }
                    }
                }
            }
        }
    }
    run
}

/// One dimension of Felzenszwalb and Huttenlocher's squared distance transform (2012), on integer cells.
fn edt_1d(f: &[i64], out: &mut [i64]) {
    let n = f.len();
    let mut v = vec![0usize; n];
    let mut z = vec![0f64; n + 1];
    let mut k = 0usize;
    let inf = i64::MAX / 4;
    let first = (0..n).find(|&q| f[q] < inf);
    let Some(first) = first else {
        out.iter_mut().for_each(|o| *o = inf);
        return;
    };
    v[0] = first;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in first + 1..n {
        if f[q] >= inf {
            continue;
        }
        loop {
            let p = v[k];
            let s = ((f[q] + (q * q) as i64) - (f[p] + (p * p) as i64)) as f64 / (2.0 * (q as f64 - p as f64));
            if s <= z[k] && k > 0 {
                k -= 1;
                continue;
            }
            if s <= z[k] {
                v[0] = q;
                z[0] = f64::NEG_INFINITY;
                z[1] = f64::INFINITY;
                break;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f64::INFINITY;
            break;
        }
    }
    let mut k = 0;
    for (q, o) in out.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let d = q as i64 - v[k] as i64;
        *o = d * d + f[v[k]];
    }
}

/// Each cell's squared distance (in cells²) to the nearest cell that is not copper; outside the grid is not copper.
fn edt(copper: &[bool], w: usize, h: usize) -> Vec<i64> {
    let inf = i64::MAX / 4;
    let mut g = vec![0i64; w * h];
    let mut col = vec![0i64; h + 2];
    let mut out = vec![0i64; h + 2];
    for x in 0..w {
        col[0] = 0;
        col[h + 1] = 0;
        for y in 0..h {
            col[y + 1] = if copper[y * w + x] { inf } else { 0 };
        }
        edt_1d(&col, &mut out);
        for y in 0..h {
            g[y * w + x] = out[y + 1];
        }
    }
    let mut row = vec![0i64; w + 2];
    let mut out = vec![0i64; w + 2];
    let mut d = vec![0i64; w * h];
    for y in 0..h {
        row[0] = 0;
        row[w + 1] = 0;
        row[1..=w].copy_from_slice(&g[y * w..(y + 1) * w]);
        edt_1d(&row, &mut out);
        d[y * w..(y + 1) * w].copy_from_slice(&out[1..=w]);
    }
    d
}

struct Uf(Vec<usize>);

impl Uf {
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a] = b;
        }
    }
}

/// What a route through the raster runs between: the start and end cells (each set joined in itself: a station's
/// pads are its end), and the barrels joining layers (pairs of cells).
pub struct Ends {
    pub from: Vec<Cell>,
    pub to: Vec<Cell>,
    pub barrels: Vec<(Cell, Cell)>,
}

impl Raster {
    fn neighbours(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = (i % self.w, i / self.w);
        [(x > 0).then(|| i - 1), (x + 1 < self.w).then(|| i + 1), (y > 0).then(|| i - self.w), (y + 1 < self.h).then(|| i + self.w)]
            .into_iter()
            .flatten()
    }

    /// The copper cells of `layer` in pieces, each cell's piece (None: no copper), cells joined through their four
    /// neighbours.
    pub fn pieces(&self, layer: usize) -> Vec<Option<usize>> {
        let n = self.w * self.h;
        let mut out = vec![None; n];
        let mut next = 0;
        for start in 0..n {
            if !self.copper[layer][start] || out[start].is_some() {
                continue;
            }
            out[start] = Some(next);
            let mut stack = vec![start];
            while let Some(i) = stack.pop() {
                for m in self.neighbours(i) {
                    if self.copper[layer][m] && out[m].is_none() {
                        out[m] = Some(next);
                        stack.push(m);
                    }
                }
            }
            next += 1;
        }
        out
    }

    /// The ends and the barrels on the grid of every layer: whether each cell is a `from` or `to` end, and each cell's
    /// barrel partners (a dense mask, the partners of the few cells a barrel stands in kept apart).
    fn wiring(&self, e: &Ends) -> Wiring {
        let n = self.w * self.h;
        let total = n * self.copper.len();
        let id = |c: &Cell| c.0 * n + c.1;
        let mut from = vec![false; total];
        let mut to = vec![false; total];
        for c in &e.from {
            from[id(c)] = true;
        }
        for c in &e.to {
            to[id(c)] = true;
        }
        let mut barrel = vec![false; total];
        let mut partners: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
        for (a, b) in &e.barrels {
            let (a, b) = (id(a), id(b));
            barrel[a] = true;
            barrel[b] = true;
            partners.entry(a).or_default().push(b);
            partners.entry(b).or_default().push(a);
        }
        Wiring { n, from, to, barrel, partners }
    }

    /// The widest route's narrowest width, nm: the largest w such that copper of local width at least w joins the
    /// ends (the end cells pass at any width). None when no copper joins them.
    pub fn widest(&self, widths: &[Vec<f64>], e: &Ends) -> Option<f64> {
        let wr = self.wiring(e);
        let n = wr.n;
        let total = n * self.copper.len();
        let (s, t) = (total, total + 1);
        let mut uf = Uf((0..total + 2).collect());
        let mut on = vec![false; total];
        let mut order: Vec<(f64, usize)> = Vec::new();
        for (l, layer) in self.copper.iter().enumerate() {
            for (i, c) in layer.iter().enumerate() {
                let k = l * n + i;
                let end = wr.from[k] || wr.to[k];
                if *c || end {
                    order.push((if end { f64::INFINITY } else { widths[l][i] }, k));
                }
            }
        }
        order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        for k in (0..total).filter(|k| wr.from[*k]) {
            uf.join(k, s);
        }
        for k in (0..total).filter(|k| wr.to[*k]) {
            uf.join(k, t);
        }
        for (w, k) in order {
            on[k] = true;
            let (l, i) = (k / n, k % n);
            for m in self.neighbours(i) {
                if on[l * n + m] {
                    uf.join(k, l * n + m);
                }
            }
            if wr.barrel[k] {
                for &m in &wr.partners[&k] {
                    if on[m] {
                        uf.join(k, m);
                    }
                }
            }
            if uf.find(s) == uf.find(t) {
                return Some(w);
            }
        }
        None
    }

    /// Whether the cells `ok` admits join the ends (the end cells always pass).
    pub fn joins(&self, ok: &dyn Fn(usize, usize) -> bool, e: &Ends) -> bool {
        let wr = self.wiring(e);
        let n = wr.n;
        let pass = |k: usize| wr.from[k] || wr.to[k] || (self.copper[k / n][k % n] && ok(k / n, k % n));
        let mut seen = vec![false; n * self.copper.len()];
        let mut stack: Vec<usize> = (0..seen.len()).filter(|k| wr.from[*k]).collect();
        for k in &stack {
            seen[*k] = true;
        }
        while let Some(k) = stack.pop() {
            if wr.to[k] {
                return true;
            }
            let (l, i) = (k / n, k % n);
            let barrels = if wr.barrel[k] { wr.partners[&k].as_slice() } else { &[] };
            for m in self.neighbours(i).map(|m| l * n + m).chain(barrels.iter().copied()) {
                if !seen[m] && pass(m) {
                    seen[m] = true;
                    stack.push(m);
                }
            }
        }
        false
    }
}

/// The ends and barrels of a route search, on the cells of every layer (`Raster::wiring`).
struct Wiring {
    n: usize,
    from: Vec<bool>,
    to: Vec<bool>,
    barrel: Vec<bool>,
    partners: std::collections::BTreeMap<usize, Vec<usize>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 0.5 mm track along x and one at 45°, each on a 0.01 mm grid: the width the raster reads in the track's middle
    /// is within one cell of 0.5 mm.
    #[test]
    fn a_tracks_width_reads_within_one_cell() {
        for (a, b) in [((0, 0), (4_000_000, 0)), ((0, 0), (3_000_000, 3_000_000))] {
            let s = Shape::seg(a, b, 250_000);
            let mut r = Raster::new(&s.bbox(), 10_000, 1);
            r.paint(0, &s);
            let w = r.widths(0);
            let mid = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
            let i = (0..w.len()).min_by_key(|i| {
                let c = r.centre(*i);
                (c.0 - mid.0).abs() + (c.1 - mid.1).abs()
            });
            let got = w[i.unwrap()];
            assert!((got - 500_000.0).abs() <= 10_000.0, "{got}");
        }
    }

    /// Two 0.2 mm tracks 0.5 mm apart are two pieces, and a third crossing both makes them one.
    #[test]
    fn pieces_are_the_copper_joined_through_neighbours() {
        let a = Shape::seg((0, 0), (2_000_000, 0), 100_000);
        let b = Shape::seg((0, 500_000), (2_000_000, 500_000), 100_000);
        let mut r = Raster::new(&a.bbox().union(&b.bbox()), 10_000, 1);
        r.paint(0, &a);
        r.paint(0, &b);
        let count = |r: &Raster| r.pieces(0).into_iter().flatten().collect::<std::collections::BTreeSet<_>>().len();
        assert_eq!(count(&r), 2);
        r.paint(0, &Shape::seg((1_000_000, 0), (1_000_000, 500_000), 100_000));
        assert_eq!(count(&r), 1);
        assert_eq!(r.pieces(0).iter().filter(|p| p.is_some()).count(), r.copper[0].iter().filter(|c| **c).count());
    }

    /// Two tracks side by side, 0.3 mm and 0.8 mm, joining two end pads: the widest route is the wider, to a cell;
    /// with the wider cut, the narrower.
    #[test]
    fn the_widest_route_is_the_wider_branch() {
        let narrow = Shape::seg((0, 0), (5_000_000, 0), 150_000);
        let wide = Shape::seg((0, 2_000_000), (5_000_000, 2_000_000), 400_000);
        let a = Shape::seg((0, 0), (0, 2_000_000), 600_000);
        let b = Shape::seg((5_000_000, 0), (5_000_000, 2_000_000), 600_000);
        let bbox = Rect::new(-700_000, -700_000, 5_700_000, 2_700_000);
        let mut r = Raster::new(&bbox, 10_000, 1);
        for s in [&narrow, &wide, &a, &b] {
            r.paint(0, s);
        }
        let ends = Ends { from: r.cells_of(&a).into_iter().map(|i| (0, i)).collect(), to: r.cells_of(&b).into_iter().map(|i| (0, i)).collect(), barrels: vec![] };
        let w = r.widest(&[r.widths(0)], &ends).unwrap();
        assert!((w - 800_000.0).abs() <= 10_000.0, "{w}");
        let mut cut = Raster::new(&bbox, 10_000, 1);
        for s in [&narrow, &a, &b] {
            cut.paint(0, s);
        }
        let w = cut.widest(&[cut.widths(0)], &ends).unwrap();
        assert!((w - 300_000.0).abs() <= 10_000.0, "{w}");
        assert!(cut.joins(&|_, _| true, &ends));
        let widths = cut.widths(0);
        assert!(!cut.joins(&|_, i| widths[i] >= 400_000.0, &ends));
    }

    /// The cells a shape holds by its runs are the cells whose centres the exact predicate holds, one by one: a disc,
    /// a track at an odd angle, a rounded pentagon, a bare triangle, a point, each placed off the grid.
    #[test]
    fn a_shapes_cells_are_the_centres_it_holds() {
        let shapes = [
            Shape::point((123_457, -98_765), 333_333),
            Shape::seg((-1_234_567, 20_001), (987_654, 765_431), 125_000),
            Shape::poly(vec![(0, 0), (600_013, -50_000), (900_000, 400_000), (450_000, 800_007), (-10_000, 500_000)], 70_001),
            Shape::poly(vec![(5_000, 5_000), (805_000, 5_000), (5_000, 605_000)], 0),
            Shape::seg((10_000, 10_000), (10_000, 10_000), 0),
        ];
        for s in &shapes {
            let r = Raster::new(&s.bbox(), 10_000, 1);
            let brute: Vec<usize> = (0..r.w * r.h).filter(|i| s.contains(r.centre(*i))).collect();
            assert_eq!(r.cells_of(s), brute, "{s:?}");
        }
    }

    /// A region painted by scan line: a 1 mm square with a 0.4 mm hole is 0.84 mm², to the cells'.
    #[test]
    fn a_region_is_painted_even_odd() {
        let p = Polygon::new(vec![
            vec![(0, 0), (1_000_000, 0), (1_000_000, 1_000_000), (0, 1_000_000)],
            vec![(300_000, 300_000), (700_000, 300_000), (700_000, 700_000), (300_000, 700_000)],
        ]);
        let mut r = Raster::new(&p.bbox(), 10_000, 1);
        r.paint_region(0, &p);
        assert!((r.area_mm2(0) - 0.84).abs() < 1e-9, "{}", r.area_mm2(0));
    }
}
