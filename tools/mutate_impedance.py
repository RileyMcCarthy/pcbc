"""The mutation run of the impedance thickness corrections (`docs/impedance.md`): each mutation of
`src/pcbc/stackup.py` is applied to a copy of the tree in a temporary directory, the tests it names are run, and the
mutation must make them fail. The working tree is never written.

    python tools/mutate_impedance.py            # prints one line per mutation; exits 1 if any survives
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
S = "src/pcbc/stackup.py"
T = "tests/test_impedance.py"

M = [
 ("Z1 sidewall term without er", S, "    dt = th / (g * er)\n", "    dt = th / g\n", [T+"::test_jansens_widths"]),
 ("Z2 even mode keeps the whole widening", S, "du_e = du * (1.0 - 0.5 * math.exp(-0.69 * du / dt))", "du_e = du", [T+"::test_jansens_widths"]),
 ("Z3 odd mode without the sidewall term", S, "return u + du_e, u + du_e + dt", "return u + du_e, u + du_e", [T+"::test_the_coupled_pair_with_copper_is_within_5_percent_of_openems"]),
 ("Z4 odd mode at the even width", S, "zo, eps_o = _kj_odd(uo, g, er)", "zo, eps_o = _kj_odd(ue, g, er)", [T+"::test_the_coupled_pair_with_copper_is_within_5_percent_of_openems"]),
 ("Z5 no air-filled widening in eps", S, "ue1, uo1 = _coupled_widths(u, g, th, 1.0)", "ue1, uo1 = ue, uo", [T+"::test_the_mode_permittivities_carry_the_air_filled_widening"]),
 ("Z6 thickness ignored (bare u)", S, "    ue, uo = _coupled_widths(u, g, th, er)\n", "    ue, uo = u, u\n", [T+"::test_the_coupled_pair_with_copper_is_within_5_percent_of_openems"]),
 ("Z7 7628 bias left at the old fit", S, "z_bias_diff=0.8836,", "z_bias_diff=0.8532,", [T+"::test_jlcs_rows_read_no_worse_than_before"]),
 ("Z8 bare_z0 drops the CPWG copper", S, "cpwg(w_mm, pour_gap, h, er, t)", "cpwg(w_mm, pour_gap, h, er)", [T+"::test_the_cpwg_past_its_range_and_its_report"]),
 ("Z9 Gupta 1.25 -> 1.0", S, "(1.25 * t / math.pi)", "(1.0 * t / math.pi)", [T+"::test_guptas_widening"]),
 ("Z10 slot narrowed by D/2 not D", S, "k1 = (w + d) / (w + 2.0 * s - d)", "k1 = (w + d) / (w + 2.0 * s)", [T+"::test_the_grounded_cpw_with_copper_is_within_5_percent_of_openems"]),
 ("Z11 dielectric half widened too", S, "    q3 = _k_ratio(k3)\n", "    q3 = _k_ratio(math.tanh(math.pi * (w + d) / (4.0 * h)) / math.tanh(math.pi * (w + 2.0 * s - d) / (4.0 * h)))\n", [T+"::test_the_grounded_cpw_with_copper_is_within_5_percent_of_openems"]),
 ("Z12 slot floor removed", S, "d = min(gupta_cpw_delta(w, t), (1.0 - CPWG_SLOT_FLOOR) * s)", "d = gupta_cpw_delta(w, t)", [T+"::test_a_cpwg_width_solve_with_thick_copper_and_a_narrow_slot_stays_monotone"]),
 ("Z13 CPWG ignores thickness", S, "    d = min(gupta_cpw_delta", "    d = 0.0 * min(gupta_cpw_delta", [T+"::test_the_grounded_cpw_with_copper_is_within_5_percent_of_openems"]),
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
