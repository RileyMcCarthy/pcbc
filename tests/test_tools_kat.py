"""Known-answer tests for the external tools pcbc may adopt (audit A3; docs/direction.md §0.2: a tool is adopted only
after a known-answer test against a reference value from a published source). Results and verdicts: docs/tools-kat.md.

Every tool runs as its own process (docs/direction.md §0.4b: GPL tools are never imported into pcbc's process, and
pcbc has no numpy), from the path in its environment variable, else its install under ~/tools:

    PCBC_SKRF_PY      scikit-rf's interpreter                     ~/tools/skrf/venv/bin/python
    PCBC_PADNE        padne's venv (or its interpreter)           ~/tools/padne/venv   (solver only: no KiCad on macOS)
    PCBC_PADNE_RUN    padne + KiCad 10 in a container             ~/tools/padne-container/padne-run   (the KiCad path)
    PCBC_OPENEMS_PY   openEMS v0.37.0's venv (or interpreter)     ~/tools/openems/venv
    PCBC_GERBER2EMS_PY  gerber2ems's venv (or interpreter): the   ~/tools/openems/venv-g2e
                      openEMS commit gerber2ems pins (it fails on v0.37.0, docs/tools-kat.md)
    PCBC_GERBV        the directory of the gerbv gerber2ems runs  ~/tools/openems/gerbv/bin
    PCBC_FREEROUTING  the Freerouting CLI binary                  ~/tools/freerouting/freerouting-cli

A test whose tool is absent is skipped and says which path it looked at; a padne-run that cannot run here (Docker not
running, image not built) is skipped with the reason it gives. The references are computed here in plain Python from
the cited closed forms, never by the tool under test. Set PCBC_TOOLS_KAT_REPORT=path.json to write every case's answer,
reference, error and run time (the source of docs/tools-kat.md's table). The openEMS cases are FDTD runs of minutes
each (docs/tools-kat.md has the times); `-k "not openems and not gerber2ems"` leaves them out.
"""

from __future__ import annotations

import json
import math
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

import pytest

FIX = Path(__file__).resolve().parent / "fixtures" / "tools_kat"
sys.path.insert(0, str(FIX))

import make_boards as kb  # noqa: E402

TOOLS = Path.home() / "tools"


def _path(env: str, default: Path) -> Path:
    return Path(os.environ.get(env) or default)


def _python(env: str, default_venv: Path) -> Path:
    """A venv directory or an interpreter, from `env`; the interpreter it names."""
    p = _path(env, default_venv)
    return p / "bin" / "python" if p.is_dir() else p


SKRF_PY = _path("PCBC_SKRF_PY", TOOLS / "skrf" / "venv" / "bin" / "python")
PADNE_PY = _python("PCBC_PADNE", TOOLS / "padne" / "venv")
OPENEMS_PY = _python("PCBC_OPENEMS_PY", TOOLS / "openems" / "venv")
G2E_PY = _python("PCBC_GERBER2EMS_PY", TOOLS / "openems" / "venv-g2e")
GERBV_DIR = _path("PCBC_GERBV", TOOLS / "openems" / "gerbv" / "bin")
PADNE_RUN = _path("PCBC_PADNE_RUN", TOOLS / "padne-container" / "padne-run")
FREEROUTING = _path("PCBC_FREEROUTING", TOOLS / "freerouting" / "freerouting-cli")

RHO_OHM_MM = kb.RHO_OHM_M * 1e3  # 1.72e-5 ohm mm
T_CU = kb.CU_MM
MU0_GROVER = 4e-7 * math.pi  # Rosa/Grover's 0.002 uH/cm is mu0/2pi with the classical mu0 = 4 pi 1e-7
MU0 = 1.25663706212e-6  # CODATA 2018; scikit-rf's eta0 comes from scipy.constants (CODATA 2022 in scipy 1.17),
# 7e-10 apart, far inside every tolerance below
EPS0 = 8.8541878128e-12
ETA0 = math.sqrt(MU0 / EPS0)

_REPORT: list[dict] = []


def _record(tool: str, case: str, answer: float, reference: float, unit: str, seconds: float, **extra) -> float:
    err = (answer - reference) / reference
    _REPORT.append({"tool": tool, "case": case, "answer": answer, "reference": reference, "unit": unit,
                    "rel_error": err, "seconds": round(seconds, 3), **extra})
    return err


@pytest.fixture(scope="module", autouse=True)
def _write_report():
    yield
    out = os.environ.get("PCBC_TOOLS_KAT_REPORT")
    if out and _REPORT:
        Path(out).write_text(json.dumps(_REPORT, indent=1) + "\n")


def _need(path: Path, name: str, env: str) -> None:
    if not path.exists():
        pytest.skip(f"{name} not installed: nothing at {path} (set {env})")


def _run(cmd: list, cwd: Path, timeout: float = 600) -> tuple[subprocess.CompletedProcess, float]:
    t0 = time.perf_counter()
    p = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=True, text=True, timeout=timeout)
    return p, time.perf_counter() - t0


def _driver(py: Path, driver: str, *args: str, cwd: Path) -> tuple[dict, float]:
    """Run a fixture driver in the tool's interpreter (`-I`: isolated, nothing from cwd or the environment's
    PYTHONPATH); its last stdout line is the JSON answer."""
    p, dt = _run([py, "-I", FIX / driver, *args], cwd=cwd)
    assert p.returncode == 0, f"{driver} failed ({p.returncode}):\n{p.stderr[-3000:]}"
    return json.loads(p.stdout.strip().splitlines()[-1]), dt


# =============================================================================================================
# scikit-rf: microstrip (Hammerstad-Jensen) and grounded coplanar waveguide (Ghione-Naldi)
# =============================================================================================================


def pozar_microstrip(w_over_d: float, er: float) -> tuple[float, float]:
    """Pozar, Microwave Engineering, 4th ed. (Wiley 2012), §3.8: eps_e and Z0 of a microstrip, zero thickness,
    quasi-static (the analysis formulas of the section)."""
    ee = (er + 1) / 2 + (er - 1) / 2 / math.sqrt(1 + 12 / w_over_d)
    if w_over_d <= 1:
        z0 = 60 / math.sqrt(ee) * math.log(8 / w_over_d + w_over_d / 4)
    else:
        z0 = 120 * math.pi / (math.sqrt(ee) * (w_over_d + 1.393 + 0.667 * math.log(w_over_d + 1.444)))
    return z0, ee


def pozar_synthesis(z0: float, er: float) -> float:
    """Pozar §3.8's synthesis formula: W/d for a given Z0 (the A branch, W/d < 2)."""
    a = z0 / 60 * math.sqrt((er + 1) / 2) + (er - 1) / (er + 1) * (0.23 + 0.11 / er)
    return 8 * math.exp(a) / (math.exp(2 * a) - 2)


def hj_microstrip(w: float, h: float, t: float | None, er: float) -> tuple[float, float]:
    """Hammerstad & Jensen, "Accurate Models for Microstrip Computer-Aided Design", IEEE MTT-S Int. Microwave Symp.
    Digest, 1980, pp. 407-409: Z0 and eps_eff with the strip-thickness correction, quasi-static. Transcribed from the
    paper's equations, not from scikit-rf."""

    def z01(u: float) -> float:
        f = 6 + (2 * math.pi - 6) * math.exp(-((30.666 / u) ** 0.7528))
        return ETA0 / (2 * math.pi) * math.log(f / u + math.sqrt(1 + (2 / u) ** 2))

    def ee(u: float) -> float:
        a = 1 + math.log((u**4 + (u / 52) ** 2) / (u**4 + 0.432)) / 49 + math.log(1 + (u / 18.1) ** 3) / 18.7
        b = 0.564 * ((er - 0.9) / (er + 3)) ** 0.053
        return (er + 1) / 2 + (er - 1) / 2 * (1 + 10 / u) ** (-a * b)

    u = w / h
    du1 = 0.0
    if t:
        tn = t / h
        du1 = tn / math.pi * math.log(1 + 4 * math.e / (tn / math.tanh(math.sqrt(6.517 * u)) ** 2))
    dur = du1 * (1 + 1 / math.cosh(math.sqrt(er - 1))) / 2
    u1, ur = u + du1, u + dur
    e = ee(ur)
    return z01(ur) / math.sqrt(e), e * (z01(u1) / z01(ur)) ** 2


def ellipk(k: float) -> float:
    """Complete elliptic integral of the first kind K(k) (modulus k), by the arithmetic-geometric mean: exact to
    machine precision."""
    a, b = 1.0, math.sqrt(1 - k * k)
    while abs(a - b) > 1e-15 * a:
        a, b = (a + b) / 2, math.sqrt(a * b)
    return math.pi / (2 * a)


def ghione_naldi_cpwg(w: float, s: float, h: float, er: float) -> tuple[float, float]:
    """Ghione & Naldi, "Parameters of coplanar waveguides with lower common planes", Electronics Letters 19(18),
    1983, pp. 734-735: conductor-backed CPW (centre strip w, gaps s, substrate h, infinitely wide side grounds),
    zero thickness. k1 = w/(w+2s), k3 = tanh(pi w/4h)/tanh(pi(w+2s)/4h);
    eps_eff = (1 + er q)/(1 + q), q = [K(k3)/K(k3')]/[K(k1)/K(k1')]; Z0 = 60 pi/sqrt(eps_eff)/(K(k1)/K(k1') + K(k3)/K(k3'))."""

    def ratio(k: float) -> float:
        return ellipk(k) / ellipk(math.sqrt(1 - k * k))

    k1 = w / (w + 2 * s)
    k3 = math.tanh(math.pi * w / (4 * h)) / math.tanh(math.pi * (w + 2 * s) / (4 * h))
    r1, r3 = ratio(k1), ratio(k3)
    e = (r1 + er * r3) / (r1 + r3)
    return ETA0 / 2 / (r1 + r3) / math.sqrt(e), e


# Pozar, Example 3.7: a 50 ohm line on 0.5 mm alumina (er 9.9). His synthesis gives W/d = 0.9657 (W = 0.483 mm) and
# eps_e = 6.665. Those printed numbers are the reference; the formulas above reproduce them (the citation is checked).
POZAR = {"z0": 50.0, "ep_reff": 6.665, "h": 0.5e-3, "w": 0.483e-3, "er": 9.9}

MLINES = {  # name: (w, h, t, er), metres
    "fr4_1v6_w3_t0": (3.0e-3, 1.6e-3, None, 4.5),
    "fr4_1v6_w3_t35": (3.0e-3, 1.6e-3, 35e-6, 4.5),
    "thin_0v2_w0v35_t35": (0.35e-3, 0.2e-3, 35e-6, 4.5),
}
CPWGS = {  # name: (w, s, h, er), metres
    "cpwg_w0v3_s0v15_h0v2": (0.3e-3, 0.15e-3, 0.2e-3, 4.5),
    "cpwg_w1_s0v2_h1v5": (1.0e-3, 0.2e-3, 1.5e-3, 4.5),
}


def test_pozar_reference_reproduces_its_printed_numbers():
    """The cited example, recomputed from Pozar's own formulas: the synthesis gives W/d 0.9657 for 50 ohm and the
    analysis gives eps_e 6.665 there. Pozar's analysis formula returns 49.8 ohm at that W/d, not 50: his synthesis
    and analysis closed forms disagree by 0.4 %, which is why the scikit-rf comparison below is held to 1 %."""
    wd = pozar_synthesis(POZAR["z0"], POZAR["er"])
    assert wd == pytest.approx(0.9657, abs=1e-4)
    z0, ee = pozar_microstrip(POZAR["w"] / POZAR["h"], POZAR["er"])
    assert ee == pytest.approx(POZAR["ep_reff"], abs=1e-3)
    assert z0 == pytest.approx(49.80, abs=0.01)


def test_skrf_microstrip_pozar_example(tmp_path):
    """scikit-rf's MLine (Hammerstad-Jensen) on Pozar's Example 3.7 line: within 1 % of the textbook's 50 ohm and
    6.665. Pozar's formulas are the older, simpler closed forms, so a sub-percent difference is the models', not
    the translation's (the next test pins the translation to 1e-6)."""
    _need(SKRF_PY, "scikit-rf", "PCBC_SKRF_PY")
    case = [{"kind": "mline", "w": POZAR["w"], "h": POZAR["h"], "t": None, "ep_r": POZAR["er"]}]
    out, dt = _driver(SKRF_PY, "skrf_driver.py", json.dumps(case), cwd=tmp_path)
    r = out["results"][0]
    ez = _record("scikit-rf " + out["skrf"], "MLine Z0, Pozar Ex. 3.7", r["z0"], POZAR["z0"], "ohm", dt)
    ee = _record("scikit-rf " + out["skrf"], "MLine eps_eff, Pozar Ex. 3.7", r["ep_reff"], POZAR["ep_reff"], "", dt)
    assert abs(ez) < 0.01 and abs(ee) < 0.01, (r, ez, ee)


def test_skrf_microstrip_matches_hammerstad_jensen(tmp_path):
    """MLine(model='hammerstadjensen') against the 1980 paper's equations, with and without the thickness term."""
    _need(SKRF_PY, "scikit-rf", "PCBC_SKRF_PY")
    cases = [{"kind": "mline", "w": w, "h": h, "t": t, "ep_r": er} for w, h, t, er in MLINES.values()]
    out, dt = _driver(SKRF_PY, "skrf_driver.py", json.dumps(cases), cwd=tmp_path)
    for (name, geo), r in zip(MLINES.items(), out["results"]):
        z0, ee = hj_microstrip(*geo)
        assert abs(_record("scikit-rf " + out["skrf"], f"MLine Z0 {name}", r["z0"], z0, "ohm", dt)) < 1e-6
        assert abs(_record("scikit-rf " + out["skrf"], f"MLine eps_eff {name}", r["ep_reff"], ee, "", dt)) < 1e-6


def test_skrf_grounded_cpw_matches_ghione_naldi(tmp_path):
    """CPW(has_metal_backside=True) against Ghione-Naldi's closed form with exact elliptic integrals. scikit-rf uses
    Hilberg's approximation of K/K' (2 ppm), so 1e-5 is the bound."""
    _need(SKRF_PY, "scikit-rf", "PCBC_SKRF_PY")
    cases = [{"kind": "cpwg", "w": w, "s": s, "h": h, "t": None, "ep_r": er} for w, s, h, er in CPWGS.values()]
    out, dt = _driver(SKRF_PY, "skrf_driver.py", json.dumps(cases), cwd=tmp_path)
    for (name, geo), r in zip(CPWGS.items(), out["results"]):
        z0, ee = ghione_naldi_cpwg(*geo)
        assert abs(_record("scikit-rf " + out["skrf"], f"CPWG Z0 {name}", r["z0"], z0, "ohm", dt)) < 1e-5
        assert abs(_record("scikit-rf " + out["skrf"], f"CPWG eps_eff {name}", r["ep_reff"], ee, "", dt)) < 1e-5


# =============================================================================================================
# DC resistance of copper: R = rho L / (w t), rho = 1.72e-8 ohm m, t = 35 um
# =============================================================================================================

STRIP_R = RHO_OHM_MM * kb.STRIP_L / (kb.STRIP_W * T_CU)  # 0.024080 ohm
PLANE_R = RHO_OHM_MM * kb.PLANE_L / (kb.PLANE_W * T_CU)  # 0.00093371 ohm


def test_fixture_boards_are_the_generator_output():
    for rel, text in kb.files().items():
        assert (FIX / rel).read_text() == text, f"{rel} differs from make_boards.py's output: rerun it"


def _pinned_rect(x0: float, x1: float, y0: float, y1: float, n: int = 41):
    """A rectangle whose short edges carry n interior pin points each (polygon vertices, as padne needs)."""
    ys = [y0 + (y1 - y0) * (i + 1) / (n + 1) for i in range(n)]
    left, right = [[x0, y] for y in ys], [[x1, y] for y in ys]
    ring = [[x0, y0], [x1, y0], *right, [x1, y1], [x0, y1], *left[::-1]]
    return ring, left, right


SHEETS = {  # the copper between the pads' inner edges of each board, both short edges pinned equipotential
    "strip": (_pinned_rect(kb.STRIP_X0 + kb.STRIP_PAD / 2, kb.STRIP_X1 - kb.STRIP_PAD / 2,
                           kb.STRIP_Y - kb.STRIP_W / 2, kb.STRIP_Y + kb.STRIP_W / 2), STRIP_R),
    "plane": (_pinned_rect(kb.PLANE_X0 + kb.PLANE_PAD, kb.PLANE_X1 - kb.PLANE_PAD, kb.PLANE_Y0, kb.PLANE_Y1), PLANE_R),
}
SHEET_G = T_CU / RHO_OHM_MM  # sheet conductance, S


@pytest.mark.parametrize("case", sorted(SHEETS))
def test_padne_solver_dc_resistance(case, tmp_path):
    """padne's mesher and FEM solver on the same copper given directly (no KiCad: see the next test), each pad's
    inner edge pinned equipotential by 0 V sources as padne's own sheet-resistance test does."""
    _need(PADNE_PY, "padne", "PCBC_PADNE")
    (ring, left, right), r = SHEETS[case]
    spec = {"polygon": ring, "pins_a": left, "pins_b": right, "amps": 1.0, "conductance": SHEET_G}
    out, dt = _driver(PADNE_PY, "padne_driver.py", "sheet", json.dumps(spec), cwd=tmp_path)
    err = _record("padne " + out["padne"], f"R {case} (solver, pinned edges)", abs(out["v_a"] - out["v_b"]), r, "ohm",
                  dt, solve_s=round(out["seconds"], 3), vertices=out["vertices"])
    assert abs(err) < 1e-3, out


def _padne_run(pro: Path, *args: str, cwd: Path) -> tuple[dict, float]:
    """padne on a KiCad project through padne-run (padne and KiCad 10 in a Linux container: padne's KiCad reader needs
    a pcbnew that imports in Python >= 3.10, which KiCad for macOS does not ship). The project directory is mounted
    read-only and the container has no network. (its JSON answer, the wall time of the run, container start and exit
    included). padne-run's exit status 3 is "cannot run here" (no Docker, Docker not running, image not built): a skip
    with its reason."""
    _need(PADNE_RUN, "padne-run (padne in its container)", "PCBC_PADNE_RUN")
    p, dt = _run([PADNE_RUN, pro, *args], cwd=cwd, timeout=1200)
    lines = p.stdout.strip().splitlines()
    try:
        out = json.loads(lines[-1]) if lines else {}
    except json.JSONDecodeError:
        out = {}
    if p.returncode == 3 and "unavailable" in out:
        pytest.skip(f"padne-run cannot run here: {out['unavailable']}")
    said = f"{out.get('error') or p.stdout[-2000:]}\n{out.get('traceback', '')}{p.stderr[-2000:]}"
    assert p.returncode == 0 and "error" not in out and out, f"padne-run failed ({p.returncode}): {said}"
    return out, dt


def _probe_args(points) -> list[str]:
    return [a for x, y in points for a in ("--probe", f"{x:.6f},{y:.6f},F.Cu")]


SECTION_N = 20


def _section(at, along: str, w: float) -> list[tuple[float, float]]:
    """SECTION_N points across a strip of width `w` running `along` "x" or "y", centred on `at`: the midpoint rule.
    Averaged, they give the cross-section's mean potential, which is exactly the one-dimensional solution: every other
    term of a strip's potential is cos(n pi s / w) across it (n >= 1), whose mean is zero, and the midpoint rule
    integrates those exactly for n < 2 * SECTION_N. So a point contact's spreading does not reach the comparison, as
    it does on the centreline (the plane's centreline drop between x = 26 and 34 mm reads +0.97 %, its sections'
    3.9e-5)."""
    x, y = at
    offs = [-w / 2 + (k + 0.5) * w / SECTION_N for k in range(SECTION_N)]
    return [(x, y + o) for o in offs] if along == "x" else [(x + o, y) for o in offs]


def _means(out: dict, n_sections: int) -> list[float]:
    vs = [p["v"] for p in out["probes"]]
    assert len(vs) == n_sections * SECTION_N, len(vs)
    return [sum(vs[k * SECTION_N:(k + 1) * SECTION_N]) / SECTION_N for k in range(n_sections)]


def _f_cu(out: dict) -> dict:
    return next(layer for layer in out["layers"] if layer["name"] == "F.Cu")


def _padne_name(out: dict) -> str:
    return f"padne {out['padne']} (container, KiCad {out['kicad']})"


PADNE_PROBES = {  # two cross-sections (centre, strip width), the drop between them at 1 A, the copper's area
    "strip": ([(20.0, kb.STRIP_Y), (50.0, kb.STRIP_Y)], kb.STRIP_W, RHO_OHM_MM * 30.0 / (kb.STRIP_W * T_CU),
              (kb.STRIP_X1 - kb.STRIP_X0 + kb.STRIP_PAD) * kb.STRIP_W),
    "plane": ([(26.0, 20.0), (34.0, 20.0)], kb.PLANE_W, RHO_OHM_MM * 8.0 / (kb.PLANE_W * T_CU),
              (kb.PLANE_X1 - kb.PLANE_X0) * kb.PLANE_W),
}


@pytest.mark.parametrize("case", sorted(PADNE_PROBES))
def test_padne_kicad_dc_drop(case, tmp_path):
    """padne's own path, run in its container (padne-run): the KiCad project (pcbnew reads the board, the schematic's
    `!padne CURRENT` drives 1 A J2 to J1, `!padne COPPER` sets 1/rho). padne connects an SMD pad at its centre point,
    so the pad-to-pad drop carries a mesh-dependent contact term (docs/tools-kat.md); the known answer is the drop
    between the mean potentials of two cross-sections (`_section`), I rho dx / (w t). The board's saved copper is read as written
    (the plane's fill is in the file); padne's copper area and sheet conductance are checked first, so a wrong read
    cannot pass on a right gradient."""
    centres, w, ref, area = PADNE_PROBES[case]
    probes = [p for c in centres for p in _section(c, "x", w)]
    out, dt = _padne_run(FIX / case / f"{case}.kicad_pro", *_probe_args(probes), cwd=tmp_path)
    cu = _f_cu(out)
    assert cu["conductance"] == pytest.approx(SHEET_G, rel=1e-6), "padne's sheet conductance is not sigma * 35 um"
    assert cu["area_mm2"] == pytest.approx(area, rel=2e-3), (cu, "padne did not read the board's copper")
    v0, v1 = _means(out, 2)
    # `CURRENT f=J2.1 t=J1.1` draws the current out of the copper at J2 and returns it at J1: it flows J1 -> J2 in
    # the copper, so the probe nearer J1 is the higher potential
    assert v0 > v1, (v0, v1, "the current does not flow J1 -> J2 in the copper")
    err = _record(_padne_name(out), f"dV {case} (KiCad path, two cross-sections)", v0 - v1, ref, "V", dt,
                  load_s=round(out["seconds"]["load"], 3), solve_s=round(out["seconds"]["solve"], 3),
                  vertices=out["vertices"], area_mm2=cu["area_mm2"])
    assert abs(err) < 5e-3, out


# The pour (make_boards.py): a regulator's output pour, U1.1 to L1.1 (2 A) and L2.1 (1 A). Each leg: its centreline
# from the pad or junction it starts at, through two probe points in its uniform region, to where it ends; its width;
# the current it carries (a tree: fixed by the declared loads). Every probe is at least three widths from a pad
# centre, the junction block (x >= 70) and the trunk-to-branch steps, where the end effects have decayed below 1e-4.
POUR_LEGS = {
    "trunk": ([kb.POUR_PADS["U1"], (30.0, kb.POUR_Y), (52.0, kb.POUR_Y), kb.JUNCTION], kb.TRUNK_W,
              sum(kb.POUR_AMPS.values())),
    "branch_a": ([kb.JUNCTION, (88.0, kb.POUR_Y), (112.0, kb.POUR_Y), kb.POUR_PADS["L1"]], kb.BRANCH_A_W,
                 kb.POUR_AMPS["L1"]),
    "branch_b": ([kb.JUNCTION, (kb.BRANCH_B_X, 32.0), (kb.BRANCH_B_X, 52.0), kb.POUR_PADS["L2"]], kb.BRANCH_B_W,
                 kb.POUR_AMPS["L2"]),
}


def _ngspice() -> Path | None:
    """The ngspice the build runs (`pcbc.ngspice.locate`: `$PCBC_NGSPICE`, else PATH), or None."""
    from pcbc.ngspice import NgspiceMissing, locate

    try:
        return Path(locate())
    except NgspiceMissing:
        return None


def pcbc_pour(work: Path) -> tuple[dict, dict, list, dict]:
    """pcbc's own answer on the same copper: each leg of the T as wide F.Cu segments (`tool_spice.network`: a segment
    is rho L / (w t) along its centreline, a pad is one node and only copper outside it is charged), cut at the probe
    points, and ngspice's DC operating point (`tool_spice.solve`) with the loads' currents drawn at their pads and U1.1
    the reference. (node volts, pad nodes, resistors, {leg: its probe-to-probe resistor})."""
    from types import SimpleNamespace

    from pcbc.route_geom import rect_shape
    from pcbc.stackup import get_stackup
    from pcbc.tool_spice import RHO, _Pad, network, solve

    stack = get_stackup("jlcpcb_2l_1oz")
    assert RHO == kb.RHO_OHM_M and stack.copper_t("F.Cu") == T_CU, "pcbc's extraction is not on the fixture's copper"
    segs = [(f"{leg}{k}", "F.Cu", a, b, w) for leg, (pts, w, _i) in POUR_LEGS.items()
            for k, (a, b) in enumerate(zip(pts, pts[1:]))]
    side = kb.POUR_PAD
    pads = [_Pad(f"{ref}.1", [SimpleNamespace(layers=frozenset({"F.Cu"}), copper=rect_shape(x, y, side, side),
                                              at=lambda x=x, y=y: (x, y))])
            for ref, (x, y) in kb.POUR_PADS.items()]
    res, node_of = network(segs, [], pads, stack)
    src = node_of["U1.1"]
    sources = [(src, node_of[f"{ref}.1"], amps) for ref, amps in kb.POUR_AMPS.items()]
    volts = solve(res, sources, src, work)
    mid = {leg: next(r for r in res if r[3] == ("seg", f"{leg}1")) for leg in POUR_LEGS}
    return volts, node_of, res, mid


def test_padne_kicad_pour_matches_pcbc_extraction_and_ngspice(tmp_path):
    """Closer to pcbc's use: a regulator's output pour (an unfilled zone, as pcbc emits it) between the regulator's pad
    and two load pads with declared currents (2 A to L1, 1 A to L2). KiCad 10 fills the zone in the container
    (`kicad-cli pcb drc --refill-zones --save-board`), padne solves it, and the drop between two cross-sections of each
    leg's uniform region is held to I rho dx / (w t) and to pcbc's own answer on the same copper: `tool_spice.network`
    extracts the T's legs as resistors and ngspice solves them. The pads-to-pads drops are recorded, not judged: padne
    connects an SMD pad at one point (a contact term that grows as its mesh is refined) where pcbc holds a pad
    equipotential, and pcbc's centrelines meet at the junction's centre where the copper is two-dimensional."""
    ng = _ngspice()
    if ng is None:
        pytest.skip("ngspice not found (PCBC_NGSPICE or PATH, `pcbc.ngspice.locate`): pcbc's answer is ngspice's")
    along = {"trunk": "x", "branch_a": "x", "branch_b": "y"}
    probes = [p for leg, (pts, w, _i) in POUR_LEGS.items() for c in pts[1:3] for p in _section(c, along[leg], w)]
    pads = [a for ref in kb.POUR_PADS for a in ("--pad", f"{ref}.1,F.Cu")]
    out, dt = _padne_run(FIX / "pour" / "pour.kicad_pro", "--refill-zones", *_probe_args(probes), *pads, cwd=tmp_path)
    cu = _f_cu(out)
    assert cu["conductance"] == pytest.approx(SHEET_G, rel=1e-6), "padne's sheet conductance is not sigma * 35 um"
    # KiCad filled the zone (unfilled, the board has only the pads' 12 mm2) and the fill is the outline: every pad is
    # inside it; KiCad rounds the convex corners by min_thickness / 2, 0.03 mm2 in all
    assert cu["area_mm2"] == pytest.approx(kb.POUR_AREA, rel=2e-4), (cu, out["refill"])
    t0 = time.perf_counter()
    volts, node_of, res, mid = pcbc_pour(tmp_path / "spice")
    t_pcbc = time.perf_counter() - t0
    name = _padne_name(out)
    timing = {"refill_s": round(out["seconds"]["refill"], 3), "load_s": round(out["seconds"]["load"], 3),
              "solve_s": round(out["seconds"]["solve"], 3), "vertices": out["vertices"]}
    means = _means(out, 2 * len(POUR_LEGS))
    for k, (leg, (pts, w, amps)) in enumerate(POUR_LEGS.items()):
        (xa, ya), (xb, yb) = pts[1], pts[2]
        dx = math.dist((xa, ya), (xb, yb))
        ref = amps * RHO_OHM_MM * dx / (w * T_CU)
        va, vb = means[2 * k], means[2 * k + 1]
        # the current flows from U1.1 out to the loads: the potential falls along each leg
        assert va > vb, (leg, va, vb)
        r = mid[leg]
        assert r[2] == pytest.approx(RHO_OHM_MM * dx / (w * T_CU), rel=1e-9), (leg, r, "pcbc's extraction of the strip")
        dv_pcbc = volts[r[0]] - volts[r[1]]
        e_padne = _record(name, f"dV pour {leg} {amps:g} A (KiCad fill, cross-sections)", va - vb, ref, "V", dt, **timing)
        e_pcbc = _record("pcbc tool_spice.network + ngspice", f"dV pour {leg} {amps:g} A (probe-to-probe resistor)", dv_pcbc, ref, "V",
                         t_pcbc, ngspice=str(ng))
        e_vs = _record(name, f"dV pour {leg}: padne vs pcbc + ngspice", va - vb, dv_pcbc, "V", dt)
        assert abs(e_pcbc) < 1e-6, (leg, dv_pcbc, ref)
        assert abs(e_padne) < 5e-3 and abs(e_vs) < 5e-3, (leg, va - vb, dv_pcbc, ref)
    # recorded, not judged (the docstring): each load's pad-to-pad drop from the regulator's pad
    vpad = {p["pad"]: p["v"] for p in out["pads"]}
    for ref in kb.POUR_AMPS:
        got = vpad["U1.1"] - vpad[f"{ref}.1"]
        want = volts[node_of["U1.1"]] - volts[node_of[f"{ref}.1"]]
        _record(name, f"pads U1.1 -> {ref}.1 (point contacts) vs pcbc + ngspice (equipotential pads): not judged", got,
                want, "V", dt)
        assert got > 0 and want > 0, (ref, got, want)


# =============================================================================================================
# openEMS (FDTD, the final electromagnetic check of docs/direction.md §0.4c): microstrip, coupled pair, loop inductance
# =============================================================================================================


def kirschning_jansen_coupled(w: float, s: float, h: float, er: float) -> dict:
    """Edge-coupled microstrip, zero thickness, quasi-static: Kirschning & Jansen, "Accurate Wide-Range Design Equations
    for the Frequency-Dependent Characteristic of Parallel Coupled Microstrip Lines", IEEE Trans. MTT-32(1), Jan. 1984,
    pp. 83-90 (with the correction in MTT-33(3), 1985, p. 288). Transcribed from the paper's equations as the Qucs
    Technical Papers set them out (§11.3, eqs. 11.89-11.129; checked term by term against qucsator's mscoupled.cpp);
    stated accuracy of the static impedances 0.6 % for 0.1 <= w/h <= 10, 0.1 <= s/h <= 10, 1 <= er <= 18.
    eps_eff(0) and Z_L(0) are the single zero-thickness line's (Hammerstad-Jensen, hj_microstrip). The papers' 377 ohm
    is ETA0 here (the term it enters is a correction; the difference is 1e-5 of Z)."""
    u, g = w / h, s / h
    z0, ee0 = hj_microstrip(w, h, None, er)

    def hj_ee(v: float) -> float:  # Hammerstad-Jensen's eps_eff with a_e(v), b_e(er): eqs. 11.91, 11.93, 11.94
        a = 1 + math.log((v**4 + (v / 52) ** 2) / (v**4 + 0.432)) / 49 + math.log(1 + (v / 18.1) ** 3) / 18.7
        b = 0.564 * ((er - 0.9) / (er + 3)) ** 0.053
        return (er + 1) / 2 + (er - 1) / 2 * (1 + 10 / v) ** (-a * b)

    v = u * (20 + g * g) / (10 + g * g) + g * math.exp(-g)  # 11.92
    ee_e = hj_ee(v)
    a_o = 0.7287 * (ee0 - (er + 1) / 2) * (1 - math.exp(-0.179 * u))  # 11.96
    b_o = 0.747 * er / (0.15 + er)  # 11.97
    c_o = b_o - (b_o - 0.207) * math.exp(-0.414 * u)  # 11.98
    d_o = 0.593 + 0.694 * math.exp(-0.562 * u)  # 11.99
    ee_o = ((er + 1) / 2 + a_o - ee0) * math.exp(-c_o * g**d_o) + ee0  # 11.95
    q1 = 0.8695 * u**0.194
    q2 = 1 + 0.7519 * g + 0.189 * g**2.31
    q3 = 0.1975 + (16.6 + (8.4 / g) ** 6) ** -0.387 + math.log(g**10 / (1 + (g / 3.4) ** 10)) / 241
    q4 = q1 / q2 * 2 / (math.exp(-g) * u**q3 + (2 - math.exp(-g)) * u**-q3)
    q5 = 1.794 + 1.14 * math.log(1 + 0.638 / (g + 0.517 * g**2.43))
    q6 = 0.2305 + math.log(g**10 / (1 + (g / 5.8) ** 10)) / 281.3 + math.log(1 + 0.598 * g**1.154) / 5.1
    q7 = (10 + 190 * g * g) / (1 + 82.3 * g**3)
    q8 = math.exp(-6.5 - 0.95 * math.log(g) - (g / 0.15) ** 5)
    q9 = math.log(q7) * (q8 + 1 / 16.5)
    q10 = q4 - q5 / q2 * math.exp(q6 * math.log(u) * u**-q9)
    z_e = math.sqrt(ee0 / ee_e) * z0 / (1 - z0 / ETA0 * math.sqrt(ee0) * q4)  # 11.118
    z_o = math.sqrt(ee0 / ee_o) * z0 / (1 - z0 / ETA0 * math.sqrt(ee0) * q10)  # 11.123
    return {"z_even": z_e, "z_odd": z_o, "z_diff": 2 * z_o, "z_cm": z_e / 2, "eps_even": ee_e, "eps_odd": ee_o}


def test_kirschning_jansen_transcription_limits():
    """The transcription's own sanity: far apart (g = 10) the pair is two single lines, Z_even and Z_odd within 1 % of
    Hammerstad-Jensen's Z0 and of each other; close together Z_odd < Z0 < Z_even."""
    z0, _ = hj_microstrip(0.3e-3, 0.2e-3, None, 4.5)
    far = kirschning_jansen_coupled(0.3e-3, 2.0e-3, 0.2e-3, 4.5)
    assert far["z_even"] == pytest.approx(z0, rel=0.01) and far["z_odd"] == pytest.approx(z0, rel=0.01)
    near = kirschning_jansen_coupled(0.3e-3, 0.2e-3, 0.2e-3, 4.5)
    assert near["z_odd"] < z0 < near["z_even"]


def rosa_bar(l: float, w: float, t: float) -> float:
    """Self-inductance of a straight bar of rectangular section (H, metres), uniform current: Rosa, "The self and mutual
    inductances of linear conductors", Bull. Bureau of Standards 4(2) (1908) 301-344; Grover, Inductance Calculations
    (1946), straight bar of rectangular section: L = 0.002 l [ln(2l/(B+C)) + 1/2 + 0.2235 (B+C)/l] uH, l in cm."""
    return MU0_GROVER * l / (2 * math.pi) * (math.log(2 * l / (w + t)) + 0.5 + 0.2235 * (w + t) / l)


def grover_parallel(l: float, d: float) -> float:
    """Mutual inductance of two parallel filaments of length l, d apart, ends aligned (H, metres): Rosa 1908;
    Grover (1946), equal parallel filaments: M = 0.002 l [ln(l/d + sqrt(1 + l^2/d^2)) - sqrt(1 + d^2/l^2) + d/l] uH."""
    return MU0_GROVER * l / (2 * math.pi) * (math.log(l / d + math.sqrt(1 + l * l / (d * d))) - math.sqrt(1 + d * d / (l * l)) + d / l)


def rect_loop(a: float, b: float, w: float, t: float) -> float:
    """A rectangular loop as Grover sums it: the four sides' self-inductances less the opposite sides' mutuals
    (perpendicular sides have none)."""
    return 2 * rosa_bar(a, w, t) + 2 * rosa_bar(b, w, t) - 2 * grover_parallel(a, b) - 2 * grover_parallel(b, a)


def test_grover_loop_reference():
    """The loop reference, 100 x 50 mm of 1 x 1 mm bar: 254.878 nH (Grover's sum of Rosa's bar and filament forms)."""
    assert rect_loop(0.1, 0.05, 1e-3, 1e-3) == pytest.approx(254.878e-9, abs=1e-12)


def _need_openems() -> None:
    _need(OPENEMS_PY, "openEMS", "PCBC_OPENEMS_PY")


def _openems(case: dict, tmp_path: Path) -> tuple[dict, float]:
    """One openEMS run through the fixture driver, in its own interpreter (`-I`) and its own simulation directory."""
    p, dt = _run([OPENEMS_PY, "-I", FIX / "openems_driver.py", json.dumps(case), tmp_path / "sim"], cwd=tmp_path,
                 timeout=7200)
    assert p.returncode == 0, f"openems_driver.py failed ({p.returncode}):\n{p.stdout[-2000:]}\n{p.stderr[-3000:]}"
    return json.loads(p.stdout.strip().splitlines()[-1]), dt


def _at(out: dict, f: float, key: str, port: int = 0) -> float:
    res = out["results"]
    i = min(range(len(res["f"])), key=lambda k: abs(res["f"][k] - f))
    return res["ports"][port][key][i]


# Zero-thickness lines throughout: every reference here is a zero-thickness closed form, and openEMS's MSL port measures
# a sheet (its current probe is a loop around the sheet; a thick strip needs probes that enclose it, not yet built).
OPENEMS_MSL = {  # name: (w mm, h mm, er, f_eval Hz, fmax Hz); the mesh is the driver's default (docs/tools-kat.md)
    "pozar_ex3.7_alumina": (0.483, 0.5, 9.9, 1e9, 6e9),
    "jlc_2layer_fr4_1v6_w3": (3.0, 1.6, 4.5, 0.5e9, 3e9),
}


@pytest.mark.parametrize("name", list(OPENEMS_MSL))
def test_openems_microstrip_z0(name, tmp_path):
    """Z0 and eps_eff of a microstrip from openEMS's MSL port (telegrapher's extraction, termination independent), at a
    frequency low enough that dispersion is below 0.3 % (f h <= 0.8 GHz mm), against Hammerstad-Jensen's quasi-static
    value: the transcription test_skrf_microstrip_matches_hammerstad_jensen holds equal to scikit-rf's MLine to 1e-6
    (scikit-rf: Pozar's line 49.888 ohm, the 1.6 mm FR-4 line 50.1083 ohm), and for Pozar's line also against the
    textbook's 50 ohm. 2 % is the bound: an FDTD staircase with the thirds rule, against closed forms good to ~0.5 %."""
    _need_openems()
    w, h, er, f_eval, fmax = OPENEMS_MSL[name]
    case = {"kind": "msl", "w": w, "h": h, "er": er, "f_eval": [f_eval], "fmax": fmax, "res_w": 16}
    out, dt = _openems(case, tmp_path)
    z = _at(out, f_eval, "z_re")
    ee = _at(out, f_eval, "eps_eff")
    z_hj, ee_hj = hj_microstrip(w * 1e-3, h * 1e-3, None, er)
    tool = "openEMS " + out["openems"]
    ez = _record(tool, f"MSL Z0 {name} @ {f_eval / 1e9:g} GHz vs Hammerstad-Jensen = scikit-rf", z, z_hj, "ohm", dt,
                 cells=out["cells"], fdtd_s=round(out["seconds_fdtd"], 1), z_im=_at(out, f_eval, "z_im"))
    ee_err = _record(tool, f"MSL eps_eff {name} @ {f_eval / 1e9:g} GHz vs Hammerstad-Jensen", ee, ee_hj, "", dt)
    if name.startswith("pozar"):
        _record(tool, f"MSL Z0 {name} vs Pozar Ex. 3.7", z, POZAR["z0"], "ohm", dt)
        _record(tool, f"MSL eps_eff {name} vs Pozar Ex. 3.7", ee, POZAR["ep_reff"], "", dt)
    assert abs(ez) < 0.02, (z, z_hj)
    assert abs(ee_err) < 0.02, (ee, ee_hj)


# A 100 ohm-class pair on a JLC 4-layer outer layer (7628 prepreg ~0.2 mm, er 4.5): u = 1.5, g = 1, mid-range for K-J.
OPENEMS_PAIR = {"w": 0.3, "s": 0.2, "h": 0.2, "er": 4.5, "f_eval": 1e9, "fmax": 8e9}


@pytest.mark.parametrize("mode", ["odd", "even"])
def test_openems_coupled_microstrip(mode, tmp_path):
    """The pair driven in one mode (odd: +1/-1, even: +1/+1); each strip's MSL port gives that mode's impedance.
    Z_diff = Z_odd,1 + Z_odd,2 and Z_cm = Z_even/2 against Kirschning-Jansen (the reference pcbc's coupled-microstrip
    formula is to be validated against), at f h = 0.2 GHz mm (static). 2.5 %: the FDTD bound above plus K-J's 0.6 %."""
    _need_openems()
    p = OPENEMS_PAIR
    case = {"kind": "cpl", "w": p["w"], "s": p["s"], "h": p["h"], "er": p["er"], "mode": mode, "f_eval": [p["f_eval"]],
            "fmax": p["fmax"], "res_w": 16}
    out, dt = _openems(case, tmp_path)
    z1, z2 = _at(out, p["f_eval"], "z_re", 0), _at(out, p["f_eval"], "z_re", 1)
    assert z1 == pytest.approx(z2, rel=2e-3), "the symmetric pair's two strips disagree"
    kj = kirschning_jansen_coupled(p["w"] * 1e-3, p["s"] * 1e-3, p["h"] * 1e-3, p["er"])
    tool = "openEMS " + out["openems"]
    geo = f"w {p['w']} s {p['s']} h {p['h']} mm er {p['er']}"
    if mode == "odd":
        err = _record(tool, f"Z_diff {geo} vs Kirschning-Jansen", z1 + z2, kj["z_diff"], "ohm", dt, cells=out["cells"],
                      fdtd_s=round(out["seconds_fdtd"], 1))
        _record(tool, f"eps_eff,odd {geo} vs Kirschning-Jansen", _at(out, p["f_eval"], "eps_eff"), kj["eps_odd"], "", dt)
    else:
        err = _record(tool, f"Z_cm {geo} vs Kirschning-Jansen", (z1 + z2) / 4, kj["z_cm"], "ohm", dt,
                      cells=out["cells"], fdtd_s=round(out["seconds_fdtd"], 1))
        _record(tool, f"eps_eff,even {geo} vs Kirschning-Jansen", _at(out, p["f_eval"], "eps_eff"), kj["eps_even"], "",
                dt)
    assert abs(err) < 0.025, (z1, z2, kj)


# sigma such that the skin depth at the top fit frequency (10 MHz) is 2.5 mm, five times the bar's half width: the
# current is uniform over the section (the internal inductance within 1e-4 of its DC value), Grover's condition.
# openEMS's PML lies inside the mesh (its last 8 cells): 250 mm of margin graded to 20 mm cells leaves ~100 mm of free
# space around the loop (with 100 mm of margin and 10 mm cells it left 20 mm, and L came out 2.7 % low). The full
# volume is meshed: with the loop's plane as a PMC symmetry wall (pmc_z) openEMS gives the bar's cells on that wall no
# conductivity (R came out 1.32x its DC value, L 0.77 % low), so the symmetry is not used here.
OPENEMS_LOOP = {"a": 100.0, "b": 50.0, "bar": 1.0, "margin": 250.0, "res_max": 20.0, "fmax": 6e8, "pmc_z": False,
                "f_fit": [2e6, 4e6, 6e6, 8e6, 10e6]}
OPENEMS_LOOP["sigma"] = 1 / (math.pi * max(OPENEMS_LOOP["f_fit"]) * MU0 * 2.5e-3**2)


def test_openems_loop_inductance(tmp_path):
    """The 100 x 50 mm loop of 1 x 1 mm bar, fed by a lumped port in a 1 mm gap; L from Im(Z_in) at 2-10 MHz with the
    self-resonance's omega^2 L C term fitted out, against Grover's 254.878 nH. The FDTD loop inductance converges at
    first order in the cell size across the bar (measured: 2 cells -5.6 %, 4 cells -2.9 %), so the case runs 2 and 4
    cells across and the known answer is the Richardson value 2 L(4) - L(2), within 1 %; both runs must show the bar's DC
    resistance (uniform current, Grover's condition)."""
    _need_openems()
    ref = rect_loop(OPENEMS_LOOP["a"] * 1e-3, OPENEMS_LOOP["b"] * 1e-3, 1e-3, 1e-3)
    r_dc = 1 / (OPENEMS_LOOP["sigma"] * 1e-6) * (2 * (OPENEMS_LOOP["a"] + OPENEMS_LOOP["b"]) - OPENEMS_LOOP["bar"]) * 1e-3
    loop = "rectangular loop 100 x 50 mm, 1 x 1 mm bar (uniform current)"
    L, total = {}, 0.0
    for n in (2, 4):
        work = tmp_path / f"cells{n}"
        work.mkdir()
        out, dt = _openems({"kind": "loop", **OPENEMS_LOOP, "cells_across": n}, work)
        res = out["results"]
        total += dt
        L[n] = res["L_fit"]
        _record("openEMS " + out["openems"], f"L {loop}, {n} cells across the bar", L[n], ref, "H", dt,
                cells=out["cells"], fdtd_s=round(out["seconds_fdtd"], 1), C_fit=res["C_fit"], R_2MHz=res["z_re"][0],
                skin_depth_mm=res["skin_depth_mm_at_fmax_fit"], pml_clearance_mm=res["pml_clearance_mm"])
        assert res["z_re"][0] == pytest.approx(r_dc, rel=0.03), f"{n} cells: R is not the DC R (current not uniform)"
    l_ext = 2 * L[4] - L[2]
    err = _record("openEMS " + out["openems"], f"L {loop}, Richardson 2 L(4) - L(2)", l_ext, ref, "H", total)
    assert L[2] < L[4] < ref * 1.01, L  # converging from below
    assert abs(err) < 0.01, (L, l_ext, ref)


# =============================================================================================================
# gerber2ems (Antmicro): openEMS driven from fab outputs, on a 50 ohm trace exported by KiCad
# =============================================================================================================

G2E = FIX / "gerber2ems"


def test_g2e_fixture_is_the_generator_output():
    """The board, simulation.json and stackup.json are make_g2e_board.py's output byte for byte (the fab files are
    KiCad's export of that board: `make_g2e_board.py --export`)."""
    import make_g2e_board as g2e

    for rel, text in g2e.files().items():
        assert (G2E / rel).read_text() == text, f"gerber2ems/{rel} differs from make_g2e_board.py's output: rerun it"
    fab = {p.name for p in (G2E / "run" / "fab").iterdir()}
    assert {"board-F_Cu.gbr", "board-B_Cu.gbr", "board-Edge_Cuts.gbr", "board-PTH.drl", "board-top-pos.csv"} <= fab


def test_gerber2ems_trace_impedance(tmp_path):
    """gerber2ems -a on the exported fab files of `gerber2ems/board.kicad_pcb` (make_g2e_board.py: a 0.35 mm F.Cu
    trace, 20 mm, over a B.Cu plane through 0.2 mm of er 4.5: the KAT's thin JLC-like line, 49.71 ohm with its 35 um
    copper by Hammerstad-Jensen = scikit-rf, 52.19 ohm at zero thickness). gerber2ems draws copper as zero-thickness
    sheets (it reads the stackup's copper thickness and does not use it), so the known answer is Hammerstad-Jensen at
    t = 0, for the line impedance openEMS measures at gerber2ems's own MSL ports (g2e_driver.py reads their probes after
    the run), within 5 %: gerber2ems rasterises the Gerbers (pixel_size 5 um) and meshes by its own rules. Its reported
    |Z| (50 (1 + S11)/(1 - S11), S11 referred to the ports' measured impedance, so not Z0) is recorded as well."""
    _need(G2E_PY, "gerber2ems", "PCBC_GERBER2EMS_PY")
    if not (GERBV_DIR / "gerbv").exists():
        pytest.skip(f"gerbv not installed: nothing at {GERBV_DIR / 'gerbv'} (set PCBC_GERBV)")
    work = tmp_path / "g2e"
    shutil.copytree(G2E / "run", work)
    env = dict(os.environ, PATH=f"{GERBV_DIR}:{G2E_PY.parent}:/usr/bin:/bin")
    t0 = time.perf_counter()
    p = subprocess.run([G2E_PY.parent / "gerber2ems", "-a"], cwd=work, env=env, capture_output=True, text=True,
                       timeout=7200)
    dt = time.perf_counter() - t0
    assert p.returncode == 0, p.stdout[-3000:] + p.stderr[-3000:]
    out, _ = _driver(G2E_PY, "g2e_driver.py", str(work), cwd=work)
    w, h = 0.35e-3, 0.2e-3
    z_ref, _ = hj_microstrip(w, h, None, 4.5)
    f_eval = out["f_eval"]
    tool = "gerber2ems " + out["gerber2ems"] + " / openEMS " + out["openems"]
    err = _record(tool, f"trace Z0 (port line impedance) @ {f_eval / 1e9:g} GHz vs Hammerstad-Jensen t=0", out["z_port"],
                  z_ref, "ohm", dt, z_port2=out["z_port2"], cells=out["cells"])
    _record(tool, "reported |Z1| (mean over band) vs 50 ohm", out["z_reported_mean"], 50.0, "ohm", dt)
    assert abs(err) < 0.05, out


# =============================================================================================================
# Freerouting: a hand-written two-net DSN, routed headless, the SES read back and judged here
# =============================================================================================================


def sexp(text: str):
    """A minimal s-expression reader for Specctra DSN/SES (quoted strings kept as strings)."""
    tokens = re.findall(r'"[^"]*"|[()]|[^\s()]+', text)
    stack: list[list] = [[]]
    for tok in tokens:
        if tok == "(":
            stack.append([])
        elif tok == ")":
            done = stack.pop()
            stack[-1].append(done)
        else:
            stack[-1].append(tok.strip('"'))
    return stack[0][0]


def find(node, head: str):
    return [c for c in node if isinstance(c, list) and c and c[0] == head]


def seg_dist(p, q, r, s) -> float:
    """Shortest distance between segments pq and rs (2-D)."""

    def pt_seg(a, b, c):
        bx, by, cx, cy = b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]
        ll = bx * bx + by * by
        u = 0.0 if ll == 0 else max(0.0, min(1.0, (cx * bx + cy * by) / ll))
        return math.hypot(cx - u * bx, cy - u * by)

    def cross(a, b, c):
        return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])

    d1, d2, d3, d4 = cross(p, q, r), cross(p, q, s), cross(r, s, p), cross(r, s, q)
    if d1 * d2 < 0 and d3 * d4 < 0:
        return 0.0
    return min(pt_seg(p, q, r), pt_seg(p, q, s), pt_seg(r, s, p), pt_seg(r, s, q))


def rect_edges(cx, cy, hw, hh):
    c = [(cx - hw, cy - hh), (cx + hw, cy - hh), (cx + hw, cy + hh), (cx - hw, cy + hh)]
    return [(c[i], c[(i + 1) % 4]) for i in range(4)]


def test_freerouting_routes_two_crossing_nets(tmp_path):
    """Net A (J1 left to J2 right) and net B (J3 top to J4 bottom) cross on a two-layer board of SMD pads: the router
    must change layer or go round a pad. Known answer, judged here from the SES alone: both nets connected pad to pad,
    every trace and via at least the 0.2 mm clearance from the other net's copper (pads included), inside the board,
    and the same session from a second run."""
    _need(FREEROUTING, "Freerouting", "PCBC_FREEROUTING")
    shutil.copy(FIX / "freerouting" / "cross.dsn", tmp_path / "cross.dsn")
    cmd = [FREEROUTING, "-de", "cross.dsn", "-do", "cross.ses", "--router.autorouter.max_passes=20",
           # no telemetry, no settings or log written outside this directory, no GUI
           "-da", "--profile.allow_telemetry=false", f"--user_data_path={tmp_path / 'ud'}", "--gui.enabled=false",
           "--logging.file.enabled=false"]
    p, dt = _run(cmd, cwd=tmp_path, timeout=300)
    ses_path = tmp_path / "cross.ses"
    assert p.returncode == 0 and ses_path.exists(), p.stdout[-3000:] + p.stderr[-3000:]
    # deterministic (docs/direction.md §0.2): a second run writes the same session byte for byte
    first = ses_path.read_text()
    p2, _ = _run(cmd, cwd=tmp_path, timeout=300)
    assert p2.returncode == 0 and ses_path.read_text() == first, "a second run routed differently"

    dsn = sexp((tmp_path / "cross.dsn").read_text())
    ses = sexp(ses_path.read_text())
    routes = find(ses, "routes")[0]
    res = float(find(routes, "resolution")[0][2])  # SES units per um
    clearance, width = 200.0, 250.0  # um, the DSN's rule
    via_d = 600.0
    pads = {}  # "J1-1" -> (x, y) um; every pin is pad 1 of image kat:Pad, a 1000 um square on F.Cu
    for comp in find(find(dsn, "placement")[0], "component"):
        for pl in find(comp, "place"):
            pads[f"{pl[1]}-1"] = (float(pl[2]), float(pl[3]))
    nets = {n[1]: find(n, "pins")[0][1:] for n in find(find(dsn, "network")[0], "net")}

    wires: dict[str, list] = {}  # net -> [(layer, (x, y), (x, y), width)]
    vias: dict[str, list] = {}
    for net in find(find(routes, "network_out")[0], "net"):
        name = net[1]
        for w in find(net, "wire"):
            path = find(w, "path")[0]
            layer, wd = path[1], float(path[2]) / res
            xy = [float(v) / res for v in path[3:]]
            pts = list(zip(xy[0::2], xy[1::2]))
            wires.setdefault(name, []).extend((layer, a, b, wd) for a, b in zip(pts, pts[1:]))
        vias[name] = [(float(v[2]) / res, float(v[3]) / res) for v in find(net, "via")]
    assert set(wires) == {"A", "B"}, f"routed nets: {sorted(wires)}"

    # connectivity: union-find over pads, segment ends and vias (a via joins both layers)
    parent: dict = {}

    def root(k):
        parent.setdefault(k, k)
        while parent[k] != k:
            parent[k] = parent[parent[k]]
            k = parent[k]
        return k

    def join(a, b):
        parent[root(a)] = root(b)

    tol = 1.0  # um
    for name, pins in nets.items():
        nodes = []  # (layer, (x, y), key)
        for layer, a, b, _ in wires[name]:
            join(("seg", name, layer, a), ("seg", name, layer, b))
            nodes += [(layer, a), (layer, b)]
        for v in vias[name]:
            nodes += [("F.Cu", v), ("B.Cu", v)]
            join(("seg", name, "F.Cu", v), ("seg", name, "B.Cu", v))
        for la, pa in nodes:
            for lb, pb in nodes:
                if la == lb and math.dist(pa, pb) <= tol:
                    join(("seg", name, la, pa), ("seg", name, lb, pb))
        for pin in pins:
            cx, cy = pads[pin]
            for la, pa in nodes:
                if la == "F.Cu" and abs(pa[0] - cx) <= 500 + tol and abs(pa[1] - cy) <= 500 + tol:
                    join(("pin", pin), ("seg", name, la, pa))
        assert len({root(("pin", pin)) for pin in pins}) == 1, f"net {name} is not connected pad to pad"

    # clearance between the two nets' copper, per layer (edge to edge)
    worst = math.inf
    other = {"A": "B", "B": "A"}
    for name in ("A", "B"):
        o = other[name]
        for layer, a, b, wd in wires[name]:
            for layer2, c, d, wd2 in wires[o]:
                if layer == layer2:
                    worst = min(worst, seg_dist(a, b, c, d) - wd / 2 - wd2 / 2)
            for v in vias[o]:
                worst = min(worst, seg_dist(a, b, v, v) - wd / 2 - via_d / 2)
            if layer == "F.Cu":
                for pin in nets[o]:
                    for e0, e1 in rect_edges(*pads[pin], 500, 500):
                        worst = min(worst, seg_dist(a, b, e0, e1) - wd / 2)
        for v in vias[name]:
            for v2 in vias[o]:
                worst = min(worst, math.dist(v, v2) - via_d)
            for pin in nets[o]:
                for e0, e1 in rect_edges(*pads[pin], 500, 500):
                    worst = min(worst, seg_dist(v, v, e0, e1) - via_d / 2)
    # inside the 30 x 20 mm board
    for segs in wires.values():
        for _, a, b, wd in segs:
            for x, y in (a, b):
                assert wd / 2 <= x <= 30000 - wd / 2 and wd / 2 <= y <= 20000 - wd / 2, (x, y)
    n_vias = sum(len(v) for v in vias.values())
    ver = re.search(r"Freerouting CLI v(\S+)", p.stdout + p.stderr)
    _REPORT.append({"tool": "Freerouting " + (ver.group(1) if ver else "?"), "case": "2 crossing nets", "answer": worst, "reference": clearance,
                    "unit": "um (worst clearance)", "rel_error": None, "seconds": round(dt, 3), "vias": n_vias,
                    "segments": sum(len(s) for s in wires.values())})
    assert worst >= clearance - tol, f"clearance {worst:.1f} um < {clearance} um"
    assert all(wd == width for segs in wires.values() for _, _, _, wd in segs)
