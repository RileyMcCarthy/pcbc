"""Partial and loop inductance of straight copper in closed form: the inner loop's fast method (`docs/direction.md`
§0.4c). openEMS is the judge at commit; this is the millisecond estimate an AI iterates on. Every formula here is a
published closed form, validated against published values in `tests/test_inductance.py`, with the measured error
stated there. Pure Python and `math` (and `decimal` for one exact formula's cancellation).

Units: lengths in mm, inductance in nH. mu0/4pi = 1e-7 H/m = 0.1 nH/mm (`MU0_4PI`; mu0 = 4pi x 1e-7 H/m, the value
Rosa, Grover and FastHenry use; the 2019 SI mu0 is larger by 5.5e-10, far under anything printed).

The physics is Neumann's: the partial inductance of conductor i with conductor j is
    M_ij = (mu0/4pi) / (A_i A_j) * integral over both volumes of (dl_i . dl_j) / |r_i - r_j|
for uniform current over each cross-section A (Ruehli 1972 calls these partial inductances), and the inductance of a
closed loop is the sum of every M_ij over its conductors, oriented along the current. Nothing below is a fit.

The closed forms, their sources and where each holds:

1. **Two parallel bars of rectangular cross-section, faces parallel** (`parallel_bars`, `bar_self`): Hoer and Love,
   "Exact inductance equations for rectangular conductors with applications to more complicated geometries",
   J. Res. NBS 69C(2), 127-137 (1965), eq. for the mutual inductance of two parallel rectangular bars (the 64-term
   sum of their function f(x, y, z)); the self inductance is the same integral with a bar against itself (Ruehli,
   "Inductance calculations in a complex integrated circuit environment", IBM J. Res. Dev. 16(5), 470-481 (1972)).
   Exact for any size and spacing under uniform current. The 64 terms cancel by about (length^4 / (w1 t1 w2 t2)), so
   when double precision would lose more than `HL_FLOAT_TOL` the same formula is evaluated in 45-digit `decimal`
   (8 ms instead of 50 us), or, for bars at least `APART` half-sections apart, Grover's filaments are averaged over
   both sections by Gauss-Legendre (under 1e-8 from the exact sum, measured).
2. **Two straight filaments, parallel** (`filament_parallel`): Grover, *Inductance Calculations* (1946), parallel
   filaments of unequal length in any axial position (Rosa 1908's form for equal, aligned filaments):
   M = (mu0/4pi) sum of +-F(z), F(z) = z asinh(z/d) - sqrt(z^2 + d^2). Exact for filaments. Used for two parallel
   tubes (vias) apart: the geometric mean distance of two disjoint circles is their centre distance exactly, so the
   logarithmic part is exact and the rest errs by O((r/s)^2).
3. **Two straight filaments at an angle, anywhere** (`filament_mutual`): Campbell, "Mutual inductances of circuits
   composed of straight wires", Phys. Rev. 5, 452-458 (1915), as Grover (1946) gives it for filaments inclined and
   not in one plane: M = (mu0/4pi) cos(e) [Phi(s1,t1) - Phi(s1,t0) - Phi(s0,t1) + Phi(s0,t0)] with
   Phi(s,t) = s ln(t - s cos e + R) + t ln(s - t cos e + R) - (d / sin e) atan((d^2 cos e + s t sin^2 e)/(d R sin e)),
   s and t measured from the feet of the common perpendicular (length d). Exact for filaments. Used between
   non-parallel bars (pcbc's 45-degree legs): at their centrelines when they are apart (under 0.2 % of the term for
   0.5 mm legs 0.8 mm apart), averaged over both widths by 3-point Gauss when closer than `WIDTH_RESOLVE` times
   their widths (at a shared corner, 0.2-1.1 % of the term against 40 points; the centrelines alone erred 2.4-12 %).
   Perpendicular conductors have no mutual inductance (dl_i . dl_j = 0): a via and a track never couple.
4. **A thin-walled tube, and coaxial tubes** (`tube_self`, `tube_coaxial`): the Neumann integral for uniform axial
   current on a circle of radius r, split as F(z, rho) = -|z| ln(rho) + G(z, rho). The logarithmic part averages
   exactly to ln max(r1, r2) (the mean of ln|.| over a circle; Rosa 1908's geometric mean distance of a circle from
   itself is its radius); G = |z| ln(|z| + sqrt(z^2 + rho^2)) - sqrt(z^2 + rho^2) is smooth and is averaged
   by 24-point Gauss-Legendre (1e-13 against 30-digit quadrature, even for a tube shorter than its radius). A via
   barrel is the tube at its mid-wall radius (`via_partial`). Holds for a wall much thinner than the radius (JLC's
   18 um plating on a 0.3 mm hole: 0.12).
5. **A conductor over a ground plane** (`image`, `loop_inductance(plane=True)`, `segment_over_plane`): image theory
   (Paul, *Inductance: Loop and Partial*, Wiley-IEEE 2010; Ramo, Whinnery and Van Duzer, *Fields and Waves in Communication Electronics*): a perfectly
   conducting, unbounded, solid plane at z = 0 is replaced by the mirror image of every conductor, horizontal
   currents reversed and vertical ones kept. The loop's field fills only the half space above the plane, so its
   inductance is half that of the conductors and their images together:
       L = sum_ij M(i, j) + sum_ij M(i, image(j)).
   Holds when the plane is solid under the loop and extends well past it (`loop_measure` measures how much of the
   ideal return current would fall where the plane has no copper, and refuses a number past its limit), and at
   frequencies where the return current follows the path of least inductance (the plane thicker than a skin depth:
   3.6 MHz for 35 um copper, 19 MHz for 15.2 um).

6. **Two vias across a plate pair** (`cavity_pair`): the same image theory between two parallel planes makes the vias
   a two-wire line of length d (Paul 2010): L = d (mu0/2pi) ln(s^2/(r1 r2)). Used where a loop's route goes through
   its own net's plane beyond the reference plane (a 4-layer board's 3V3 plane under its GND plane); the part above the
   reference plane is item 5's, and the reference plane separates the two fields, so the two add.

Two published via formulas are kept as references, not used in a loop: Goldfarb and Pucel, "Modeling via hole grounds
in microstrip", IEEE Microwave Guided Wave Lett. 1(6), 135-137 (1991), and Johnson and Graham, *High-Speed Digital
Design* (1993), ch. 7: L = 5.08 h [ln(4h/d) + 1] nH, h and d in inches. They disagree with each other (and with the
tube's partial inductance) by factors of two to three for the same via, because each answers a different question
(a via to a ground plane in isolation; a rough via in a loop); a via has no inductance of its own outside a loop,
which is why a loop is summed from partial inductances instead.

Every conductor carries a uniform current over its cross-section (the DC distribution). At high frequency the current
crowds to the surfaces and edges, which lowers a partial inductance by its internal part and a trace-over-plane loop by
the edge crowding: against Hammerstad-Jensen's TEM microstrip in air, a long track over a plane here is 6 % (0.16 mm
over 1.53 mm) to 12 % (0.5 mm over 0.21 mm) high, and a round wire over a plane against the exact acosh(h/r) 0.08 %
(h/r = 10) to 1.6 % (h/r = 3) high (`tests/test_inductance.py`). A uniform current is one admissible distribution and
the high-frequency one is the energy minimum, so the uniform value bounds the high-frequency one from above.
"""

from __future__ import annotations

import decimal
import functools
import math
from dataclasses import dataclass, replace

MU0_4PI = 0.1
"""mu0 / 4pi in nH/mm (1e-7 H/m)."""

HL_FLOAT_TOL = 1e-7
"""The relative error the Hoer-Love sum may carry in double precision before it is evaluated in `decimal`. The estimate
(`_hl_sum`) is 2.2e-16 x (extent)^5 / |sum|, which bounded the measured error by 6-10x on every case tried against
60-digit mpmath (bar 100x1x1: estimate 2.4e-9, measured 2.5e-10; trace 100x0.1x0.0152: 6.0e-4, measured 9.8e-5)."""

PARALLEL_SIN = 1e-9
"""|sin| of the angle between two conductors under which they are parallel (pcbc's copper is 0/45/90 degrees exactly
to the 1e-4 mm grid of its coordinates; this only absorbs rounding)."""

_DEC = decimal.Context(prec=45)


class OutOfRange(ValueError):
    """A closed form asked outside the range it holds in: the message is the stated fact, and there is no number."""


# ---------------------------------------------------------------------------------------------------------------------
# 1. Hoer and Love (1965): parallel rectangular bars
# ---------------------------------------------------------------------------------------------------------------------


def _hl_f(x: float, y: float, z: float) -> float:
    """Hoer and Love's f(x, y, z), whose mixed sixth derivative d2/dx2 d2/dy2 d2/dz2 is 1/sqrt(x^2 + y^2 + z^2) (checked
    in `tests/test_inductance.py` by finite differences). ln((x + rho)/sqrt(y^2 + z^2)) is written asinh(x/sqrt(y^2+z^2)),
    the same function and stable for negative x; a term whose polynomial factor vanishes is its limit, zero."""
    x2, y2, z2 = x * x, y * y, z * z
    r = math.sqrt(x2 + y2 + z2)
    s = (x2 * x2 + y2 * y2 + z2 * z2 - 3.0 * (x2 * y2 + y2 * z2 + x2 * z2)) * r / 60.0
    if x and (y2 + z2) > 0.0:
        s += (y2 * z2 / 4.0 - y2 * y2 / 24.0 - z2 * z2 / 24.0) * x * math.asinh(x / math.sqrt(y2 + z2))
    if y and (x2 + z2) > 0.0:
        s += (x2 * z2 / 4.0 - x2 * x2 / 24.0 - z2 * z2 / 24.0) * y * math.asinh(y / math.sqrt(x2 + z2))
    if z and (x2 + y2) > 0.0:
        s += (x2 * y2 / 4.0 - x2 * x2 / 24.0 - y2 * y2 / 24.0) * z * math.asinh(z / math.sqrt(x2 + y2))
    if x and y and z:
        s -= x * y * z * (z2 * math.atan(x * y / (z * r)) + y2 * math.atan(x * z / (y * r)) + x2 * math.atan(y * z / (x * r))) / 6.0
    return s


def _d_atan(u: decimal.Decimal) -> decimal.Decimal:
    """atan in `decimal` (the module has none): halve the angle with atan(u) = 2 atan(u / (1 + sqrt(1 + u^2))) until
    |u| < 0.05, then the Taylor series to the context's precision."""
    c = _DEC
    if u < 0:
        return -_d_atan(-u)
    k = 0
    small = decimal.Decimal("0.05")
    while u > small:
        u = c.divide(u, c.add(1, c.sqrt(c.add(1, c.multiply(u, u)))))
        k += 1
    u2 = c.multiply(u, u)
    term, s, n = u, u, 1
    eps = decimal.Decimal(10) ** (-(c.prec + 2))
    while True:
        term = c.multiply(term, -u2)
        n += 2
        t = c.divide(term, n)
        if abs(t) < eps:
            break
        s = c.add(s, t)
    return c.multiply(s, 2**k)


def _d_asinh(u: decimal.Decimal) -> decimal.Decimal:
    c = _DEC
    if u < 0:
        return -_d_asinh(-u)
    return c.ln(c.add(u, c.sqrt(c.add(c.multiply(u, u), 1))))


def _hl_f_dec(x: float, y: float, z: float) -> decimal.Decimal:
    """`_hl_f` in 45-digit `decimal`, term for term."""
    D = decimal.Decimal
    with decimal.localcontext(_DEC):
        x, y, z = D(x), D(y), D(z)
        x2, y2, z2 = x * x, y * y, z * z
        r = (x2 + y2 + z2).sqrt()
        s = (x2 * x2 + y2 * y2 + z2 * z2 - 3 * (x2 * y2 + y2 * z2 + x2 * z2)) * r / 60
        if x and (y2 + z2) > 0:
            s += (y2 * z2 / 4 - y2 * y2 / 24 - z2 * z2 / 24) * x * _d_asinh(x / (y2 + z2).sqrt())
        if y and (x2 + z2) > 0:
            s += (x2 * z2 / 4 - x2 * x2 / 24 - z2 * z2 / 24) * y * _d_asinh(y / (x2 + z2).sqrt())
        if z and (x2 + y2) > 0:
            s += (x2 * y2 / 4 - x2 * x2 / 24 - y2 * y2 / 24) * z * _d_asinh(z / (x2 + y2).sqrt())
        if x and y and z:
            s -= x * y * z * (z2 * _d_atan(x * y / (z * r)) + y2 * _d_atan(x * z / (y * r)) + x2 * _d_atan(y * z / (x * r))) / 6
        return s


def _axis(v0: float, v1: float, v2: float, v3: float) -> tuple[tuple[float, int], ...]:
    """One axis of the 64-corner sum, signs + - + -, folded on |v| (f is even in each argument): (|v|, net sign) for
    every |v| whose signs do not cancel. A bar against itself needs 8 evaluations of f instead of 64."""
    acc: dict[float, int] = {}
    for v, sg in ((v0, 1), (v1, -1), (v2, 1), (v3, -1)):
        acc[abs(v)] = acc.get(abs(v), 0) + sg
    return tuple((v, n) for v, n in acc.items() if n)


@functools.lru_cache(maxsize=65536)
def _hl_float(a: float, b: float, l1: float, d: float, c: float, l2: float, E: float, P: float, l3: float) -> float | None:
    """Hoer and Love's sum over the 64 corners, divided by a b c d (a length, mm), in double precision; None when the
    terms cancel past `HL_FLOAT_TOL`. Bar 1 is x in [0, a], y in [0, b], z in [0, l1]; bar 2 is x in [E, E + d],
    y in [P, P + c], z in [l3, l3 + l2]; current along +z in both. The corners are q_i = E - a, E + d - a, E + d, E
    (and r_j, s_k alike) with the sign (-1)^(i+j+k) (0-based), which `_axis` folds."""
    qs = _axis(E - a, E + d - a, E + d, E)
    rs = _axis(P - b, P + c - b, P + c, P)
    ss = _axis(l3 - l1, l3 + l2 - l1, l3 + l2, l3)
    total = math.fsum(nq * nr * ns * _hl_f(q, r, s) for q, nq in qs for r, nr in rs for s, ns in ss)
    extent = max(abs(E - a), abs(E + d)) + max(abs(P - b), abs(P + c)) + max(abs(l3 - l1), abs(l3 + l2))
    if total != 0.0 and 2.2e-16 * extent**5 / abs(total) <= HL_FLOAT_TOL:
        return total / (a * b * c * d)
    return None


@functools.lru_cache(maxsize=65536)
def _hl_decimal(a: float, b: float, l1: float, d: float, c: float, l2: float, E: float, P: float, l3: float) -> float:
    """`_hl_float`'s sum in 45-digit `decimal`: the same formula, every digit."""
    qs = _axis(E - a, E + d - a, E + d, E)
    rs = _axis(P - b, P + c - b, P + c, P)
    ss = _axis(l3 - l1, l3 + l2 - l1, l3 + l2, l3)
    with decimal.localcontext(_DEC):
        acc = decimal.Decimal(0)
        for q, nq in qs:
            for r, nr in rs:
                for s, ns in ss:
                    acc += nq * nr * ns * _hl_f_dec(q, r, s)
        return float(acc / (decimal.Decimal(a) * decimal.Decimal(b) * decimal.Decimal(c) * decimal.Decimal(d)))


def _hl_sum(a: float, b: float, l1: float, d: float, c: float, l2: float, E: float, P: float, l3: float) -> tuple[float, bool]:
    """Hoer and Love exactly: (the sum over a b c d, whether it needed `decimal`)."""
    v = _hl_float(a, b, l1, d, c, l2, E, P, l3)
    return (v, False) if v is not None else (_hl_decimal(a, b, l1, d, c, l2, E, P, l3), True)


APART = 3.0
"""Two parallel bars whose axes are at least this many times their half-sections apart (max(w, t)/2 each, summed) and
whose Hoer-Love sum cancels past `HL_FLOAT_TOL` in double precision are averaged over their sections instead of
summed in `decimal`: 4 x 2 Gauss-Legendre points across each width and thickness of Grover's parallel-filament form.
Against the 45-digit sum it errs by under 1e-8 from 3 half-sections apart (1e-5 at 1.5), in a quarter of the time."""

_GL4 = None


def _apart_bars(w1: float, t1: float, s10: float, s11: float, w2: float, t2: float, s20: float, s21: float, dx: float, dy: float) -> float:
    global _GL4
    if _GL4 is None:
        _GL4 = _gauss_legendre(4)
    g2 = ((-1.0 / math.sqrt(3.0), 1.0), (1.0 / math.sqrt(3.0), 1.0))
    tot = 0.0
    for xa, wa in _GL4:
        for ya, wya in g2:
            for xb, wb in _GL4:
                for yb, wyb in g2:
                    d = math.hypot(dx + xb * w2 / 2 - xa * w1 / 2, dy + yb * t2 / 2 - ya * t1 / 2)
                    tot += wa * wya * wb * wyb * filament_parallel(s10, s11, s20, s21, d)
    return tot / 16.0


def parallel_bars(w1: float, t1: float, s10: float, s11: float, w2: float, t2: float, s20: float, s21: float, dx: float, dy: float) -> float:
    """Mutual inductance (nH) of two parallel bars with uniform current in the same direction (Hoer and Love 1965):
    bar 1 has cross-section w1 x t1 centred at (0, 0) and spans [s10, s11] along the axis; bar 2 is w2 x t2 centred at
    (dx, dy) (dx along the widths, dy along the thicknesses) and spans [s20, s21]. Exact for any geometry (`APART`
    for the one approximation, under 1e-8)."""
    if min(w1, t1, w2, t2) <= 0 or s11 <= s10 or s21 <= s20:
        raise OutOfRange(f"a bar needs a positive width, thickness and length (got {w1}, {t1}, [{s10}, {s11}]; {w2}, {t2}, [{s20}, {s21}])")
    args = (w1, t1, s11 - s10, w2, t2, s21 - s20, dx - w2 / 2 + w1 / 2, dy - t2 / 2 + t1 / 2, s20 - s10)
    v = _hl_float(*args)
    if v is not None:
        return MU0_4PI * v
    if math.hypot(dx, dy) >= APART * (max(w1, t1) + max(w2, t2)) / 2.0:
        return _apart_bars(w1, t1, s10, s11, w2, t2, s20, s21, dx, dy)
    return MU0_4PI * _hl_decimal(*args)


def bar_self(l: float, w: float, t: float) -> float:
    """Partial self inductance (nH) of a straight bar l x w x t mm with uniform current (Hoer and Love 1965 with the
    bar against itself; Ruehli 1972). Exact. 100 x 1 x 1 mm: 102.172 nH (Rosa's GMD form 102.172, Grover's working
    formula 102.193); 20 x 0.5 x 0.035 mm: 19.2839 nH (Grover's working formula 19.2814)."""
    return parallel_bars(w, t, 0.0, l, w, t, 0.0, l, 0.0, 0.0)


# ---------------------------------------------------------------------------------------------------------------------
# 2-3. Filaments: parallel (Grover) and at an angle (Campbell)
# ---------------------------------------------------------------------------------------------------------------------


def _grover_f(z: float, d: float) -> float:
    if d == 0.0:
        return abs(z) * math.log(abs(z)) if z else 0.0
    return z * math.asinh(z / d) - math.sqrt(z * z + d * d)


def filament_parallel(s0: float, s1: float, t0: float, t1: float, d: float) -> float:
    """Mutual inductance (nH) of two parallel filaments d mm apart, the first spanning [s0, s1] and the second [t0, t1]
    along their common direction, current the same way in both (Grover 1946, parallel filaments of unequal length).
    d = 0 is two collinear filaments, valid only when they do not overlap."""
    if d < 0:
        raise OutOfRange(f"a distance is never negative (got {d})")
    if d == 0.0 and min(s1, t1) > max(s0, t0) + 1e-12:
        raise OutOfRange("two collinear filaments that overlap have an infinite mutual inductance; a conductor needs a cross-section")
    zs = ((t1 - s0, 1.0), (t1 - s1, -1.0), (t0 - s0, -1.0), (t0 - s1, 1.0))
    if d == 0.0:
        return MU0_4PI * math.fsum(sg * _grover_f(z, 0.0) for z, sg in zs)
    return MU0_4PI * math.fsum(sg * _grover_f(z, d) for z, sg in zs)


def _sub(p, q):
    return (p[0] - q[0], p[1] - q[1], p[2] - q[2])


def _dot(p, q) -> float:
    return p[0] * q[0] + p[1] * q[1] + p[2] * q[2]


def _norm(p) -> float:
    return math.sqrt(_dot(p, p))


def _log_sum(A: float, B2: float) -> float:
    """ln(A + sqrt(A^2 + B2)) without cancellation when A < 0."""
    R = math.sqrt(A * A + B2)
    if A >= 0.0:
        return math.log(A + R)
    return math.log(B2) - math.log(R - A)


def _campbell_phi(s: float, t: float, c: float, sn: float, d: float) -> float:
    R2 = s * s + t * t - 2.0 * s * t * c + d * d
    out = 0.0
    if s:
        out += s * _log_sum(t - s * c, s * s * sn * sn + d * d)
    if t:
        out += t * _log_sum(s - t * c, t * t * sn * sn + d * d)
    if d > 1e-12:
        out -= d / sn * math.atan((d * d * c + s * t * sn * sn) / (d * math.sqrt(R2) * sn))
    return out


def filament_mutual(p0, p1, q0, q1) -> float:
    """Mutual inductance (nH) of two straight filaments p0 -> p1 and q0 -> q1 (3-D points, mm), each oriented by its
    current: Campbell (1915) / Grover (1946) for inclined filaments in any position, `filament_parallel` when they are
    parallel, 0 when perpendicular. Exact for filaments."""
    u, v = _sub(p1, p0), _sub(q1, q0)
    lu, lv = _norm(u), _norm(v)
    if lu == 0.0 or lv == 0.0:
        raise OutOfRange("a filament needs a length")
    u = (u[0] / lu, u[1] / lu, u[2] / lu)
    v = (v[0] / lv, v[1] / lv, v[2] / lv)
    c = _dot(u, v)
    sn = math.sqrt(max(0.0, 1.0 - c * c))
    if abs(c) < 1e-12:
        return 0.0
    w0 = _sub(p0, q0)
    if sn < PARALLEL_SIN:
        sign = 1.0 if c > 0 else -1.0
        # q's span along u from p0, and the distance between the two lines
        a0 = -_dot(w0, u)
        a1 = a0 + sign * lv
        d = _norm((w0[0] + u[0] * a0, w0[1] + u[1] * a0, w0[2] + u[2] * a0))
        t0, t1 = (a0, a1) if sign > 0 else (a1, a0)
        return sign * filament_parallel(0.0, lu, t0, t1, d)
    # feet of the common perpendicular: p0 + sp u and q0 + tq v
    du, dv = _dot(u, w0), _dot(v, w0)
    den = 1.0 - c * c
    sp = (c * dv - du) / den
    tq = (dv - c * du) / den
    f1 = (p0[0] + sp * u[0], p0[1] + sp * u[1], p0[2] + sp * u[2])
    f2 = (q0[0] + tq * v[0], q0[1] + tq * v[1], q0[2] + tq * v[2])
    d = _norm(_sub(f1, f2))
    s0, s1 = -sp, lu - sp
    t0, t1 = -tq, lv - tq
    ph = _campbell_phi
    total = ph(s1, t1, c, sn, d) - ph(s1, t0, c, sn, d) - ph(s0, t1, c, sn, d) + ph(s0, t0, c, sn, d)
    return MU0_4PI * c * total


# ---------------------------------------------------------------------------------------------------------------------
# 4. Tubes: a via barrel, coaxial tubes
# ---------------------------------------------------------------------------------------------------------------------


def _gauss_legendre(n: int) -> tuple[tuple[float, float], ...]:
    """Nodes and weights on [-1, 1] by Newton's method on P_n (Golub-Welsch would need numpy)."""
    out = []
    for i in range(1, n + 1):
        x = math.cos(math.pi * (i - 0.25) / (n + 0.5))
        for _ in range(100):
            p0, p1 = 1.0, x
            for k in range(2, n + 1):
                p0, p1 = p1, ((2 * k - 1) * x * p1 - (k - 1) * p0) / k
            dp = n * (x * p1 - p0) / (x * x - 1.0)
            dx = p1 / dp
            x -= dx
            if abs(dx) < 1e-16:
                break
        p0, p1 = 1.0, x
        for k in range(2, n + 1):
            p0, p1 = p1, ((2 * k - 1) * x * p1 - (k - 1) * p0) / k
        dp = n * (x * p1 - p0) / (x * x - 1.0)
        out.append((x, 2.0 / ((1.0 - x * x) * dp * dp)))
    return tuple(sorted(out))


_RING_NODES: tuple[tuple[float, float], ...] = tuple((math.pi / 2 * (1.0 + x), w / 2) for x, w in _gauss_legendre(24))
"""phi in [0, pi] and its weight for the mean (1/pi) integral over [0, pi]: the ring average of a function of
|phi1 - phi2|, which is symmetric about pi."""


def _g(z: float, rho: float) -> float:
    az = abs(z)
    R = math.sqrt(z * z + rho * rho)
    return (az * math.log(az + R) if az else 0.0) - R


@functools.lru_cache(maxsize=65536)
def tube_coaxial(s0: float, s1: float, t0: float, t1: float, r1: float, r2: float) -> float:
    """Mutual inductance (nH) of two coaxial thin-walled tubes of radii r1 and r2 spanning [s0, s1] and [t0, t1] along
    their common axis, uniform axial current the same way in both: the Neumann integral with the logarithm averaged
    exactly (ln max(r1, r2)) and the smooth rest by Gauss-Legendre. The tube against itself is its self inductance;
    a via and its image, end to end, is the same function."""
    if min(r1, r2) <= 0 or s1 <= s0 or t1 <= t0:
        raise OutOfRange(f"a tube needs a radius and a length (got r {r1}, {r2}; [{s0}, {s1}], [{t0}, {t1}])")
    zs = ((t1 - s0, 1.0), (t1 - s1, -1.0), (t0 - s0, -1.0), (t0 - s1, 1.0))
    log_part = -math.fsum(sg * abs(z) for z, sg in zs) * math.log(max(r1, r2))
    acc = 0.0
    for phi, w in _RING_NODES:
        rho = math.sqrt(max(0.0, r1 * r1 + r2 * r2 - 2.0 * r1 * r2 * math.cos(phi)))
        acc += w * math.fsum(sg * _g(z, rho) for z, sg in zs)
    return MU0_4PI * (log_part + acc)


def tube_self(l: float, r: float) -> float:
    """Partial self inductance (nH) of a thin-walled tube of length l and radius r mm (uniform axial current)."""
    return tube_coaxial(0.0, l, 0.0, l, r, r)


def via_partial(length: float, drill: float, plating: float) -> float:
    """Partial self inductance (nH) of a via barrel `length` mm long: the tube at its mid-wall radius, the hole's
    radius plus half the plating (KiCad's drill is the finished hole; the copper is outside it)."""
    return tube_self(length, drill / 2.0 + plating / 2.0)


def via_goldfarb_pucel(h: float, r: float) -> float:
    """Goldfarb and Pucel (1991): L = (mu0/2pi) [h ln((h + sqrt(r^2 + h^2))/r) + 1.5 (r - sqrt(r^2 + h^2))], nH from
    mm. A via hole to a ground plane in microstrip, in isolation; reference only (see the module's note)."""
    q = math.sqrt(r * r + h * h)
    return 2.0 * MU0_4PI * (h * math.log((h + q) / r) + 1.5 * (r - q))


def via_johnson_graham(h_in: float, d_in: float) -> float:
    """Johnson and Graham (1993), ch. 7: L = 5.08 h [ln(4h/d) + 1] nH, h and d in inches. Their example, h 0.063 in,
    d 0.016 in, is 1.2 nH. Reference only (see the module's note)."""
    return 5.08 * h_in * (math.log(4.0 * h_in / d_in) + 1.0)


# ---------------------------------------------------------------------------------------------------------------------
# Conductors and loops
# ---------------------------------------------------------------------------------------------------------------------

P3 = tuple[float, float, float]


@dataclass(frozen=True)
class Bar:
    """A straight conductor carrying a uniform current from `a` to `b` (mm: board x, y and the height z above the
    reference plane's surface). `kind="bar"`: a rectangular section `w` wide (horizontal, across the axis) and `t` thick
    (vertical); a bar is horizontal. `kind="tube"`: a thin-walled tube of radius `w` (a via barrel; any direction)."""

    a: P3
    b: P3
    w: float
    t: float = 0.0
    kind: str = "bar"
    label: str = ""

    def __post_init__(self) -> None:
        if self.kind not in ("bar", "tube"):
            raise OutOfRange(f"{self.label or 'conductor'}: kind is 'bar' or 'tube', not {self.kind!r}")
        if self.kind == "bar" and abs(self.a[2] - self.b[2]) > 1e-9:
            raise OutOfRange(f"{self.label or 'bar'}: a bar is horizontal (z {self.a[2]:g} -> {self.b[2]:g}); a vertical conductor is a tube")
        if self.length <= 0.0:
            raise OutOfRange(f"{self.label or 'conductor'}: no length")
        if self.w <= 0.0 or (self.kind == "bar" and self.t <= 0.0):
            raise OutOfRange(f"{self.label or 'conductor'}: needs a positive {'radius' if self.kind == 'tube' else 'width and thickness'}")

    @property
    def length(self) -> float:
        return _norm(_sub(self.b, self.a))

    @property
    def unit(self) -> P3:
        d = _sub(self.b, self.a)
        n = _norm(d)
        return (d[0] / n, d[1] / n, d[2] / n)


def image(c: Bar) -> Bar:
    """The conductor's image in a perfectly conducting plane at z = 0: the mirrored points, the current's horizontal
    part reversed and its vertical part kept (so the mirrored segment, run backwards)."""
    return replace(c, a=(c.b[0], c.b[1], -c.b[2]), b=(c.a[0], c.a[1], -c.a[2]), label=f"image of {c.label}" if c.label else "")


WIDTH_RESOLVE = 2.0
"""Two non-parallel bars closer than this many times their summed widths are averaged over their widths
(`_across_widths`) instead of taken at their centrelines. At a shared 45-degree corner the centreline filaments
overstate the bars' mutual term by 2.4 % (0.16 mm wide, 1 mm legs) to 12 % (0.4 mm, 0.5 mm); three Gauss points across
each width bring that to 0.2-1.1 % of the term (0.04-0.25 % of the two legs' sum), measured against 40 points in
`tests/test_inductance.py`. Apart by more, the centrelines err by under 0.2 % (0.5 mm wide legs 0.8 mm apart)."""

_GL3 = ((-math.sqrt(0.6), 5.0 / 18.0), (0.0, 8.0 / 18.0), (math.sqrt(0.6), 5.0 / 18.0))


def _seg_seg_dist(p0, p1, q0, q1) -> float:
    """The least distance between two 3-D segments (Ericson, Real-Time Collision Detection, 2005, 5.1.9)."""
    d1, d2, r = _sub(p1, p0), _sub(q1, q0), _sub(p0, q0)
    a, e, f = _dot(d1, d1), _dot(d2, d2), _dot(d2, r)
    c, b = _dot(d1, r), _dot(d1, d2)
    den = a * e - b * b
    s = min(1.0, max(0.0, (b * f - c * e) / den)) if den > 1e-15 else 0.0
    t = (b * s + f) / e
    if t < 0.0:
        t, s = 0.0, min(1.0, max(0.0, -c / a))
    elif t > 1.0:
        t, s = 1.0, min(1.0, max(0.0, (b - c) / a))
    return _norm(_sub((p0[0] + d1[0] * s, p0[1] + d1[1] * s, p0[2] + d1[2] * s), (q0[0] + d2[0] * t, q0[1] + d2[1] * t, q0[2] + d2[2] * t)))


def _across_widths(c1: "Bar", c2: "Bar") -> float:
    """Campbell's filaments averaged over both bars' widths by 3-point Gauss-Legendre (the thickness, under a tenth of
    a width on any pcbc track, is left at the centre)."""
    n1 = _bar_frame(c1.unit)[0]
    n2 = _bar_frame(c2.unit)[0]
    tot = 0.0
    for x1, w1 in _GL3:
        o1 = x1 * c1.w / 2.0
        p0 = (c1.a[0] + n1[0] * o1, c1.a[1] + n1[1] * o1, c1.a[2])
        p1 = (c1.b[0] + n1[0] * o1, c1.b[1] + n1[1] * o1, c1.b[2])
        for x2, w2 in _GL3:
            o2 = x2 * c2.w / 2.0
            q0 = (c2.a[0] + n2[0] * o2, c2.a[1] + n2[1] * o2, c2.a[2])
            q1 = (c2.b[0] + n2[0] * o2, c2.b[1] + n2[1] * o2, c2.b[2])
            tot += w1 * w2 * filament_mutual(p0, p1, q0, q1)
    return tot


def _bar_frame(u: P3) -> tuple[P3, P3]:
    """(across, up) unit vectors for a horizontal bar along u: across = z x u, up = z."""
    return (-u[1], u[0], 0.0), (0.0, 0.0, 1.0)


def mutual(c1: Bar, c2: Bar) -> float:
    """Partial mutual inductance (nH) of two conductors, signed by their currents' directions; `mutual(c, c)` is c's
    partial self inductance. Parallel bars: Hoer and Love. Parallel tubes: coaxial (exact) or apart (Grover's filaments
    at the axis distance). Perpendicular: 0. Otherwise Campbell's filaments, averaged over both widths when the bars
    are within `WIDTH_RESOLVE` widths of each other, at the centrelines when farther apart."""
    u1, u2 = c1.unit, c2.unit
    c = _dot(u1, u2)
    if abs(c) < 1e-12:
        return 0.0
    cross = (u1[1] * u2[2] - u1[2] * u2[1], u1[2] * u2[0] - u1[0] * u2[2], u1[0] * u2[1] - u1[1] * u2[0])
    parallel = _norm(cross) < PARALLEL_SIN
    if not parallel:
        if c1.kind == c2.kind == "bar" and _seg_seg_dist(c1.a, c1.b, c2.a, c2.b) < WIDTH_RESOLVE * (c1.w + c2.w):
            return _across_widths(c1, c2)
        return filament_mutual(c1.a, c1.b, c2.a, c2.b)
    sign = 1.0 if c > 0 else -1.0
    a2, b2 = (c2.a, c2.b) if sign > 0 else (c2.b, c2.a)
    s10, s11 = 0.0, c1.length
    s20, s21 = _dot(_sub(a2, c1.a), u1), _dot(_sub(b2, c1.a), u1)
    off = _sub(a2, c1.a)
    lat = (off[0] - u1[0] * s20, off[1] - u1[1] * s20, off[2] - u1[2] * s20)
    if c1.kind == "bar" and c2.kind == "bar":
        across, up = _bar_frame(u1)
        return sign * parallel_bars(c1.w, c1.t, s10, s11, c2.w, c2.t, s20, s21, _dot(lat, across), _dot(lat, up))
    dist = _norm(lat)
    if c1.kind == "tube" and c2.kind == "tube":
        if dist < 1e-9:
            return sign * tube_coaxial(s10, s11, s20, s21, c1.w, c2.w)
        if dist < c1.w + c2.w:
            raise OutOfRange(f"{c1.label or 'tube'} and {c2.label or 'tube'} overlap ({dist:g} mm apart, radii {c1.w:g} and {c2.w:g})")
        return sign * filament_parallel(s10, s11, s20, s21, dist)
    # a tube parallel to a bar (a horizontal wire beside a track): filaments at the axis distance
    reach = (c1.w if c1.kind == "tube" else max(c1.w, c1.t) / 2) + (c2.w if c2.kind == "tube" else max(c2.w, c2.t) / 2)
    if dist < reach:
        raise OutOfRange(f"{c1.label or 'conductor'} and {c2.label or 'conductor'} overlap ({dist:g} mm apart)")
    return sign * filament_parallel(s10, s11, s20, s21, dist)


@dataclass(frozen=True)
class LoopL:
    """A loop's inductance (nH) and its parts: each conductor's partial self inductance, the sum of the mutual terms
    between distinct conductors, the sum of the terms with the images (0 without a plane), and each conductor's row of
    the sum (its self term, its mutual terms and its image terms; the rows add up to `nh`, each pair's term split evenly
    between its two conductors), which says where a loop's inductance sits."""

    nh: float
    partial: tuple[float, ...]
    mutual: float
    images: float
    rows: tuple[float, ...] = ()


def loop_inductance(conductors: list[Bar] | tuple[Bar, ...], *, plane: bool = False, tol: float = 1e-6) -> LoopL:
    """The inductance (nH) of the loop the conductors form, in order, head to tail. Without a plane the chain must
    close on itself; with `plane=True` (a perfect plane at z = 0) every conductor is above it (z >= 0) and the chain
    may break only on the plane, where the current leaves and re-enters it (the images close every piece). Outside
    that: `OutOfRange`, no number."""
    cs = list(conductors)
    if not cs:
        raise OutOfRange("a loop needs conductors")
    for i, (p, q) in enumerate(zip(cs, cs[1:] + cs[:1])):
        last = i == len(cs) - 1
        gap = _norm(_sub(p.b, q.a))
        if gap > tol and not (plane and abs(p.b[2]) <= tol and abs(q.a[2]) <= tol):
            what = "the loop does not close" if last else f"conductor {i + 1} ({p.label}) ends {gap:.4g} mm from where conductor {i + 2} ({q.label}) starts"
            raise OutOfRange(what + (" (on a plane the chain may break only on it, at z = 0)" if plane else ""))
    if plane:
        for c in cs:
            if min(c.a[2], c.b[2]) < -tol:
                raise OutOfRange(f"{c.label or 'a conductor'} is below the plane (z {min(c.a[2], c.b[2]):g} mm): the image model holds above it only")
    n = len(cs)
    partial = tuple(mutual(c, c) for c in cs)
    rows = [[p] for p in partial]
    muts = []
    for i in range(n):
        for j in range(i + 1, n):
            m = mutual(cs[i], cs[j])
            muts.append(2.0 * m)
            rows[i].append(m)
            rows[j].append(m)
    imgs = []
    if plane:
        # M(i, image j) = M(j, image i): the image map is minus a reflection, an isometry that is its own inverse
        ims = [image(c) for c in cs]
        for i in range(n):
            for j in range(i, n):
                m = mutual(cs[i], ims[j])
                imgs.append(m if i == j else 2.0 * m)
                rows[i].append(m)
                if j != i:
                    rows[j].append(m)
    mut, img = math.fsum(muts), math.fsum(imgs)
    return LoopL(math.fsum(partial) + mut + img, partial, mut, img, tuple(math.fsum(r) for r in rows))


def cavity_pair(s: float, r1: float, r2: float, d: float) -> float:
    """The inductance (nH) a pair of vias adds where they cross a plate pair: two parallel, perfectly conducting planes
    d mm apart, the vias (thin-walled barrels of radii r1, r2) s mm apart, current down one and up the other, spreading
    on the plates between them. Image theory in the two plates repeats each via without end, so the field is exactly
    the two-wire line's and L = d (mu0/2pi) ln(s^2 / (r1 r2)) (Paul 2010: the two-wire line, L' = (mu0/pi) ln(s/r) for
    uniform current on each barrel; the geometric mean distance of two disjoint circles is their centre distance, of a
    circle from itself its radius). Holds for vias that do not overlap (s >= r1 + r2) in plates that are solid around
    the pair and reach well past it (`loop_measure` checks the coverage); the antipad of each via in the plate it passes
    through adds a small term this leaves out."""
    if s < r1 + r2:
        raise OutOfRange(f"two vias {s:g} mm apart with radii {r1:g} and {r2:g} overlap")
    if d <= 0:
        raise OutOfRange(f"a plate pair needs a gap (got {d:g} mm)")
    return 2.0 * MU0_4PI * d * math.log(s * s / (r1 * r2))


def segment_over_plane(l: float, w: float, t: float, h: float) -> float:
    """A straight track's own term in any loop it carries over a plane (nH): its partial self inductance less its mutual
    inductance with its image, l x w x t mm with its centre h mm above the plane's surface. Per unit length, a long track
    tends to (mu0/2pi) ln(GMD to the image / GMD of the section)."""
    if h < t / 2:
        raise OutOfRange(f"the track's centre ({h:g} mm) is closer to the plane than half its thickness ({t / 2:g} mm)")
    bar = Bar((0.0, 0.0, h), (l, 0.0, h), w, t)
    return mutual(bar, bar) + mutual(bar, image(bar))


# ---------------------------------------------------------------------------------------------------------------------
# The hook for openEMS, the judge at commit (§0.4c)
# ---------------------------------------------------------------------------------------------------------------------

OPENEMS_CASE_VERSION = 1


def openems_case(conductors, *, plane: bool, port: int, name: str = "", margin_mm: float = 10.0, port_gap_mm: float = 0.1) -> dict:
    """A loop as data for an openEMS driver: openEMS is GPL-3, so it runs as its own program (§0.4b) and reads this.

    Every conductor is a box (a bar: centreline, width, thickness) or a cylinder (a tube: axis and radius), in mm with
    z above the plane's surface; `plane` puts a PEC sheet at z = 0 reaching `margin_mm` past the loop on every side; the
    lumped port sits in a `port_gap_mm` gap at the middle of conductor `port` (the part's closure, where a real loop is
    driven). `nh` is this method's answer for the same geometry, an upper bound on openEMS's high-frequency one (uniform
    current, `loop_measure`'s module note). The driver's protocol is in `tests/test_inductance_openems.py`."""
    cs = list(conductors)
    if not 0 <= port < len(cs):
        raise OutOfRange(f"port {port} is not one of the loop's {len(cs)} conductors")
    xs = [p[0] for c in cs for p in (c.a, c.b)]
    ys = [p[1] for c in cs for p in (c.a, c.b)]
    return {
        "version": OPENEMS_CASE_VERSION,
        "name": name,
        "units": "mm",
        "conductors": [
            {"kind": c.kind, "a": list(c.a), "b": list(c.b), "w": c.w, "t": c.t, "label": c.label} for c in cs
        ],
        "plane": {"z": 0.0, "x": [min(xs) - margin_mm, max(xs) + margin_mm], "y": [min(ys) - margin_mm, max(ys) + margin_mm]} if plane else None,
        "port": {"conductor": port, "gap_mm": port_gap_mm},
        "nh": loop_inductance(cs, plane=plane).nh,
    }
