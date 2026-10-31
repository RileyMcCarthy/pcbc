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
    // Cells, each a stack down its column.
    let mut by_cell: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (i, r) in regions.iter().enumerate() {
        by_cell.entry((r.row, r.col)).or_default().push(i);
    }
    for v in by_cell.values_mut() {
        v.sort_by_key(|&i| (regions[i].stack, i));
    }
    let stack_h =
        |v: &[usize]| v.iter().map(|&i| local[i].height()).sum::<f64>() + GUTTER * (v.len().saturating_sub(1)) as f64;
    // A stack beside a hub taller than the row's hub (or its tallest region) opens further columns outward, so the
    // sheet grows across before it grows down.
    // The height a sheet of the regions' total area would have at the paper's 1.41 aspect.
    let area: f64 = local.iter().map(|f| (f.width() + GUTTER) * (f.height() + GUTTER)).sum();
    let balanced = (area / 1.41).sqrt();
    let mut limit: BTreeMap<u32, f64> = BTreeMap::new();
    for ((row, _), v) in &by_cell {
        let hub = v.iter().filter(|&&i| regions[i].hub).map(|&i| local[i].height()).fold(0.0, f64::max);
        let tallest = v.iter().map(|&i| local[i].height()).fold(0.0, f64::max);
        let e = limit.entry(*row).or_insert(balanced);
        *e = e.max(hub).max(tallest);
    }
    // (row, col, sub) → stack; sub grows outward from the hub (negative to its left).
    let mut cells: BTreeMap<(u32, i64, i64), Vec<usize>> = BTreeMap::new();
    for ((row, col), v) in &by_cell {
        if v.iter().all(|&i| regions[i].alone) {
            continue;
        }
        let face = v.iter().find_map(|&i| regions[i].face);
        let outward: i64 = match face {
            Some(pcbc_model::sch::Side::Right) => -1,
            Some(pcbc_model::sch::Side::Left) => 1,
            _ => 0,
        };
        let mut sub = 0i64;
        let mut cur: Vec<usize> = Vec::new();
        for &i in v {
            let mut next = cur.clone();
            next.push(i);
            if outward != 0 && !cur.is_empty() && stack_h(&next) > limit[row] + 1e-6 {
                cells.insert((*row, *col as i64, sub), std::mem::take(&mut cur));
                sub += outward;
            }
            cur.push(i);
        }
        cells.insert((*row, *col as i64, sub), cur);
    }
    let mut col_w: BTreeMap<(i64, i64), f64> = BTreeMap::new();
    for ((_, col, sub), v) in &cells {
        let w = v.iter().map(|&i| local[i].width()).fold(0.0, f64::max);
        let e = col_w.entry((*col, *sub)).or_insert(0.0);
        *e = e.max(w);
    }
    let mut col_x: BTreeMap<(i64, i64), f64> = BTreeMap::new();
    let mut x = START;
    for (k, w) in &col_w {
        col_x.insert(*k, x);
        x += w + GUTTER;
    }
    let mut rows: Vec<u32> = regions.iter().map(|r| r.row).collect();
    rows.sort_unstable();
    rows.dedup();
    let mut row_y: BTreeMap<u32, f64> = BTreeMap::new();
    let mut y = START;
    for r in &rows {
        row_y.insert(*r, y);
        let h = cells.iter().filter(|((rr, _, _), _)| rr == r).map(|(_, v)| stack_h(v)).fold(0.0, f64::max);
        y += h + GUTTER;
    }
    let mut origin = vec![(0.0, 0.0); n];
    for ((row, col, sub), v) in &cells {
        let mut y = row_y[row];
        for &i in v {
            let f = &local[i];
            origin[i] = (snap(col_x[&(*col, *sub)] - f.x0, G), snap(y - f.y0, G));
            y += f.height() + GUTTER;
        }
    }
    // Regions beside no hub flow in rows under the grid, each row as wide as the grid or the balanced sheet. A grid
    // far wider than the balanced sheet (a board of many hubs) flows whole, in the grid's order, so neighbours stay
    // near.
    let grid_w = x - START;
    let flow_all = grid_w > 1.6 * balanced * 1.41;
    let mut alone: Vec<usize> = (0..n).filter(|&i| regions[i].alone).collect();
    if flow_all {
        let mut order: Vec<((i64, i64, u32), usize)> = Vec::new();
        for ((row, col, sub), v) in &cells {
            for (k, &i) in v.iter().enumerate() {
                order.push(((*col, *sub, *row * 1000 + k as u32), i));
            }
        }
        order.sort();
        alone = order.into_iter().map(|(_, i)| i).chain(alone).collect();
    }
    if !alone.is_empty() {
        let width = if flow_all { balanced * 1.41 * 1.6 } else { grid_w.max(balanced * 1.41) };
        let width = width.max(alone.iter().map(|&i| local[i].width()).fold(0.0, f64::max));
        let (mut cx, mut cy, mut shelf) = (START, if cells.is_empty() || flow_all { START } else { y }, 0.0f64);
        for i in alone {
            let f = &local[i];
            if cx > START && cx + f.width() > START + width {
                cx = START;
                cy += shelf + GUTTER;
                shelf = 0.0;
            }
            origin[i] = (snap(cx - f.x0, G), snap(cy - f.y0, G));
            cx += f.width() + GUTTER;
            shelf = shelf.max(f.height());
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
                    "the drawing does not fit an A0 sheet; the sheet is A0 and parts of it lie past its border",
                ));
                Paper::A0
            }
        },
    };
    Packed { origin, frame, paper, facts }
}
