//! Partial and loop inductance of straight copper in closed form: the inner loop's fast method (direction §0.4c), the
//! port of the Python tree's `inductance.py` with every known answer of `docs/inductance.md`. openEMS is the judge at
//! commit; this is the millisecond estimate the place stage optimises and verify will report. Every formula is a
//! published closed form.
//!
//! Units: lengths in mm, inductance in nH. mu0/4pi = 1e-7 H/m = 0.1 nH/mm (`MU0_4PI`).
//!
//! The physics is Neumann's: the partial inductance of conductors i and j with uniform current is
//! `M_ij = (mu0/4pi) / (A_i A_j) * integral over both volumes of (dl_i . dl_j) / |r_i - r_j|` (Ruehli 1972), and a
//! closed loop's inductance is the sum of every M_ij over its conductors, oriented along the current. Nothing is a fit.
//!
//! 1. **Parallel rectangular bars** (`parallel_bars`, `bar_self`): Hoer and Love, J. Res. NBS 69C(2), 127-137 (1965),
//!    the 64-term sum of their f(x, y, z); the self term is a bar against itself (Ruehli, IBM J. Res. Dev. 16(5),
//!    470-481, 1972). Exact under uniform current. The terms cancel by about length^4/(w1 t1 w2 t2): when double
//!    precision would lose more than `HL_FLOAT_TOL` the sum runs in double-double (`dd`, about 32 digits; the Python
//!    tree used 45-digit `decimal`), or, for bars at least `APART` half-sections apart, Grover's filaments are averaged
//!    over both sections by Gauss-Legendre (under 1e-8 from the exact sum). Past what double-double holds the answer
//!    is `OutOfRange`, never a number.
//! 2. **Parallel filaments** (`filament_parallel`): Grover, *Inductance Calculations* (1946); Rosa (1908).
//! 3. **Filaments at an angle** (`filament_mutual`): Campbell, Phys. Rev. 5, 452-458 (1915), as Grover gives it. Bars
//!    at an angle use their centrelines when apart and a 3-point Gauss average over both widths when closer than
//!    `WIDTH_RESOLVE` times their summed widths. Perpendicular conductors do not couple.
//! 4. **Thin-walled tubes** (`tube_self`, `tube_coaxial`, `via_partial`): the Neumann integral on a circle, its
//!    logarithm averaged exactly (Rosa's GMD of a circle) and the smooth rest by 24-point Gauss-Legendre.
//! 5. **Over a ground plane** (`image`, `loop_inductance` with `plane`, `segment_over_plane`): image theory (Paul,
//!    *Inductance: Loop and Partial*, 2010): L = sum M(i, j) + sum M(i, image j), for a solid plane well past the loop.
//! 6. **Two vias across a plate pair** (`cavity_pair`): a two-wire line of length d (Paul 2010).
//!
//! Every conductor carries a uniform current, one admissible distribution; the high-frequency one is the energy
//! minimum, so this number bounds the high-frequency loop inductance of the same copper from above (measured against
//! openEMS: +12 to +19 %, `docs/inductance.md`).

use crate::dd::Dd;

/// mu0 / 4pi in nH/mm.
pub const MU0_4PI: f64 = 0.1;

/// The relative error the Hoer-Love sum may carry before it is evaluated in double-double (the Python tree's
/// `HL_FLOAT_TOL`; its estimate 2.2e-16 x extent^5 / |sum| bounded the measured error by 6-10x against 60-digit
/// arithmetic).
pub const HL_FLOAT_TOL: f64 = 1e-7;

/// |sin| of the angle under which two conductors are parallel (pcbc's copper is 0/45/90 exactly; this absorbs
/// rounding).
pub const PARALLEL_SIN: f64 = 1e-9;

/// Bars whose axes are at least this many half-sections apart (max(w, t)/2 each, summed), where the sum cancels in
/// double precision, are averaged from Grover's filaments over both sections (4 x 2 Gauss points each): under 1e-8 from
/// the exact sum at 3 half-sections.
pub const APART: f64 = 3.0;

/// Non-parallel bars closer than this many times their summed widths are averaged over their widths (3-point Gauss)
/// instead of taken at their centrelines (0.2-1.1 % of the term at a shared 45-degree corner against 40 points; the
/// centrelines alone erred 2.4-12 %).
pub const WIDTH_RESOLVE: f64 = 2.0;

/// A closed form asked outside the range it holds in: the stated fact, and no number.
#[derive(Clone, Debug, PartialEq)]
pub struct OutOfRange(pub String);

impl std::fmt::Display for OutOfRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OutOfRange {}

fn oor<T>(m: impl Into<String>) -> Result<T, OutOfRange> {
    Err(OutOfRange(m.into()))
}

fn fsum(it: impl IntoIterator<Item = f64>) -> f64 {
    // Neumaier's compensated sum: the Python tree used math.fsum.
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for x in it {
        let t = s + x;
        if s.abs() >= x.abs() {
            c += (s - t) + x;
        } else {
            c += (x - t) + s;
        }
        s = t;
    }
    s + c
}

// ------------------------------------------------------------------------------------------------- 1. Hoer and Love

/// Hoer and Love's f(x, y, z), whose mixed sixth derivative d2/dx2 d2/dy2 d2/dz2 is 1/sqrt(x^2 + y^2 + z^2).
/// ln((x + rho)/sqrt(y^2 + z^2)) is written asinh(x/sqrt(y^2 + z^2)); a term whose polynomial factor vanishes is its
/// limit, zero.
pub fn hl_f(x: f64, y: f64, z: f64) -> f64 {
    let (x2, y2, z2) = (x * x, y * y, z * z);
    let r = (x2 + y2 + z2).sqrt();
    let mut s = (x2 * x2 + y2 * y2 + z2 * z2 - 3.0 * (x2 * y2 + y2 * z2 + x2 * z2)) * r / 60.0;
    if x != 0.0 && (y2 + z2) > 0.0 {
        s += (y2 * z2 / 4.0 - y2 * y2 / 24.0 - z2 * z2 / 24.0) * x * (x / (y2 + z2).sqrt()).asinh();
    }
    if y != 0.0 && (x2 + z2) > 0.0 {
        s += (x2 * z2 / 4.0 - x2 * x2 / 24.0 - z2 * z2 / 24.0) * y * (y / (x2 + z2).sqrt()).asinh();
    }
    if z != 0.0 && (x2 + y2) > 0.0 {
        s += (x2 * y2 / 4.0 - x2 * x2 / 24.0 - y2 * y2 / 24.0) * z * (z / (x2 + y2).sqrt()).asinh();
    }
    if x != 0.0 && y != 0.0 && z != 0.0 {
        s -= x * y * z * (z2 * (x * y / (z * r)).atan() + y2 * (x * z / (y * r)).atan() + x2 * (y * z / (x * r)).atan())
            / 6.0;
    }
    s
}

/// `hl_f` in double-double, term for term.
fn hl_f_dd(x: f64, y: f64, z: f64) -> Dd {
    let (x, y, z) = (Dd::from(x), Dd::from(y), Dd::from(z));
    let (x2, y2, z2) = (x.mul(x), y.mul(y), z.mul(z));
    let r = x2.add(y2).add(z2).sqrt();
    let quarter = |a: Dd, b: Dd| a.mul(b).div_f(4.0);
    let poly = x2.mul(x2).add(y2.mul(y2)).add(z2.mul(z2)).sub(x2.mul(y2).add(y2.mul(z2)).add(x2.mul(z2)).mul_f(3.0));
    let mut s = poly.mul(r).div_f(60.0);
    let term = |a: Dd, b2: Dd, c2: Dd| -> Dd {
        let k = quarter(b2, c2).sub(b2.mul(b2).div_f(24.0)).sub(c2.mul(c2).div_f(24.0));
        k.mul(a).mul(a.div(b2.add(c2).sqrt()).asinh())
    };
    if !x.is_zero() && y2.add(z2).hi > 0.0 {
        s = s.add(term(x, y2, z2));
    }
    if !y.is_zero() && x2.add(z2).hi > 0.0 {
        s = s.add(term(y, x2, z2));
    }
    if !z.is_zero() && x2.add(y2).hi > 0.0 {
        s = s.add(term(z, x2, y2));
    }
    if !x.is_zero() && !y.is_zero() && !z.is_zero() {
        let a = z2.mul(x.mul(y).div(z.mul(r)).atan());
        let b = y2.mul(x.mul(z).div(y.mul(r)).atan());
        let c = x2.mul(y.mul(z).div(x.mul(r)).atan());
        s = s.sub(x.mul(y).mul(z).mul(a.add(b).add(c)).div_f(6.0));
    }
    s
}

/// One axis of the 64-corner sum, signs + - + -, folded on |v| (f is even in each argument).
fn axis(v: [f64; 4]) -> Vec<(f64, i32)> {
    let mut acc: Vec<(f64, i32)> = Vec::new();
    for (v, sg) in v.into_iter().zip([1, -1, 1, -1]) {
        let a = v.abs();
        match acc.iter_mut().find(|(x, _)| *x == a) {
            Some(e) => e.1 += sg,
            None => acc.push((a, sg)),
        }
    }
    acc.retain(|(_, n)| *n != 0);
    acc
}

/// The arguments of the Hoer-Love sum: bar 1 is x in [0, a], y in [0, b], z in [0, l1]; bar 2 x in [e, e + d],
/// y in [p, p + c], z in [l3, l3 + l2].
#[derive(Clone, Copy, Debug)]
struct Hl {
    a: f64,
    b: f64,
    l1: f64,
    d: f64,
    c: f64,
    l2: f64,
    e: f64,
    p: f64,
    l3: f64,
}

impl Hl {
    fn axes(&self) -> [Vec<(f64, i32)>; 3] {
        let Hl { a, b, l1, d, c, l2, e, p, l3 } = *self;
        [
            axis([e - a, e + d - a, e + d, e]),
            axis([p - b, p + c - b, p + c, p]),
            axis([l3 - l1, l3 + l2 - l1, l3 + l2, l3]),
        ]
    }

    fn extent(&self) -> f64 {
        let Hl { a, b, l1, d, c, l2, e, p, l3 } = *self;
        (e - a).abs().max((e + d).abs()) + (p - b).abs().max((p + c).abs()) + (l3 - l1).abs().max((l3 + l2).abs())
    }

    /// The sum over a b c d in double precision; None when its terms cancel past `HL_FLOAT_TOL`.
    fn float(&self) -> Option<f64> {
        let [qs, rs, ss] = self.axes();
        let mut terms = Vec::with_capacity(64);
        for &(q, nq) in &qs {
            for &(r, nr) in &rs {
                for &(s, ns) in &ss {
                    terms.push((nq * nr * ns) as f64 * hl_f(q, r, s));
                }
            }
        }
        let total = fsum(terms);
        if total != 0.0 && 2.2e-16 * self.extent().powi(5) / total.abs() <= HL_FLOAT_TOL {
            Some(total / (self.a * self.b * self.c * self.d))
        } else {
            None
        }
    }

    /// The sum in double-double; `OutOfRange` when even that cancels past `HL_FLOAT_TOL` (estimate 1e-32 x extent^5 /
    /// |sum|).
    fn double_double(&self) -> Result<f64, OutOfRange> {
        let [qs, rs, ss] = self.axes();
        let mut acc = Dd::ZERO;
        for &(q, nq) in &qs {
            for &(r, nr) in &rs {
                for &(s, ns) in &ss {
                    acc = acc.add(hl_f_dd(q, r, s).mul_f((nq * nr * ns) as f64));
                }
            }
        }
        let total = acc.to_f64();
        if total == 0.0 || 1e-32 * self.extent().powi(5) / total.abs() > HL_FLOAT_TOL {
            return oor(format!(
                "the Hoer-Love sum for bars {} x {} and {} x {} mm cancels past double-double precision",
                self.a, self.b, self.d, self.c
            ));
        }
        Ok(acc.div(Dd::from(self.a).mul_f(self.b).mul_f(self.c).mul_f(self.d)).to_f64())
    }
}

fn gauss_legendre(n: usize) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(n);
    let nf = n as f64;
    for i in 1..=n {
        let mut x = (std::f64::consts::PI * (i as f64 - 0.25) / (nf + 0.5)).cos();
        let legendre = |x: f64| -> (f64, f64) {
            let (mut p0, mut p1) = (1.0, x);
            for k in 2..=n {
                let kf = k as f64;
                let p2 = ((2.0 * kf - 1.0) * x * p1 - (kf - 1.0) * p0) / kf;
                p0 = p1;
                p1 = p2;
            }
            (p1, nf * (x * p1 - p0) / (x * x - 1.0))
        };
        for _ in 0..100 {
            let (p, dp) = legendre(x);
            let dx = p / dp;
            x -= dx;
            if dx.abs() < 1e-16 {
                break;
            }
        }
        let (_, dp) = legendre(x);
        out.push((x, 2.0 / ((1.0 - x * x) * dp * dp)));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

#[allow(clippy::too_many_arguments)]
fn apart_bars(w1: f64, t1: f64, s10: f64, s11: f64, w2: f64, t2: f64, s20: f64, s21: f64, dx: f64, dy: f64) -> f64 {
    let gl4 = gauss_legendre(4);
    let g = 1.0 / 3f64.sqrt();
    let g2 = [(-g, 1.0), (g, 1.0)];
    let mut tot = 0.0;
    for &(xa, wa) in &gl4 {
        for &(ya, wya) in &g2 {
            for &(xb, wb) in &gl4 {
                for &(yb, wyb) in &g2 {
                    let d = (dx + xb * w2 / 2.0 - xa * w1 / 2.0).hypot(dy + yb * t2 / 2.0 - ya * t1 / 2.0);
                    tot += wa * wya * wb * wyb * filament_parallel_unchecked(s10, s11, s20, s21, d);
                }
            }
        }
    }
    tot / 16.0
}

/// Mutual inductance (nH) of two parallel bars with current the same way (Hoer and Love 1965): bar 1 is w1 x t1
/// centred at (0, 0) spanning [s10, s11] along the axis; bar 2 is w2 x t2 centred at (dx, dy) (dx along the widths, dy
/// along the thicknesses) spanning [s20, s21].
#[allow(clippy::too_many_arguments)]
pub fn parallel_bars(
    w1: f64,
    t1: f64,
    s10: f64,
    s11: f64,
    w2: f64,
    t2: f64,
    s20: f64,
    s21: f64,
    dx: f64,
    dy: f64,
) -> Result<f64, OutOfRange> {
    if w1.min(t1).min(w2).min(t2) <= 0.0 || s11 <= s10 || s21 <= s20 {
        return oor(format!(
            "a bar needs a positive width, thickness and length (got {w1}, {t1}, [{s10}, {s11}]; {w2}, {t2}, [{s20}, {s21}])"
        ));
    }
    let h = Hl {
        a: w1,
        b: t1,
        l1: s11 - s10,
        d: w2,
        c: t2,
        l2: s21 - s20,
        e: dx - w2 / 2.0 + w1 / 2.0,
        p: dy - t2 / 2.0 + t1 / 2.0,
        l3: s20 - s10,
    };
    if let Some(v) = h.float() {
        return Ok(MU0_4PI * v);
    }
    if dx.hypot(dy) >= APART * (w1.max(t1) + w2.max(t2)) / 2.0 {
        return Ok(apart_bars(w1, t1, s10, s11, w2, t2, s20, s21, dx, dy));
    }
    Ok(MU0_4PI * h.double_double()?)
}

/// Partial self inductance (nH) of a straight bar l x w x t mm (Hoer and Love with the bar against itself; Ruehli).
pub fn bar_self(l: f64, w: f64, t: f64) -> Result<f64, OutOfRange> {
    parallel_bars(w, t, 0.0, l, w, t, 0.0, l, 0.0, 0.0)
}

// -------------------------------------------------------------------------------------- 2-3. Grover and Campbell

fn grover_f(z: f64, d: f64) -> f64 {
    if d == 0.0 {
        return if z != 0.0 { z.abs() * z.abs().ln() } else { 0.0 };
    }
    z * (z / d).asinh() - (z * z + d * d).sqrt()
}

fn filament_parallel_unchecked(s0: f64, s1: f64, t0: f64, t1: f64, d: f64) -> f64 {
    let zs = [(t1 - s0, 1.0), (t1 - s1, -1.0), (t0 - s0, -1.0), (t0 - s1, 1.0)];
    MU0_4PI * fsum(zs.iter().map(|&(z, sg)| sg * grover_f(z, d)))
}

/// Mutual inductance (nH) of two parallel filaments d mm apart, spanning [s0, s1] and [t0, t1] along their common
/// direction, current the same way (Grover 1946). d = 0 is two collinear filaments, valid only when they do not
/// overlap.
pub fn filament_parallel(s0: f64, s1: f64, t0: f64, t1: f64, d: f64) -> Result<f64, OutOfRange> {
    if d < 0.0 {
        return oor(format!("a distance is never negative (got {d})"));
    }
    if d == 0.0 && s1.min(t1) > s0.max(t0) + 1e-12 {
        return oor("two collinear filaments that overlap have an infinite mutual inductance; a conductor needs a cross-section");
    }
    Ok(filament_parallel_unchecked(s0, s1, t0, t1, d))
}

/// A point in space, mm.
pub type P3 = [f64; 3];

fn sub(p: P3, q: P3) -> P3 {
    [p[0] - q[0], p[1] - q[1], p[2] - q[2]]
}

fn dot(p: P3, q: P3) -> f64 {
    p[0] * q[0] + p[1] * q[1] + p[2] * q[2]
}

fn norm(p: P3) -> f64 {
    dot(p, p).sqrt()
}

fn add_scaled(p: P3, u: P3, s: f64) -> P3 {
    [p[0] + u[0] * s, p[1] + u[1] * s, p[2] + u[2] * s]
}

/// ln(A + sqrt(A^2 + B2)) without cancellation when A < 0.
fn log_sum(a: f64, b2: f64) -> f64 {
    let r = (a * a + b2).sqrt();
    if a >= 0.0 {
        (a + r).ln()
    } else {
        b2.ln() - (r - a).ln()
    }
}

fn campbell_phi(s: f64, t: f64, c: f64, sn: f64, d: f64) -> f64 {
    let r2 = s * s + t * t - 2.0 * s * t * c + d * d;
    let mut out = 0.0;
    if s != 0.0 {
        out += s * log_sum(t - s * c, s * s * sn * sn + d * d);
    }
    if t != 0.0 {
        out += t * log_sum(s - t * c, t * t * sn * sn + d * d);
    }
    if d > 1e-12 {
        out -= d / sn * ((d * d * c + s * t * sn * sn) / (d * r2.sqrt() * sn)).atan();
    }
    out
}

/// Mutual inductance (nH) of two straight filaments p0 -> p1 and q0 -> q1, each oriented by its current (Campbell
/// 1915 inclined; Grover parallel; 0 perpendicular).
pub fn filament_mutual(p0: P3, p1: P3, q0: P3, q1: P3) -> Result<f64, OutOfRange> {
    let (u, v) = (sub(p1, p0), sub(q1, q0));
    let (lu, lv) = (norm(u), norm(v));
    if lu == 0.0 || lv == 0.0 {
        return oor("a filament needs a length");
    }
    let u = [u[0] / lu, u[1] / lu, u[2] / lu];
    let v = [v[0] / lv, v[1] / lv, v[2] / lv];
    let c = dot(u, v);
    let sn = (1.0 - c * c).max(0.0).sqrt();
    if c.abs() < 1e-12 {
        return Ok(0.0);
    }
    let w0 = sub(p0, q0);
    if sn < PARALLEL_SIN {
        let sign = if c > 0.0 { 1.0 } else { -1.0 };
        let a0 = -dot(w0, u);
        let a1 = a0 + sign * lv;
        let d = norm(add_scaled(w0, u, a0));
        let (t0, t1) = if sign > 0.0 { (a0, a1) } else { (a1, a0) };
        return Ok(sign * filament_parallel(0.0, lu, t0, t1, d)?);
    }
    let (du, dv) = (dot(u, w0), dot(v, w0));
    let den = 1.0 - c * c;
    let sp = (c * dv - du) / den;
    let tq = (dv - c * du) / den;
    let d = norm(sub(add_scaled(p0, u, sp), add_scaled(q0, v, tq)));
    let (s0, s1, t0, t1) = (-sp, lu - sp, -tq, lv - tq);
    let ph = |s, t| campbell_phi(s, t, c, sn, d);
    Ok(MU0_4PI * c * (ph(s1, t1) - ph(s1, t0) - ph(s0, t1) + ph(s0, t0)))
}

// ------------------------------------------------------------------------------------------------------- 4. Tubes

fn g(z: f64, rho: f64) -> f64 {
    let az = z.abs();
    let r = (z * z + rho * rho).sqrt();
    (if az != 0.0 { az * (az + r).ln() } else { 0.0 }) - r
}

/// Mutual inductance (nH) of two coaxial thin-walled tubes of radii r1, r2 spanning [s0, s1] and [t0, t1] along their
/// axis, current the same way: the logarithm averaged exactly (ln max(r1, r2)) and the rest by 24-point Gauss-Legendre.
pub fn tube_coaxial(s0: f64, s1: f64, t0: f64, t1: f64, r1: f64, r2: f64) -> Result<f64, OutOfRange> {
    if r1.min(r2) <= 0.0 || s1 <= s0 || t1 <= t0 {
        return oor(format!("a tube needs a radius and a length (got r {r1}, {r2}; [{s0}, {s1}], [{t0}, {t1}])"));
    }
    let zs = [(t1 - s0, 1.0), (t1 - s1, -1.0), (t0 - s0, -1.0), (t0 - s1, 1.0)];
    let log_part = -fsum(zs.iter().map(|&(z, sg)| sg * z.abs())) * r1.max(r2).ln();
    let mut acc = 0.0;
    for (x, w) in gauss_legendre(24) {
        let phi = std::f64::consts::FRAC_PI_2 * (1.0 + x);
        let rho = (r1 * r1 + r2 * r2 - 2.0 * r1 * r2 * phi.cos()).max(0.0).sqrt();
        acc += w / 2.0 * fsum(zs.iter().map(|&(z, sg)| sg * g(z, rho)));
    }
    Ok(MU0_4PI * (log_part + acc))
}

/// Partial self inductance (nH) of a thin-walled tube l x radius r.
pub fn tube_self(l: f64, r: f64) -> Result<f64, OutOfRange> {
    tube_coaxial(0.0, l, 0.0, l, r, r)
}

/// A via barrel's partial self inductance (nH): the tube at mid-wall radius, drill/2 + plating/2 (KiCad's drill is the
/// finished hole; the copper is outside it).
pub fn via_partial(length: f64, drill: f64, plating: f64) -> Result<f64, OutOfRange> {
    tube_self(length, drill / 2.0 + plating / 2.0)
}

/// Goldfarb and Pucel (1991), a via to a ground plane in isolation. A reference only: a via has no inductance of its
/// own outside a loop.
pub fn via_goldfarb_pucel(h: f64, r: f64) -> f64 {
    let q = (r * r + h * h).sqrt();
    2.0 * MU0_4PI * (h * ((h + q) / r).ln() + 1.5 * (r - q))
}

/// Johnson and Graham (1993) ch. 7: L = 5.08 h [ln(4h/d) + 1] nH, h and d in inches. A reference only.
pub fn via_johnson_graham(h_in: f64, d_in: f64) -> f64 {
    5.08 * h_in * ((4.0 * h_in / d_in).ln() + 1.0)
}

// -------------------------------------------------------------------------------------------- Conductors and loops

/// What a conductor's section is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Section {
    /// A rectangular bar `w` wide (horizontal, across the axis) and `t` thick: a horizontal track.
    Bar { w: f64, t: f64 },
    /// A thin-walled tube of radius `r`: a via barrel, any direction.
    Tube { r: f64 },
}

/// A straight conductor carrying a uniform current from `a` to `b` (board x, y and the height z above the reference
/// plane's surface, mm).
#[derive(Clone, Debug, PartialEq)]
pub struct Conductor {
    pub a: P3,
    pub b: P3,
    pub section: Section,
    pub label: String,
}

impl Conductor {
    pub fn bar(a: P3, b: P3, w: f64, t: f64, label: &str) -> Result<Conductor, OutOfRange> {
        Conductor::new(a, b, Section::Bar { w, t }, label)
    }

    pub fn tube(a: P3, b: P3, r: f64, label: &str) -> Result<Conductor, OutOfRange> {
        Conductor::new(a, b, Section::Tube { r }, label)
    }

    fn new(a: P3, b: P3, section: Section, label: &str) -> Result<Conductor, OutOfRange> {
        let c = Conductor { a, b, section, label: label.to_string() };
        let name = if label.is_empty() { "conductor" } else { label };
        match section {
            Section::Bar { w, t } => {
                if (a[2] - b[2]).abs() > 1e-9 {
                    return oor(format!(
                        "{name}: a bar is horizontal (z {} -> {}); a vertical conductor is a tube",
                        a[2], b[2]
                    ));
                }
                if w <= 0.0 || t <= 0.0 {
                    return oor(format!("{name}: needs a positive width and thickness"));
                }
            }
            Section::Tube { r } => {
                if r <= 0.0 {
                    return oor(format!("{name}: needs a positive radius"));
                }
            }
        }
        if c.length() <= 0.0 {
            return oor(format!("{name}: no length"));
        }
        Ok(c)
    }

    pub fn length(&self) -> f64 {
        norm(sub(self.b, self.a))
    }

    pub fn unit(&self) -> P3 {
        let d = sub(self.b, self.a);
        let n = norm(d);
        [d[0] / n, d[1] / n, d[2] / n]
    }

    fn width(&self) -> f64 {
        match self.section {
            Section::Bar { w, .. } => w,
            Section::Tube { r } => 2.0 * r,
        }
    }

    /// Half the conductor's largest cross dimension (a tube's radius).
    fn reach(&self) -> f64 {
        match self.section {
            Section::Bar { w, t } => w.max(t) / 2.0,
            Section::Tube { r } => r,
        }
    }
}

/// The conductor's image in a perfect plane at z = 0: the mirrored points, the horizontal current reversed and the
/// vertical kept (the mirrored segment run backwards).
pub fn image(c: &Conductor) -> Conductor {
    Conductor {
        a: [c.b[0], c.b[1], -c.b[2]],
        b: [c.a[0], c.a[1], -c.a[2]],
        section: c.section,
        label: if c.label.is_empty() { String::new() } else { format!("image of {}", c.label) },
    }
}

/// The least distance between two 3-D segments (Ericson, Real-Time Collision Detection, 2005, 5.1.9).
fn seg_seg_dist(p0: P3, p1: P3, q0: P3, q1: P3) -> f64 {
    let (d1, d2, r) = (sub(p1, p0), sub(q1, q0), sub(p0, q0));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (c, b) = (dot(d1, r), dot(d1, d2));
    let den = a * e - b * b;
    let mut s = if den > 1e-15 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = (b * s + f) / e;
    if t < 0.0 {
        t = 0.0;
        s = (-c / a).clamp(0.0, 1.0);
    } else if t > 1.0 {
        t = 1.0;
        s = ((b - c) / a).clamp(0.0, 1.0);
    }
    norm(sub(add_scaled(p0, d1, s), add_scaled(q0, d2, t)))
}

/// (across, up) of a horizontal bar along u: across = z x u, up = z.
fn bar_frame(u: P3) -> (P3, P3) {
    ([-u[1], u[0], 0.0], [0.0, 0.0, 1.0])
}

const GL3: [(f64, f64); 3] = [(-0.774_596_669_241_483_4, 5.0 / 18.0), (0.0, 8.0 / 18.0), (0.774_596_669_241_483_4, 5.0 / 18.0)];

fn across_widths(c1: &Conductor, c2: &Conductor) -> Result<f64, OutOfRange> {
    let n1 = bar_frame(c1.unit()).0;
    let n2 = bar_frame(c2.unit()).0;
    let mut tot = 0.0;
    for (x1, w1) in GL3 {
        let o1 = x1 * c1.width() / 2.0;
        let (p0, p1) = (add_scaled(c1.a, n1, o1), add_scaled(c1.b, n1, o1));
        for (x2, w2) in GL3 {
            let o2 = x2 * c2.width() / 2.0;
            tot += w1 * w2 * filament_mutual(p0, p1, add_scaled(c2.a, n2, o2), add_scaled(c2.b, n2, o2))?;
        }
    }
    Ok(tot)
}

/// Partial mutual inductance (nH) of two conductors, signed by their currents' directions; `mutual(c, c)` is c's
/// partial self inductance.
pub fn mutual(c1: &Conductor, c2: &Conductor) -> Result<f64, OutOfRange> {
    let (u1, u2) = (c1.unit(), c2.unit());
    let c = dot(u1, u2);
    if c.abs() < 1e-12 {
        return Ok(0.0);
    }
    let cross = [u1[1] * u2[2] - u1[2] * u2[1], u1[2] * u2[0] - u1[0] * u2[2], u1[0] * u2[1] - u1[1] * u2[0]];
    if norm(cross) >= PARALLEL_SIN {
        let both_bars = matches!((c1.section, c2.section), (Section::Bar { .. }, Section::Bar { .. }));
        if both_bars && seg_seg_dist(c1.a, c1.b, c2.a, c2.b) < WIDTH_RESOLVE * (c1.width() + c2.width()) {
            return across_widths(c1, c2);
        }
        return filament_mutual(c1.a, c1.b, c2.a, c2.b);
    }
    let sign = if c > 0.0 { 1.0 } else { -1.0 };
    let (a2, b2) = if sign > 0.0 { (c2.a, c2.b) } else { (c2.b, c2.a) };
    let (s10, s11) = (0.0, c1.length());
    let (s20, s21) = (dot(sub(a2, c1.a), u1), dot(sub(b2, c1.a), u1));
    let off = sub(a2, c1.a);
    let lat = add_scaled(off, u1, -s20);
    match (c1.section, c2.section) {
        (Section::Bar { w: w1, t: t1 }, Section::Bar { w: w2, t: t2 }) => {
            let (across, up) = bar_frame(u1);
            Ok(sign * parallel_bars(w1, t1, s10, s11, w2, t2, s20, s21, dot(lat, across), dot(lat, up))?)
        }
        (Section::Tube { r: r1 }, Section::Tube { r: r2 }) => {
            let dist = norm(lat);
            if dist < 1e-9 {
                return Ok(sign * tube_coaxial(s10, s11, s20, s21, r1, r2)?);
            }
            if dist < r1 + r2 {
                return oor(format!(
                    "{} and {} overlap ({dist} mm apart, radii {r1} and {r2})",
                    or_name(&c1.label, "tube"),
                    or_name(&c2.label, "tube")
                ));
            }
            Ok(sign * filament_parallel(s10, s11, s20, s21, dist)?)
        }
        _ => {
            let dist = norm(lat);
            if dist < c1.reach() + c2.reach() {
                return oor(format!(
                    "{} and {} overlap ({dist} mm apart)",
                    or_name(&c1.label, "conductor"),
                    or_name(&c2.label, "conductor")
                ));
            }
            Ok(sign * filament_parallel(s10, s11, s20, s21, dist)?)
        }
    }
}

fn or_name<'a>(label: &'a str, default: &'a str) -> &'a str {
    if label.is_empty() {
        default
    } else {
        label
    }
}

/// A loop's inductance (nH) and its parts: each conductor's partial self term, the mutual terms between distinct
/// conductors, the terms with the images (0 without a plane), and each conductor's row of the sum (its self, mutual
/// and image terms, each pair's term split evenly), which says where the inductance sits.
#[derive(Clone, Debug, PartialEq)]
pub struct LoopL {
    pub nh: f64,
    pub partial: Vec<f64>,
    pub mutual: f64,
    pub images: f64,
    pub rows: Vec<f64>,
}

/// The inductance (nH) of the loop the conductors form, in order, head to tail. Without a plane the chain must close;
/// with a plane (a perfect plane at z = 0) every conductor is above it and the chain may break only on it, where the
/// current leaves and re-enters it. Outside that: `OutOfRange`, no number.
pub fn loop_inductance(cs: &[Conductor], plane: bool) -> Result<LoopL, OutOfRange> {
    let tol = 1e-6;
    if cs.is_empty() {
        return oor("a loop needs conductors");
    }
    let n = cs.len();
    for i in 0..n {
        let (p, q) = (&cs[i], &cs[(i + 1) % n]);
        let gap = norm(sub(p.b, q.a));
        if gap > tol && !(plane && p.b[2].abs() <= tol && q.a[2].abs() <= tol) {
            let what = if i == n - 1 {
                "the loop does not close".to_string()
            } else {
                format!("conductor {} ({}) ends {gap:.4} mm from where conductor {} ({}) starts", i + 1, p.label, i + 2, q.label)
            };
            let tail = if plane { " (on a plane the chain may break only on it, at z = 0)" } else { "" };
            return oor(format!("{what}{tail}"));
        }
    }
    if plane {
        for c in cs {
            let z = c.a[2].min(c.b[2]);
            if z < -tol {
                return oor(format!(
                    "{} is below the plane (z {z} mm): the image model holds above it only",
                    or_name(&c.label, "a conductor")
                ));
            }
        }
    }
    let partial: Vec<f64> = cs.iter().map(|c| mutual(c, c)).collect::<Result<_, _>>()?;
    let mut rows: Vec<Vec<f64>> = partial.iter().map(|p| vec![*p]).collect();
    let mut muts = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let m = mutual(&cs[i], &cs[j])?;
            muts.push(2.0 * m);
            rows[i].push(m);
            rows[j].push(m);
        }
    }
    let mut imgs = Vec::new();
    if plane {
        // M(i, image j) = M(j, image i): the image map is minus a reflection, its own inverse.
        let ims: Vec<Conductor> = cs.iter().map(image).collect();
        for i in 0..n {
            for j in i..n {
                let m = mutual(&cs[i], &ims[j])?;
                imgs.push(if i == j { m } else { 2.0 * m });
                rows[i].push(m);
                if j != i {
                    rows[j].push(m);
                }
            }
        }
    }
    let (mutual_sum, images) = (fsum(muts), fsum(imgs));
    Ok(LoopL {
        nh: fsum(partial.iter().copied()) + mutual_sum + images,
        partial,
        mutual: mutual_sum,
        images,
        rows: rows.into_iter().map(fsum).collect(),
    })
}

/// The inductance (nH) a via pair adds across a plate pair d mm apart: L = d (mu0/2pi) ln(s^2/(r1 r2)) (Paul 2010).
pub fn cavity_pair(s: f64, r1: f64, r2: f64, d: f64) -> Result<f64, OutOfRange> {
    if s < r1 + r2 {
        return oor(format!("two vias {s} mm apart with radii {r1} and {r2} overlap"));
    }
    if d <= 0.0 {
        return oor(format!("a plate pair needs a gap (got {d} mm)"));
    }
    Ok(2.0 * MU0_4PI * d * (s * s / (r1 * r2)).ln())
}

/// A straight track's own term in any loop over a plane (nH): its partial self inductance less its mutual with its
/// image, l x w x t with its centre h above the plane's surface.
pub fn segment_over_plane(l: f64, w: f64, t: f64, h: f64) -> Result<f64, OutOfRange> {
    if h < t / 2.0 {
        return oor(format!("the track's centre ({h} mm) is closer to the plane than half its thickness ({} mm)", t / 2.0));
    }
    let bar = Conductor::bar([0.0, 0.0, h], [l, 0.0, h], w, t, "")?;
    Ok(mutual(&bar, &bar)? + mutual(&bar, &image(&bar))?)
}

#[cfg(test)]
mod tests;
