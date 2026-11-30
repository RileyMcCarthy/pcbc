"""The mutation run of the inner loop's inductance method (`docs/direction.md` §0.4c): each mutation of
`src/pcbc/inductance.py` or `src/pcbc/loop_measure.py` is applied to a copy of the tree in a temporary directory, the
tests it names are run, and the mutation must make them fail. The working tree is never written.

    python tools/mutate_inductance.py            # prints one line per mutation; exits 1 if any survives
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
I, L = "src/pcbc/inductance.py", "src/pcbc/loop_measure.py"
TI, TL, TO = "tests/test_inductance.py", "tests/test_loop_measure.py", "tests/test_inductance_openems.py"

M = [
 ("M1 _hl_f atan term added", I, "        s -= x * y * z * (z2 * math.atan(", "        s += x * y * z * (z2 * math.atan(", [TI+"::test_bar_100x1x1_against_grover_and_rosa"]),
 ("M2 _axis signs + + - -", I, "((v0, 1), (v1, -1), (v2, 1), (v3, -1))", "((v0, 1), (v1, 1), (v2, -1), (v3, -1))", [TI+"::test_track_20x0_5x0_035"]),
 ("M3 each mutual pair once", I, "muts.append(2.0 * m)", "muts.append(1.0 * m)", [TI+"::test_rectangular_loop_100x50"]),
 ("M4 vertical offset to the widths", I, "_dot(lat, across), _dot(lat, up))", "_dot(lat, up), _dot(lat, across))", [TI+"::test_parallel_bars_mutual_against_grover_filaments"]),
 ("M5 never fall back to decimal", I, "HL_FLOAT_TOL = 1e-7", "HL_FLOAT_TOL = 1e9", [TI+"::test_decimal_path_agrees_and_catches_cancellation"]),
 ("M6 Campbell without its atan", I, "        out -= d / sn * math.atan(", "        out -= 0.0 * d / sn * math.atan(", [TI+"::test_campbell_against_quadrature"]),
 ("M7 tube log ln min", I, "* math.log(max(r1, r2))", "* math.log(min(r1, r2))", [TI+"::test_tube_long_limit_and_additivity"]),
 ("M8 via at drill/2", I, "return tube_self(length, drill / 2.0 + plating / 2.0)", "return tube_self(length, drill / 2.0)", [TI+"::test_via_partial_uses_the_mid_wall_radius"]),
 ("M9 image keeps the mirrored direction", I, "a=(c.b[0], c.b[1], -c.b[2]), b=(c.a[0], c.a[1], -c.a[2])", "a=(c.a[0], c.a[1], -c.a[2]), b=(c.b[0], c.b[1], -c.b[2])",
  [TI+"::test_round_wire_over_plane_against_the_exact_tem", TI+"::test_a_via_over_its_plane_is_half_the_doubled_tube"]),
 ("M10 centrelines always", I, "WIDTH_RESOLVE = 2.0", "WIDTH_RESOLVE = 0.0", [TI+"::test_corner_of_a_45_degree_bend_is_width_resolved"]),
 ("M11 closure check removed", I, "        if gap > tol and not (plane and", "        if False and gap > tol and not (plane and", [TI+"::test_a_loop_that_does_not_close_is_a_fact"]),
 ("M12 images left out", I, "mut, img = math.fsum(muts), math.fsum(imgs)", "mut, img = math.fsum(muts), 0.0 * math.fsum(imgs)", [TI+"::test_a_trace_and_two_vias_over_a_plane"]),
 ("M13 f's polynomial 1/30", I, "* r / 60.0", "* r / 30.0", [TI+"::test_hoer_love_f_has_the_right_sixth_derivative"]),
 ("M14 Johnson-Graham ln(2h/d)", I, "math.log(4.0 * h_in / d_in)", "math.log(2.0 * h_in / d_in)", [TI+"::test_johnson_graham_via_example"]),
 ("M15 segment_over_plane adds the image", I, "return mutual(bar, bar) + mutual(bar, image(bar))", "return mutual(bar, bar) - mutual(bar, image(bar))", [TI+"::test_track_over_plane_against_hammerstad_jensen"]),
 ("M16 openems case without its plane", I, "if plane else None,", "if False else None,", [TO+"::test_the_case_is_complete_data"]),
 ("L1 no via-to-plane edge", L, "if plane_net == net and side.plane[1] in span and here:", "if False and plane_net == net and side.plane[1] in span and here:", [TL+"::test_a_decap_loop_is_its_route_the_parts_and_the_plane"]),
 ("L2 route ignores banned edges", L, "            if e in banned:\n                continue", "            if False:\n                continue", [TL+"::test_a_decap_loop_is_its_route_the_parts_and_the_plane"]),
 ("L3 a contact costs nothing", L, '"contact", (lay, p, G.nodes[m][1:], w), d)', '"contact", (lay, p, G.nodes[m][1:], w), 0.0)', [TL+"::test_a_short_jog_is_copper_not_a_free_hop"]),
 ("L4 second route never searched", L, "other = _route(G, a, b, banned) is not None", "other = False", [TL+"::test_parallel_copper_is_named_and_the_number_stays_an_upper_bound"]),
 ("L5 displaced check removed", L, "        if disp > DISPLACED_MAX:", "        if False:", [TL+"::test_a_plane_that_does_not_reach_under_the_loop_withholds_the_number"]),
 ("L6 layers past the plane allowed", L, "        if v > 0:\n            h[lay] = round(v, 6)", "        h[lay] = round(abs(v), 6)", [TL+"::test_a_route_through_another_layer_is_outside_the_model"]),
 ("L7 a Loop() names no parts", L, "        named.update(lp.parts)", "        pass", [TL+"::test_a_declared_loop_names_its_parts_out_of_the_guess"]),
 ("M17 cavity_pair with ln(s/(r1 r2))", I, "math.log(s * s / (r1 * r2))", "math.log(s / (r1 * r2))", [TI+"::test_a_via_pair_across_a_plate_pair_is_a_two_wire_line"]),
 ("M18 cross image pairs counted once", I, "imgs.append(m if i == j else 2.0 * m)", "imgs.append(m)", [TI+"::test_a_trace_and_two_vias_over_a_plane"]),
 ("L9 pass-through cut removed", L, "            if 0.0 < t < 1.0 and q != a and q != b and _pad_inside(g, lay, q):", "            if False:", [TL+"::test_a_track_that_runs_through_both_pads_joins_them"]),
 ("L10 plate-pair term left out", L, "res.nh + cav_nh,", "res.nh,", [TL+"::test_a_route_through_its_own_plane_beyond_the_reference_adds_the_plate_pair"]),
 ("L11 plate coverage check removed", L, "        if frac > DISPLACED_MAX:", "        if False:", [TL+"::test_a_plate_pair_that_does_not_reach_between_the_vias_withholds_the_number"]),
 ("L12 antipads not counted as copper", L, "        got = board.edge_index[key] = _Discs(discs)", "        got = board.edge_index[key] = _Discs([])", [TL+"::test_a_route_through_its_own_plane_beyond_the_reference_adds_the_plate_pair"]),
 ("M19 the sections' average over 8", I, "    return tot / 16.0", "    return tot / 8.0", [TI+"::test_bars_apart_are_averaged_to_the_exact_sum"]),
 ("M20 APART = 0 (every cancelling pair averaged)", I, "APART = 3.0", "APART = 0.0", [TI+"::test_decimal_path_agrees_and_catches_cancellation"]),
 ("L8 side check removed", L, "        if not (g.cu_layers & set(side.height)):", "        if False:", [TL+"::test_a_station_on_the_far_side_of_the_plane_is_a_fact"]),
]


def main() -> int:
    survived = 0
    with tempfile.TemporaryDirectory(prefix="pcbc-mutate-") as tmp:
        for name, f, old, new, tests in M:
            work = Path(tmp) / "tree"
            shutil.rmtree(work, ignore_errors=True)
            shutil.copytree(ROOT / "src", work / "src")
            shutil.copytree(ROOT / "tests", work / "tests", ignore=shutil.ignore_patterns("fixtures", "__pycache__"))
            (work / "tests" / "fixtures").symlink_to(ROOT / "tests" / "fixtures")
            shutil.copy(ROOT / "pyproject.toml", work / "pyproject.toml")
            p = work / f
            text = p.read_text()
            if text.count(old) != 1:
                print(f"{name}: the pattern occurs {text.count(old)} times; fix the mutation")
                survived += 1
                continue
            p.write_text(text.replace(old, new))
            r = subprocess.run([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "-x", *tests], cwd=work,
                               env={"PYTHONPATH": str(work / "src"), "PATH": "/usr/bin:/bin"}, capture_output=True, text=True, timeout=900)
            last = (r.stdout.strip().splitlines() or [""])[-1]
            killed = r.returncode == 1
            survived += not killed
            print(f"{name}: {'killed' if killed else 'SURVIVED (rc ' + str(r.returncode) + ')'} ({last})", flush=True)
    return 1 if survived else 0


if __name__ == "__main__":
    sys.exit(main())
