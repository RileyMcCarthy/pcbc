//! The regions on the sheet: each region's frame (its drawing, padded, with a band for its title) packed on the grid
//! of rows and columns `regions` chose, a locked origin where `SchRegion(at=)` says, and the paper that holds them.

use crate::font;
use crate::geom::{overlaps, rect, snap, translate, Pt, Rect};
use crate::layout::{Drawing, G};
use crate::regions::Region;
use pcbc_model::sch::{Paper, SchCore};
use pcbc_model::Fact;
use std::collections::BTreeMap;

/// Inside a region's frame, around its drawing.
pub const PAD: f64 = 2.54;
/// The title's band at the top of a frame.
pub const HEADER: f64 = 5.08;
/// Between two frames.
pub const GUTTER: f64 = 10.16;
/// Where the first frame's corner goes: inside KiCad's drawing-sheet border.
pub const START: f64 = 20.32;
/// KiCad's default drawing sheet: its border 12 mm in from the paper's edge, its title block 108 × 32 mm in the
/// bottom-right corner of the border (measured on `kicad-cli sch export svg` of an A3 sheet by the Python tree).
pub const BORDER: f64 = 12.0;
pub const TITLE_BLOCK: (f64, f64) = (108.0, 32.0);
/// Title text size.
pub const TITLE_SIZE: f64 = 2.54;

pub struct Packed {
    /// Region index → its origin on the sheet.
    pub origin: Vec<Pt>,
    /// Region index → its frame on the sheet.
    pub frame: Vec<Rect>,
    pub paper: Paper,
    pub facts: Vec<Fact>,
}

/// A region's frame in its own frame (around its origin).
pub fn local_frame(region: &Region, d: &Drawing) -> Rect {
    let drawn = d.drawn.unwrap_or(rect(0.0, 0.0, 0.0, 0.0));
    let mut f = drawn.grow(PAD);
    if region.outline {
        f.y0 -= HEADER;
        let title_w = font::width(&region.title) * TITLE_SIZE / font::SIZE + 2.0 * PAD;
        if f.width() < title_w {
            f.x1 = f.x0 + title_w;
        }
    }
    rect(snap(f.x0 - G / 2.0, G), snap(f.y0 - G / 2.0, G), snap(f.x1 + G / 2.0, G), snap(f.y1 + G / 2.0, G))
}

pub fn title_block(paper: Paper) -> Rect {
    let (w, h) = paper.size();
    rect(w - BORDER - TITLE_BLOCK.0, h - BORDER - TITLE_BLOCK.1, w - BORDER, h - BORDER)
}

pub fn fits(paper: Paper, frames: &[Rect]) -> bool {
    let (w, h) = paper.size();
    let tb = title_block(paper);
    frames
        .iter()
        .all(|f| f.x0 >= BORDER && f.y0 >= BORDER && f.x1 <= w - BORDER && f.y1 <= h - BORDER && !overlaps(f, &tb))
}

pub fn pack(regions: &[Region], drawings: &[Drawing], core: &SchCore) -> Packed {
    let n = regions.len();
    let local: Vec<Rect> = (0..n).map(|i| local_frame(&regions[i], &drawings[i])).collect();
    let mut cols: Vec<u32> = regions.iter().map(|r| r.col).collect();
    cols.sort_unstable();
    cols.dedup();
    let mut rows: Vec<u32> = regions.iter().map(|r| r.row).collect();
    rows.sort_unstable();
    rows.dedup();
    // Column widths and cell heights.
    let mut col_w: BTreeMap<u32, f64> = BTreeMap::new();
    let mut cell_h: BTreeMap<(u32, u32), f64> = BTreeMap::new();
    let mut by_cell: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = &regions[i];
        by_cell.entry((r.row, r.col)).or_default().push(i);
    }
    for (cell, v) in by_cell.iter_mut() {
        v.sort_by_key(|&i| (regions[i].stack, i));
        let h: f64 = v.iter().map(|&i| local[i].height()).sum::<f64>() + GUTTER * (v.len().saturating_sub(1)) as f64;
        cell_h.insert(*cell, h);
        let w = v.iter().map(|&i| local[i].width()).fold(0.0, f64::max);
        let e = col_w.entry(cell.1).or_insert(0.0);
        *e = e.max(w);
    }
    let mut col_x: BTreeMap<u32, f64> = BTreeMap::new();
    let mut x = START;
    for c in &cols {
        col_x.insert(*c, x);
        x += col_w[c] + GUTTER;
    }
    let mut row_y: BTreeMap<u32, f64> = BTreeMap::new();
    let mut y = START;
    for r in &rows {
        row_y.insert(*r, y);
        let h = cell_h.iter().filter(|((rr, _), _)| rr == r).map(|(_, h)| *h).fold(0.0, f64::max);
        y += h + GUTTER;
    }
    let mut origin = vec![(0.0, 0.0); n];
    for ((row, col), v) in &by_cell {
        let mut y = row_y[row];
        for &i in v {
            let f = &local[i];
            origin[i] = (snap(col_x[col] - f.x0, G), snap(y - f.y0, G));
            y += f.height() + GUTTER;
        }
    }
    let mut facts = Vec::new();
    for (i, r) in regions.iter().enumerate() {
        if let Some(line) = r.declared.map(|d| &core.regions[d]) {
            if let Some(at) = line.origin {
                origin[i] = at;
            }
        }
    }
    let frame: Vec<Rect> = (0..n).map(|i| translate(&local[i], origin[i])).collect();
    // A region whose origin a line locks never sits on another's frame.
    for i in 0..n {
        for j in (i + 1)..n {
            if overlaps(&frame[i], &frame[j]) {
                let locked: Vec<String> = [i, j]
                    .iter()
                    .filter_map(|&k| regions[k].declared.map(|d| &core.regions[d]).filter(|l| l.origin.is_some()))
                    .map(|l| format!("{}:{}", l.at.file, l.at.line))
                    .collect();
                facts.push(Fact::error(
                    "sch.region_overlap",
                    format!(
                        "regions {} and {} overlap ({:.2} mm²){}",
                        regions[i].name,
                        regions[j].name,
                        crate::geom::overlap_area(&frame[i], &frame[j]),
                        if locked.is_empty() {
                            String::new()
                        } else {
                            format!("; locked origins: {}", locked.join(", "))
                        }
                    ),
                ));
            }
        }
    }
    let paper = match core.sheet.as_ref().and_then(|s| s.paper) {
        Some(p) => {
            if !fits(p, &frame) {
                facts.push(
                    Fact::error("sch.paper", format!("SchSheet(paper={:?}): the drawing does not fit inside its border and clear of its title block", p.word()))
                        .at(core.sheet.as_ref().map(|s| s.at.clone())),
                );
            }
            p
        }
        None => match Paper::ALL.into_iter().find(|&p| fits(p, &frame)) {
            Some(p) => p,
            None => {
                facts.push(Fact::error(
                    "sch.paper",
                    "the drawing does not fit an A1 sheet; the sheet is A1 and parts of it lie past its border",
                ));
                Paper::A1
            }
        },
    };
    Packed { origin, frame, paper, facts }
}
