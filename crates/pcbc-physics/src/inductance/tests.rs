//! The inner loop's inductance method against published values (`docs/inductance.md`), ported from the Python tree's
//! `tests/test_inductance.py`. Every reference is computed here from its cited source, never by the code under test.
//! Each test names the mutation it fails under (the same 32 the Python tree's `tools/mutate_inductance.py` applies,
//! where they have a Rust counterpart).

use super::*;

const MU0_2PI: f64 = 0.2;

fn err(got: f64, r: f64) -> f64 {
    (got - r) / r
}

fn approx(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-300)
}

/// Grover (1946) / Rosa (1908), a straight bar: 0.2 l [ln(2l/(w+t)) + 1/2 + 0.2235 (w+t)/l] nH, l in mm.
fn grover_bar(l: f64, w: f64, t: f64) -> f64 {
    MU0_2PI * l * ((2.0 * l / (w + t)).ln() + 0.5 + 0.2235 * (w + t) / l)
}

/// Grover / Rosa, equal parallel filaments, ends aligned.
fn grover_filaments(l: f64, d: f64) -> f64 {
    MU0_2PI * l * ((l / d + (1.0 + l * l / (d * d)).sqrt()).ln() - (1.0 + d * d / (l * l)).sqrt() + d / l)
}

/// Rosa (1908): the geometric mean distance of a square of side a from itself (0.44705 a).
fn rosa_gmd_square(a: f64) -> f64 {
    let b = a;
    let lg = 0.5 * (a * a + b * b).ln() - a * a / (12.0 * b * b) * (1.0 + b * b / (a * a)).ln()
        - b * b / (12.0 * a * a) * (1.0 + a * a / (b * b)).ln()
        + 2.0 * a / (3.0 * b) * (b / a).atan()
        + 2.0 * b / (3.0 * a) * (a / b).atan()
        - 25.0 / 12.0;
    lg.exp()
}

/// The mean distance between two points of a square of side a: a (2 + sqrt 2 + 5 ln(1 + sqrt 2)) / 15.
fn amd_square(a: f64) -> f64 {
    a * (2.0 + 2f64.sqrt() + 5.0 * (1.0 + 2f64.sqrt()).ln()) / 15.0
}

/// Rosa (1908): 0.2 l [ln(2l/R) - 1 + AMD/l] nH; `next_term` adds -<rho^2>/(4 l^2), <rho^2> = a^2/3.
fn rosa_bar_gmd(l: f64, a: f64, next_term: bool) -> f64 {
    let nxt = if next_term { -(a * a / 3.0) / (4.0 * l * l) } else { 0.0 };
    MU0_2PI * l * ((2.0 * l / rosa_gmd_square(a)).ln() - 1.0 + amd_square(a) / l + nxt)
}

fn bar(a: P3, b: P3, w: f64, t: f64) -> Conductor {
    Conductor::bar(a, b, w, t, "").unwrap()
}

fn tube(a: P3, b: P3, r: f64) -> Conductor {
    Conductor::tube(a, b, r, "").unwrap()
}

/// Grover's working formula 102.193 nH; Rosa's GMD/AMD form 102.1724; Hoer-Love exact on Rosa's to its omitted
/// O((a/l)^2) term, to 1e-10 with it. Mutation: `hl_f`'s atan term added instead of subtracted.
#[test]
fn bar_100x1x1_against_grover_and_rosa() {
    let got = bar_self(100.0, 1.0, 1.0).unwrap();
    assert_eq!((grover_bar(100.0, 1.0, 1.0) * 1000.0).round() / 1000.0, 102.193);
    assert!(err(got, rosa_bar_gmd(100.0, 1.0, false)).abs() < 2e-6, "{got}");
    assert!(err(got, rosa_bar_gmd(100.0, 1.0, true)).abs() < 1e-10, "{got}");
    let e = err(got, 102.193);
    assert!(-2.2e-4 < e && e < -1.8e-4, "{got}");
    assert_eq!((got * 1e4).round() / 1e4, 102.1722);
}

/// Published 19.2814 nH (Grover's working formula); exact 19.2839, +0.013 %. Mutation: `axis` signs + + - -.
#[test]
fn track_20x0_5x0_035() {
    let got = bar_self(20.0, 0.5, 0.035).unwrap();
    assert_eq!((grover_bar(20.0, 0.5, 0.035) * 1e4).round() / 1e4, 19.2814);
    let e = err(got, 19.2814);
    assert!(1.1e-4 < e && e < 1.5e-4, "{got}");
    assert_eq!((got * 1e4).round() / 1e4, 19.2839);
}

/// Grover's sum 2 L_a + 2 L_b - 2 M_a - 2 M_b: 254.878 nH; pcbc's four 1 x 1 mm bars: 254.830, -0.019 %.
/// Mutation: `loop_inductance` summing each mutual pair once instead of twice.
#[test]
fn rectangular_loop_100x50() {
    let r = 2.0 * grover_bar(100.0, 1.0, 1.0) + 2.0 * grover_bar(50.0, 1.0, 1.0)
        - 2.0 * grover_filaments(100.0, 50.0)
        - 2.0 * grover_filaments(50.0, 100.0);
    assert_eq!((r * 1000.0).round() / 1000.0, 254.878);
    let z = 0.5;
    let pts = [[0.0, 0.0, z], [100.0, 0.0, z], [100.0, 50.0, z], [0.0, 50.0, z]];
    let cs: Vec<Conductor> = (0..4).map(|i| bar(pts[i], pts[(i + 1) % 4], 1.0, 1.0)).collect();
    let got = loop_inductance(&cs, false).unwrap();
    let e = err(got.nh, r);
    assert!(-2.1e-4 < e && e < -1.7e-4, "{got:?}");
    assert_eq!((got.nh * 1000.0).round() / 1000.0, 254.830);
    assert!(got.images == 0.0 && got.partial.len() == 4);
    assert!(approx(fsum(got.rows.iter().copied()), got.nh, 1e-12) && approx(got.rows[0], got.rows[2], 1e-12));
}

/// Two 1 x 1 x 100 mm bars 50 mm apart: Grover 16.5120 nH, Hoer-Love 16.5122; antiparallel is the negative; a flat
/// track above another is offset along the thicknesses. Mutation: `mutual` handing the vertical offset to the widths.
#[test]
fn parallel_bars_mutual_against_grover_filaments() {
    let a = bar([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 1.0, 1.0);
    let b = bar([0.0, 50.0, 0.0], [100.0, 50.0, 0.0], 1.0, 1.0);
    let r = grover_filaments(100.0, 50.0);
    let got = mutual(&a, &b).unwrap();
    assert!((r * 1e4).round() / 1e4 == 16.5120 && 0.0 < err(got, r) && err(got, r) < 3e-5, "{got}");
    assert!(approx(mutual(&a, &bar([100.0, 50.0, 0.0], [0.0, 50.0, 0.0], 1.0, 1.0)).unwrap(), -got, 1e-12));
    let c = bar([0.0, 0.0, 30.0], [100.0, 0.0, 30.0], 1.0, 1.0);
    assert!(approx(mutual(&a, &c).unwrap(), grover_filaments(100.0, 30.0), 1e-4));
    let shifted = filament_parallel(0.0, 100.0, 40.0, 140.0, 50.0).unwrap();
    assert!(approx(mutual(&a, &bar([40.0, 50.0, 0.0], [140.0, 50.0, 0.0], 1.0, 1.0)).unwrap(), shifted, 1e-4));
    let flat = bar([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 1.0, 0.035);
    let above = bar([0.0, 0.0, 0.3], [10.0, 0.0, 0.3], 1.0, 0.035);
    let m = mutual(&flat, &above).unwrap();
    assert!(approx(m, parallel_bars(1.0, 0.035, 0.0, 10.0, 1.0, 0.035, 0.0, 10.0, 0.0, 0.3).unwrap(), 1e-12));
    assert!(m > 1.02 * parallel_bars(1.0, 0.035, 0.0, 10.0, 1.0, 0.035, 0.0, 10.0, 1.3, 0.0).unwrap());
}

/// Johnson and Graham's via, 0.063 in long, 0.016 in across: 1.2 nH (two digits), their formula 1.2023; the tube and
/// Goldfarb-Pucel differ by factors. Mutation: `via_johnson_graham` with ln(2h/d).
#[test]
fn johnson_graham_via_example() {
    let got = via_johnson_graham(0.063, 0.016);
    assert!(err(got, 1.2).abs() < 0.005 && (got * 1e4).round() / 1e4 == 1.2023);
    let (h, d) = (0.063 * 25.4, 0.016 * 25.4);
    let t = tube_self(h, d / 2.0).unwrap();
    let gp = via_goldfarb_pucel(h, d / 2.0);
    assert!(0.55 < t && t < 0.70 && 0.40 < gp && gp < 0.50, "{t} {gp}");
}

/// A round wire over a plane: the exact TEM (mu0/2pi) acosh(h/r); pcbc's long limit (mu0/2pi) ln(2h/r) is +0.084 %
/// at h/r = 10 and +1.6 % at 3. Mutation: `image` keeping the current's direction.
#[test]
fn round_wire_over_plane_against_the_exact_tem() {
    for (r, h, lo, hi) in [(0.1, 1.0, 7e-4, 1e-3), (0.1, 0.3, 0.015, 0.018)] {
        let x = 500.0 * h;
        let over = |l: f64| {
            let w = tube([0.0, 0.0, h], [l, 0.0, h], r);
            mutual(&w, &w).unwrap() + mutual(&w, &image(&w)).unwrap()
        };
        let per = (over(2.0 * x) - over(x)) / x;
        let e = err(per, MU0_2PI * (h / r).acosh());
        assert!(lo < e && e < hi, "{per}");
        assert!(approx(per, MU0_2PI * (2.0 * h / r).ln(), 1e-5));
    }
}

/// A long track over a plane against Hammerstad-Jensen's TEM microstrip in air (`impedance::microstrip`): pcbc is
/// 6-12 % higher, a uniform current against the crowded one. Mutation: `segment_over_plane` adding the image's mutual.
#[test]
fn track_over_plane_against_hammerstad_jensen() {
    for (w, t, h, lo, hi) in [
        (0.16, 0.035, 0.2104, 0.10, 0.115),
        (0.16, 0.035, 1.53, 0.055, 0.065),
        (0.5, 0.035, 0.2104, 0.11, 0.12),
        (3.0, 0.035, 0.2104, 0.08, 0.095),
    ] {
        let hc = h + t / 2.0;
        let x = 200.0 * h;
        let per = (segment_over_plane(2.0 * x, w, t, hc).unwrap() - segment_over_plane(x, w, t, hc).unwrap()) / x;
        let (z0, _) = crate::impedance::microstrip(w, h, t, 1.0);
        let e = err(per, z0 / 299.792458);
        assert!(lo < e && e < hi, "{w} {h}: {per} ({e})");
    }
}

/// d2/dx2 d2/dy2 d2/dz2 f = 1/r by central differences; f is even in each argument. Mutation: the polynomial's 1/60
/// written 1/30.
#[test]
fn hoer_love_f_has_the_right_sixth_derivative() {
    let e = 0.02;
    for (x, y, z) in [(0.7, 0.4, 1.1), (1.3, 0.2, 0.5)] {
        let mut acc = 0.0;
        for (i, ci) in [(-1.0, 1.0), (0.0, -2.0), (1.0, 1.0)] {
            for (j, cj) in [(-1.0, 1.0), (0.0, -2.0), (1.0, 1.0)] {
                for (k, ck) in [(-1.0, 1.0), (0.0, -2.0), (1.0, 1.0)] {
                    acc += ci * cj * ck * hl_f(x + i * e, y + j * e, z + k * e);
                }
            }
        }
        assert!(approx(acc / e.powi(6), 1.0 / (x * x + y * y + z * z).sqrt(), 5e-3));
    }
    assert_eq!(hl_f(-0.7, 0.4, -1.1), hl_f(0.7, 0.4, 1.1));
    // The double-double f is the same function.
    for (x, y, z) in [(0.7, 0.4, 1.1), (100.0, 0.1, 0.0152), (-3.0, 0.0, 2.0)] {
        assert!(approx(hl_f_dd(x, y, z).to_f64(), hl_f(x, y, z), 1e-9), "{x} {y} {z}");
    }
}

/// A 100 x 0.1 x 0.0152 mm inner-layer track loses 1e-4 in double precision (60-digit mpmath: 159.147031009263 nH);
/// the sum falls back to double-double and gets every digit; a short bar stays in floats. Mutation: `HL_FLOAT_TOL` =
/// 1e9 (never fall back).
#[test]
fn double_double_path_agrees_and_catches_cancellation() {
    let got = bar_self(100.0, 0.1, 0.0152).unwrap();
    assert!(approx(got, 159.147031009263, 1e-10), "{got}");
    let thin = Hl { a: 0.1, b: 0.0152, l1: 100.0, d: 0.1, c: 0.0152, l2: 100.0, e: 0.0, p: 0.0, l3: 0.0 };
    assert!(thin.float().is_none(), "the thin track's sum cancels in double precision");
    let short = Hl { a: 0.16, b: 0.035, l1: 3.0, d: 0.16, c: 0.035, l2: 3.0, e: 0.0, p: 0.0, l3: 0.0 };
    assert!(short.float().is_some());
}

/// Where double precision cancels and the bars are `APART` or more, Grover's filaments averaged over both sections
/// replace the exact sum: under 1e-8 from it. Mutation: the average's 1/16 written 1/8.
#[test]
fn bars_apart_are_averaged_to_the_exact_sum() {
    for case in [
        (0.16, 0.035, 0.0, 0.87, 0.16, 0.035, 0.89, 1.51, -0.02, -3.095),
        (0.16, 0.035, 0.0, 0.8271, 0.16, 0.035, 0.775, 1.725, -3.65, 0.0),
        (0.16, 0.035, 0.0, 0.714, 0.16, 0.035, -1.911, -1.0945, 2.4, -0.4558),
    ] {
        let (w1, t1, s10, s11, w2, t2, s20, s21, dx, dy) = case;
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
        assert!(h.float().is_none(), "the case is one the fallback serves");
        let got = parallel_bars(w1, t1, s10, s11, w2, t2, s20, s21, dx, dy).unwrap();
        assert!(approx(got, MU0_4PI * h.double_double().unwrap(), 1e-8), "{got}");
    }
}

fn quad_filaments(p0: P3, p1: P3, q0: P3, q1: P3, n: usize) -> f64 {
    let u = sub(p1, p0);
    let v = sub(q1, q0);
    let gl = gauss_legendre(n);
    let mut acc = 0.0;
    for &(x, wx) in &gl {
        let s = (x + 1.0) / 2.0;
        for &(y, wy) in &gl {
            let t = (y + 1.0) / 2.0;
            let d = norm(sub(add_scaled(p0, u, s), add_scaled(q0, v, t)));
            acc += wx * wy / 4.0 / d;
        }
    }
    0.1 * dot(u, v) * acc
}

/// Campbell's closed form (and Grover's parallel one) against Neumann's integral by quadrature, to 1e-9.
/// Mutation: `campbell_phi` without its atan term.
#[test]
fn campbell_against_quadrature() {
    for (p0, p1, q0, q1) in [
        ([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.5, 0.3, 0.4], [3.5, 1.3, 0.4]),
        ([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.5, 0.3, 0.0], [3.5, 1.3, 0.0]),
        ([0.3, -1.2, 0.5], [1.9, 0.4, -0.7], [-1.0, 1.5, 1.2], [0.2, 2.6, -0.3]),
        ([0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [5.0, 0.5, 0.2], [1.0, 0.5, 0.2]),
    ] {
        let got = filament_mutual(p0, p1, q0, q1).unwrap();
        let r = quad_filaments(p0, p1, q0, q1, 48);
        assert!((got - r).abs() <= 1e-9 * r.abs() + 1e-12, "{got} {r}");
    }
}

/// A via and a track: dl . dl' = 0 (structural: the zero needs no mutation to pin it).
#[test]
fn perpendicular_conductors_do_not_couple() {
    let via = tube([1.0, 0.0, 0.0], [1.0, 0.0, 1.5], 0.16);
    let trk = bar([0.0, 0.0, 1.5], [3.0, 0.0, 1.5], 0.16, 0.035);
    assert_eq!(mutual(&via, &trk).unwrap(), 0.0);
    assert_eq!(filament_mutual([0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 2.0]).unwrap(), 0.0);
}

/// A thin tube's long limit (Rosa's form, to O((r/l)^4)) and additivity; two radii against plain Gauss-Legendre.
/// Mutations: ln max(r1, r2) written ln min; the ring's rho without its cosine.
#[test]
fn tube_long_limit_and_additivity() {
    let (l, r) = (20.0f64, 0.2f64);
    let rf = MU0_2PI * (l * (2.0 * l / r).ln() - l + 4.0 * r / std::f64::consts::PI - r * r / (2.0 * l));
    assert!(approx(tube_self(l, r).unwrap(), rf, 1e-7));
    for h in [0.2, 1.53] {
        let two = 2.0 * tube_self(h, 0.16).unwrap() + 2.0 * tube_coaxial(0.0, h, h, 2.0 * h, 0.16, 0.16).unwrap();
        assert!(approx(tube_self(2.0 * h, 0.16).unwrap(), two, 1e-12));
    }
    let (r1, r2, l) = (0.1, 0.3, 5.0);
    let zs = [(l, 1.0), (0.0, -1.0), (0.0, -1.0), (-l, 1.0)];
    let mut rf = 0.0;
    for (x, wt) in gauss_legendre(64) {
        let phi = std::f64::consts::FRAC_PI_2 * (x + 1.0);
        let rho = (r1 * r1 + r2 * r2 - 2.0 * r1 * r2 * phi.cos()).sqrt();
        rf += wt / 2.0 * zs.iter().map(|&(z, sg)| sg * (z * (z / rho).asinh() - (z * z + rho * rho).sqrt())).sum::<f64>();
    }
    assert!(approx(tube_coaxial(0.0, l, 0.0, l, r1, r2).unwrap(), 0.1 * rf, 1e-12));
}

/// The barrel's copper is outside KiCad's drill: radius drill/2 + plating/2. Mutation: `via_partial` at drill/2.
#[test]
fn via_partial_uses_the_mid_wall_radius() {
    let v = via_partial(1.53, 0.3, 0.018).unwrap();
    assert!(approx(v, tube_self(1.53, 0.159).unwrap(), 1e-12) && v < tube_self(1.53, 0.15).unwrap());
}

/// A via standing on the plane: self + mutual with its image = half the doubled tube. Mutation: `image` reversing the
/// vertical current too.
#[test]
fn a_via_over_its_plane_is_half_the_doubled_tube() {
    let v = tube([0.0, 0.0, 1.5475], [0.0, 0.0, 0.0], 0.159);
    let got = mutual(&v, &v).unwrap() + mutual(&v, &image(&v)).unwrap();
    assert!(approx(got, tube_self(2.0 * 1.5475, 0.159).unwrap() / 2.0, 1e-12));
}

/// Two 0.4 mm legs of 0.5 mm at 135 degrees: the centrelines overstate the corner by 12 %; widths averaged, within
/// 1.1 % of 40 points per width. Mutation: `WIDTH_RESOLVE` = 0.
#[test]
fn corner_of_a_45_degree_bend_is_width_resolved() {
    let (w, leg, z) = (0.4, 0.5, 1.0);
    let s2 = 2f64.sqrt();
    let (a, b, c) = ([0.0, 0.0, z], [leg, 0.0, z], [leg + leg / s2, leg / s2, z]);
    let fils = |p: P3, q: P3, n: usize| -> Vec<((P3, P3), f64)> {
        let d = norm(sub(q, p));
        let u = [(q[0] - p[0]) / d, (q[1] - p[1]) / d];
        let (nx, ny) = (-u[1], u[0]);
        gauss_legendre(n)
            .into_iter()
            .map(|(x, wt)| {
                let o = x * w / 2.0;
                (([p[0] + nx * o, p[1] + ny * o, z], [q[0] + nx * o, q[1] + ny * o, z]), wt / 2.0)
            })
            .collect()
    };
    let mut rf = 0.0;
    for (fa, wa) in fils(a, b, 40) {
        for (fb, wb) in fils(b, c, 40) {
            rf += wa * wb * filament_mutual(fa.0, fa.1, fb.0, fb.1).unwrap();
        }
    }
    let got = mutual(&bar(a, b, w, 0.035), &bar(b, c, w, 0.035)).unwrap();
    let centre = filament_mutual(a, b, b, c).unwrap();
    assert!(err(got, rf).abs() < 0.012 && err(centre, rf) > 0.11, "{got} {centre} {rf}");
}

/// No number for an open chain, a conductor under the plane, or a chain broken off the plane. Mutation:
/// `loop_inductance`'s closure check removed.
#[test]
fn a_loop_that_does_not_close_is_a_fact() {
    let z = 0.5;
    let e = loop_inductance(&[bar([0.0, 0.0, z], [10.0, 0.0, z], 0.2, 0.035), bar([10.0, 0.0, z], [10.0, 5.0, z], 0.2, 0.035)], false)
        .unwrap_err();
    assert!(e.0.contains("does not close"), "{e}");
    let e = loop_inductance(&[tube([0.0, 0.0, 0.0], [0.0, 0.0, -0.2], 0.15), tube([0.0, 0.0, -0.2], [0.0, 0.0, 0.0], 0.15)], true)
        .unwrap_err();
    assert!(e.0.contains("below the plane"), "{e}");
    let e = loop_inductance(&[bar([0.0, 0.0, z], [10.0, 0.0, z], 0.2, 0.035), bar([10.0, 1.0, z], [0.0, 1.0, z], 0.2, 0.035)], true)
        .unwrap_err();
    assert!(e.0.contains("break only on it"), "{e}");
}

/// A 10 mm track at h with a via to the plane at each end, summed independently from the primitives. Mutations:
/// `loop_inductance` leaving out the image terms; counting each cross image pair once.
#[test]
fn a_trace_and_two_vias_over_a_plane() {
    let (h, w, t, r) = (0.2279, 0.2, 0.035, 0.11);
    let via1 = tube([0.0, 0.0, 0.0], [0.0, 0.0, h], r);
    let trk = bar([0.0, 0.0, h], [10.0, 0.0, h], w, t);
    let via2 = tube([10.0, 0.0, h], [10.0, 0.0, 0.0], r);
    let got = loop_inductance(&[via1.clone(), trk, via2.clone()], true).unwrap();
    let vias = tube_self(2.0 * h, r).unwrap() / 2.0 * 2.0;
    let pair = 2.0 * (mutual(&via1, &via2).unwrap() + mutual(&via1, &image(&via2)).unwrap());
    assert!(approx(got.nh, segment_over_plane(10.0, w, t, h).unwrap() + vias + pair, 1e-12));
    assert!(approx(fsum(got.rows.iter().copied()), got.nh, 1e-12));
    assert!(approx(mutual(&via1, &image(&via2)).unwrap(), mutual(&via2, &image(&via1)).unwrap(), 1e-12));
    assert!(got.nh < 0.5 * bar_self(10.0, w, t).unwrap());
}

/// Between two perfect planes a via pair is a two-wire line: 0.2 d ln(s^2/(r1 r2)), against pcbc's own tubes' long
/// limit. Mutation: `cavity_pair` with ln(s/(r1 r2)).
#[test]
fn a_via_pair_across_a_plate_pair_is_a_two_wire_line() {
    let (s, r1, r2, d) = (1.6, 0.109, 0.15, 1.065);
    let x = 400.0;
    let pair = |l: f64| {
        tube_self(l, r1).unwrap() + tube_self(l, r2).unwrap() - 2.0 * filament_parallel(0.0, l, 0.0, l, s).unwrap()
    };
    let per = (pair(2.0 * x) - pair(x)) / x;
    let got = cavity_pair(s, r1, r2, d).unwrap();
    assert!(approx(got, d * per, 1e-5));
    assert!(approx(got, 0.2 * d * (s * s / (r1 * r2)).ln(), 1e-12));
    assert!(cavity_pair(0.2, 0.109, 0.109, d).unwrap_err().0.contains("overlap"));
}
