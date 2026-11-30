# Loop inductance: the inner loop's fast method

`docs/direction.md` §0.4c: openEMS is the final electromagnetic check at commit; the inner loop gets a fast internal
method, validated against published values with the measured error stated. This page summarises that method:
`src/pcbc/inductance.py` (the closed forms) and `src/pcbc/loop_measure.py` (a routed board's loops turned into
conductors). The modules' docstrings are the full record; `tests/test_inductance.py` holds every known answer.

Pure Python and `math` (and `decimal` for one formula's cancellation). Lengths in mm, inductance in nH,
mu0/4pi = 0.1 nH/mm. Every conductor carries a uniform current over its cross-section (the DC distribution).

## The physics

Neumann's partial inductance (Ruehli 1972): for conductors i and j with uniform current,

    M_ij = (mu0/4pi) / (A_i A_j) * integral over both volumes of (dl_i . dl_j) / |r_i - r_j|

and a closed loop's inductance is the sum of every M_ij over its conductors, oriented along the current. Nothing is
a fit.

## The closed forms, their sources and where each holds

| # | Structure | Function | Source | Holds |
|---|---|---|---|---|
| 1 | Two parallel rectangular bars, faces parallel; a bar's self term | `parallel_bars`, `bar_self` | Hoer and Love, J. Res. NBS 69C(2), 127-137 (1965); self case Ruehli, IBM J. Res. Dev. 16(5), 470-481 (1972) | Exact for any size and spacing. When double precision would lose more than `HL_FLOAT_TOL` (1e-7) the 64-term sum runs in 45-digit `decimal`; bars at least `APART` (3) half-sections apart are averaged from Grover's filaments by Gauss-Legendre (under 1e-8 from the exact sum) |
| 2 | Two parallel filaments, any axial position | `filament_parallel` | Grover, *Inductance Calculations* (1946); Rosa (1908) for the aligned case | Exact for filaments; for two parallel tubes (vias) the log part is exact (a disjoint circle's GMD is its centre distance), the rest errs O((r/s)^2) |
| 3 | Two filaments at an angle, anywhere | `filament_mutual` | Campbell, Phys. Rev. 5, 452-458 (1915), as Grover (1946) gives it | Exact for filaments. Non-parallel bars (45-degree legs) use their centrelines when apart (under 0.2 % for 0.5 mm legs 0.8 mm apart) and a 3-point Gauss average over both widths when closer than `WIDTH_RESOLVE` (2) times their summed widths (0.2-1.1 % at a shared corner; centrelines alone erred 2.4-12 %). Perpendicular conductors do not couple |
| 4 | Thin-walled tube (via barrel), coaxial tubes | `tube_self`, `tube_coaxial`, `via_partial` | Neumann integral on a circle; Rosa (1908) for the GMD of a circle | Wall much thinner than the radius (JLC's 18 um plating on a 0.3 mm hole: 0.12). A via barrel is the tube at mid-wall radius, drill/2 + plating/2 |
| 5 | Conductors over a ground plane | `image`, `segment_over_plane`, `loop_inductance(plane=True)` | Image theory: Paul, *Inductance: Loop and Partial* (Wiley-IEEE 2010); Ramo, Whinnery and Van Duzer | A perfectly conducting, solid plane that extends well past the loop; frequencies where the plane is thicker than a skin depth (3.6 MHz for 35 um copper, 19 MHz for 15.2 um). L = sum M(i, j) + sum M(i, image j) |
| 6 | Two vias across a plate pair | `cavity_pair` | Image theory between two plates (Paul 2010): a two-wire line of length d | L = 0.2 d ln(s^2/(r1 r2)) nH. Used where a loop's route crosses its own net's plane beyond the reference plane (a 4-layer board's 3V3 plane under GND) |

Kept as references, not used in a loop: Goldfarb and Pucel, IEEE MGWL 1(6), 135-137 (1991) (`via_goldfarb_pucel`),
and Johnson and Graham, *High-Speed Digital Design* (1993) ch. 7 (`via_johnson_graham`). They disagree with each
other and with the tube's partial inductance by factors of two to three for the same via; a via has no inductance of
its own outside a loop, which is why a loop is summed from partial inductances.

Outside its range a form raises `OutOfRange` with the stated fact and gives no number (an open chain, a conductor
under the plane, a chain broken off the plane, overlapping via pair).

## Why the number is an upper bound

Uniform current is one admissible distribution; at high frequency the current crowds to the surfaces and edges, which
is the energy minimum, so the uniform value bounds the high-frequency one from above. `loop_measure` adds a second
reason: each net step takes one route, and parallel copper lets the current divide. A budget check on the number is
conservative (L_true <= L_measured).

## Known answers (`tests/test_inductance.py`)

| Case | Published | pcbc | Error |
|---|---|---|---|
| Bar 100 x 1 x 1 mm (Grover's working formula; Rosa 1908 / Grover 1946) | 102.193 nH | 102.1722 nH | -0.020 % |
| Same bar, Rosa's GMD/AMD form | 102.1724 nH | 102.1722 nH | -1.6e-6 (the form's omitted (a/l)^2 term; 1e-10 with it) |
| Track 20 x 0.5 x 0.035 mm (Grover's working formula) | 19.2814 nH | 19.2839 nH | +0.013 % |
| Loop 100 x 50 mm of 1 x 1 mm bar (Grover's sum of Rosa's forms) | 254.878 nH | 254.8301 nH | -0.019 % |
| Two 1 x 1 x 100 mm bars 50 mm apart (Grover's parallel filaments) | 16.5120 nH | 16.5122 nH | +0.001 % |
| Johnson and Graham's via, 0.063 in long, 0.016 in across | 1.2 nH | 1.2023 nH | +0.19 % (published to 2 digits) |
| Round wire over a plane, h/r = 10, exact TEM (mu0/2pi) acosh(h/r) | 0.598645 nH/mm | 0.599146 nH/mm | +0.084 % (+1.6 % at h/r = 3) |
| Track over a plane, Hammerstad-Jensen TEM microstrip in air | 0.4255 / 0.8038 nH/mm | 0.4712 / 0.8525 nH/mm | +10.7 % / +6.0 % |

The last two rows are a physics difference, not a formula error: uniform current against the TEM's crowded one, the
upper bound above. (FastHenry, before it was removed under §0.4c, gave 102.172, 19.2838 and 254.831 nH for the first
three geometries.)

The formulas themselves are also pinned: Hoer and Love's f has the right sixth derivative (finite differences); the
decimal path catches the double-precision cancellation (100 x 0.1 x 0.0152 mm track, 1e-4 lost in double); Campbell
against Neumann's integral by quadrature to 1e-9; the tube's long limit and additivity; a via over its plane is half
the doubled tube; the 45-degree corner is width-resolved to 1.1 % of a 40-point reference; a trace and two vias over a
plane equals its independently summed terms; the plate pair against the two-tube long limit.

`tools/mutate_inductance.py` applies 32 mutations to a copy of the tree, each named in its test's docstring; all 32
are caught.

## On a routed board (`loop_measure`)

Every declared `Loop()` and every decoupling capacitor's loop (IC supply pad -> cap supply pad -> cap ground pad -> IC
ground pad) is measured on the emitted, filled board and recorded as `route.loop_inductance`: reported, never a gate
(the `L <= ripple/(di/dt)` budget has no `board.py` input yet). A net step is the shortest route through that net's
copper on the loop's side of its reference plane; a part step is a straight bar between the two pad centres (the part's
own ESL or package inductance is the datasheet's, not included). Each loop states its nH per step.

A loop gets a fact instead of a number when a closed form does not hold: no copper joins two stations on the loop's
side of its plane, stations on two sides of a plane, or more than `DISPLACED_MAX` (5 %) of the ideal return current
(sampled `LORENTZ_REACH` = 5 h either side of each track, 87 % of the image current) or of a plate pair's field over
no copper. The fact names the nearest uncovered point. A via or through-hole pad of another net is an antipad counted
as copper (`ANTIPAD_MM` 0.3); slots, voids and edges still count.

Measured when the method landed: node's 8 decap loops 1.50-3.07 nH (four through the plate pair); c3_usb's 6 stay
facts (its B.Cu pour is cut by B.Cu tracks or ends within 5 h of each loop).

## Against openEMS

`tests/test_inductance_openems.py` runs a loop exported by `openems_case` through the executable `PCBC_OPENEMS_DRIVER`
names (openEMS is GPL-3: its own process, §0.4b) and skips while that is unset. The driver is `tools/openems-inductance`,
which runs `tools/openems_inductance.py` in openEMS's own venv (`PCBC_OPENEMS_PY`, default `~/tools/openems/venv`;
openEMS 0.37.0 is installed and known-answer tested, `docs/tools-kat.md`: its 100 x 50 mm loop extrapolates to
254.500 nH, -0.15 % from Grover). What it builds, all stated in its output's `notes`:

- conductors PEC: a bar a box (axis-aligned, carried w/2 past each end so corners and via tops join), a tube a cylinder;
  PEC carries its current on its surfaces, so openEMS's answer is the **high-frequency limit**, the one pcbc's uniform
  current bounds from above;
- the plane the PEC bottom boundary at z = 0, the box the case's plane extent plus 8 PML cells, 10 mm of air above;
- a 50 ohm lumped port in the case's 0.1 mm gap mid conductor `port`; no de-embedding (the gap's copper is missing);
- L the intercept of omega/Im(Z) against omega^2 over 0.25-1 GHz (the self-resonance's term fitted out);
- cells of (narrowest conductor)/n over the loop's box, n = 2 and 4, extrapolated as 2 L(4) - L(2) (FDTD's loop
  inductance converges at first order, the tools-kat openEMS loop's method); `exact_endcriteria`, so a run is
  deterministic.

Measured 2026-10-26, err = (pcbc - openEMS) / openEMS:

| Case | pcbc | openEMS L(2) / L(4) | openEMS 2 L(4) - L(2) | err | openEMS run |
|---|---|---|---|---|---|
| decap_4l: 4 mm 3V3 track, capacitor, GND via at each end (4-layer, h 0.2279 mm) | 2.8271 nH | 2.1223 / 2.2453 nH | 2.3684 nH | +19.4 % | 22.5 min |
| track_10mm_4l: 10 mm x 0.2 mm track over the plane, a via at each end | 4.3979 nH | 3.8564 / 3.8953 nH | 3.9341 nH | +11.8 % | 29.4 min |

(Run times: both cases at once on a shared machine, load average about 20 on 8 cores.) pcbc is the higher on both, as
the upper bound says, by more than the 6-12 % the TEM microstrip comparison above suggested beforehand, most on the
short decap loop. So a budget checked against pcbc's number is conservative by 12-19 % on these geometries, against
the high-frequency limit. The test pins each err to one percentage point and asserts pcbc above openEMS.
