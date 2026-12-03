"""ngspice in the build (`docs/audit.md` A2; `docs/direction.md` §0.2, §5c): every current split the build judges is
solved by ngspice through `pcbc.ngspice`, and pcbc's own code is the glue around it.

Known answers first (§0.2: an adopted tool's integration is proven once with a known answer, so a wrong translation
cannot hide behind a validated tool): a resistor network solved by hand, a strip of copper whose resistance is
rho L / (w t), and a tee whose split is the current divider. Then what makes ngspice the build's solver and nothing
else: the router's and the gates' solves run the configured program (a shim that logs each run), a missing ngspice is
a fact and never another solver's answer, and the text ngspice reads is screened and run in a closed environment.
Each test is pinned by a mutation of the code it covers (listed in the commit message that added this file).
"""

from __future__ import annotations

import os
import re
import stat
from fractions import Fraction
from pathlib import Path
from types import SimpleNamespace

import pytest

from pcbc import ngspice
from pcbc.ngspice import NgspiceError, NgspiceMissing, ScreenRefused
from pcbc.route_geom import rect_shape
from pcbc.stackup import get_stackup
from pcbc.tool_spice import STATION_OHMS, _Pad, network, solve, tee_solve

RHO = 1.72e-8
"""Copper's resistivity at 20 C, ohm m: the value the extraction charges (`stackup.RHO_CU_OHM_M`), written here as the
number the hand calculations below use."""


def _real_ngspice() -> str:
    """The ngspice on PATH (no shim). The suite needs it: without it this raises `NgspiceMissing`, the fact."""
    saved = os.environ.pop(ngspice.ENV, None)
    try:
        return ngspice.locate()
    finally:
        if saved is not None:
            os.environ[ngspice.ENV] = saved


def _shim(tmp_path: Path, monkeypatch) -> Path:
    """`PCBC_NGSPICE` set to a script that logs each run (its cwd and argv) and runs the real ngspice: the log is the
    proof that a solve ran ngspice. Returns the log's path (absent until something runs)."""
    real = _real_ngspice()
    d = tmp_path / "shim"
    d.mkdir(parents=True, exist_ok=True)
    log = d / "runs.log"
    sh = d / "ngspice"
    sh.write_text(f'#!/bin/sh\necho "$PWD $*" >> "{log}"\nexec "{real}" "$@"\n')
    sh.chmod(sh.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    monkeypatch.setenv(ngspice.ENV, str(sh))
    return log


def _runs(log: Path) -> list[str]:
    """The deck solves the shim logged (`-b`). An ngspice whose rawfile names no version (ngspice 42) is also asked
    `-v` once for it (`ngspice._banner_version`), and that is not a solve."""
    return [ln for ln in log.read_text().splitlines() if " -b " in f"{ln} "] if log.exists() else []


# --- known answers -------------------------------------------------------------------------------------------


def test_a_resistor_bridge_solves_to_its_hand_answer(tmp_path: Path, monkeypatch):
    """1 A into node a of the bridge a-b 2 ohm, a-c 4, b-0 6, c-0 3, b-c 5. Nodal analysis (x60): 45Va - 30Vb - 15Vc
    = 60, -30Va + 52Vb - 12Vc = 0, -15Va - 12Vb + 47Vc = 0; so Vb = 53/38 Vc, Va = 115/57 Vc, 645/19 Vc = 60:
    Vc = 76/43, Vb = 106/43, Va = 460/129 V (check: (Va-Vb)/2 + (Va-Vc)/4 = 71/129 + 58/129 = 1 A). ngspice's doubles
    agree to 1e-12 relative (KLU's scatter is about 1e-12, `docs/spice-stage.md` §4), with the source's sign: the
    voltages are positive, current flowing into a."""
    log = _shim(tmp_path, monkeypatch)
    res = [("a", "b", 2.0, "ab"), ("a", "c", 4.0, "ac"), ("b", "ref", 6.0, "b0"), ("c", "ref", 3.0, "c0"), ("b", "c", 5.0, "bc")]
    v = solve(res, [("a", "ref", 1.0)], "ref", tmp_path / "bridge")
    want = {"a": Fraction(460, 129), "b": Fraction(106, 43), "c": Fraction(76, 43), "ref": Fraction(0)}
    for node, w in want.items():
        assert v[node] == pytest.approx(float(w), rel=1e-12, abs=1e-15), (node, v[node], float(w))
    assert len(_runs(log)) == 1, "one ngspice run"
    assert v.by.startswith("ngspice-") and str(tmp_path / "shim" / "ngspice") in v.by, v.by
    kept = tmp_path / "bridge"
    assert (kept / "deck.cir").exists() and (kept / "out.raw").exists() and (kept / "deck.map").exists()


def test_an_ngspice_whose_rawfile_names_no_version_is_asked_for_it_once(tmp_path: Path, monkeypatch):
    """ngspice 42 (Ubuntu 24.04's) writes no `Command:` line in its rawfile, where 45.2 and 47 write `Command:
    ngspice-45.2`; the record then took the default and said plain "ngspice". The version comes from the program's
    own `-v` banner instead, asked once per program however many decks it solves. The shim here runs the real ngspice
    and strips that line, as 42 writes it."""
    import sys

    real = _real_ngspice()
    d = tmp_path / "shim42"
    d.mkdir()
    log = d / "runs.log"
    strip = (
        "import pathlib; p = pathlib.Path('out.raw'); h, s, b = p.read_bytes().partition(b'Binary:\\n'); "
        "p.write_bytes(b''.join(ln for ln in h.splitlines(True) if not ln.startswith(b'Command:')) + s + b)"
    )
    sh = d / "ngspice"
    sh.write_text(f'#!/bin/sh\necho "$PWD $*" >> "{log}"\n"{real}" "$@"\nrc=$?\n[ -f out.raw ] && "{sys.executable}" -c "{strip}"\nexit $rc\n')
    sh.chmod(sh.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    monkeypatch.setenv(ngspice.ENV, str(sh))
    res = [("a", "ref", 2.0, "a0")]
    v = solve(res, [("a", "ref", 1.0)], "ref", tmp_path / "one")
    assert b"Command:" not in (tmp_path / "one" / "out.raw").read_bytes(), "the shim stands in for ngspice 42"
    assert v["a"] == pytest.approx(2.0, rel=1e-12)
    assert re.match(r"ngspice-\d", v.by) and str(sh) in v.by, v.by
    solve(res, [("a", "ref", 1.0)], "ref", tmp_path / "two")
    lines = log.read_text().splitlines()
    assert len(_runs(log)) == 2 and sum(ln.endswith(" -v") for ln in lines) == 1, lines


def test_a_copper_strip_has_the_resistance_rho_l_over_w_t(tmp_path: Path, monkeypatch):
    """A 0.5 mm strip on F.Cu of the 1 oz stackup (t = 0.035 mm) from the centre of a 1 mm square pad at (0,0) to one at
    (12,0), drawn as three segments. Only the copper outside the pads is charged (`tool_spice.network`): 12 - 0.5 - 0.5
    = 11 mm. R = rho L / (w t) = 1.72e-8 x 11e-3 / (0.5e-3 x 0.035e-3) = 1.892e-10 / 1.75e-8 = 10.8114286 mohm, so
    1 A from pad to pad drops 10.8114286 mV. Tolerance 1e-6 relative: the extraction takes a point within 1e-6 mm of a
    pad's copper as inside it (`tool_spice._span`), so each pad edge may move 1e-6 mm, 2e-6 of 11 mm (1.8e-7, measured
    1.8e-7); ngspice's own scatter is about 1e-12."""
    _shim(tmp_path, monkeypatch)
    stack = get_stackup("jlcpcb_2l_1oz")
    assert stack.copper_t("F.Cu") == 0.035, "the t of the hand calculation"
    pads = [
        _Pad("P1.1", [SimpleNamespace(layers=frozenset({"F.Cu"}), copper=rect_shape(0.0, 0.0, 1.0, 1.0), at=lambda: (0.0, 0.0))]),
        _Pad("P2.1", [SimpleNamespace(layers=frozenset({"F.Cu"}), copper=rect_shape(12.0, 0.0, 1.0, 1.0), at=lambda: (12.0, 0.0))]),
    ]
    segs = [("s0", "F.Cu", (0.0, 0.0), (4.0, 0.0), 0.5), ("s1", "F.Cu", (4.0, 0.0), (9.0, 0.0), 0.5), ("s2", "F.Cu", (9.0, 0.0), (12.0, 0.0), 0.5)]
    res, node_of = network(segs, [], pads, stack)
    v = solve(res, [(node_of["P1.1"], node_of["P2.1"], 1.0)], node_of["P2.1"])
    r_hand = RHO * 11e-3 / (0.5e-3 * 0.035e-3)
    assert r_hand == pytest.approx(10.8114286e-3, rel=1e-8)
    assert v[node_of["P1.1"]] == pytest.approx(r_hand, rel=1e-6), (v[node_of["P1.1"]], r_hand)


def _pad(owner: str, cx: float, cy: float):
    """A scene pad item as `tee_solve` reads one: 0.6 x 1.3 mm (J1's VBUS pads), F.Cu."""
    return SimpleNamespace(owner=owner, layers=frozenset({"F.Cu"}), copper=rect_shape(cx, cy, 0.6, 1.3), at=lambda: (cx, cy))


def _seg(a, b, link: str, w: float = 0.4):
    return SimpleNamespace(kind="seg", layer="F.Cu", a=a, b=b, w=w, drill=None, link=link)


def test_a_tee_splits_its_current_as_the_divider_of_its_two_leads(tmp_path: Path, monkeypatch):
    """The router's model of a tee (`tee_solve`): station pads A (0,0) and B (10,0), each 0.6 x 1.3 mm, joined off the
    board by STATION_OHMS each; lead A (0,0) -> (0,-4) -> (3,-4), lead B (10,0) -> (10,-4) -> (3,-4), both 0.4 mm; the
    0.781 mm trunk (3,-4) -> (3,-10) to pad R1.1; 2 A in. Outside the pads lead A is 3.35 + 3 = 6.35 mm and lead B
    3.35 + 7 = 10.35 mm, at r = rho / (w t) = 1.72e-8 / (0.4e-3 x 0.035e-3) = 1.2285714 mohm/mm. The two branches
    from the station node to the tee point are R_A + Rs and R_B + Rs in parallel, so I_A = 2 (R_B + Rs) / (R_A + R_B +
    2 Rs) = 1.2394 A and I_B = 0.7606 A (the trunk carries the 2 A either way and does not move the split). 1e-6
    relative, as the strip (one pad edge per lead, each within 1e-6 mm)."""
    log = _shim(tmp_path, monkeypatch)
    stack = get_stackup("jlcpcb_2l_1oz")
    pt = (3.0, -4.0)
    lead_a = [_seg((0.0, 0.0), (0.0, -4.0), "A"), _seg((0.0, -4.0), pt, "A")]
    lead_b = [_seg((10.0, 0.0), (10.0, -4.0), "B"), _seg((10.0, -4.0), pt, "B")]
    trunk = [_seg(pt, (3.0, -10.0), "T", 0.781)]
    pads = [_pad("J1.A", 0.0, 0.0), _pad("J1.B", 10.0, 0.0), _pad("R1.1", 3.0, -10.0)]
    got = tee_solve(lead_a + lead_b + trunk, pads, ("J1.A", "J1.B"), "R1.1", 2.0, stack)
    r = RHO * 1e-3 / (0.4e-3 * 0.035e-3)
    ra, rb, rs = 6.35 * r, 10.35 * r, STATION_OHMS
    ia = 2.0 * (rb + rs) / (ra + rb + 2 * rs)
    assert ia == pytest.approx(1.2394, abs=1e-4)
    assert got["pads"]["J1.A"] == pytest.approx(ia, rel=1e-6) and got["pads"]["J1.B"] == pytest.approx(2.0 - ia, rel=1e-6), got["pads"]
    each = {pc.link: i for pc, i in got["pieces"]}
    assert each["A"] == pytest.approx(ia, rel=1e-6) and each["B"] == pytest.approx(2.0 - ia, rel=1e-6) and each["T"] == pytest.approx(2.0, rel=1e-9), each
    assert len(_runs(log)) == 1 and got["by"].startswith("ngspice-"), (_runs(log), got.get("by"))


# --- ngspice is the solver, and nothing stands in for it -------------------------------------------------------


def test_without_ngspice_the_solve_is_a_fact_and_no_other_solver_answers(tmp_path: Path, monkeypatch):
    """No `PCBC_NGSPICE` and no ngspice on PATH: `solve` (and the router's `tee_solve`) raise `NgspiceMissing`, saying
    where it was looked for; a `PCBC_NGSPICE` that names no program is that fact, not a reason to try PATH."""
    real = _real_ngspice()
    monkeypatch.delenv(ngspice.ENV, raising=False)
    empty = tmp_path / "bin"
    empty.mkdir()
    monkeypatch.setenv("PATH", str(empty))
    res = [("a", "ref", 1.0, "r")]
    with pytest.raises(NgspiceMissing) as e:
        solve(res, [("a", "ref", 1.0)], "ref")
    assert str(e.value).startswith("ngspice is not on PATH and PCBC_NGSPICE is not set; ngspice solves every current split the build judges"), e.value
    stack = get_stackup("jlcpcb_2l_1oz")
    with pytest.raises(NgspiceMissing):
        tee_solve([_seg((0.0, 0.0), (0.0, -4.0), "A"), _seg((10.0, 0.0), (10.0, -4.0), "B"), _seg((0.0, -4.0), (10.0, -4.0), "T", 0.781)],
                  [_pad("J1.A", 0.0, 0.0), _pad("J1.B", 10.0, 0.0), _pad("R1.1", 5.0, -4.0)], ("J1.A", "J1.B"), "R1.1", 2.0, stack)
    monkeypatch.setenv("PATH", os.pathsep.join([str(empty), str(Path(real).parent)]))
    monkeypatch.setenv(ngspice.ENV, str(tmp_path / "no-such-ngspice"))
    with pytest.raises(NgspiceMissing) as e:
        solve(res, [("a", "ref", 1.0)], "ref")
    assert f"PCBC_NGSPICE is '{tmp_path / 'no-such-ngspice'}', which is not an executable file" in str(e.value), e.value


def test_a_node_that_reaches_no_reference_is_an_error_not_a_number(tmp_path: Path, monkeypatch):
    """An island (b-c, joined to nothing else): ngspice warns `singular matrix`, steps gmin and still prints a number,
    exit 0. The runner refuses that operating point with ngspice's line."""
    _shim(tmp_path, monkeypatch)
    with pytest.raises(NgspiceError) as e:
        solve([("a", "ref", 1.0, "r0"), ("b", "c", 1.0, "r1")], [("a", "ref", 1.0)], "ref")
    assert "singular" in str(e.value) and "check node" in str(e.value), e.value


@pytest.mark.parametrize(
    "line",
    [".control", ".endc", "shell rm -rf ~", "exec /bin/sh", "system ls", "source evil.cir", "load evil.raw", ".include /etc/passwd", ".lib models.lib typ", "*ng_script", "* a comment that says SHELL"],
)
def test_the_screen_refuses_control_commands_before_ngspice_reads_anything(tmp_path: Path, monkeypatch, line: str):
    """§5c: text is checked for control commands before ngspice reads it. Every word of the screen, anywhere (a comment
    too: the screen does not parse SPICE, so no parser difference lets one through), refuses the deck naming the line,
    and ngspice is not run (the shim's log stays empty)."""
    log = _shim(tmp_path, monkeypatch)
    text = f"* deck\nR0 n1 0 1\n{line}\nI0 0 n1 1\n.op\n.end\n"
    with pytest.raises(ScreenRefused) as e:
        ngspice.op(text, ["n1"])
    assert "line 3 names" in str(e.value) and "ngspice was not run" in str(e.value), e.value
    assert _runs(log) == []


def test_the_screen_passes_the_decks_pcbc_writes():
    """What `ngspice.deck` writes (a title, `.options klu`, R and I lines on `n<k>` nodes, `.op`, `.end`) passes the
    screen, and words that only contain a screened one (`loader`, `systems`, `execute`) are not refused."""
    text, _names = ngspice.deck([(("seg", "x"), "ref", 1.0, ("seg", "x"))], [(("seg", "x"), "ref", 1.0)], "ref", title="pcbc tool spice: bench B1")
    ngspice.screen(text)
    ngspice.screen("* the loader of systems, to execute\nR0 n1 0 1\n")


def test_ngspice_reads_no_spiceinit_and_no_spice_scripts(tmp_path: Path, monkeypatch):
    """Measured (ngspice-47): a `.spiceinit` in the cwd runs its `shell` line unless ngspice is started with `-n`, and
    `SPICE_SCRIPTS` replaces the system `spinit` even under `-n` (`docs/spice-stage.md` §4). The runner passes `-n` and a
    closed environment, so neither runs: no marker file appears, and the answer is the one without them."""
    _shim(tmp_path, monkeypatch)
    work = tmp_path / "work"
    work.mkdir()
    m1, m2 = tmp_path / "from-spiceinit", tmp_path / "from-spinit"
    (work / ".spiceinit").write_text(f"shell touch {m1}\n")
    scripts = tmp_path / "scripts"
    scripts.mkdir()
    (scripts / "spinit").write_text(f"shell touch {m2}\n")
    monkeypatch.setenv("SPICE_SCRIPTS", str(scripts))
    v = solve([("a", "ref", 2.0, "r")], [("a", "ref", 1.5)], "ref", work)
    assert v["a"] == pytest.approx(3.0, rel=1e-12)
    assert not m1.exists(), "a .spiceinit beside the deck ran: ngspice was started without -n"
    assert not m2.exists(), "SPICE_SCRIPTS reached ngspice: its environment is not closed"


def test_the_raw_file_is_read_by_name_not_by_position(tmp_path: Path, monkeypatch):
    """ngspice lists a rawfile's variables in the order the nodes first appear in the deck's text (measured, ngspice-47:
    a 12-node chain written from its far end lists v(n12) first), so values are read by the names `Variables:` gives.
    Here n2 appears before n1: R0 n2-n1 1 ohm, R1 n1-0 1 ohm, 1 A into n2: n1 = 1 V and n2 = 2 V, whatever the order."""
    _shim(tmp_path, monkeypatch)
    got = ngspice.op("* by name\nR0 n2 n1 1\nR1 n1 0 1\nI0 0 n2 1\n.op\n.end\n", ["n1", "n2"], tmp_path / "w")
    assert (got.volts["n1"], got.volts["n2"]) == (pytest.approx(1.0, rel=1e-12), pytest.approx(2.0, rel=1e-12)), got.volts
    head = (tmp_path / "w" / "out.raw").read_bytes().split(b"Binary:")[0].decode()
    assert head.index("v(n2)") < head.index("v(n1)"), "the deck's order, not the names' order: the case this test is for"
