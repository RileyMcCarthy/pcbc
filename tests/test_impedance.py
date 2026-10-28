"""The thickness corrections of the coupled pair (C.3) and the grounded CPW (C.5) against openEMS.

The openEMS numbers are the impedance study of 2026-10-26 (`docs/impedance.md`): openEMS 0.37.0, PEC strips of their
real thickness, the MSL port's telegrapher extraction, 16 cells across the strip (24 moved them -0.1 % / -0.5 %). They
are pinned here as data; this file does not run openEMS. Each in-range row must sit within +-5 % of openEMS with bare
copper; the formula's own number is pinned too, so a change to it is seen even when it stays inside the band.
"""

from __future__ import annotations

import math

import pytest

from pcbc.stackup import (
    CPWG_SLOT_FLOOR,
    STACKUPS,
    _coupled_widths,
    _hj_du,
    _hj_eeff,
    _hj_z01,
    bare_z0,
    coupled_microstrip,
    coupling_k,
    cpwg,
    diff_pair_z,
    gupta_cpw_delta,
    microstrip,
    microstrip_z0,
    width_for_z0,
    zdiff,
)

L2 = STACKUPS["jlcpcb_2l_1oz"]
L4 = STACKUPS["jlcpcb_4l_1oz"]
L1080 = STACKUPS["jlcpcb_4l_1oz_1080"]

# (name, w, s, h, t, er, formula Zdiff, openEMS Zdiff = 2 Zo)
PAIRS = [
    ("pair_4l7628_w0.2332_s0.15 (JLC 90 row)", 0.2332, 0.15, 0.2104, 0.035, 4.4, 101.347, 98.276),
    ("pair_4l7628_w0.1722_s0.15 (JLC 100 row)", 0.1722, 0.15, 0.2104, 0.035, 4.4, 113.735, 110.066),
    ("pair_4l1080_w0.09_s0.09 (JLC 90 row)", 0.09, 0.09, 0.0764, 0.035, 3.91, 104.341, 100.069),
    ("xt_4l7628_w0.15_s0.45", 0.15, 0.45, 0.2104, 0.035, 4.4, 142.306, 142.066),
    ("xt_4l7628_w0.15_s1.0", 0.15, 1.0, 0.2104, 0.035, 4.4, 149.653, 150.176),
]

# (name, w, gap, h, t, er, formula Z0, openEMS Z0, openEMS eeff)
CPWGS = [
    ("cpwg_2l_w1.0_g0.2", 1.0, 0.2, 1.53, 0.035, 4.6, 49.809, 50.382, 2.742),
    ("cpwg_4l7628_w0.3_g0.15", 0.3, 0.15, 0.2104, 0.035, 4.4, 50.575, 48.654, 2.794),
]


@pytest.mark.parametrize("name, w, s, h, t, er, formula, oems", PAIRS, ids=[p[0] for p in PAIRS])
def test_the_coupled_pair_with_copper_is_within_5_percent_of_openems(name, w, s, h, t, er, formula, oems):
    """C.3: Jansen's even/odd widths. Before them the formula read +6.5 to +11.9 % on these rows."""
    z = zdiff(w, s, h, t, er)
    assert abs(z - formula) <= 0.01, f"{name}: the formula reads {formula}; got {z}"
    assert abs(z / oems - 1.0) <= 0.05, f"{name}: openEMS reads {oems}; the formula {z} is {z / oems - 1:+.1%}"


def test_the_pair_outside_the_formulas_range_is_still_stated():
    """c3_usb's pair at the 2-layer floor, u = g = 0.083 (KJ 1984 holds from 0.1): -4.7 % against openEMS's 125.17,
    where the old form read +11.9 %. Its eps_o (1.77 against openEMS's 2.48) is out of range and not used."""
    z = zdiff(0.127, 0.127, 1.53, 0.035, 4.6)
    assert abs(z - 119.250) <= 0.01 and abs(z / 125.169 - 1) <= 0.05, z
    assert diff_pair_z(0.127, 0.127, L2) == 119.25, "the clamped 2L pair's report"


def test_zero_thickness_is_unchanged():
    """The t = 0 twin openEMS agreed with to 0.3 % (108.53) is the same number as before the correction."""
    ze, zo, eps_e, eps_o = coupled_microstrip(0.2332, 0.15, 0.2104, 0.0, 4.4)
    assert abs(2 * zo - 108.888) <= 0.01 and abs(ze - 79.319) <= 0.01, (ze, zo)
    assert abs(2 * zo / 108.535 - 1) <= 0.005
    assert _coupled_widths(1.1, 0.7, 0.0, 4.4) == (1.1, 1.1)


def test_jansens_widths():
    """Jansen 1978: dt = th/(g er); du_e = du (1 - 0.5 exp(-0.69 du/dt)); du_o = du_e + dt."""
    u, g, th, er = 0.2332 / 0.2104, 0.15 / 0.2104, 0.035 / 0.2104, 4.4
    ue, uo = _coupled_widths(u, g, th, er)
    du, dt = _hj_du(u, th, er), th / (g * er)
    assert abs((uo - ue) - dt) < 1e-12, "the odd mode is wider than the even by the sidewall term dt"
    assert du / 2 < ue - u < du, "the even mode keeps between half and all of the single strip's widening"
    assert abs((ue - u) - du * (1 - 0.5 * math.exp(-0.69 * du / dt))) < 1e-12
    assert (round(ue, 4), round(uo, 4)) == (1.2421, 1.2951)
    ue_far, uo_far = _coupled_widths(u, 200.0, th, er)
    assert abs(ue_far - (u + du)) < 1e-6 and abs(uo_far - ue_far) < 1e-3, "pulled apart, both modes are the single strip"


def test_a_pair_pulled_apart_is_the_hammerstad_jensen_single_strip():
    """g -> inf: Ze = Zo = Z01(ur)/sqrt(eeff(ur)), H&J's own single strip (C.1 keeps KiCad's q_t on top, +1.5 %)."""
    w, h, t, er = 0.3244, 0.2104, 0.035, 4.4
    ze, zo, _, _ = coupled_microstrip(w, 40 * h, h, t, er)
    ur = w / h + _hj_du(w / h, t / h, er)
    single = _hj_z01(ur) / math.sqrt(_hj_eeff(ur, er))
    assert abs(ze / single - 1) < 0.001 and abs(zo / single - 1) < 0.002, (ze, zo, single)
    assert abs(single - 53.858) <= 0.01 and abs(microstrip(w, h, t, er)[0] - 54.660) <= 0.01


def test_the_mode_permittivities_carry_the_air_filled_widening():
    """eps_m = eps_m0(u_m(er)) (Za_m(u_m(1))/Za_m(u_m(er)))^2, as H&J assemble the single strip. openEMS (bare copper):
    eps_e 3.346, eps_o 2.628 at the 7628 90 ohm row; eps_e 3.133, eps_o 2.720 at w 0.15 s 0.45."""
    _, _, eps_e, eps_o = coupled_microstrip(0.2332, 0.15, 0.2104, 0.035, 4.4)
    assert (round(eps_e, 4), round(eps_o, 4)) == (3.3573, 2.5315)
    assert abs(eps_e / 3.346 - 1) <= 0.01 and abs(eps_o / 2.628 - 1) <= 0.04
    _, _, eps_e, eps_o = coupled_microstrip(0.15, 0.45, 0.2104, 0.035, 4.4)
    assert abs(eps_e / 3.133 - 1) <= 0.01 and abs(eps_o / 2.720 - 1) <= 0.03


K_ROWS = [  # (w, s, h, t, er, formula k, openEMS k, the old form's k)
    (0.2332, 0.15, 0.2104, 0.035, 4.4, 0.1902, 0.2163, 0.1712),
    (0.1722, 0.15, 0.2104, 0.035, 4.4, 0.2037, 0.2319, 0.1804),
    (0.09, 0.09, 0.0764, 0.035, 3.91, 0.1319, 0.1747, 0.0954),
    (0.15, 0.45, 0.2104, 0.035, 4.4, 0.0640, 0.0725, 0.0486),
    (0.15, 1.0, 0.2104, 0.035, 4.4, 0.0176, 0.0209, 0.0064),
]


@pytest.mark.parametrize("w, s, h, t, er, formula, oems, old", K_ROWS)
def test_the_coupling_coefficient_still_reads_low_and_by_how_much(w, s, h, t, er, formula, oems, old):
    """k = (Ze - Zo)/(Ze + Zo). The correction takes the shortfall from -21..-70 % to -12..-25 %; it still reads LOW
    (Ze -1.0..-4.5 %, Zo -0.3..+4.3 %), so a crosstalk rule may not use it as a bound without a margin."""
    k = coupling_k(w, s, h, t, er)
    assert abs(k - formula) <= 0.0001, k
    assert k < oems and k / oems - 1 >= -0.25, f"k {k} against openEMS {oems}: {k / oems - 1:+.1%}"
    assert abs(k / oems - 1) < abs(old / oems - 1), "closer than the old form"


def test_jlcs_rows_read_no_worse_than_before():
    """C.2: refit z_bias_diff (geometric mean over the two diff rows) on the corrected formula. Residuals before:
    7628 -0.81 / +0.82 %, 1080 +2.77 / -2.70 %; after: -0.50 / +0.50 %, +2.51 / -2.44 %. The SE formula and bias
    are untouched."""
    before = {("jlcpcb_4l_1oz", 90.0): 0.0081, ("jlcpcb_4l_1oz", 100.0): 0.0082, ("jlcpcb_4l_1oz_1080", 90.0): 0.0277, ("jlcpcb_4l_1oz_1080", 100.0): 0.0270}
    got = {}
    for st in (L4, L1080):
        for r in st.rows:
            if r.structure == "diff":
                got[(st.name, r.z_ohm)] = diff_pair_z(r.width_mm, r.gap_mm, st)
            else:
                assert microstrip_z0(r.width_mm, st) == r.z_ohm
    assert got == {("jlcpcb_4l_1oz", 90.0): 89.55, ("jlcpcb_4l_1oz", 100.0): 100.5, ("jlcpcb_4l_1oz_1080", 90.0): 92.26, ("jlcpcb_4l_1oz_1080", 100.0): 97.56}
    for (name, z), rep in got.items():
        assert abs(rep / z - 1) <= before[(name, z)], (name, z, rep)
    assert (L4.z_bias_diff, L1080.z_bias_diff) == (0.8836, 0.8842)
    for name in ("jlcpcb_4l_1oz_3313", "jlcpcb_4l_1oz_2116"):
        assert STACKUPS[name].z_bias_diff == 0.8839, "the mean of the two fits"


@pytest.mark.parametrize("name, w, s, h, t, er, formula, oems, oems_eeff", CPWGS, ids=[c[0] for c in CPWGS])
def test_the_grounded_cpw_with_copper_is_within_5_percent_of_openems(name, w, s, h, t, er, formula, oems, oems_eeff):
    """C.5: Gupta's widening on the air half. Before it the formula (t = 0) read +5.5 and +12.5 %."""
    z, eeff = cpwg(w, s, h, er, t)
    assert abs(z - formula) <= 0.01, f"{name}: the formula reads {formula}; got {z}"
    assert abs(z / oems - 1) <= 0.05, f"{name}: openEMS {oems}, formula {z}: {z / oems - 1:+.1%}"
    assert abs(eeff / oems_eeff - 1) <= 0.02, f"{name}: eeff {eeff} against openEMS {oems_eeff}"


def test_the_cpwg_past_its_range_and_its_report():
    """1080, w 0.15 gap 0.1: s/h = 1.31, past Ghione-Naldi's range; bare_z0 takes min(cpwg, microstrip) = cpwg 45.71,
    +2.7 % on openEMS's 44.50 (was +10.0 %). The stackup reads it with the thickness."""
    assert abs(bare_z0(0.15, L1080, pour_gap=0.1) - 45.712) <= 0.01
    assert abs(bare_z0(0.15, L1080, pour_gap=0.1) / 44.505 - 1) <= 0.05
    assert abs(bare_z0(1.0, L2, pour_gap=0.2) - cpwg(1.0, 0.2, 1.53, 4.6, 0.035)[0]) < 1e-12, "bare_z0 passes the layer's copper"


def test_guptas_widening():
    """D = (1.25 t/pi)(1 + ln(4 pi w/t)); k_e = (w + D)/(w + 2s - D) (Gupta et al. 1996; Simons 2001 2.2)."""
    d = gupta_cpw_delta(0.3, 0.035)
    assert abs(d - 1.25 * 0.035 / math.pi * (1 + math.log(4 * math.pi * 0.3 / 0.035))) < 1e-15 and abs(d - 0.07909) < 1e-5
    assert gupta_cpw_delta(0.3, 0.0) == 0.0
    assert cpwg(0.5, 0.3, 1.53, 4.6) == cpwg(0.5, 0.3, 1.53, 4.6, 0.0), "t = 0 is Ghione-Naldi"
    z0, _ = cpwg(0.5, 0.3, 1.53, 4.6)
    zt, _ = cpwg(0.5, 0.3, 1.53, 4.6, 0.035)
    assert zt < z0 and abs(zt - 70.237) <= 0.01, zt


def test_a_cpwg_width_solve_with_thick_copper_and_a_narrow_slot_stays_monotone():
    """Past Gupta's t << s the widening would close the slot (w 6 mm, t 0.07, s 0.0889: D 0.22 mm); the effective slot
    holds at CPWG_SLOT_FLOOR x s so Z keeps falling with width and the bisection never raises."""
    st = STACKUPS["jlcpcb_2l_2oz"]
    assert CPWG_SLOT_FLOOR == 0.05
    for s in (0.0889, 0.16, 0.3):
        zs = [bare_z0(0.16 + 0.05 * i, st, pour_gap=s) for i in range(118)]
        assert all(b < a for a, b in zip(zs, zs[1:])), s
    assert width_for_z0(50, st, pour_gap=0.0889) > 0
    assert abs(width_for_z0(50, L2, pour_gap=0.2) - 0.9881) <= 0.0005, "C.10 #14 with the copper: 0.9881 (1.1992 at t = 0)"
