//! Closed-form impedance of the lines pcbc builds, ported from the Python tree's `stackup.py` (C.1, C.3, C.4, C.5) with
//! the thickness corrections of `docs/impedance.md` (2026-10-26). Lengths in mm, impedance in ohm. Every function is
//! the formula alone: a fab's calibration (`z_bias`) is applied by the caller and recorded.
//!
//! - `microstrip`: Hammerstad and Jensen 1980, static, with the strip-thickness correction assembled as KiCad 10.0.6's
//!   `pcb_calculator/transline/microstrip.cpp::microstrip_Z0()` (no cover).
//! - `coupled_microstrip`: Kirschning and Jansen, IEEE MTT-32(1):83-90, 1984 (errata MTT-33(3):288, 1985), static,
//!   with Jansen 1978's even/odd thickness widths (IEEE MTT-26(2):75-82) assembled as H&J assemble the single strip.
//! - `stripline`: Wadell, *Transmission Line Design Handbook*, 1991, §4.2.1 (Cohn with thickness);
//!   `stripline_asym` the parallel combination of §4.2.2.
//! - `cpwg`: Ghione and Naldi 1987 conductor-backed CPW, with Gupta, Garg, Bahl and Bhartia, *Microstrip Lines and
//!   Slotlines*, 2nd ed. 1996, ch. 7 edge widening on the air half.
//! - `coupled_cpwg`: an edge-coupled pair over a backing plane with coplanar side ground, odd mode by conformal mapping
//!   (Wen 1969's CPW map; Ghione and Naldi 1987's conductor-backed tanh map; Simons, *Coplanar Waveguide Circuits,
//!   Components, and Systems*, 2001, ch. 6, coupled CPW), with the same edge widening on the air half.
//!
//! Each form states the geometry its source validates (`Form::validity`); `check` refuses a geometry outside it
//! (`Outside`), so a caller never reads a number the form does not vouch for. coupled CPWG's range and its interval are
//! its openEMS rows' (`COUPLED_CPWG_ROWS`).

use std::f64::consts::{E, PI};

/// A closed form asked outside the geometry its source validates: the form, and what lies outside.
#[derive(Clone, Debug, PartialEq)]
pub struct Outside {
    pub form: &'static str,
    pub why: String,
}

impl std::fmt::Display for Outside {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} does not hold here: {}", self.form, self.why)
    }
}

/// The closed forms, each with the geometry its source validates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    /// Hammerstad and Jensen 1980: 0.01 <= w/h <= 100, 1 <= er <= 128 (0.2 %).
    Microstrip { w: f64, h: f64, er: f64 },
    /// Kirschning and Jansen 1984: 0.1 <= w/h <= 10, 0.1 <= s/h <= 10, 1 <= er <= 18 (1 %).
    CoupledMicrostrip { w: f64, s: f64, h: f64, er: f64 },
    /// Wadell 1991 §4.2.1: a strip inside its planes, 0 <= t < b.
    Stripline { b: f64, t: f64 },
    /// Ghione and Naldi 1987 conductor-backed CPW: s/h <= 1 (past it both tanh saturate: a microstrip).
    Cpwg { s: f64, h: f64 },
    /// coupled CPWG: inside the box its openEMS rows of the same family span (`coupled_cpwg_box`: with side ground on
    /// both sides, or on neither), side gaps at least the rows' least (a gap past their widest is bounded by the widest
    /// and by none: `coupled_cpwg_bounds`).
    CoupledCpwg { w: f64, s: f64, g: [Option<f64>; 2], h: f64, er: f64, t: f64 },
}

fn within(name: &str, v: f64, lo: f64, hi: f64) -> Result<(), String> {
    if (lo..=hi).contains(&v) {
        Ok(())
    } else {
        Err(format!("{name} {} is outside {lo} to {hi}", (v * 1e4).round() / 1e4))
    }
}

impl Form {
    pub fn name(&self) -> &'static str {
        match self {
            Form::Microstrip { .. } => "Hammerstad-Jensen 1980 microstrip",
            Form::CoupledMicrostrip { .. } => "Kirschning-Jansen 1984 coupled microstrip",
            Form::Stripline { .. } => "Wadell 1991 stripline",
            Form::Cpwg { .. } => "Ghione-Naldi 1987 grounded CPW",
            Form::CoupledCpwg { .. } => "coupled CPWG (conformal map, its openEMS rows)",
        }
    }

    /// Ok when the geometry is inside what the form's source validates.
    pub fn check(&self) -> Result<(), Outside> {
        let r = match *self {
            Form::Microstrip { w, h, er } => within("w/h", w / h, 0.01, 100.0).and(within("er", er, 1.0, 128.0)),
            Form::CoupledMicrostrip { w, s, h, er } => {
                within("w/h", w / h, 0.1, 10.0).and(within("s/h", s / h, 0.1, 10.0)).and(within("er", er, 1.0, 18.0))
            }
            Form::Stripline { b, t } => {
                if t >= 0.0 && t < b {
                    Ok(())
                } else {
                    Err(format!("t {t} is not under b {b}"))
                }
            }
            Form::Cpwg { s, h } => within("s/h", s / h, 0.0, 1.0),
            Form::CoupledCpwg { g: [Some(_), None] | [None, Some(_)], .. } => {
                Err("side ground on one side and none on the other: every row has it on both sides or on neither".to_string())
            }
            Form::CoupledCpwg { w, s, g, h, er, t } => {
                let b = coupled_cpwg_box(g.iter().any(Option::is_some));
                let side = |gap: Option<f64>| gap.map_or(Ok(()), |x| if x / h >= b.g_h.0 - 1e-12 { Ok(()) } else { within("g/h", x / h, b.g_h.0, b.g_h.1) });
                within("w/h", w / h, b.w_h.0 - 1e-12, b.w_h.1 + 1e-12)
                    .and(within("s/h", s / h, b.s_h.0 - 1e-12, b.s_h.1 + 1e-12))
                    .and(within("t/h", t / h, b.t_h.0 - 1e-12, b.t_h.1 + 1e-12))
                    .and(within("er", er, b.er.0 - 1e-12, b.er.1 + 1e-12))
                    .and(side(g[0]))
                    .and(side(g[1]))
            }
        };
        r.map_err(|why| Outside { form: self.name(), why })
    }
}

/// Impedance of free space, ohm.
pub const ETA0: f64 = 376.730313668;
/// The speed of light, mm per ps.
pub const C_MM_PER_PS: f64 = 0.299792458;

fn hj_z01(u: f64) -> f64 {
    let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
    (ETA0 / (2.0 * PI)) * (f / u + (1.0 + (2.0 / u).powi(2)).sqrt()).ln()
}

fn hj_a(u: f64) -> f64 {
    1.0 + ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln() / 49.0 + (1.0 + (u / 18.1).powi(3)).ln() / 18.7
}

fn hj_b(er: f64) -> f64 {
    0.564 * ((er - 0.9) / (er + 3.0)).powf(0.053)
}

fn hj_eeff(u: f64, er: f64) -> f64 {
    (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-hj_a(u) * hj_b(er))
}

/// Hammerstad and Jensen's strip-thickness widening of `u`, in a medium of Dk `er`.
fn hj_du(u: f64, th: f64, er: f64) -> f64 {
    if th <= 0.0 {
        return 0.0;
    }
    let d = (th / PI) * (1.0 + (4.0 * E) * (6.517 * u).sqrt().tanh().powi(2) / th).ln();
    0.5 * d * (1.0 + 1.0 / (er - 1.0).sqrt().cosh())
}

/// (Z0, eeff) of a microstrip of width `w` over dielectric `h`, strip thickness `t`, Dk `er`. Valid 0.01 <= w/h <= 100,
/// 1 <= er <= 128 (H&J, 0.2 %). `eeff` is the permittivity Z0 is built from.
pub fn microstrip(w: f64, h: f64, t: f64, er: f64) -> (f64, f64) {
    let u = w / h;
    let th = if t > 0.0 { t / h } else { 0.0 };
    let ur = u + hj_du(u, th, er);
    let q_t = if th > 0.0 { (2.0 * 2f64.ln() / PI) * (th / ur.sqrt()) } else { 0.0 };
    let q = (1.0 + 10.0 / ur).powf(-hj_a(ur) * hj_b(er)) - q_t;
    let eeff = (er + 1.0) / 2.0 + q * (er - 1.0) / 2.0;
    (hj_z01(ur) / eeff.sqrt(), eeff)
}

/// Jansen 1978's even- and odd-mode widths, over h, standing in for strips of thickness `th` (over h).
fn coupled_widths(u: f64, g: f64, th: f64, er: f64) -> (f64, f64) {
    if th <= 0.0 {
        return (u, u);
    }
    let du = hj_du(u, th, er);
    let dt = th / (g * er);
    let du_e = du * (1.0 - 0.5 * (-0.69 * du / dt).exp());
    (u + du_e, u + du_e + dt)
}

fn kj_q(u: f64, g: f64) -> (f64, f64, f64) {
    let q1 = 0.8695 * u.powf(0.194);
    let q2 = 1.0 + 0.7519 * g + 0.189 * g.powf(2.31);
    let q3 = 0.1975 + (16.6 + (8.4 / g).powi(6)).powf(-0.387) + (g.powi(10) / (1.0 + (g / 3.4).powi(10))).ln() / 241.0;
    let q4 = 2.0 * q1 / q2 / (u.powf(q3) * (-g).exp() + (2.0 - (-g).exp()) * u.powf(-q3));
    (q2, q4, q3)
}

fn kj_even(u: f64, g: f64, er: f64) -> (f64, f64) {
    let eeff = hj_eeff(u, er);
    let z0 = hj_z01(u) / eeff.sqrt();
    let v = u * (20.0 + g * g) / (10.0 + g * g) + g * (-g).exp();
    let eps_e = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / v).powf(-hj_a(v) * hj_b(er));
    let (_, q4, _) = kj_q(u, g);
    let ze = z0 * (eeff / eps_e).sqrt() / (1.0 - z0 * eeff.sqrt() * q4 / ETA0);
    (ze, eps_e)
}

fn kj_odd(u: f64, g: f64, er: f64) -> (f64, f64) {
    let eeff = hj_eeff(u, er);
    let z0 = hj_z01(u) / eeff.sqrt();
    let a_o = 0.7287 * (eeff - (er + 1.0) / 2.0) * (1.0 - (-0.179 * u).exp());
    let b_o = 0.747 * er / (0.15 + er);
    let c_o = b_o - (b_o - 0.207) * (-0.414 * u).exp();
    let d_o = 0.593 + 0.694 * (-0.562 * u).exp();
    let eps_o = ((er + 1.0) / 2.0 + a_o - eeff) * (-c_o * g.powf(d_o)).exp() + eeff;
    let (q2, q4, _) = kj_q(u, g);
    let q5 = 1.794 + 1.14 * (1.0 + 0.638 / (g + 0.517 * g.powf(2.43))).ln();
    let q6 = 0.2305 + (g.powi(10) / (1.0 + (g / 5.8).powi(10))).ln() / 281.3 + (1.0 + 0.598 * g.powf(1.154)).ln() / 5.1;
    let q7 = (10.0 + 190.0 * g * g) / (1.0 + 82.3 * g.powi(3));
    let q8 = (-6.5 - 0.95 * g.ln() - (g / 0.15).powi(5)).exp();
    let q9 = q7.ln() * (q8 + 1.0 / 16.5);
    let q10 = (q2 * q4 - q5 * (u.ln() * q6 * u.powf(-q9)).exp()) / q2;
    let zo = z0 * (eeff / eps_o).sqrt() / (1.0 - z0 * eeff.sqrt() * q10 / ETA0);
    (zo, eps_o)
}

/// (Ze, Zo, eps_e, eps_o) of an edge-coupled microstrip pair; Zdiff = 2 Zo. Valid 0.1 <= w/h, s/h <= 10 (KJ 1984).
pub fn coupled_microstrip(w: f64, s: f64, h: f64, t: f64, er: f64) -> (f64, f64, f64, f64) {
    let (u, g, th) = (w / h, s / h, t / h);
    let (ue, uo) = coupled_widths(u, g, th, er);
    let (ze, mut eps_e) = kj_even(ue, g, er);
    let (zo, mut eps_o) = kj_odd(uo, g, er);
    if th > 0.0 {
        let (ue1, uo1) = coupled_widths(u, g, th, 1.0);
        eps_e *= (kj_even(ue1, g, 1.0).0 / kj_even(ue, g, 1.0).0).powi(2);
        eps_o *= (kj_odd(uo1, g, 1.0).0 / kj_odd(uo, g, 1.0).0).powi(2);
    }
    (ze, zo, eps_e, eps_o)
}

/// Differential impedance of an edge-coupled microstrip pair: 2 Zo.
pub fn zdiff(w: f64, s: f64, h: f64, t: f64, er: f64) -> f64 {
    2.0 * coupled_microstrip(w, s, h, t, er).1
}

/// The backward coupling coefficient `(Ze - Zo)/(Ze + Zo)`. It reads 12 to 25 % low against openEMS
/// (docs/impedance.md): not a bound without a margin.
pub fn coupling_k(w: f64, s: f64, h: f64, t: f64, er: f64) -> f64 {
    let (ze, zo, _, _) = coupled_microstrip(w, s, h, t, er);
    (ze - zo) / (ze + zo)
}

/// Kirschning-Jansen's coupled microstrip with Jansen's thickness against its openEMS rows
/// (`the_coupled_pair_with_copper_is_within_5_percent_of_openems`): ±5 % on Zdiff.
pub const KJ_INTERVAL: f64 = 0.05;

/// Where an edge-coupled pair of strips `w` over `h` (Dk `er`, copper `t`, nothing beside them) is coupled by `tol`, a
/// fraction: its odd mode's impedance (Kirschning-Jansen, ±`KJ_INTERVAL`) stands more than `tol` below one strip's own
/// (Hammerstad-Jensen, `microstrip`). Zo/Z0 rises with the gap towards 1, strips that do not see each other. The first
/// gap is the widest at which the pair is surely coupled (Zo/Z0 surely at most 1 - tol; None when no gap in KJ's
/// range 0.1-10 h is), the second the least past which it surely is not (surely above it; None when some gap up to
/// 10 h still may be). Refused where KJ does not hold at `w` and `er`.
pub fn coupled_gaps(w: f64, h: f64, t: f64, er: f64, tol: f64) -> Result<(Option<f64>, Option<f64>), Outside> {
    Form::CoupledMicrostrip { w, s: h, h, er }.check()?;
    let z0 = microstrip(w, h, t, er).0;
    let ratio = |s: f64| coupled_microstrip(w, s, h, t, er).1 / z0;
    let (least, most) = (0.1 * h, 10.0 * h);
    // The widest gap in KJ's range at which the ratio times `m` is at most 1 - tol; None when none is.
    let last = |m: f64| -> Option<f64> {
        let at = |s: f64| ratio(s) * m <= 1.0 - tol;
        if !at(least) {
            return None;
        }
        if at(most) {
            return Some(most);
        }
        let (mut lo, mut hi) = (least, most);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if at(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(lo)
    };
    let coupled = last(1.0 + KJ_INTERVAL);
    let apart = match last(1.0 - KJ_INTERVAL) {
        None => Some(least),
        Some(x) if x >= most => None,
        Some(x) => Some(x),
    };
    Ok((coupled, apart))
}

/// Z0 of a centred stripline of width `w` between planes `b` apart, strip thickness `t` (0 <= t < b).
pub fn stripline(w: f64, b: f64, t: f64, er: f64) -> f64 {
    let x = t / b;
    let m = 6.0 * (1.0 - x) / (3.0 - x);
    let dw = if x > 0.0 {
        (b - t)
            * (x / (PI * (1.0 - x)))
            * (1.0 - 0.5 * ((x / (2.0 - x)).powi(2) + (0.0796 * x / (w / b + 1.1 * x)).powf(m)).ln())
    } else {
        0.0
    };
    let wp = w + dw;
    let a = (8.0 / PI) * (b - t) / wp;
    (30.0 / er.sqrt()) * (1.0 + (4.0 / PI) * ((b - t) / wp) * (a + (a * a + 6.27).sqrt())).ln()
}

/// Z0 of a stripline `h1` under one plane and `h2` over the other: the parallel combination with the
/// thickness-weighted Dk (Wadell §4.2.2; an approximation, printed ±5 %).
pub fn stripline_asym(w: f64, h1: f64, h2: f64, t: f64, er1: f64, er2: f64) -> f64 {
    let er = (er1 * h1 + er2 * h2) / (h1 + h2);
    let za = stripline(w, 2.0 * h1 + t, t, er);
    let zb = stripline(w, 2.0 * h2 + t, t, er);
    2.0 * za * zb / (za + zb)
}

/// The complete elliptic integral of the first kind by the arithmetic-geometric mean.
pub fn elliptic_k(k: f64) -> f64 {
    let (mut a, mut b) = (1.0, (1.0 - k * k).sqrt());
    for _ in 0..40 {
        let (na, nb) = (0.5 * (a + b), (a * b).sqrt());
        a = na;
        b = nb;
        if (a - b).abs() < 1e-16 {
            break;
        }
    }
    PI / (2.0 * a)
}

fn k_ratio(k: f64) -> f64 {
    elliptic_k(k) / elliptic_k((1.0 - k * k).sqrt())
}

/// Gupta's edge widening of a coplanar strip: `D = (1.25 t/π)(1 + ln(4π w/t))`.
pub fn gupta_cpw_delta(w: f64, t: f64) -> f64 {
    if t > 0.0 {
        (1.25 * t / PI) * (1.0 + (4.0 * PI * w / t).ln())
    } else {
        0.0
    }
}

/// The narrowest effective slot, as a fraction of the drawn one, where Gupta's widening would close it (far outside
/// its `t << s`): a width solve stays monotone instead of raising (docs/impedance.md, "slot floor").
pub const CPWG_SLOT_FLOOR: f64 = 0.05;

/// (Z0, eeff) of a conductor-backed coplanar waveguide: track `w`, gap `s` to the flanking pour, dielectric `h`, copper
/// `t`. Ghione-Naldi `s/h <= 1`; past both tanh saturating it is a microstrip.
pub fn cpwg(w: f64, s: f64, h: f64, er: f64, t: f64) -> (f64, f64) {
    let k3 = (PI * w / (4.0 * h)).tanh() / (PI * (w + 2.0 * s) / (4.0 * h)).tanh();
    if k3 >= 1.0 - 1e-12 {
        return microstrip(w, h, t, er);
    }
    let d = gupta_cpw_delta(w, t).min((1.0 - CPWG_SLOT_FLOOR) * s);
    let k1 = (w + d) / (w + 2.0 * s - d);
    let q1 = k_ratio(k1);
    let q3 = k_ratio(k3);
    let eeff = (q1 + er * q3) / (q1 + q3);
    ((ETA0 / 2.0) / ((q1 + q3) * eeff.sqrt()), eeff)
}

/// The cross-ratio modulus of four points on a line, the electrode [x2, x3] against (-inf, x1] and [x4, inf): the
/// half-space between them holds eps K(k)/K(k') of capacitance per length (Wen 1969). `x4` infinite has its limit.
fn cross_ratio(x1: f64, x2: f64, x3: f64, x4: f64) -> f64 {
    if x4.is_infinite() {
        ((x3 - x2) / (x3 - x1)).sqrt()
    } else {
        ((x3 - x2) * (x4 - x1) / ((x4 - x2) * (x3 - x1))).sqrt()
    }
}

/// One half of an odd-mode coupled CPWG: (Z, eeff). The electric wall at the symmetry plane makes the half a strip
/// from s/2 to s/2 + w beside a wall at 0, its side ground from s/2 + w + g (None: none). Above, the quarter plane maps
/// by z^2 to a half plane; below, the slab over its backing plane maps by tanh(pi z / 2h) to a quarter plane and then
/// by its square (Ghione and Naldi). The strip's edges and the side ground's grow by Gupta's D/2 on the air half (as
/// `cpwg`), each slot kept at least `CPWG_SLOT_FLOOR` of its drawn width.
fn coupled_cpwg_half(w: f64, s: f64, g: Option<f64>, h: f64, er: f64, t: f64) -> (f64, f64) {
    let d = gupta_cpw_delta(w, t).min((1.0 - CPWG_SLOT_FLOOR) * g.map_or(s, |g| s.min(g)));
    let x = [0.0, s / 2.0, s / 2.0 + w, g.map_or(f64::INFINITY, |g| s / 2.0 + w + g)];
    let xa = [0.0, s / 2.0 - d / 2.0, s / 2.0 + w + d / 2.0, x[3] - d / 2.0];
    let sq = |v: f64| v * v;
    let k1 = cross_ratio(0.0, sq(xa[1]), sq(xa[2]), sq(xa[3]));
    let tanh2 = |v: f64| if v.is_infinite() { 1.0 } else { sq((PI * v / (2.0 * h)).tanh()) };
    let k3 = cross_ratio(0.0, tanh2(x[1]), tanh2(x[2]), tanh2(x[3]));
    let (q1, q3) = (k_ratio(k1), k_ratio(k3));
    let eeff = (q1 + er * q3) / (q1 + q3);
    (ETA0 / ((q1 + er * q3) * (q1 + q3)).sqrt(), eeff)
}

/// (Zdiff, eeff odd) of an edge-coupled pair of strips `w` at gap `s`, each with its side ground at `g[0]`, `g[1]`
/// (None: none), over dielectric `h` of Dk `er` and a backing plane, copper `t`: the two halves in series. With the
/// two side gaps equal this is the quasi-static odd mode exactly (at t = 0); unequal, each half is its own odd-mode
/// half (an approximation). The formula alone: `Form::CoupledCpwg` is its range.
pub fn coupled_cpwg(w: f64, s: f64, g: [Option<f64>; 2], h: f64, er: f64, t: f64) -> (f64, f64) {
    let (za, ea) = coupled_cpwg_half(w, s, g[0], h, er, t);
    let (zb, eb) = coupled_cpwg_half(w, s, g[1], h, er, t);
    (za + zb, 0.5 * (ea + eb))
}

/// One openEMS row of coupled CPWG (`tools/openems_coupled_cpwg.py`, openEMS 0.37.0, odd mode, the MSL ports'
/// telegrapher extraction at 1 GHz): w, s, side gap (None: none), h, er, t, mm; Zdiff and the odd mode's eeff.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub w: f64,
    pub s: f64,
    pub g: Option<f64>,
    pub h: f64,
    pub er: f64,
    pub t: f64,
    pub zdiff: f64,
    pub eeff: f64,
}

/// The box a family of rows covers, in ratios to h: (least, most) of each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CpwgBox {
    pub w_h: (f64, f64),
    pub s_h: (f64, f64),
    pub g_h: (f64, f64),
    pub t_h: (f64, f64),
    pub er: (f64, f64),
}

fn span(v: impl Iterator<Item = f64>) -> (f64, f64) {
    v.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
}

/// The box the openEMS rows of one family cover: with side ground (`side`), or with none.
pub fn coupled_cpwg_box(side: bool) -> CpwgBox {
    let r: Vec<&Row> = COUPLED_CPWG_ROWS.iter().filter(|x| x.g.is_some() == side).collect();
    CpwgBox {
        w_h: span(r.iter().map(|x| x.w / x.h)),
        s_h: span(r.iter().map(|x| x.s / x.h)),
        g_h: span(r.iter().filter_map(|x| x.g.map(|g| g / x.h))),
        t_h: span(r.iter().map(|x| x.t / x.h)),
        er: span(r.iter().map(|x| x.er)),
    }
}

/// The interval the rows of one family show: (least, most) of openEMS over the formula, for Zdiff and for eeff.
pub fn coupled_cpwg_interval(side: bool) -> ((f64, f64), (f64, f64)) {
    let r: Vec<&Row> = COUPLED_CPWG_ROWS.iter().filter(|x| x.g.is_some() == side).collect();
    let f = |x: &Row| coupled_cpwg(x.w, x.s, [x.g, x.g], x.h, x.er, x.t);
    (span(r.iter().map(|x| x.zdiff / f(x).0)), span(r.iter().map(|x| x.eeff / f(x).1)))
}

/// The interval Zdiff lies in, from the side ground's nearest (`near`) and farthest (`far`) gaps on each side (None:
/// none): the formula at each times its family's worst row ratio. The formula falls as a side ground comes nearer, so
/// the true value lies between the two. A gap past the rows' widest is bounded below by the widest; a side with none
/// (`far` None on either side) is bounded above by no side ground on both; `near` None on both is the family with
/// none. A mix of one side with ground and one without is no row's family, so the bounds take the symmetric ones
/// around it.
pub fn coupled_cpwg_bounds(w: f64, s: f64, near: [Option<f64>; 2], far: [Option<f64>; 2], h: f64, er: f64, t: f64) -> Result<(f64, f64), Outside> {
    let widest = coupled_cpwg_box(true).g_h.1 * h;
    let near = if near.iter().all(Option::is_none) { near } else { near.map(|x| Some(x.map_or(widest, |v| v.min(widest)))) };
    let far = if far.iter().any(Option::is_none) || far.iter().flatten().any(|v| *v > widest) { [None, None] } else { far };
    Form::CoupledCpwg { w, s, g: near, h, er, t }.check()?;
    Form::CoupledCpwg { w, s, g: far, h, er, t }.check()?;
    let side = |x: [Option<f64>; 2]| x.iter().any(Option::is_some);
    let ((lo, _), _) = coupled_cpwg_interval(side(near));
    let ((_, hi), _) = coupled_cpwg_interval(side(far));
    Ok((coupled_cpwg(w, s, near, h, er, t).0 * lo, coupled_cpwg(w, s, far, h, er, t).0 * hi))
}

/// coupled CPWG's openEMS rows (`coupled_cpwg_against_openems` reruns them at the commit tier), spread over the range
/// the h2h corpus and the gate use; the box a family's rows span is its validity, and the family's worst ratio its
/// interval anywhere in that box (w 0.127-0.6 mm, s 0.13-0.32 mm, side gap 0.1-0.2 mm or none, t 0 and 0.035 mm, on
/// 1.53 mm of Dk 4.6) and its own sections (0.3/0.15/0.2, 0.37/0.13/0.2, 0.127/0.155, 0.4/0.2). Narrow strips beside
/// side ground (w 0.127 with g 0.1) ran past 40 minutes without settling and are not rows, so the side-ground family's
/// box starts at w 0.3 mm. Run 2026-11-12, openEMS 0.37.0, CSXCAD 0.7.0.
pub const COUPLED_CPWG_ROWS: &[Row] = &[
    Row { w: 0.3, s: 0.15, g: Some(0.2), h: 1.53, er: 4.6, t: 0.0, zdiff: 108.34, eeff: 2.7864 },
    Row { w: 0.6, s: 0.32, g: Some(0.2), h: 1.53, er: 4.6, t: 0.0, zdiff: 102.947, eeff: 2.7892 },
    Row { w: 0.127, s: 0.13, g: None, h: 1.53, er: 4.6, t: 0.0, zdiff: 144.375, eeff: 2.8004 },
    Row { w: 0.6, s: 0.32, g: None, h: 1.53, er: 4.6, t: 0.0, zdiff: 117.677, eeff: 2.8236 },
    Row { w: 0.3, s: 0.15, g: Some(0.2), h: 1.53, er: 4.6, t: 0.035, zdiff: 97.802, eeff: 2.5434 },
    Row { w: 0.37, s: 0.13, g: Some(0.2), h: 1.53, er: 4.6, t: 0.035, zdiff: 89.146, eeff: 2.552 },
    Row { w: 0.6, s: 0.13, g: Some(0.1), h: 1.53, er: 4.6, t: 0.035, zdiff: 72.703, eeff: 2.5515 },
    Row { w: 0.6, s: 0.32, g: Some(0.2), h: 1.53, er: 4.6, t: 0.035, zdiff: 96.939, eeff: 2.6365 },
    Row { w: 0.127, s: 0.13, g: None, h: 1.53, er: 4.6, t: 0.035, zdiff: 124.927, eeff: 2.4742 },
    Row { w: 0.127, s: 0.155, g: None, h: 1.53, er: 4.6, t: 0.035, zdiff: 132.671, eeff: 2.497 },
    Row { w: 0.127, s: 0.32, g: None, h: 1.53, er: 4.6, t: 0.035, zdiff: 168.03, eeff: 2.5665 },
    Row { w: 0.4, s: 0.2, g: None, h: 1.53, er: 4.6, t: 0.035, zdiff: 109.225, eeff: 2.6381 },
    Row { w: 0.6, s: 0.13, g: None, h: 1.53, er: 4.6, t: 0.035, zdiff: 87.573, eeff: 2.6355 },
    Row { w: 0.6, s: 0.32, g: None, h: 1.53, er: 4.6, t: 0.035, zdiff: 112.171, eeff: 2.7037 },
];

/// The width at which the falling function `z_of_w` meets `target`, by bisection over a bracket that starts at
/// `[lo, hi]` and widens `hi` (doubling, to 1000 mm) until it holds the answer; None when no width in that range
/// reaches `target`. Deterministic: 200 halvings, rounded to 0.1 µm.
pub fn solve_width(z_of_w: impl Fn(f64) -> f64, target: f64, lo: f64, hi: f64) -> Option<f64> {
    let (lo0, mut hi) = (lo, hi);
    if z_of_w(lo0) < target {
        return None;
    }
    while z_of_w(hi) > target {
        hi *= 2.0;
        if hi > 1000.0 {
            return None;
        }
    }
    let mut lo = lo0;
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if z_of_w(mid) > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some((0.5 * (lo + hi) * 1e4).round() / 1e4)
}

#[cfg(test)]
mod tests {
    //! Known answers from the Python tree's `tests/test_impedance.py` (dev b6576e4): the formula's own numbers, and
    //! openEMS 0.37.0's (docs/impedance.md, 2026-10-26) that each in-range row sits within ±5 % of.
    use super::*;

    /// (w, s, h, t, er, formula Zdiff, openEMS Zdiff)
    const PAIRS: [(f64, f64, f64, f64, f64, f64, f64); 5] = [
        (0.2332, 0.15, 0.2104, 0.035, 4.4, 101.347, 98.276),
        (0.1722, 0.15, 0.2104, 0.035, 4.4, 113.735, 110.066),
        (0.09, 0.09, 0.0764, 0.035, 3.91, 104.341, 100.069),
        (0.15, 0.45, 0.2104, 0.035, 4.4, 142.306, 142.066),
        (0.15, 1.0, 0.2104, 0.035, 4.4, 149.653, 150.176),
    ];

    #[test]
    fn the_coupled_pair_with_copper_is_within_5_percent_of_openems() {
        for (w, s, h, t, er, formula, oems) in PAIRS {
            let z = zdiff(w, s, h, t, er);
            assert!((z - formula).abs() <= 0.01, "w {w} s {s}: formula {formula}, got {z}");
            assert!((z / oems - 1.0).abs() <= 0.05, "w {w} s {s}: openEMS {oems}, got {z}");
        }
    }

    /// Kirschning and Jansen state 0.1 <= w/h, s/h <= 10: the pcbc limits guide's 0.127/0.127 mm on 1.53 mm (u = g =
    /// 0.083, where the formula reads 119.25 ohm against openEMS's 125.17) is refused, naming both ratios; 0.3/0.2 mm is
    /// inside. Every form refuses outside its range: a microstrip at w/h 200, a stripline as thick as its planes, a
    /// grounded CPW with its slot past h.
    #[test]
    fn kj_refuses_outside_validity() {
        let out = Form::CoupledMicrostrip { w: 0.127, s: 0.127, h: 1.53, er: 4.6 }.check().unwrap_err();
        assert!(out.why.contains("w/h 0.083") && out.form.contains("Kirschning"), "{out}");
        assert!(Form::CoupledMicrostrip { w: 0.127, s: 0.3, h: 1.53, er: 4.6 }.check().unwrap_err().why.contains("w/h 0.083"));
        assert!(Form::CoupledMicrostrip { w: 0.3, s: 0.2, h: 1.53, er: 4.6 }.check().is_ok());
        assert!(Form::Microstrip { w: 200.0, h: 1.0, er: 4.6 }.check().is_err());
        assert!(Form::Microstrip { w: 0.3, h: 1.53, er: 4.6 }.check().is_ok());
        assert!(Form::Stripline { b: 1.0, t: 1.0 }.check().is_err());
        assert!(Form::Cpwg { s: 2.0, h: 1.53 }.check().is_err() && Form::Cpwg { s: 0.2, h: 1.53 }.check().is_ok());
    }

    /// With its side ground pulled away coupled CPWG is the zero-thickness coupled microstrip: Kirschning-Jansen at t =
    /// 0 within KJ's own stated 1 % across the corpus's widths and gaps (0.3/0.15 mm: 117.5 ohm; the h2h field solve 117.5). The
    /// two halves of a symmetric pair are equal, so Zdiff is twice the half; the formula falls as the side ground comes
    /// nearer (the bound `coupled_cpwg_bounds` takes).
    #[test]
    fn coupled_cpwg_far_ground_is_kj() {
        for (w, s) in [(0.3, 0.15), (0.6, 0.2), (0.4, 0.2), (0.18, 0.32), (1.0, 0.2)] {
            let (z, _) = coupled_cpwg(w, s, [None, None], 1.53, 4.6, 0.0);
            let kj = zdiff(w, s, 1.53, 0.0, 4.6);
            assert!((z / kj - 1.0).abs() <= 0.01, "{w}/{s}: {z} against KJ {kj}");
        }
        let (z, _) = coupled_cpwg(0.3, 0.15, [None, None], 1.53, 4.6, 0.0);
        assert!((z - 117.5).abs() <= 0.6, "{z}");
        let mut last = f64::INFINITY;
        for g in [1.0, 0.5, 0.3, 0.2, 0.15, 0.1] {
            let (z, _) = coupled_cpwg(0.3, 0.15, [Some(g), Some(g)], 1.53, 4.6, 0.0);
            assert!(z < last, "{g}: {z} not below {last}");
            last = z;
        }
        let half = coupled_cpwg_half(0.3, 0.15, Some(0.2), 1.53, 4.6, 0.0).0;
        assert!((coupled_cpwg(0.3, 0.15, [Some(0.2), Some(0.2)], 1.53, 4.6, 0.0).0 - 2.0 * half).abs() < 1e-12);
    }

    /// The rows set coupled CPWG's range and interval. With side ground: w/h 0.196-0.392, s/h 0.085-0.209, g/h
    /// 0.065-0.131, Zdiff openEMS / formula 0.998-1.062 (its worst the 0.6/0.13 mm pair 0.1 mm from its ground, where
    /// the copper's thickness matters most); with none: w/h 0.083-0.392, Zdiff 0.960-1.032. At zero thickness every
    /// row is within 0.3 %, the map's own accuracy; the spread is the thickness correction's. A narrow strip beside side
    /// ground is refused: no row holds it.
    #[test]
    fn coupled_cpwg_rows_set_its_box_and_interval() {
        let r4 = |v: f64| (v * 1e3).round() / 1e3;
        let side = coupled_cpwg_box(true);
        assert_eq!((r4(side.w_h.0), r4(side.w_h.1), r4(side.s_h.0), r4(side.s_h.1), r4(side.g_h.0), r4(side.g_h.1)), (0.196, 0.392, 0.085, 0.209, 0.065, 0.131));
        assert_eq!(r4(coupled_cpwg_box(false).w_h.0), 0.083);
        let ((a, b), _) = coupled_cpwg_interval(true);
        let ((c, d), _) = coupled_cpwg_interval(false);
        assert_eq!((r4(a), r4(b), r4(c), r4(d)), (0.998, 1.062, 0.960, 1.032));
        for x in COUPLED_CPWG_ROWS.iter().filter(|x| x.t == 0.0) {
            let z = coupled_cpwg(x.w, x.s, [x.g, x.g], x.h, x.er, x.t).0;
            assert!((x.zdiff / z - 1.0).abs() <= 0.003, "{x:?}: {z}");
        }
        assert!(Form::CoupledCpwg { w: 0.127, s: 0.155, g: [Some(0.15), Some(0.15)], h: 1.53, er: 4.6, t: 0.035 }.check().is_err());
        assert!(Form::CoupledCpwg { w: 0.127, s: 0.155, g: [None, None], h: 1.53, er: 4.6, t: 0.035 }.check().is_ok());
        assert!(Form::CoupledCpwg { w: 0.3, s: 0.15, g: [Some(0.05), Some(0.2)], h: 1.53, er: 4.6, t: 0.035 }.check().is_err());
        // A side gap past the widest row is bounded by the widest below and by none above.
        let (lo, hi) = coupled_cpwg_bounds(0.3, 0.15, [Some(0.5), Some(0.5)], [Some(0.5), Some(0.5)], 1.53, 4.6, 0.035).unwrap();
        let near = coupled_cpwg(0.3, 0.15, [Some(0.2), Some(0.2)], 1.53, 4.6, 0.035).0 * a;
        let far = coupled_cpwg(0.3, 0.15, [None, None], 1.53, 4.6, 0.035).0 * d;
        assert!((lo - near).abs() < 1e-9 && (hi - far).abs() < 1e-9 && lo < 98.0 && hi > 110.0, "{lo} {hi}");
        // Ground on one side only is no row's family: the check refuses it, and the bounds take the widest row's gap
        // on the side with none below and no side ground on both above; none on both sides is the family with none,
        // below and above (a bare 0.127 mm pair is derived).
        assert!(Form::CoupledCpwg { w: 0.3, s: 0.15, g: [Some(0.2), None], h: 1.53, er: 4.6, t: 0.035 }.check().unwrap_err().why.contains("one side"));
        let (lo, hi) = coupled_cpwg_bounds(0.3, 0.15, [Some(0.15), None], [Some(0.15), None], 1.53, 4.6, 0.035).unwrap();
        let both = coupled_cpwg(0.3, 0.15, [Some(0.15), Some(0.2)], 1.53, 4.6, 0.035).0 * a;
        assert!((lo - both).abs() < 1e-9 && (hi - far).abs() < 1e-9, "{lo} {hi}");
        let (lo, hi) = coupled_cpwg_bounds(0.127, 0.155, [None, None], [None, None], 1.53, 4.6, 0.035).unwrap();
        let bare = coupled_cpwg(0.127, 0.155, [None, None], 1.53, 4.6, 0.035).0;
        assert!((lo - bare * c).abs() < 1e-9 && (hi - bare * d).abs() < 1e-9, "{lo} {hi}");
    }

    /// Where a bare pair stops being coupled by 15 %, on 1.53 mm of Dk 4.6 with 35 µm copper. The odd mode's
    /// impedance over one strip's own, by hand from the formulas at 0.3 mm strips: 0.84 at a 1.5 mm gap and 0.89 at
    /// 2 mm (t = 0, verify-design's zz.py KJ and H&J), so the surely-coupled gap (ratio × 1.05 ≤ 0.85) lies under
    /// 1.5 mm and the surely-apart gap (ratio × 0.95 > 0.85) past it; each bound meets its condition and the next
    /// micrometre does not. A 0.127 mm strip is outside KJ (w/h 0.083) and is refused.
    #[test]
    fn coupled_gaps_bound_where_a_pair_stops_coupling() {
        let (c, a) = coupled_gaps(0.3, 1.53, 0.035, 4.6, 0.15).unwrap();
        let (c, a) = (c.unwrap(), a.unwrap());
        assert!(0.5 < c && c < 1.5 && 1.5 < a && a < 3.0 && c < a, "{c} {a}");
        let z0 = microstrip(0.3, 1.53, 0.035, 4.6).0;
        let r = |s: f64| coupled_microstrip(0.3, s, 1.53, 0.035, 4.6).1 / z0;
        assert!(r(c) * 1.05 <= 0.85 && r(c + 1e-3) * 1.05 > 0.85);
        assert!(r(a) * 0.95 <= 0.85 + 1e-12 && r(a + 1e-3) * 0.95 > 0.85);
        assert!(coupled_gaps(0.127, 1.53, 0.035, 4.6, 0.15).unwrap_err().why.contains("w/h 0.083"));
    }

    /// The zero-thickness map reproduces the h2h field solve (c3_usb-common-mode, t = 0): 0.3/0.15 with side ground at
    /// 0.2 mm 108.7 ohm, 0.37/0.13 at 0.2 mm 102.6 ohm, each within 5 %.
    #[test]
    fn coupled_cpwg_against_h2h_fd_t0() {
        for (w, s, g, fd) in [(0.3, 0.15, 0.2, 108.7), (0.37, 0.13, 0.2, 102.6)] {
            let (z, _) = coupled_cpwg(w, s, [Some(g), Some(g)], 1.53, 4.6, 0.0);
            assert!((z / fd - 1.0).abs() <= 0.05, "{w}/{s}/{g}: {z} against {fd}");
        }
    }

    #[test]
    fn zero_thickness_is_the_bare_kirschning_jansen_pair() {
        let (ze, zo, _, _) = coupled_microstrip(0.2332, 0.15, 0.2104, 0.0, 4.4);
        assert!((2.0 * zo - 108.888).abs() <= 0.01 && (ze - 79.319).abs() <= 0.01, "{ze} {zo}");
        assert!((2.0 * zo / 108.535 - 1.0).abs() <= 0.005, "openEMS agreed with the t = 0 twin to 0.3 %");
        assert_eq!(coupled_widths(1.1, 0.7, 0.0, 4.4), (1.1, 1.1));
    }

    #[test]
    fn jansens_widths() {
        let (u, g, th, er) = (0.2332 / 0.2104, 0.15 / 0.2104, 0.035 / 0.2104, 4.4);
        let (ue, uo) = coupled_widths(u, g, th, er);
        let (du, dt) = (hj_du(u, th, er), th / (g * er));
        assert!(((uo - ue) - dt).abs() < 1e-12);
        assert!(du / 2.0 < ue - u && ue - u < du);
        assert_eq!(((ue * 1e4).round() / 1e4, (uo * 1e4).round() / 1e4), (1.2421, 1.2951));
    }

    #[test]
    fn a_pair_pulled_apart_is_the_hammerstad_jensen_single_strip() {
        let (w, h, t, er) = (0.3244, 0.2104, 0.035, 4.4);
        let (ze, zo, _, _) = coupled_microstrip(w, 40.0 * h, h, t, er);
        let ur = w / h + hj_du(w / h, t / h, er);
        let single = hj_z01(ur) / hj_eeff(ur, er).sqrt();
        assert!((ze / single - 1.0).abs() < 0.001 && (zo / single - 1.0).abs() < 0.002);
        assert!((single - 53.858).abs() <= 0.01);
        assert!((microstrip(w, h, t, er).0 - 54.660).abs() <= 0.01, "KiCad 10.0.6's microstrip_Z0 reads 54.660");
    }

    #[test]
    fn the_mode_permittivities_carry_the_air_filled_widening() {
        let (_, _, eps_e, eps_o) = coupled_microstrip(0.2332, 0.15, 0.2104, 0.035, 4.4);
        assert_eq!(((eps_e * 1e4).round() / 1e4, (eps_o * 1e4).round() / 1e4), (3.3573, 2.5315));
        assert!((eps_e / 3.346 - 1.0).abs() <= 0.01 && (eps_o / 2.628 - 1.0).abs() <= 0.04);
    }

    #[test]
    fn the_coupling_coefficient_reads_low_and_by_how_much() {
        for (w, s, h, t, er, formula, oems) in [
            (0.2332, 0.15, 0.2104, 0.035, 4.4, 0.1902, 0.2163),
            (0.1722, 0.15, 0.2104, 0.035, 4.4, 0.2037, 0.2319),
            (0.09, 0.09, 0.0764, 0.035, 3.91, 0.1319, 0.1747),
            (0.15, 0.45, 0.2104, 0.035, 4.4, 0.0640, 0.0725),
            (0.15, 1.0, 0.2104, 0.035, 4.4, 0.0176, 0.0209),
        ] {
            let k = coupling_k(w, s, h, t, er);
            assert!((k - formula).abs() <= 0.0001, "{k}");
            assert!(k < oems && k / oems - 1.0 >= -0.25);
        }
    }

    #[test]
    fn the_grounded_cpw_with_copper_is_within_5_percent_of_openems() {
        for (w, s, h, t, er, formula, oems, oems_eeff) in [
            (1.0, 0.2, 1.53, 0.035, 4.6, 49.809, 50.382, 2.742),
            (0.3, 0.15, 0.2104, 0.035, 4.4, 50.575, 48.654, 2.794),
        ] {
            let (z, eeff) = cpwg(w, s, h, er, t);
            assert!((z - formula).abs() <= 0.01, "{z}");
            assert!((z / oems - 1.0).abs() <= 0.05);
            assert!((eeff / oems_eeff - 1.0).abs() <= 0.02);
        }
    }

    #[test]
    fn guptas_widening() {
        let d = gupta_cpw_delta(0.3, 0.035);
        assert!((d - 0.07909).abs() < 1e-5);
        assert_eq!(gupta_cpw_delta(0.3, 0.0), 0.0);
        assert!((cpwg(0.5, 0.3, 1.53, 4.6, 0.035).0 - 70.237).abs() <= 0.01);
    }

    /// stackup.py's microstrip_z0 on JLC's own 50 ohm rows: 0.3244 mm on 7628 reads 50.00 with z_bias_se 0.9147; 0.1176
    /// mm on 1080 reads 50.00 with 0.8968. And the coupled rows with z_bias_diff re-fitted (docs/impedance.md).
    #[test]
    fn jlcs_rows_read_back_through_the_calibration() {
        let se = |w: f64, h: f64, er: f64, bias: f64| (bias * microstrip(w, h, 0.035, er).0 * 100.0).round() / 100.0;
        assert_eq!(se(0.3244, 0.2104, 4.4, 0.9147), 50.0);
        assert_eq!(se(0.1176, 0.0764, 3.91, 0.8968), 50.0);
        let diff =
            |w: f64, s: f64, h: f64, er: f64, bias: f64| (bias * zdiff(w, s, h, 0.035, er) * 100.0).round() / 100.0;
        assert_eq!(diff(0.2332, 0.15, 0.2104, 4.4, 0.8836), 89.55);
        assert_eq!(diff(0.1722, 0.15, 0.2104, 4.4, 0.8836), 100.5);
        assert_eq!(diff(0.09, 0.09, 0.0764, 3.91, 0.8842), 92.26);
        assert_eq!(diff(0.09, 0.137, 0.0764, 3.91, 0.8842), 97.56);
    }

    /// stackup.py's width solve: the 2-layer 50 ohm CPWG at gap 0.2 is 0.9881 mm with the copper (C.10 #14).
    #[test]
    fn a_width_solve_finds_the_python_trees_widths() {
        let w = solve_width(|w| cpwg(w, 0.2, 1.53, 4.6, 0.035).0, 50.0, 0.01, 1.0).unwrap();
        assert!((w - 0.9881).abs() <= 0.0005, "{w}");
        // node's 90 ohm pair on 7628 at gap 0.15: 0.2303 mm (docs/impedance.md).
        let w = solve_width(|w| zdiff(w, 0.15, 0.2104, 0.035, 4.4), 90.0 / 0.8836, 0.01, 1.0).unwrap();
        assert!((w - 0.2303).abs() <= 0.0001, "{w}");
        assert_eq!(
            solve_width(|w| microstrip(w, 1.0, 0.035, 4.4).0, 500.0, 0.01, 1.0),
            None,
            "no width reaches 500 ohm"
        );
    }

    /// The Python tree's vectors 12 and 13 (test_stackup.py): Wadell reproduces the conformal map as t -> 0 (b = 1,
    /// er 4.6), and In1.Cu on 7628 reads 60.09 ohm at 0.2 mm, 50 ohm at 0.2968 mm.
    #[test]
    fn stripline_known_answers() {
        for (w, expected, exact) in [(0.2, 71.39, 71.40), (0.3, 60.31, 60.33), (0.5, 46.82, 46.86)] {
            let zs = stripline(w, 1.0, 1e-9, 4.6);
            assert!((zs - expected).abs() <= 0.05, "{w}: {zs}");
            let k = (PI * w / 2.0).tanh();
            let map = (30.0 * PI / 4.6f64.sqrt()) * elliptic_k((1.0 - k * k).sqrt()) / elliptic_k(k);
            assert!((map - exact).abs() <= 0.01 && (zs - map).abs() / map <= 0.001, "{w}: {zs} vs {map}");
        }
        assert!((stripline_asym(0.2, 0.2104, 1.065, 0.0152, 4.4, 4.6) - 60.09).abs() <= 0.02);
        let w = solve_width(|w| stripline_asym(w, 0.2104, 1.065, 0.0152, 4.4, 4.6), 50.0, 0.01, 1.0).unwrap();
        assert!((w - 0.2968).abs() <= 0.0005, "{w}");
        assert!((elliptic_k(0.5) - 1.685_750_354_812_596).abs() < 1e-9, "K(0.5), Abramowitz and Stegun 17.3");
    }
}
