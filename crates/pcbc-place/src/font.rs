//! KiCad's stroke font, measured: where a reference designator's ink lies, so the silk pass can keep it the fab's
//! clearance from everything else before KiCad's DRC judges the printed text.
//!
//! Measured 2026-11-01 with KiCad 10.0.6's own `pcbnew` module (`PCB_TEXT::GetEffectiveTextShape().BBox()`), text
//! 1 mm high with a 1/6 mm stroke (JLC's preferred 1:6 ratio), on printable ASCII: each glyph's advance and its ink box
//! when written alone, left-justified and vertically centred. A string's box, centred: x from `x0(first) - A/2 - K` to
//! `sum of the advances before the last + x1(last) - A/2 - K` (A the sum of every advance, K = 0.65788 x the stroke),
//! y from the least `y0` to the greatest `y1`. Checked against KiCad on 917 strings (every reference of the seven
//! measured boards and 400 random ones): within 0.00002 mm. Scales with the height; a stroke other than 1/6 of it
//! widens the box by the difference, a superset. A measurement, not an enforced number: KiCad judges the text.

/// (glyph, advance, x0, x1, y0, y1), mm at 1 mm height and a 1/6 mm stroke.
const GLYPHS: &[(char, f64, f64, f64, f64, f64)] = &[
    ('!', 0.47619, 0.21679, 0.4787, -0.62938, 0.53729),
    ('"', 0.76191, 0.21679, 0.76441, -0.62938, -0.27224),
    ('#', 1.0, 0.12155, 1.09774, -0.72462, 0.72776),
    ('$', 0.95238, 0.21679, 0.95489, -0.77224, 0.68014),
    ('%', 1.14286, 0.21679, 1.14536, -0.62938, 0.53729),
    ('&', 1.23809, 0.26441, 1.2406, -0.62938, 0.53729),
    ('\'', 0.47619, 0.21679, 0.4787, -0.62938, -0.27224),
    ('(', 0.66667, 0.26441, 0.71679, -0.77224, 0.91824),
    (')', 0.66667, 0.16917, 0.62155, -0.77224, 0.91824),
    ('*', 0.76191, 0.16917, 0.81203, -0.62938, -0.03414),
    ('+', 1.23809, 0.26441, 1.19298, -0.39129, 0.53729),
    (',', 0.47619, 0.21679, 0.4787, 0.323, 0.68014),
    ('-', 1.23809, 0.26441, 1.19298, -0.01034, 0.15633),
    ('.', 0.47619, 0.21679, 0.4787, 0.27538, 0.53729),
    ('/', 1.04762, 0.12155, 1.14536, -0.677, 0.77538),
    ('0', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    ('1', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    ('2', 0.95238, 0.16917, 0.95489, -0.62938, 0.53729),
    ('3', 0.95238, 0.16917, 0.95489, -0.62938, 0.53729),
    ('4', 0.95238, 0.21679, 1.00251, -0.677, 0.53729),
    ('5', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    ('6', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    ('7', 0.95238, 0.16917, 1.00251, -0.62938, 0.53729),
    ('8', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    ('9', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    (':', 0.47619, 0.21679, 0.4787, -0.24843, 0.53729),
    (';', 0.47619, 0.21679, 0.4787, -0.24843, 0.68014),
    ('<', 1.23809, 0.26441, 1.19298, -0.29605, 0.44205),
    ('=', 1.23809, 0.26441, 1.19298, -0.15319, 0.29919),
    ('>', 1.23809, 0.26441, 1.19298, -0.29605, 0.44205),
    ('?', 0.85714, 0.21679, 0.85965, -0.62938, 0.53729),
    ('@', 1.28571, 0.21679, 1.28822, -0.4389, 0.68014),
    ('A', 0.85714, 0.12155, 0.95489, -0.62938, 0.53729),
    ('B', 1.0, 0.26441, 1.00251, -0.62938, 0.53729),
    ('C', 1.0, 0.21679, 1.00251, -0.62938, 0.53729),
    ('D', 1.0, 0.26441, 1.00251, -0.62938, 0.53729),
    ('E', 0.90476, 0.26441, 0.90727, -0.62938, 0.53729),
    ('F', 0.85714, 0.26441, 0.90727, -0.62938, 0.53729),
    ('G', 1.0, 0.21679, 1.00251, -0.62938, 0.53729),
    ('H', 1.04762, 0.26441, 1.00251, -0.62938, 0.53729),
    ('I', 0.47619, 0.26441, 0.43108, -0.62938, 0.53729),
    ('J', 0.7619, 0.16917, 0.71679, -0.62938, 0.53729),
    ('K', 1.0, 0.26441, 1.00251, -0.62938, 0.53729),
    ('L', 0.80952, 0.26441, 0.90727, -0.62938, 0.53729),
    ('M', 1.14286, 0.26441, 1.09774, -0.62938, 0.53729),
    ('N', 1.04762, 0.26441, 1.00251, -0.62938, 0.53729),
    ('O', 1.04762, 0.21679, 1.05012, -0.62938, 0.53729),
    ('P', 1.0, 0.26441, 1.00251, -0.62938, 0.53729),
    ('Q', 1.04762, 0.21679, 1.09774, -0.62938, 0.63252),
    ('R', 1.0, 0.26441, 1.00251, -0.62938, 0.53729),
    ('S', 0.95238, 0.21679, 0.95489, -0.62938, 0.53729),
    ('T', 0.7619, 0.12155, 0.85965, -0.62938, 0.53729),
    ('U', 1.04762, 0.26441, 1.00251, -0.62938, 0.53729),
    ('V', 0.85714, 0.12155, 0.95489, -0.62938, 0.53729),
    ('W', 1.14286, 0.16917, 1.19298, -0.62938, 0.53729),
    ('X', 0.95238, 0.16917, 1.00251, -0.62938, 0.53729),
    ('Y', 0.85714, 0.12155, 0.95489, -0.62938, 0.53729),
    ('Z', 0.95238, 0.16917, 1.00251, -0.62938, 0.53729),
    ('[', 0.66667, 0.31203, 0.71679, -0.72462, 0.87062),
    ('\\', 0.66667, -0.06892, 0.95489, -0.72462, 0.72776),
    (']', 0.66667, 0.16917, 0.57393, -0.72462, 0.87062),
    ('^', 0.57143, 0.12155, 0.66917, -0.677, -0.36747),
    ('_', 0.76191, 0.02632, 0.95489, 0.46586, 0.63252),
    ('`', 0.38095, 0.12155, 0.43108, -0.677, -0.36747),
    ('a', 0.90476, 0.21679, 0.85965, -0.29605, 0.53729),
    ('b', 0.90476, 0.26441, 0.90727, -0.62938, 0.53729),
    ('c', 0.85714, 0.21679, 0.85965, -0.29605, 0.53729),
    ('d', 0.90476, 0.21679, 0.85965, -0.62938, 0.53729),
    ('e', 0.85714, 0.21679, 0.85965, -0.29605, 0.53729),
    ('f', 0.57143, 0.12155, 0.66917, -0.62938, 0.53729),
    ('g', 0.90476, 0.21679, 0.85965, -0.29605, 0.87062),
    ('h', 0.90476, 0.26441, 0.85965, -0.62938, 0.53729),
    ('i', 0.47619, 0.21679, 0.4787, -0.62938, 0.53729),
    ('j', 0.47619, 0.07393, 0.4787, -0.62938, 0.87062),
    ('k', 0.80952, 0.26441, 0.81203, -0.62938, 0.53729),
    ('l', 0.52381, 0.26441, 0.57393, -0.62938, 0.53729),
    ('m', 1.33333, 0.26441, 1.28822, -0.29605, 0.53729),
    ('n', 0.90476, 0.26441, 0.85965, -0.29605, 0.53729),
    ('o', 0.90476, 0.21679, 0.90727, -0.29605, 0.53729),
    ('p', 0.90476, 0.26441, 0.90727, -0.29605, 0.87062),
    ('q', 0.90476, 0.21679, 0.85965, -0.29605, 0.87062),
    ('r', 0.61905, 0.26441, 0.71679, -0.29605, 0.53729),
    ('s', 0.80952, 0.21679, 0.81203, -0.29605, 0.53729),
    ('t', 0.57143, 0.12155, 0.66917, -0.62938, 0.53729),
    ('u', 0.90476, 0.26441, 0.85965, -0.29605, 0.53729),
    ('v', 0.76191, 0.16917, 0.81203, -0.29605, 0.53729),
    ('w', 1.04762, 0.16917, 1.09774, -0.29605, 0.53729),
    ('x', 0.80952, 0.16917, 0.85965, -0.29605, 0.53729),
    ('y', 0.76191, 0.16917, 0.81203, -0.29605, 0.87062),
    ('z', 0.80952, 0.16917, 0.85965, -0.29605, 0.53729),
    ('{', 0.66667, 0.21679, 0.71679, -0.77224, 0.91824),
    ('|', 0.95238, 0.5025, 0.66917, -0.72462, 0.87062),
    ('}', 0.66667, 0.16917, 0.66917, -0.77224, 0.91824),
    ('~', 0.71429, 0.12155, 0.76441, -0.10557, 0.15633),
];

/// The stroke the table was measured at, per mm of height.
const STROKE: f64 = 1.0 / 6.0;
/// KiCad's centring offset per mm of stroke.
const K: f64 = 0.65788;

/// A glyph's advance and ink box; a character the table does not hold takes the envelope of every glyph it does, so the
/// text's box is never under KiCad's (the silk pass also says so, `place.font`): the widest advance, and each glyph's
/// ink shifted by half of what that advance adds to its own (the text is centred on its advance, so a wider slot moves
/// the characters before it left and after it right by that half).
fn glyph(c: char) -> (f64, f64, f64, f64, f64) {
    if let Some(g) = GLYPHS.iter().find(|g| g.0 == c) {
        return (g.1, g.2, g.3, g.4, g.5);
    }
    let adv = GLYPHS.iter().map(|g| g.1).fold(f64::NEG_INFINITY, f64::max);
    GLYPHS.iter().fold((adv, f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY), |a, g| {
        let d = (adv - g.1) / 2.0;
        (adv, a.1.min(g.2 + d), a.2.max(g.3 + d), a.3.min(g.4), a.4.max(g.5))
    })
}

/// The characters of `text` the measured table does not hold.
pub fn unknown(text: &str) -> Vec<char> {
    text.chars().filter(|c| !GLYPHS.iter().any(|g| g.0 == *c)).collect()
}

/// The ink box of `text` centred at the origin, reading across: (x0, y0, x1, y1), mm, for text `size` mm high with a
/// `stroke` mm stroke (y down).
pub fn text_box(text: &str, size: f64, stroke: f64) -> (f64, f64, f64, f64) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let adv: f64 = chars.iter().map(|c| glyph(*c).0).sum();
    let k = K * STROKE;
    let before: f64 = chars[..chars.len() - 1].iter().map(|c| glyph(*c).0).sum();
    let x0 = glyph(chars[0]).1 - adv / 2.0 - k;
    let x1 = before + glyph(chars[chars.len() - 1]).2 - adv / 2.0 - k;
    let y0 = chars.iter().map(|c| glyph(*c).3).fold(f64::INFINITY, f64::min);
    let y1 = chars.iter().map(|c| glyph(*c).4).fold(f64::NEG_INFINITY, f64::max);
    let extra = (stroke / size - STROKE).abs();
    (size * (x0 - extra), size * (y0 - extra), size * (x1 + extra), size * (y1 + extra))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Known answers from KiCad 10.0.6 (`pcbnew`, 1 mm text, 1/6 mm stroke, centred).
    #[test]
    fn a_reference_box_is_kicads() {
        for (t, want) in
            [("C_MCU_HF", (-3.702381, -0.629381, 3.75, 0.632524)), ("A", (-0.416666, -0.629381, 0.416667, 0.537286))]
        {
            let b = text_box(t, 1.0, 1.0 / 6.0);
            for (g, w) in [(b.0, want.0), (b.1, want.1), (b.2, want.2), (b.3, want.3)] {
                assert!((g - w).abs() < 1e-4, "{t}: {b:?} against {want:?}");
            }
        }
    }

    /// A character the table does not hold is never measured smaller than any glyph it does (refutation round 4: it took
    /// W's box, and 'm', '@' and '&' are wider). Fails when the fallback is one glyph's.
    #[test]
    fn an_unmeasured_character_is_at_least_every_glyph() {
        for (pre, post) in [("", ""), ("C", "1"), ("U_", "")] {
            let odd = text_box(&format!("{pre}\u{263a}{post}"), 1.0, 1.0 / 6.0);
            for g in GLYPHS {
                let b = text_box(&format!("{pre}{}{post}", g.0), 1.0, 1.0 / 6.0);
                assert!(
                    odd.0 <= b.0 + 1e-12 && odd.1 <= b.1 + 1e-12 && odd.2 >= b.2 - 1e-12 && odd.3 >= b.3 - 1e-12,
                    "{pre}{:?}{post}: {b:?} {odd:?}",
                    g.0
                );
            }
        }
        assert_eq!(unknown("U\u{263a}1"), vec!['\u{263a}']);
    }
}
