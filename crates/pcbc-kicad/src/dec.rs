//! KiCad's numbers as the exact decimals it writes (docs/rust-architecture.md §25.3). A board file's coordinates are
//! decimal text with at most six places (KiCad's internal unit is the nanometre), so a coordinate is read straight to
//! i64 nm and never passes through f64; a ratio or a dielectric constant is held as the decimal it is; an angle is a
//! decimal number of degrees, normalised to [0, 360) because KiCad writes both −90 and 270 for one turn.
//!
//! KiCad writes an angle as C's `%.10g`, so a small one carries an exponent (`5e-05`, `1.234567891e-08`: pcbnew
//! 10.0.6, `dec_reads_the_forms_kicad_writes`); the exponent form is read exactly like the plain one.

use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Neg, Sub};

/// An exact decimal: `units / 10^scale`, held with no trailing zero in `units` (so equal values are equal structs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Dec {
    units: i64,
    scale: u8,
}

/// Why number text is not a value this reader takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecError {
    /// Not `[-]digits[.digits][e[±]digits]`: a sign alone, a letter, an empty atom, a point with no digit after it.
    NotDecimal,
    /// More significant digits than an i64 holds (18).
    TooLong,
    /// More decimal places than a `Dec` holds (18): a value finer than this reader holds, not a malformed one.
    TooManyPlaces,
    /// A coordinate written finer than KiCad's nanometre (more than six places).
    FinerThanNm,
}

impl DecError {
    /// The value is well formed and finer than the reader holds (`kicad.unmapped`), rather than not a number
    /// (`kicad.malformed`).
    pub fn is_finer(&self) -> bool {
        matches!(self, DecError::TooManyPlaces | DecError::FinerThanNm)
    }
}

impl fmt::Display for DecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DecError::NotDecimal => "not a decimal number",
            DecError::TooLong => "more significant digits than 18",
            DecError::TooManyPlaces => "more than 18 decimal places",
            DecError::FinerThanNm => "more than six decimal places (finer than 1 nm)",
        })
    }
}

impl std::error::Error for DecError {}

/// The most decimal places a `Dec` holds: an i64 has 18 whole digits, and two values aligned to 18 places still
/// compare inside an i128.
const MAX_SCALE: u8 = 18;

fn pow10(n: u8) -> i128 {
    10i128.pow(u32::from(n))
}

impl Dec {
    pub const ZERO: Dec = Dec { units: 0, scale: 0 };

    /// The decimal `units / 10^scale`, normalised.
    pub fn new(units: i64, scale: u8) -> Dec {
        let (mut units, mut scale) = (units, scale);
        while scale > 0 && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        Dec { units, scale }
    }

    pub fn from_int(v: i64) -> Dec {
        Dec { units: v, scale: 0 }
    }

    /// Number text as KiCad writes it: an optional minus, digits, an optional point and digits, and an optional
    /// exponent (`e`, an optional sign, digits). Nothing else: no plus sign before the number, no point without
    /// digits on both sides.
    pub fn parse(text: &str) -> Result<Dec, DecError> {
        let (neg, body) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exp) = match body.split_once(['e', 'E']) {
            Some((m, e)) => (m, Some(e)),
            None => (body, None),
        };
        let (int, frac) = match mantissa.split_once('.') {
            Some((i, f)) => (i, f),
            None => (mantissa, ""),
        };
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(int) || (mantissa.contains('.') && !digits(frac)) {
            return Err(DecError::NotDecimal);
        }
        // The exponent's digits, capped: past 40 places either way the value is outside every bound below.
        let exp: i64 = match exp {
            None => 0,
            Some(e) => {
                let (sign, d) = match e.strip_prefix('-') {
                    Some(d) => (-1, d),
                    None => (1, e.strip_prefix('+').unwrap_or(e)),
                };
                if !digits(d) {
                    return Err(DecError::NotDecimal);
                }
                let d = d.trim_start_matches('0');
                sign * if d.len() > 2 { 99 } else { d.parse::<i64>().unwrap_or(0) }
            }
        };
        let frac = frac.trim_end_matches('0');
        let sig = format!("{int}{frac}");
        let sig = sig.trim_start_matches('0');
        if sig.is_empty() {
            return Ok(Dec::ZERO);
        }
        if sig.len() > 18 {
            return Err(DecError::TooLong);
        }
        let mut units: i64 = sig.bytes().fold(0, |u, b| u * 10 + i64::from(b - b'0'));
        let mut scale = frac.len() as i64 - exp;
        if scale < 0 {
            if sig.len() as i64 - scale > 18 {
                return Err(DecError::TooLong);
            }
            units *= 10i64.pow(scale.unsigned_abs() as u32);
            scale = 0;
        }
        if scale > i64::from(MAX_SCALE) {
            return Err(DecError::TooManyPlaces);
        }
        Ok(Dec::new(if neg { -units } else { units }, scale as u8))
    }

    /// The value in nanometres when this is millimetres: exact, or refused when it is finer than 1 nm.
    pub fn nm(&self) -> Result<i64, DecError> {
        if self.scale > 6 {
            return Err(DecError::FinerThanNm);
        }
        i64::try_from(i128::from(self.units) * pow10(6 - self.scale)).map_err(|_| DecError::TooLong)
    }

    /// The decimal `nm / 10^6`: a nanometre count as millimetres.
    pub fn from_nm(nm: i64) -> Dec {
        Dec::new(nm, 6)
    }

    pub fn is_zero(&self) -> bool {
        self.units == 0
    }

    /// Nearest f64, for the measurements that are made in floating point (a turned pad's corner).
    pub fn to_f64(&self) -> f64 {
        self.units as f64 / pow10(self.scale) as f64
    }

    /// The two values on one scale, as i128 units: each at most 18 digits shifted by at most 18 places.
    fn aligned(a: Dec, b: Dec) -> (i128, i128, u8) {
        let s = a.scale.max(b.scale);
        (i128::from(a.units) * pow10(s - a.scale), i128::from(b.units) * pow10(s - b.scale), s)
    }
}

impl Neg for Dec {
    type Output = Dec;
    fn neg(self) -> Dec {
        Dec { units: -self.units, scale: self.scale }
    }
}

impl PartialOrd for Dec {
    fn partial_cmp(&self, o: &Dec) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Dec {
    fn cmp(&self, o: &Dec) -> Ordering {
        let (a, b, _) = Dec::aligned(*self, *o);
        a.cmp(&b)
    }
}

/// `units / 10^scale` as decimal text, with no trailing zero when `units` has none.
fn write_decimal(f: &mut fmt::Formatter<'_>, units: i128, scale: u8) -> fmt::Result {
    if scale == 0 {
        return write!(f, "{units}");
    }
    let p = pow10(scale) as u128;
    let mag = units.unsigned_abs();
    let sign = if units < 0 { "-" } else { "" };
    write!(f, "{sign}{}.{:0width$}", mag / p, mag % p, width = usize::from(scale))
}

impl fmt::Display for Dec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_decimal(f, i128::from(self.units), self.scale)
    }
}

/// A direction in exact decimal degrees, counter-clockwise as KiCad turns (y down), in [0, 360): `units / 10^scale`
/// with no trailing zero. It holds every `Dec` (at most 18 places) exactly; an i128 holds 360 · 10^18 and every sum and
/// difference of two such angles, so its arithmetic is total.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Angle {
    units: i128,
    scale: u8,
}

impl Angle {
    pub const ZERO: Angle = Angle { units: 0, scale: 0 };

    /// `units / 10^scale` degrees, normalised mod 360 and stripped of trailing zeros. `scale` is at most 18 and
    /// `|units|` below 720 · 10^scale, so nothing here overflows.
    fn normalised(units: i128, scale: u8) -> Angle {
        let (mut units, mut scale) = (units.rem_euclid(360 * pow10(scale)), scale);
        while scale > 0 && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        Angle { units, scale }
    }

    /// The two angles on one scale.
    fn aligned(a: Angle, b: Angle) -> (i128, i128, u8) {
        let s = a.scale.max(b.scale);
        (a.units * pow10(s - a.scale), b.units * pow10(s - b.scale), s)
    }

    /// The angle `deg` names, normalised mod 360.
    pub fn new(deg: Dec) -> Angle {
        Angle::normalised(i128::from(deg.units), deg.scale)
    }

    pub fn parse(text: &str) -> Result<Angle, DecError> {
        Dec::parse(text).map(Angle::new)
    }

    pub fn to_f64(&self) -> f64 {
        self.units as f64 / pow10(self.scale) as f64
    }

    /// 0, 1, 2 or 3 quarter turns, when the angle is one.
    pub fn quarter(&self) -> Option<u8> {
        let q = 90 * pow10(self.scale);
        (self.units % q == 0).then(|| (self.units / q) as u8)
    }

    /// The point `p` turned by this angle about the origin, the way KiCad turns a footprint's children (y down,
    /// counter-clockwise on screen). Exact for a quarter turn; otherwise rounded to the nearest nanometre, which is
    /// what KiCad itself stores.
    pub fn turn(&self, (x, y): (i64, i64)) -> (i64, i64) {
        match self.quarter() {
            Some(0) => (x, y),
            Some(1) => (y, -x),
            Some(2) => (-x, -y),
            Some(3) => (-y, x),
            _ => {
                let a = self.to_f64().to_radians();
                let (c, s) = (a.cos(), a.sin());
                let (xf, yf) = (x as f64, y as f64);
                ((xf * c + yf * s).round() as i64, (-xf * s + yf * c).round() as i64)
            }
        }
    }
}

impl PartialOrd for Angle {
    fn partial_cmp(&self, o: &Angle) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Angle {
    fn cmp(&self, o: &Angle) -> Ordering {
        let (a, b, _) = Angle::aligned(*self, *o);
        a.cmp(&b)
    }
}

/// This angle less another: the direction relative to a frame turned by the other.
impl Sub for Angle {
    type Output = Angle;
    fn sub(self, o: Angle) -> Angle {
        let (a, b, s) = Angle::aligned(self, o);
        Angle::normalised(a - b, s)
    }
}

impl Add for Angle {
    type Output = Angle;
    fn add(self, o: Angle) -> Angle {
        let (a, b, s) = Angle::aligned(self, o);
        Angle::normalised(a + b, s)
    }
}

/// The mirror image across the x axis: a footprint flipped to the other side turns its children the other way.
impl Neg for Angle {
    type Output = Angle;
    fn neg(self) -> Angle {
        Angle::normalised(-self.units, self.scale)
    }
}

impl fmt::Display for Angle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_decimal(f, self.units, self.scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_read_exactly() {
        assert_eq!(Dec::parse("116.399999").unwrap().nm(), Ok(116_399_999));
        assert_eq!(Dec::parse("-0.000001").unwrap().nm(), Ok(-1));
        assert_eq!(Dec::parse("1.50").unwrap(), Dec::parse("1.5").unwrap());
        assert_eq!(Dec::parse("007").unwrap().nm(), Ok(7_000_000));
        assert_eq!(Dec::parse("0.2173913043").unwrap().to_string(), "0.2173913043");
        assert_eq!(Dec::parse("0.2173913043").unwrap().nm(), Err(DecError::FinerThanNm));
        assert_eq!(Dec::parse("-12.5").unwrap().to_string(), "-12.5");
        for bad in ["", "-", "+1", "1.", ".5", "1.2.3", "abc", "0x10", "1e", "e5", "1e-", "1e5.5", "1ee5", "--1"] {
            assert_eq!(Dec::parse(bad), Err(DecError::NotDecimal), "{bad:?}");
        }
        assert_eq!(Dec::parse("1234567890123456789"), Err(DecError::TooLong));
        assert!(Dec::parse("0.1").unwrap() < Dec::parse("0.10001").unwrap());
        assert_eq!(Dec::parse("-0").unwrap(), Dec::ZERO);
        assert_eq!(Dec::parse("-0.000000").unwrap(), Dec::ZERO);
        // 18 places is the most a Dec holds; a nineteenth is finer than the reader holds, not malformed.
        assert_eq!(Dec::parse("0.000000000000000001").unwrap().to_string(), "0.000000000000000001");
        assert_eq!(Dec::parse("0.0000000000000000001"), Err(DecError::TooManyPlaces));
        assert!(DecError::TooManyPlaces.is_finer() && DecError::FinerThanNm.is_finer());
        assert!(!DecError::NotDecimal.is_finer() && !DecError::TooLong.is_finer());
    }

    /// The number forms pcbnew 10.0.6 writes (its own output, saved by KiCad's bundled Python): an angle as C's
    /// `%.10g`, so `5e-05`, `1.234567891e-08` and `0.3333333333`; a ratio with up to 16 places
    /// (`0.0000000000123457`). Each reads to the decimal it names, digit for digit.
    #[test]
    fn dec_reads_the_forms_kicad_writes() {
        assert_eq!(Dec::parse("5e-05").unwrap(), Dec::new(5, 5));
        assert_eq!(Dec::parse("1.234567891e-08").unwrap().to_string(), "0.00000001234567891");
        assert_eq!(Dec::parse("1e-12").unwrap().to_string(), "0.000000000001");
        assert_eq!(Dec::parse("1e+10").unwrap(), Dec::from_int(10_000_000_000));
        assert_eq!(Dec::parse("2.5E2").unwrap(), Dec::from_int(250));
        assert_eq!(Dec::parse("-1.5e-3").unwrap().to_string(), "-0.0015");
        assert_eq!(Dec::parse("0.0000000000123457").unwrap().to_string(), "0.0000000000123457");
        // A coordinate in the exponent form is the same nanometres; finer than 1 nm is still refused.
        assert_eq!(Dec::parse("1e-3").unwrap().nm(), Ok(1_000));
        assert_eq!(Dec::parse("1.5e-7").unwrap().nm(), Err(DecError::FinerThanNm));
        // Past the bounds: more places than 18 is finer than held; a value past 18 digits is too long.
        assert_eq!(Dec::parse("1.234567891e-10"), Err(DecError::TooManyPlaces));
        assert_eq!(Dec::parse("1e-400"), Err(DecError::TooManyPlaces));
        assert_eq!(Dec::parse("1e19"), Err(DecError::TooLong));
        assert_eq!(Dec::parse("1e400"), Err(DecError::TooLong));
        assert_eq!(Dec::parse("0e400").unwrap(), Dec::ZERO);
    }

    #[test]
    fn angles_normalise_mod_360() {
        assert_eq!(Angle::parse("-90").unwrap(), Angle::parse("270").unwrap());
        assert_eq!(Angle::parse("360").unwrap(), Angle::ZERO);
        assert_eq!(Angle::parse("-0.5").unwrap().to_string(), "359.5");
        assert_eq!(Angle::parse("720.25").unwrap().to_string(), "0.25");
        assert_eq!((Angle::parse("180").unwrap() - Angle::parse("-90").unwrap()).to_string(), "270");
        assert_eq!(-Angle::parse("90").unwrap(), Angle::parse("270").unwrap());
        assert_eq!(Angle::parse("270").unwrap().quarter(), Some(3));
        assert_eq!(Angle::parse("45").unwrap().quarter(), None);
        // pcbnew 10.0.6 writes −1e-12 degrees as 360 (its %.10g rounds 359.999999999999 up).
        assert_eq!(Angle::parse("360").unwrap().quarter(), Some(0));
        assert!(Angle::parse("0.5").unwrap() < Angle::parse("359.5").unwrap());
    }

    /// Every angle a `Dec` holds (18 places) is an Angle, and sums, differences and negations of them are exact: an
    /// i128 holds 360 · 10^18 with room for a sum of two. Hand-computed: −10^−17 degrees is 360 − 10^−17.
    #[test]
    fn angles_of_every_place_count_are_exact() {
        let tiny = Angle::parse("-0.00000000000000001").unwrap();
        assert_eq!(tiny.to_string(), "359.99999999999999999");
        assert_eq!(-tiny, Angle::parse("0.00000000000000001").unwrap());
        let fine = Angle::parse("0.000000000000000001").unwrap();
        assert_eq!((tiny + fine).to_string(), "359.999999999999999991");
        assert_eq!((fine - tiny).to_string(), "0.000000000000000011");
        assert_eq!(Angle::parse("1").unwrap() - fine, Angle::parse("0.999999999999999999").unwrap());
        assert_eq!(tiny + Angle::parse("0.00000000000000001").unwrap(), Angle::ZERO);
        assert_eq!(Angle::parse("1.234567891e-08").unwrap().to_string(), "0.00000001234567891");
        assert_eq!(Angle::parse("0.0000000000000000001"), Err(DecError::TooManyPlaces));
        assert_eq!(tiny.quarter(), None);
        assert_eq!(tiny.turn((1_000_000, 0)), (1_000_000, 0));
    }

    /// KiCad's turn: a point to the right turned a quarter turn counter-clockwise on screen (y down) points up.
    #[test]
    fn a_quarter_turn_is_kicads() {
        let q = Angle::parse("90").unwrap();
        assert_eq!(q.turn((1_000, 0)), (0, -1_000));
        assert_eq!(q.turn((0, 1_000)), (1_000, 0));
        assert_eq!(Angle::parse("180").unwrap().turn((3, -4)), (-3, 4));
        assert_eq!(Angle::parse("-90").unwrap().turn((1_000, 0)), (0, 1_000));
        // 30 degrees: (1 mm, 0) → (cos 30, −sin 30) mm, to the nanometre.
        assert_eq!(Angle::parse("30").unwrap().turn((1_000_000, 0)), (866_025, -500_000));
    }
}
