//! KiCad's numbers as the exact decimals it writes (docs/rust-architecture.md §25.3). A board file's coordinates are
//! decimal text with at most six places (KiCad's internal unit is the nanometre), so a coordinate is read straight to
//! i64 nm and never passes through f64; a ratio or a dielectric constant is held as the decimal it is; an angle is a
//! decimal number of degrees, normalised to [0, 360) because KiCad writes both −90 and 270 for one turn.

use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Neg, Sub};

/// An exact decimal: `units / 10^scale`, held with no trailing zero in `units` (so equal values are equal structs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Dec {
    units: i64,
    scale: u8,
}

/// Why decimal text is not a number this reader takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecError {
    /// Not `[-]digits[.digits]`: an exponent, a sign alone, a letter, an empty atom.
    NotDecimal,
    /// More digits than an i64 holds (18).
    TooLong,
    /// A coordinate written finer than KiCad's nanometre (more than six places).
    FinerThanNm,
}

impl fmt::Display for DecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DecError::NotDecimal => "not a decimal number",
            DecError::TooLong => "more digits than 18",
            DecError::FinerThanNm => "more than six decimal places (finer than 1 nm)",
        })
    }
}

impl std::error::Error for DecError {}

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

    /// Decimal text as KiCad writes it: an optional minus, digits, an optional point and digits. Nothing else (no
    /// exponent, no plus sign, no leading or trailing point alone).
    pub fn parse(text: &str) -> Result<Dec, DecError> {
        let (neg, body) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (int, frac) = match body.split_once('.') {
            Some((i, f)) => (i, f),
            None => (body, ""),
        };
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        if int.is_empty() || !digits(int) || !digits(frac) || (body.contains('.') && frac.is_empty()) {
            return Err(DecError::NotDecimal);
        }
        let frac = frac.trim_end_matches('0');
        let int = int.trim_start_matches('0');
        if int.len() + frac.len() > 18 || frac.len() > usize::from(MAX_SCALE) {
            return Err(DecError::TooLong);
        }
        let mut units: i64 = 0;
        for b in int.bytes().chain(frac.bytes()) {
            units = units * 10 + i64::from(b - b'0');
        }
        Ok(Dec { units: if neg { -units } else { units }, scale: frac.len() as u8 })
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

    /// The two values on one scale, as i128 units.
    fn aligned(a: Dec, b: Dec) -> (i128, i128, u8) {
        let s = a.scale.max(b.scale);
        (i128::from(a.units) * pow10(s - a.scale), i128::from(b.units) * pow10(s - b.scale), s)
    }

    fn from_i128(units: i128, scale: u8) -> Dec {
        let (mut units, mut scale) = (units, scale);
        while scale > 0 && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        // Sums and differences of two KiCad numbers stay far inside i64 (18 digits each side of a 1 m board).
        Dec { units: i64::try_from(units).expect("a decimal sum within i64"), scale }
    }

}

impl Add for Dec {
    type Output = Dec;
    fn add(self, o: Dec) -> Dec {
        let (a, b, s) = Dec::aligned(self, o);
        Dec::from_i128(a + b, s)
    }
}

impl Sub for Dec {
    type Output = Dec;
    fn sub(self, o: Dec) -> Dec {
        let (a, b, s) = Dec::aligned(self, o);
        Dec::from_i128(a - b, s)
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

impl fmt::Display for Dec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.scale == 0 {
            return write!(f, "{}", self.units);
        }
        let p = pow10(self.scale) as u128;
        let mag = self.units.unsigned_abs() as u128;
        let sign = if self.units < 0 { "-" } else { "" };
        write!(f, "{sign}{}.{:0width$}", mag / p, mag % p, width = usize::from(self.scale))
    }
}

/// A direction in exact decimal degrees, counter-clockwise as KiCad turns (y down), in [0, 360).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Angle(Dec);

impl Angle {
    pub const ZERO: Angle = Angle(Dec::ZERO);

    /// The angle `deg` names, normalised mod 360.
    pub fn new(deg: Dec) -> Angle {
        let (a, full, s) = Dec::aligned(deg, Dec::from_int(360));
        Angle(Dec::from_i128(a.rem_euclid(full), s))
    }

    pub fn parse(text: &str) -> Result<Angle, DecError> {
        Dec::parse(text).map(Angle::new)
    }

    pub fn degrees(&self) -> Dec {
        self.0
    }

    pub fn to_f64(&self) -> f64 {
        self.0.to_f64()
    }

    /// 0, 1, 2 or 3 quarter turns, when the angle is one.
    pub fn quarter(&self) -> Option<u8> {
        let (a, q, _) = Dec::aligned(self.0, Dec::from_int(90));
        (a % q == 0).then(|| (a / q) as u8)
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

/// This angle less another: the direction relative to a frame turned by the other.
impl Sub for Angle {
    type Output = Angle;
    fn sub(self, o: Angle) -> Angle {
        Angle::new(self.0 - o.0)
    }
}

impl Add for Angle {
    type Output = Angle;
    fn add(self, o: Angle) -> Angle {
        Angle::new(self.0 + o.0)
    }
}

/// The mirror image across the x axis: a footprint flipped to the other side turns its children the other way.
impl Neg for Angle {
    type Output = Angle;
    fn neg(self) -> Angle {
        Angle::new(-self.0)
    }
}

impl fmt::Display for Angle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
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
        for bad in ["", "-", "1e-5", "+1", "1.", ".5", "1.2.3", "abc", "0x10"] {
            assert_eq!(Dec::parse(bad), Err(DecError::NotDecimal), "{bad:?}");
        }
        assert_eq!(Dec::parse("1234567890123456789"), Err(DecError::TooLong));
        assert!(Dec::parse("0.1").unwrap() < Dec::parse("0.10001").unwrap());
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
