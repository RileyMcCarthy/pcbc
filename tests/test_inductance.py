"""The inner loop's inductance method (`pcbc.inductance`, `docs/direction.md` §0.4c), against published values.

Every reference is computed here from its cited source, never by the code under test. Each test names the mutation
of `src/pcbc/inductance.py` it fails under; `tools/mutate_inductance.py` applies every one and checks it is caught.

The known-answer table:

| case | published | pcbc | error |
|---|---|---|---|
| bar 100 x 1 x 1 mm (Grover's working formula, Rosa 1908 / Grover 1946) | 102.193 nH | 102.1722 nH | -0.020 % |
| same bar, Rosa's GMD/AMD form (Rosa 1908) | 102.1724 nH | 102.1722 nH | -1.6e-6 (the form's omitted (a/l)^2 term; 1e-10 with it) |
| track 20 x 0.5 x 0.035 mm (Grover's working formula) | 19.2814 nH | 19.2839 nH | +0.013 % |
| loop 100 x 50 mm of 1 x 1 mm bar (Grover's sum of Rosa's bar and filament forms) | 254.878 nH | 254.8301 nH | -0.019 % |
| two 1 x 1 x 100 mm bars 50 mm apart, Grover's parallel filaments | 16.5120 nH | 16.5122 nH | +0.001 % |
| Johnson & Graham's via, 0.063 in long, 0.016 in across | 1.2 nH | 1.2023 nH | +0.19 % (published to 2 digits) |
| round wire over a plane, h/r = 10, exact TEM (mu0/2pi) acosh(h/r) | 0.598645 nH/mm | 0.599146 nH/mm | +0.084 % |
| track over a plane, Hammerstad-Jensen TEM microstrip in air | 0.4255 / 0.8038 nH/mm | 0.4712 / 0.8525 nH/mm | +10.7 % / +6.0 % |

(FastHenry, before it was removed under §0.4c, gave 102.172, 19.2838 and 254.831 nH for the first three geometries:
`docs/tools-kat.md` on the tools-kat branch.) The last two rows are a physics difference, not an error of the formulas:
pcbc's conductors carry a uniform current, and the TEM answer has it crowded to the edges and the plane-facing side;
the uniform value is the larger, which makes pcbc's number an upper bound.
"""

from __future__ import annotations

import math

import pytest

from pcbc import inductance as ind
from pcbc.inductance import Bar, OutOfRange, image, loop_inductance, mutual
from pcbc.stackup import microstrip

MU0_2PI = 0.2  # nH/mm


def _err(got: float, ref: float) -> float:
    return (got - ref) / ref


# --------------------------------------------------------------------------------------------- published references


def grover_bar(l: float, w: float, t: float) -> float:
    """Grover (1946) / Rosa (1908), straight bar of rectangular section: L = 0.002 l [ln(2l/(B+C)) + 1/2 +
    0.2235 (B+C)/l] uH with l in cm, i.e. 0.2 l [...] nH with l in mm."""
    return MU0_2PI * l * (math.log(2 * l / (w + t)) + 0.5 + 0.2235 * (w + t) / l)


def grover_filaments(l: float, d: float) -> float:
    """Grover (1946) / Rosa (1908), equal parallel filaments, ends aligned: M = 0.2 l [ln(l/d + sqrt(1 + l^2/d^2)) -
    sqrt(1 + d^2/l^2) + d/l] nH."""
    return MU0_2PI * l * (math.log(l / d + math.sqrt(1 + l * l / (d * d))) - math.sqrt(1 + d * d / (l * l)) + d / l)


def rosa_gmd_square(a: float) -> float:
    """Rosa (1908) / Grover (1946): the geometric mean distance of a rectangle a x b from itself,
    ln g = 1/2 ln(a^2 + b^2) - (a^2/12b^2) ln(1 + b^2/a^2) - (b^2/12a^2) ln(1 + a^2/b^2) + (2a/3b) atan(b/a)
    + (2b/3a) atan(a/b) - 25/12; for a square, 0.44705 a."""
    b = a
    lg = (0.5 * math.log(a * a + b * b) - a * a / (12 * b * b) * math.log(1 + b * b / (a * a)) - b * b / (12 * a * a) * math.log(1 + a * a / (b * b))
          + 2 * a / (3 * b) * math.atan(b / a) + 2 * b / (3 * a) * math.atan(a / b) - 25.0 / 12.0)
    return math.exp(lg)


def amd_square(a: float) -> float:
    """The arithmetic mean distance between two points of a square of side a (the mean of a random chord):
    a (2 + sqrt(2) + 5 ln(1 + sqrt(2))) / 15 = 0.521405 a."""
    return a * (2 + math.sqrt(2) + 5 * math.log(1 + math.sqrt(2))) / 15


def rosa_bar_gmd(l: float, a: float, next_term: bool = False) -> float:
    """Rosa (1908): L = 0.2 l [ln(2l/R) - 1 + AMD/l] nH for a long straight conductor of GMD R (square a x a), to
    O((a/l)^2) - the form whose approximation is Grover's working formula. `next_term` adds the O((a/l)^2) term of the
    same expansion of Neumann's integral, -<rho^2>/(4 l^2), <rho^2> = a^2/3 for a square."""
    nxt = -(a * a / 3) / (4 * l * l) if next_term else 0.0
    return MU0_2PI * l * (math.log(2 * l / rosa_gmd_square(a)) - 1 + amd_square(a) / l + nxt)


# --------------------------------------------------------------------------------------------- known answers


def test_bar_100x1x1_against_grover_and_rosa():
    """Grover's working formula is published as 102.193 nH; Rosa's GMD/AMD form, of which it is an approximation,
    gives 102.1724; Hoer and Love (exact) sit on Rosa's to its omitted O((a/l)^2) term (1.6e-6), to 1e-10 with it, and
    0.020 % under Grover's. Mutation: `_hl_f`'s atan term added instead of subtracted (`s += x * y * z * ...`)."""
    got = ind.bar_self(100.0, 1.0, 1.0)
    assert round(grover_bar(100.0, 1.0, 1.0), 3) == 102.193
    assert abs(_err(got, rosa_bar_gmd(100.0, 1.0))) < 2e-6, got
    assert abs(_err(got, rosa_bar_gmd(100.0, 1.0, next_term=True))) < 1e-10, got
    assert -2.2e-4 < _err(got, 102.193) < -1.8e-4, got
    assert round(got, 4) == 102.1722


def test_track_20x0_5x0_035():
    """Published 19.2814 nH (Grover's working formula); exact 19.2839, +0.013 %.
    Mutation: `_axis` signs + + - - instead of + - + -."""
    got = ind.bar_self(20.0, 0.5, 0.035)
    assert round(grover_bar(20.0, 0.5, 0.035), 4) == 19.2814
    assert 1.1e-4 < _err(got, 19.2814) < 1.5e-4, got
    assert round(got, 4) == 19.2839


def test_rectangular_loop_100x50():
    """Grover's sum, 2 L_a + 2 L_b - 2 M_a - 2 M_b with Rosa's bar and filament forms: 254.878 nH; pcbc's loop of four
    1 x 1 mm bars, every pair summed: 254.830, -0.019 % (FastHenry gave 254.831).
    Mutation: `loop_inductance` summing each mutual pair once instead of twice."""
    ref = 2 * grover_bar(100, 1, 1) + 2 * grover_bar(50, 1, 1) - 2 * grover_filaments(100, 50) - 2 * grover_filaments(50, 100)
    assert round(ref, 3) == 254.878
    z = 0.5
    pts = [(0, 0, z), (100, 0, z), (100, 50, z), (0, 50, z)]
    got = loop_inductance([Bar(pts[i], pts[(i + 1) % 4], 1.0, 1.0) for i in range(4)])
    assert -2.1e-4 < _err(got.nh, ref) < -1.7e-4, got
    assert round(got.nh, 3) == 254.830
    assert got.images == 0.0 and len(got.partial) == 4
    assert math.fsum(got.rows) == pytest.approx(got.nh, rel=1e-12) and got.rows[0] == pytest.approx(got.rows[2], rel=1e-12)


def test_parallel_bars_mutual_against_grover_filaments():
    """Two 1 x 1 x 100 mm bars 50 mm apart: Grover's filaments 16.5120 nH; Hoer-Love 16.5122 (the sections' GMD is
    the centre distance to 1e-5 here). Antiparallel is the negative; shifted along the axis it is Grover's
    unequal-filament form; a flat track 0.3 mm above another is Hoer-Love with the offset along the thicknesses, not
    the widths. Mutation: `mutual` handing the vertical offset to the widths (`_dot(lat, up), _dot(lat, across)`)."""
    a = Bar((0, 0, 0), (100, 0, 0), 1.0, 1.0)
    b = Bar((0, 50, 0), (100, 50, 0), 1.0, 1.0)
    ref = grover_filaments(100.0, 50.0)
    got = mutual(a, b)
    assert round(ref, 4) == 16.5120 and 0 < _err(got, ref) < 3e-5, got
    assert mutual(a, Bar((100, 50, 0), (0, 50, 0), 1.0, 1.0)) == pytest.approx(-got, rel=1e-12)
    c = Bar((0, 0, 30), (100, 0, 30), 1.0, 1.0)  # 30 mm above: dy, not dx
    assert mutual(a, c) == pytest.approx(grover_filaments(100.0, 30.0), rel=1e-4)
    shifted = ind.filament_parallel(0, 100, 40, 140, 50.0)
    assert mutual(a, Bar((40, 50, 0), (140, 50, 0), 1.0, 1.0)) == pytest.approx(shifted, rel=1e-4)
    flat, above = Bar((0, 0, 0), (10, 0, 0), 1.0, 0.035), Bar((0, 0, 0.3), (10, 0, 0.3), 1.0, 0.035)
    assert mutual(flat, above) == pytest.approx(ind.parallel_bars(1.0, 0.035, 0, 10, 1.0, 0.035, 0, 10, 0.0, 0.3), rel=1e-12)
    assert mutual(flat, above) > 1.02 * ind.parallel_bars(1.0, 0.035, 0, 10, 1.0, 0.035, 0, 10, 1.3, 0.0)


def test_johnson_graham_via_example():
    """Johnson and Graham (1993) ch. 7: a via 0.063 in long and 0.016 in across is 1.2 nH (two digits); their formula
    gives 1.2023 (+0.19 %). The same via's partial inductance (tube, mid-wall) and Goldfarb-Pucel's number differ by
    factors (0.61 and 0.46 nH): a via has no inductance of its own outside a loop.
    Mutation: `via_johnson_graham` with ln(2h/d)."""
    got = ind.via_johnson_graham(0.063, 0.016)
    assert abs(_err(got, 1.2)) < 0.005 and round(got, 4) == 1.2023
    h, d = 0.063 * 25.4, 0.016 * 25.4
    tube = ind.tube_self(h, d / 2)
    gp = ind.via_goldfarb_pucel(h, d / 2)
    assert 0.55 < tube < 0.70 and 0.40 < gp < 0.50, (tube, gp)


def test_round_wire_over_plane_against_the_exact_tem():
    """A round wire (thin tube) r over a perfect plane at height h: L' = (mu0/2pi) acosh(h/r) exactly (TEM; Paul,
    Inductance: Loop and Partial, 2010). pcbc's long-wire limit (image method, uniform current) is (mu0/2pi) ln(2h/r):
    +0.084 % at h/r = 10, +1.6 % at h/r = 3 - the proximity effect a uniform current leaves out.
    Mutation: `image` keeping the current's direction (a -> b mirrored, not reversed)."""
    for r, h, lo, hi in ((0.1, 1.0, 7e-4, 1e-3), (0.1, 0.3, 0.015, 0.018)):
        X = 500 * h

        def over(l):
            w = Bar((0, 0, h), (l, 0, h), r, kind="tube")
            return mutual(w, w) + mutual(w, image(w))

        per = (over(2 * X) - over(X)) / X
        assert lo < _err(per, MU0_2PI * math.acosh(h / r)) < hi, per
        assert per == pytest.approx(MU0_2PI * math.log(2 * h / r), rel=1e-5)  # the length's 1/X^2 left over


@pytest.mark.parametrize(
    "w, t, h, lo, hi",
    [(0.16, 0.035, 0.2104, 0.10, 0.115), (0.16, 0.035, 1.53, 0.055, 0.065), (0.5, 0.035, 0.2104, 0.11, 0.12), (3.0, 0.035, 0.2104, 0.08, 0.095)],
)
def test_track_over_plane_against_hammerstad_jensen(w, t, h, lo, hi):
    """A long track over a plane against the TEM inductance of Hammerstad and Jensen's microstrip in air (pcbc's
    `stackup.microstrip`, itself pinned to the paper by tools-kat): L' = Z0/c. pcbc is 6-12 % higher: a uniform current
    against the TEM's crowded one, the upper bound the measurement relies on.
    Mutation: `segment_over_plane` adding the image's mutual instead of subtracting (`image` not reversing)."""
    hc = h + t / 2
    X = 200 * h
    per = (ind.segment_over_plane(2 * X, w, t, hc) - ind.segment_over_plane(X, w, t, hc)) / X
    z0, _ = microstrip(w, h, t, 1.0)
    assert lo < _err(per, z0 / 299.792458) < hi, per


# --------------------------------------------------------------------------------------------- the formulas themselves


def test_hoer_love_f_has_the_right_sixth_derivative():
    """d2/dx2 d2/dy2 d2/dz2 f = 1/r, by central differences of step 0.02 (truncation ~1e-3). The 64-corner sum over
    a box of side 2e is the same difference, so a wrong f cannot hide behind a right sum.
    Mutation: the polynomial term's 1/60 written 1/30."""
    e = 0.02
    for x, y, z in ((0.7, 0.4, 1.1), (1.3, 0.2, 0.5)):
        acc = 0.0
        for i, ci in ((-1, 1), (0, -2), (1, 1)):
            for j, cj in ((-1, 1), (0, -2), (1, 1)):
                for k, ck in ((-1, 1), (0, -2), (1, 1)):
                    acc += ci * cj * ck * ind._hl_f(x + i * e, y + j * e, z + k * e)
        assert acc / e**6 == pytest.approx(1 / math.sqrt(x * x + y * y + z * z), rel=5e-3)
    assert ind._hl_f(-0.7, 0.4, -1.1) == ind._hl_f(0.7, 0.4, 1.1)  # even in each argument (`_axis` folds on it)


def test_decimal_path_agrees_and_catches_cancellation():
    """A 100 x 0.1 x 0.0152 mm inner-layer track loses 1e-4 in double precision (measured against 60-digit mpmath:
    159.147031009 nH); the sum falls back to `decimal` and gets every digit. A short bar stays in floats.
    Mutation: `HL_FLOAT_TOL` = 1e9 (never fall back)."""
    ind._hl_float.cache_clear()
    ind._hl_decimal.cache_clear()
    got = ind.bar_self(100.0, 0.1, 0.0152)
    assert got == pytest.approx(159.147031009263, rel=1e-10)
    assert ind._hl_sum(0.1, 0.0152, 100.0, 0.1, 0.0152, 100.0, 0.0, 0.0, 0.0)[1] is True
    assert ind._hl_sum(0.16, 0.035, 3.0, 0.16, 0.035, 3.0, 0.0, 0.0, 0.0)[1] is False


@pytest.mark.parametrize(
    "case",
    [
        (0.16, 0.035, 0.0, 0.87, 0.16, 0.035, 0.89, 1.51, -0.02, -3.095),  # c3_usb: a track and another's image
        (0.16, 0.035, 0.0, 0.8271, 0.16, 0.035, 0.775, 1.725, -3.65, 0.0),  # c3_usb: two tracks 3.65 mm apart
        (0.16, 0.035, 0.0, 0.714, 0.16, 0.035, -1.911, -1.0945, 2.4, -0.4558),  # node: a track and an image
    ],
)
def test_bars_apart_are_averaged_to_the_exact_sum(case):
    """Where double precision cancels and the bars are `APART` (3) half-sections apart or more, Grover's filaments
    averaged over both sections replace the 45-digit sum: under 1e-8 from it. Mutation: the average's 1/16 written
    1/8."""
    w1, t1, s10, s11, w2, t2, s20, s21, dx, dy = case
    args = (w1, t1, s11 - s10, w2, t2, s21 - s20, dx - w2 / 2 + w1 / 2, dy - t2 / 2 + t1 / 2, s20 - s10)
    assert ind._hl_float(*args) is None  # the case is one the fallback serves
    assert ind.parallel_bars(*case) == pytest.approx(0.1 * ind._hl_decimal(*args), rel=1e-8)


def _gl(n):
    return ind._gauss_legendre(n)


def _quad_filaments(p0, p1, q0, q1, n=48):
    """Neumann's double integral for two filaments by n x n Gauss-Legendre (smooth: the filaments do not touch)."""
    u = [p1[i] - p0[i] for i in range(3)]
    v = [q1[i] - q0[i] for i in range(3)]
    dot = sum(u[i] * v[i] for i in range(3))
    acc = 0.0
    for x, wx in _gl(n):
        s = (x + 1) / 2
        for y, wy in _gl(n):
            t = (y + 1) / 2
            d = math.sqrt(sum((p0[i] + s * u[i] - q0[i] - t * v[i]) ** 2 for i in range(3)))
            acc += wx * wy / 4 / d
    return 0.1 * dot * acc


@pytest.mark.parametrize(
    "p0, p1, q0, q1",
    [
        ((0, 0, 0), (2, 0, 0), (2.5, 0.3, 0.4), (3.5, 1.3, 0.4)),  # 45 degrees, another layer
        ((0, 0, 0), (2, 0, 0), (2.5, 0.3, 0), (3.5, 1.3, 0)),  # 45 degrees, one layer
        ((0.3, -1.2, 0.5), (1.9, 0.4, -0.7), (-1.0, 1.5, 1.2), (0.2, 2.6, -0.3)),  # skew
        ((0, 0, 0), (3, 0, 0), (5, 0.5, 0.2), (1, 0.5, 0.2)),  # antiparallel
    ],
)
def test_campbell_against_quadrature(p0, p1, q0, q1):
    """Campbell's closed form (and Grover's parallel one) against the Neumann integral by quadrature, to 1e-9.
    Mutation: `_campbell_phi` without its atan term."""
    assert ind.filament_mutual(p0, p1, q0, q1) == pytest.approx(_quad_filaments(p0, p1, q0, q1), rel=1e-9, abs=1e-12)


def test_perpendicular_conductors_do_not_couple():
    """A via and a track: dl . dl' = 0. No mutation pins it: the zero is structural (every formula carries the cos e
    factor), so removing either early return still gives 0; the test states the rule."""
    via = Bar((1, 0, 0), (1, 0, 1.5), 0.16, kind="tube")
    trk = Bar((0, 0, 1.5), (3, 0, 1.5), 0.16, 0.035)
    assert mutual(via, trk) == 0.0 and ind.filament_mutual((0, 0, 0), (3, 0, 0), (1, 0, 0), (1, 0, 2)) == 0.0


def test_tube_long_limit_and_additivity():
    """A thin tube: the long limit 0.2 [l ln(2l/r) - l + 4r/pi - r^2/(2l)] (Rosa's form, the circle's GMD r, mean chord
    4r/pi, mean square chord 2r^2) to O((r/l)^4); and additivity, L(2l) = 2 L(l) + 2 M(end to end), which pins the
    coaxial mutual. Mutation: the log part's ln max(r1, r2) written ln min(r1, r2) and the ring's rho without its
    cosine (both pinned: the second fails the long limit)."""
    l, r = 20.0, 0.2
    ref = MU0_2PI * (l * math.log(2 * l / r) - l + 4 * r / math.pi - r * r / (2 * l))
    assert ind.tube_self(l, r) == pytest.approx(ref, rel=1e-7)
    for h in (0.2, 1.53):
        assert ind.tube_self(2 * h, 0.16) == pytest.approx(2 * ind.tube_self(h, 0.16) + 2 * ind.tube_coaxial(0, h, h, 2 * h, 0.16, 0.16), rel=1e-12)
    # two radii: the rings never meet (rho >= 0.2), so the unsplit integrand is smooth and plain Gauss-Legendre is the
    # reference; the split must reproduce it (ln max(r1, r2), not ln min)
    r1, r2, l = 0.1, 0.3, 5.0
    zs = ((l, 1.0), (0.0, -1.0), (0.0, -1.0), (-l, 1.0))
    ref = 0.0
    for x, wt in _gl(64):
        phi = math.pi / 2 * (x + 1)
        rho = math.sqrt(r1 * r1 + r2 * r2 - 2 * r1 * r2 * math.cos(phi))
        ref += wt / 2 * sum(sg * (z * math.asinh(z / rho) - math.sqrt(z * z + rho * rho)) for z, sg in zs)
    assert ind.tube_coaxial(0, l, 0, l, r1, r2) == pytest.approx(0.1 * ref, rel=1e-12)


def test_via_partial_uses_the_mid_wall_radius():
    """KiCad's drill is the finished hole; the barrel's copper is outside it: radius drill/2 + plating/2.
    Mutation: `via_partial` at drill/2."""
    assert ind.via_partial(1.53, 0.3, 0.018) == pytest.approx(ind.tube_self(1.53, 0.159), rel=1e-12)
    assert ind.via_partial(1.53, 0.3, 0.018) < ind.tube_self(1.53, 0.15)


def test_a_via_over_its_plane_is_half_the_doubled_tube():
    """The image of a via standing on the plane is its continuation (vertical current kept): self + mutual with the
    image = half the tube of twice the length. Mutation: `image` reversing the vertical current too."""
    v = Bar((0, 0, 1.5475), (0, 0, 0.0), 0.159, kind="tube")
    assert mutual(v, v) + mutual(v, image(v)) == pytest.approx(ind.tube_self(2 * 1.5475, 0.159) / 2, rel=1e-12)


def test_corner_of_a_45_degree_bend_is_width_resolved():
    """Two 0.4 mm legs of 0.5 mm meeting at 135 degrees: the centreline filaments overstate the corner's mutual by
    12 %; `mutual` averages the widths (3-point Gauss) to within 1.1 % of 40 points per width.
    Mutation: `WIDTH_RESOLVE` = 0 (centrelines always)."""
    w, leg, z = 0.4, 0.5, 1.0
    a, b, c = (0, 0, z), (leg, 0, z), (leg + leg / math.sqrt(2), leg / math.sqrt(2), z)

    def fils(p, q, n):
        u = ((q[0] - p[0]) / math.dist(p, q), (q[1] - p[1]) / math.dist(p, q))
        nx, ny = -u[1], u[0]
        return [(((p[0] + nx * x * w / 2, p[1] + ny * x * w / 2, z), (q[0] + nx * x * w / 2, q[1] + ny * x * w / 2, z)), wt / 2) for x, wt in _gl(n)]

    ref = sum(wa * wb * ind.filament_mutual(*fa, *fb) for fa, wa in fils(a, b, 40) for fb, wb in fils(b, c, 40))
    got = mutual(Bar(a, b, w, 0.035), Bar(b, c, w, 0.035))
    centre = ind.filament_mutual(a, b, b, c)
    assert abs(_err(got, ref)) < 0.012 and _err(centre, ref) > 0.11, (got, centre, ref)


# --------------------------------------------------------------------------------------------- loops and their limits


def test_a_loop_that_does_not_close_is_a_fact():
    """No number for an open chain, nor for a conductor under the plane, nor for a chain broken off the plane.
    Mutation: `loop_inductance`'s closure check removed."""
    z = 0.5
    with pytest.raises(OutOfRange, match="does not close"):
        loop_inductance([Bar((0, 0, z), (10, 0, z), 0.2, 0.035), Bar((10, 0, z), (10, 5, z), 0.2, 0.035)])
    with pytest.raises(OutOfRange, match="below the plane"):
        loop_inductance([Bar((0, 0, 0), (0, 0, -0.2), 0.15, kind="tube"), Bar((0, 0, -0.2), (0, 0, 0), 0.15, kind="tube")], plane=True)
    with pytest.raises(OutOfRange, match="break only on it"):
        loop_inductance([Bar((0, 0, z), (10, 0, z), 0.2, 0.035), Bar((10, 1, z), (0, 1, z), 0.2, 0.035)], plane=True)


def test_a_trace_and_two_vias_over_a_plane():
    """A 10 mm track at h with a via to the plane at each end: the image loop equals the track's own term plus the two
    vias' (each half its doubled tube) plus their mutual terms; summed independently here from the primitives.
    Mutations: `loop_inductance` leaving out the image terms; counting each cross image pair once (its symmetry,
    M(i, image j) = M(j, image i), is why each is evaluated once and counted twice)."""
    h, w, t, r = 0.2279, 0.2, 0.035, 0.11
    via1 = Bar((0, 0, 0), (0, 0, h), r, kind="tube")
    trk = Bar((0, 0, h), (10, 0, h), w, t)
    via2 = Bar((10, 0, h), (10, 0, 0), r, kind="tube")
    got = loop_inductance([via1, trk, via2], plane=True)
    vias = ind.tube_self(2 * h, r) / 2 * 2
    pair = 2 * (mutual(via1, via2) + mutual(via1, image(via2)))
    assert got.nh == pytest.approx(ind.segment_over_plane(10, w, t, h) + vias + pair, rel=1e-12)
    assert math.fsum(got.rows) == pytest.approx(got.nh, rel=1e-12)
    assert mutual(via1, image(via2)) == pytest.approx(mutual(via2, image(via1)), rel=1e-12)
    # the plane lowers it well under the track's free-space partial inductance
    assert got.nh < 0.5 * ind.bar_self(10, w, t)


def test_a_via_pair_across_a_plate_pair_is_a_two_wire_line():
    """Between two perfect planes d apart, a via pair is a two-wire line of length d: L = 0.2 d ln(s^2/(r1 r2)) nH.
    Checked against pcbc's own 3-D primitives: two antiparallel tubes, the long limit per unit length of their loop
    (self + self - 2 mutual) is the same logarithm, which is what the plates' endless images make of the pair.
    Mutation: `cavity_pair` with ln(s / (r1 r2))."""
    s, r1, r2, d = 1.6, 0.109, 0.15, 1.065
    X = 400.0

    def pair(length):
        return ind.tube_self(length, r1) + ind.tube_self(length, r2) - 2 * ind.filament_parallel(0, length, 0, length, s)

    per = (pair(2 * X) - pair(X)) / X
    assert ind.cavity_pair(s, r1, r2, d) == pytest.approx(d * per, rel=1e-5)
    assert ind.cavity_pair(s, r1, r2, d) == pytest.approx(0.2 * d * math.log(s * s / (r1 * r2)), rel=1e-12)
    with pytest.raises(OutOfRange, match="overlap"):
        ind.cavity_pair(0.2, 0.109, 0.109, d)
