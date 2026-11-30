//! How big KiCad draws a text: the layout's text model. The score's hard text numbers are taken again from KiCad's own
//! SVG of the written sheet (`score::with_svg`), so this model ranks spots and KiCad judges them.
//!
//! The advance of every printable ASCII character in KiCad's stroke font at 1.27 mm, measured on `kicad-cli sch
//! export svg` (KiCad 10; the Python tree's `sch_font`, docs/schematic-layout.md §2.6): the `textLength` KiCad writes
//! over ten of a character in a row, less the 0.2 mm a string carries whatever its length. A string is the sum of its
//! advances plus that 0.2 mm, scaled by its size. KiCad's overbar markup `~{…}` draws its contents.

use crate::geom::{rect, Pt, Rect};
use pcbc_model::sch::Side;

const ADVANCE: &[(char, f64)] = &[
    (' ', 0.9679),
    ('!', 0.6051),
    ('"', 0.7865),
    ('#', 1.2703),
    ('$', 1.2098),
    ('%', 1.4517),
    ('&', 1.5727),
    ('\'', 0.6051),
    ('(', 0.847),
    (')', 0.847),
    ('*', 0.9679),
    ('+', 1.5727),
    (',', 0.6051),
    ('-', 1.5727),
    ('.', 0.6051),
    ('/', 1.3308),
    ('0', 1.2098),
    ('1', 1.2098),
    ('2', 1.2098),
    ('3', 1.2098),
    ('4', 1.2098),
    ('5', 1.2098),
    ('6', 1.2098),
    ('7', 1.2098),
    ('8', 1.2098),
    ('9', 1.2098),
    (':', 0.6051),
    (';', 0.6051),
    ('<', 1.5727),
    ('=', 1.5727),
    ('>', 1.5727),
    ('?', 1.0889),
    ('@', 1.6332),
    ('A', 1.0889),
    ('B', 1.2703),
    ('C', 1.2703),
    ('D', 1.2703),
    ('E', 1.1493),
    ('F', 1.0889),
    ('G', 1.2703),
    ('H', 1.3308),
    ('I', 0.6051),
    ('J', 0.9679),
    ('K', 1.2703),
    ('L', 1.0284),
    ('M', 1.4517),
    ('N', 1.3308),
    ('O', 1.3308),
    ('P', 1.2703),
    ('Q', 1.3308),
    ('R', 1.2703),
    ('S', 1.2098),
    ('T', 0.9679),
    ('U', 1.3308),
    ('V', 1.0889),
    ('W', 1.4517),
    ('X', 1.2098),
    ('Y', 1.0889),
    ('Z', 1.2098),
    ('[', 0.847),
    ('\\', 1.3308),
    (']', 0.847),
    ('^', 0.726),
    ('_', 0.9679),
    ('`', 0.4841),
    ('a', 1.1493),
    ('b', 1.1493),
    ('c', 1.0889),
    ('d', 1.1493),
    ('e', 1.0889),
    ('f', 0.726),
    ('g', 1.1493),
    ('h', 1.1493),
    ('i', 0.6051),
    ('j', 0.6051),
    ('k', 1.0284),
    ('l', 0.6655),
    ('m', 1.6936),
    ('n', 1.1493),
    ('o', 1.1493),
    ('p', 1.1493),
    ('q', 1.1493),
    ('r', 0.7865),
    ('s', 1.0284),
    ('t', 0.726),
    ('u', 1.1493),
    ('v', 0.9679),
    ('w', 1.3308),
    ('x', 1.0284),
    ('y', 0.9679),
    ('z', 1.0284),
    ('{', 0.847),
    ('|', 1.2098),
    ('}', 0.847),
    ('~', 0.9074),
];
const STRING: f64 = 0.2;
/// A character the table does not hold: a lower-case letter's advance.
const DEFAULT: f64 = 1.1493;

/// The schematic's text size (KiCad's default, 50 mil).
pub const SIZE: f64 = 1.27;
/// A text's box height around its centre line: the cap height and KiCad's stroke width with a margin.
pub const HEIGHT: f64 = 1.6;

/// The text as drawn: `~{X}` draws X with an overbar.
pub fn drawn(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("~{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        match after.find('}') {
            Some(j) => {
                out.push_str(&after[..j]);
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The length KiCad draws `s` at 1.27 mm.
pub fn width(s: &str) -> f64 {
    let d = drawn(s);
    let d = if d.is_empty() { " ".to_string() } else { d };
    d.chars().map(|c| ADVANCE.iter().find(|(k, _)| *k == c).map_or(DEFAULT, |(_, a)| *a)).sum::<f64>() + STRING
}

/// Horizontal justification as seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HJust {
    Left,
    Center,
    Right,
}

/// A field's box as it is seen: reading across (`vertical` false) or up, centred on its anchor's line.
pub fn field_box(text: &str, at: Pt, just: HJust, vertical: bool) -> Rect {
    let w = width(text) + 0.2;
    let h = HEIGHT / 2.0;
    let (lo, hi) = match just {
        HJust::Left => (0.0, w),
        HJust::Right => (-w, 0.0),
        HJust::Center => (-w / 2.0, w / 2.0),
    };
    if vertical {
        // Reading up: left-justified runs up from the anchor.
        rect(at.0 - h, at.1 - hi, at.0 + h, at.1 - lo)
    } else {
        rect(at.0 + lo, at.1 - h, at.0 + hi, at.1 + h)
    }
}

/// What a global label's outline adds around its text: KiCad's label box expansion, its default label size ratio
/// (0.375) times the text size (KiCad 10 `SCH_LABEL_BASE::GetLabelBoxExpansion`, `DEFAULT_LABEL_SIZE_RATIO`).
pub const LABEL_MARGIN: f64 = 0.375 * SIZE;

/// A global label's box (shape passive): from the anchor toward `runs`, the text's width and a margin each side long;
/// centred on the anchor's line, the text's size and a margin each side deep. KiCad draws its outline (KiCad 10
/// `SCH_GLOBALLABEL::CreateGraphicShape`) round this box grown on its three free sides by the text's pen (an eighth of
/// its size) and 3 of its 100 nm units, 0.159 mm at 1.27 mm, so the outlines of labels on pins 2.54 mm apart touch, as
/// KiCad draws them on any symbol of that pitch; what the layout keeps clear is the text and its margin.
pub fn label_box(text: &str, at: Pt, runs: Side) -> Rect {
    let len = width(text) + 2.0 * LABEL_MARGIN;
    let half = SIZE / 2.0 + LABEL_MARGIN;
    match runs {
        Side::Right => rect(at.0, at.1 - half, at.0 + len, at.1 + half),
        Side::Left => rect(at.0 - len, at.1 - half, at.0, at.1 + half),
        Side::Top => rect(at.0 - half, at.1 - len, at.0 + half, at.1),
        Side::Bottom => rect(at.0 - half, at.1, at.0 + half, at.1 + len),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_kicads_stroke_font() {
        // KiCad 10.0.6's SVG of blinky's sheet writes these `textLength`s at 1.27 mm.
        for (s, kicad) in [("R1", 2.6827), ("1k", 2.4408), ("VCC", 3.8318), ("PWR_FLAG", 9.6375)] {
            assert!((width(s) - kicad).abs() < 0.01, "{s}: {} against KiCad's {kicad}", width(s));
        }
        assert_eq!(drawn("~{RESET}"), "RESET");
        assert_eq!(width("~{CS}"), width("CS"));
    }

    #[test]
    fn a_label_runs_from_its_anchor_centred_on_its_line() {
        // Long: the text's width plus 0.47625 mm (0.375 x 1.27 mm) each side. Deep: 0.635 mm (half of 1.27 mm) plus
        // 0.47625 mm each side of the anchor's line, 1.11125 mm.
        let b = label_box("EN", (10.0, 10.0), Side::Right);
        assert_eq!((b.x0, b.y0, b.y1), (10.0, 10.0 - 1.11125, 10.0 + 1.11125));
        assert!((b.x1 - (10.0 + width("EN") + 0.9525)).abs() < 1e-9);
        let b = label_box("EN", (10.0, 10.0), Side::Top);
        assert_eq!((b.x0, b.x1, b.y1), (10.0 - 1.11125, 10.0 + 1.11125, 10.0));
        assert!(b.y0 < 10.0);
    }

    #[test]
    fn kicads_label_outline_is_the_box_grown_by_the_texts_pen() {
        // KiCad 10.0.6's SVG of given/buck's sheet draws SW's outline (anchor (99.06, 38.1), running left) from x 95.065
        // to 99.06 and y 36.8296 to 39.3704. Deep: the box and 1.27 / 8 + 0.0003 mm each side, to the 100 nm KiCad
        // rounds the margin and the pen to. Long: the box and about 0.18 mm, the pen and KiCad's text box past the
        // glyphs' advance.
        let b = label_box("SW", (99.06, 38.1), Side::Left);
        let pen = 1.27 / 8.0 + 0.0003;
        assert_eq!(b.x1, 99.06);
        assert!((b.y0 - 36.8296 - pen).abs() < 2e-4 && (39.3704 - b.y1 - pen).abs() < 2e-4, "{b:?}");
        assert!((b.x0 - 95.065 - 0.18).abs() < 0.01, "{b:?}");
    }
}
