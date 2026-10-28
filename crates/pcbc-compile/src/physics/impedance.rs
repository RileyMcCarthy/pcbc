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

use std::f64::consts::{E, PI};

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

    #[test]
    fn the_pair_outside_the_formulas_range_is_still_stated() {
        let z = zdiff(0.127, 0.127, 1.53, 0.035, 4.6);
        assert!((z - 119.250).abs() <= 0.01 && (z / 125.169 - 1.0).abs() <= 0.05, "{z}");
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
