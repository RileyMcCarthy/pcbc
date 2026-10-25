"""Known-answer tests for the external tools pcbc may adopt (audit A3; docs/direction.md §0.2: a tool is adopted only
after a known-answer test against a reference value from a published source). Results and verdicts: docs/tools-kat.md.

Every tool runs as its own process (docs/direction.md §0.4b: GPL tools are never imported into pcbc's process, and
pcbc has no numpy), from the path in its environment variable, else its install under ~/tools:

    PCBC_SKRF_PY      scikit-rf's interpreter           ~/tools/skrf/venv/bin/python
    PCBC_PADNE        padne's venv (or its interpreter) ~/tools/padne/venv   (solver only: no KiCad on macOS)
    PCBC_PADNE_RUN    padne + KiCad 10 in a container   ~/tools/padne-container/padne-run   (the KiCad path)
    PCBC_FASTHENRY    the fasthenry binary              ~/tools/fasthenry/src/bin/fasthenry
    PCBC_FREEROUTING  the Freerouting CLI binary        ~/tools/freerouting/freerouting-cli

A test whose tool is absent is skipped and says which path it looked at; a padne-run that cannot run here (Docker not
running, image not built) is skipped with the reason it gives. The references are computed here in plain Python from
the cited closed forms, never by the tool under test. Set PCBC_TOOLS_KAT_REPORT=path.json to write every case's answer,
reference, error and run time (the source of docs/tools-kat.md's table).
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
PADNE_RUN = _path("PCBC_PADNE_RUN", TOOLS / "padne-container" / "padne-run")
FASTHENRY = _path("PCBC_FASTHENRY", TOOLS / "fasthenry" / "src" / "bin" / "fasthenry")
FREEROUTING = _path("PCBC_FREEROUTING", TOOLS / "freerouting" / "freerouting-cli")

RHO_OHM_MM = kb.RHO_OHM_M * 1e3  # 1.72e-5 ohm mm
T_CU = kb.CU_MM
MU0_FH = 4e-7 * math.pi  # FastHenry's MU0 (induct.h); Rosa/Grover's 0.002 uH/cm is the same constant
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
    from pcbc.tool_spice import NGSPICE

    found = NGSPICE if Path(NGSPICE).exists() else shutil.which("ngspice")
    return Path(found) if found else None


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
        pytest.skip("ngspice not found (pcbc.tool_spice.NGSPICE or PATH): pcbc's answer is ngspice's")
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
# FastHenry: partial inductance of a straight bar and a rectangular loop (Rosa 1908 / Grover 1946), at 1 Hz
# =============================================================================================================


def rosa_bar(l: float, w: float, t: float) -> float:
    """Self-inductance of a straight bar of rectangular section (H, metres): Rosa, "The self and mutual inductances
    of linear conductors", Bull. Bureau of Standards 4(2) (1908) 301-344; Grover, Inductance Calculations (1946),
    straight bar of rectangular section: L = 0.002 l [ln(2l/(B+C)) + 1/2 + 0.2235 (B+C)/l] uH, l in cm."""
    return MU0_FH * l / (2 * math.pi) * (math.log(2 * l / (w + t)) + 0.5 + 0.2235 * (w + t) / l)


def grover_parallel(l: float, d: float) -> float:
    """Mutual inductance of two parallel filaments of length l, d apart, ends aligned (H, metres): Rosa 1908;
    Grover (1946), equal parallel filaments: M = 0.002 l [ln(l/d + sqrt(1 + l^2/d^2)) - sqrt(1 + d^2/l^2) + d/l] uH."""
    return MU0_FH * l / (2 * math.pi) * (math.log(l / d + math.sqrt(1 + l * l / (d * d))) - math.sqrt(1 + d * d / (l * l)) + d / l)


def rect_loop(a: float, b: float, w: float, t: float) -> float:
    """A rectangular loop as Grover sums it: the four sides' self-inductances less the opposite sides' mutuals
    (perpendicular sides have none)."""
    return 2 * rosa_bar(a, w, t) + 2 * rosa_bar(b, w, t) - 2 * grover_parallel(a, b) - 2 * grover_parallel(b, a)


SIGMA_PER_MM = 1 / RHO_OHM_MM  # FastHenry's sigma is in 1/(unit * ohm); the inputs use .units mm

FH_CASES = {  # name: (nodes mm, segments (n1, n2), w, h, the closed form (H), the length for rho L/(w t) in mm)
    "bar_100x1x1mm": ([(0, 0), (100, 0)], [(1, 2)], 1.0, 1.0, rosa_bar(0.1, 1e-3, 1e-3), 100.0),
    "trace_20x0.5x0.035mm": ([(0, 0), (20, 0)], [(1, 2)], 0.5, T_CU, rosa_bar(0.02, 0.5e-3, T_CU * 1e-3), 20.0),
    "loop_100x50mm_1x1mm": ([(0, 0), (100, 0), (100, 50), (0, 50), (0, 0)], [(1, 2), (2, 3), (3, 4), (4, 5)], 1.0, 1.0,
                            rect_loop(0.1, 0.05, 1e-3, 1e-3), 300.0),
}


def fasthenry_input(name: str) -> str:
    nodes, segs, w, h, _, _ = FH_CASES[name]
    lines = [f"* pcbc tools-kat: {name}", ".units mm", f".default sigma={SIGMA_PER_MM:.10g} nwinc=1 nhinc=1"]
    lines += [f"N{i} x={x:g} y={y:g} z=0" for i, (x, y) in enumerate(nodes, 1)]
    lines += [f"E{i} N{a} N{b} w={w:g} h={h:g}" for i, (a, b) in enumerate(segs, 1)]
    lines += [f".external N1 N{len(nodes)}", ".freq fmin=1 fmax=1 ndec=1", ".end", ""]
    return "\n".join(lines)


def read_zc(path: Path) -> complex:
    """The 1x1 impedance of FastHenry's Zc.mat (`R  +Xj` after the 'Impedance matrix' line)."""
    text = path.read_text()
    m = re.search(r"Impedance matrix for frequency = (\S+) 1 x 1\s+(\S+)\s*([+-]\S+)j", text)
    assert m, text
    return complex(float(m.group(2)), float(m.group(3)))


@pytest.mark.parametrize("name", list(FH_CASES))
def test_fasthenry_inductance_and_resistance(name, tmp_path):
    """One filament per segment (uniform current: the DC limit the closed forms describe), 1 Hz."""
    _need(FASTHENRY, "FastHenry", "PCBC_FASTHENRY")
    (tmp_path / "kat.inp").write_text(fasthenry_input(name))
    p, dt = _run([FASTHENRY, "kat.inp"], cwd=tmp_path, timeout=120)
    assert p.returncode == 0 and (tmp_path / "Zc.mat").exists(), p.stdout[-2000:] + p.stderr[-2000:]
    z = read_zc(tmp_path / "Zc.mat")
    nodes, segs, w, h, l_ref, length = FH_CASES[name]
    ver = re.search(r"Running FastHenry (\S+)", p.stdout)
    tool = "FastHenry " + (ver.group(1) if ver else "?")
    el = _record(tool, f"L {name}", z.imag / (2 * math.pi), l_ref, "H", dt)
    er = _record(tool, f"R {name}", z.real, RHO_OHM_MM * length / (w * h), "ohm", dt)
    assert abs(el) < 5e-3, (z, l_ref)
    assert abs(er) < 1e-4, z  # Zc.mat prints 6 significant digits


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
