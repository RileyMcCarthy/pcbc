"""pcbc search / fetch / score: parts from LCSC or anywhere, measured by what pcbc needs."""

from __future__ import annotations

import io
import json
import os
import re
import stat
from pathlib import Path

import pytest

from pcbc.cli import main
from pcbc.seed import _absolute_models
from pcbc.source import (
    fetch_lcsc,
    guess_prefix,
    part_py_text,
    score_footprint,
    score_part,
    score_symbol,
    search_lcsc,
    slug,
)
from conftest import write_split


def _pin(num: str, name: str, x: float, y: float, rot: int, *, kind: str = "passive", length: float = 2.54) -> str:
    return (
        f'(pin {kind} line (at {x} {y} {rot}) (length {length})'
        f' (name "{name}" (effects (font (size 1.27 1.27))))'
        f' (number "{num}" (effects (font (size 1.27 1.27)))))'
    )


def _symbol(pins: list[str], *, name: str = "PART", units: int = 1) -> str:
    unit_blocks = "".join(
        f'\n  (symbol "{name}_{u}_1" {" ".join(pins)})' for u in range(1, units + 1)
    )
    return (
        "(kicad_symbol_lib (version 20251024) (generator \"t\")\n"
        f' (symbol "{name}" (in_bom yes) (on_board yes)\n'
        f'  (property "Reference" "U" (at 0 5.08 0) (effects (font (size 1.27 1.27))))\n'
        f'  (property "Value" "{name}" (at 0 -5.08 0) (effects (font (size 1.27 1.27))))\n'
        f'  (property "MPN" "{name}" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))\n'
        f'  (property "Manufacturer" "Acme(阿克梅)" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))\n'
        f'  (property "ki_keywords" "DC-DC Converters" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))\n'
        f'  (symbol "{name}_0_1" (rectangle (start -5.08 5.08) (end 5.08 -5.08) (stroke (width 0.254) (type default)) (fill (type background))))'
        f"{unit_blocks}\n ))\n"
    )


def _footprint(pads: list[str], *, legacy: bool = False, courtyard: bool = True, fab: bool = True, model: bool = True) -> str:
    pad_lines = "".join(
        f'\n  (pad "{p}" smd rect (at {i * 1.27:.2f} 0) (size 0.6 1.0) (layers "F.Cu" "F.Paste" "F.Mask"))' for i, p in enumerate(pads)
    )
    crt = '\n  (fp_rect (start -4.5 -2) (end 4.5 2) (stroke (width 0.05) (type default)) (fill no) (layer "F.CrtYd"))' if courtyard else ""
    fabl = '\n  (fp_rect (start -1.5 -1.5) (end 1.5 1.5) (stroke (width 0.1) (type default)) (fill no) (layer "F.Fab"))' if fab else ""
    silk = '\n  (fp_line (start -1 -1) (end 1 -1) (stroke (width 0.12) (type default)) (layer "F.SilkS"))'
    mdl = '\n  (model "part.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))' if model else ""
    head = "(module test:PART (layer F.Cu) (tedit 0)" if legacy else '(footprint "PART" (version 20260206) (generator "t") (layer "F.Cu")'
    return f"{head}\n  (attr smd){crt}{fabl}{silk}{pad_lines}{mdl}\n)\n"


GOOD_PINS = [
    _pin("1", "VIN", -7.62, 2.54, 0, kind="power_in"),
    _pin("2", "GND", -7.62, 0, 0, kind="power_in"),
    _pin("3", "EN", -7.62, -2.54, 0, kind="input"),
    _pin("4", "SW", 7.62, 0, 180, kind="output"),
]


def _write_part(tmp: Path, sym: str, mod: str, part_py: str | None = None) -> Path:
    tmp.mkdir(parents=True, exist_ok=True)
    (tmp / "PART.kicad_sym").write_text(sym)
    (tmp / "PART.kicad_mod").write_text(mod)
    if part_py is not None:
        write_split(tmp / "part.py", part_py)
    return tmp


def test_a_clean_part_scores_good(tmp_path: Path):
    d = _write_part(tmp_path / "p", _symbol(GOOD_PINS), _footprint(["1", "2", "3", "4"]))
    r = score_part(d)
    assert r["grade"] == "good", r
    assert r["score"] == 100
    assert r["findings"] == []


def test_symbol_pins_must_be_the_footprints_pads(tmp_path: Path):
    d = _write_part(tmp_path / "p", _symbol(GOOD_PINS), _footprint(["1", "2", "3", "5", "EP", ""]))
    r = score_part(d)
    assert r["grade"] == "bad"
    msgs = [m for sev, m in r["findings"] if sev == "fail"]
    assert any("symbol pins with no pad" in m and "4" in m for m in msgs), r["findings"]
    extra = [m for sev, m in r["findings"] if "pads with no symbol pin" in m]
    assert extra and "5, EP" in extra[0] and '""' not in extra[0]  # an unnumbered pad is mechanical


def test_symbol_faults_pcbc_cannot_draw(tmp_path: Path):
    pins = [
        _pin("1", "A", -7.62, 2.54, 0),
        _pin("1", "B", -7.62, 0, 0),  # number repeats
        _pin("A1B12", "C", -7.62, -2.5, 0),  # off grid + number wider than the pin
        _pin("3", "3", 7.62, 0, 180),  # unnamed
        _pin("4", "D", 7.62, 0, 180),  # drawn on top of pin 3
        _pin("5", "E", 7.62, 1.27, 180),  # 1.27 from pin 4
    ]
    r = score_symbol(_symbol(pins))
    text = "\n".join(m for _s, m in r["findings"])
    for expected in ("pin numbers repeat: 1", "off the 1.27 mm grid: A1B12", "on top of each other: 3/4", "wider than", "closer than 2.54", "without names: 3"):
        assert expected in text, (expected, text)
    untyped = score_symbol(_symbol([_pin("1", "A", -7.62, 0, 0, kind="unspecified"), _pin("2", "B", 7.62, 0, 180, kind="unspecified")]))
    assert any("every pin is 'unspecified'" in m for _s, m in untyped["findings"]), untyped
    # Two units are drawn (docs/schematic-layout.md §3.7) and are no fault of their own; the same pins on both units
    # are: a pad carries one pin.
    two = score_symbol(_symbol(GOOD_PINS, units=2))
    assert not any("units" in m for _s, m in two["findings"]), two
    assert any(m.startswith("pin numbers repeat") for _s, m in two["findings"]), two


def test_footprint_faults(tmp_path: Path):
    r = score_footprint(_footprint(["1", "2"], legacy=True, courtyard=False, fab=False, model=False))
    text = "\n".join(m for _s, m in r["findings"])
    assert "KiCad 5" in text and "no courtyard" in text and "no fabrication outline" in text and "no 3D model" in text
    assert r["legacy"] is True
    assert score_footprint(_footprint([]))["findings"][0][1] == "no pads"


def test_body_mm_in_part_py_is_checked_against_the_outline(tmp_path: Path):
    d = _write_part(tmp_path / "p", _symbol(GOOD_PINS), _footprint(["1", "2", "3", "4"]), "part = Component(name='PART', body_mm=(9.0, 9.0))\n")
    r = score_part(d)
    assert any("body_mm (9 x 9)" in m for _s, m in r["findings"]), r


def test_part_py_text_names_the_pins_and_guesses_the_prefix():
    from pcbc.symbol import _pins_geom, extract_main_symbol

    pins = _pins_geom(extract_main_symbol(_symbol(GOOD_PINS))[1])
    text = part_py_text(
        mpn="TPS1", manufacturer="Acme", lcsc="C1", category="DC-DC Converters", symbol="TPS1.kicad_sym",
        footprint="SOT.kicad_mod", mod_text=_footprint(["1", "2", "3", "4"]), pins=pins,
        report={"grade": "good", "score": 100},
    )
    assert "# Pins: VIN(1) GND(2) EN(3) SW(4)" in text
    assert 'prefix="U"' in text and 'lcsc="C1"' in text and "body_mm=(3.00, 3.00)" in text
    assert "kind=" not in text
    ns: dict = {}
    exec(text.replace("from pcbc import Component", "from pcbc.circuit import _library_component as Component"), ns)  # noqa: S102
    assert ns["part"].mpn == "TPS1"
    assert guess_prefix("USB Connectors") == "J"
    assert guess_prefix("MOSFETs") == "Q"
    assert guess_prefix("Power Inductors") == "L"
    assert guess_prefix("Tactile Switches") == "SW"
    assert guess_prefix("Humidity Sensors") == "U"
    assert slug("TI(德州仪器)") == "TI" and slug("B2B-XH-A(LF)(SN)") == "B2B-XH-A" and slug("韩国韩荣") == "unknown"


def test_seed_resolves_a_model_beside_the_footprint(tmp_path: Path):
    block = '(footprint "X"\n\t(model "X.step"\n\t\t(offset (xyz 0 0 0))))'
    out = _absolute_models(block, tmp_path)
    assert f'(model "{(tmp_path / "X.step").resolve()}"' in out
    keep = '(model "/abs/X.step")'
    assert _absolute_models(keep, tmp_path) == keep
    env = '(model "${KICAD9_3DMODEL_DIR}/x.step")'
    assert _absolute_models(env, tmp_path) == env


def test_search_reads_the_jlcsearch_rows():
    payload = json.dumps({"components": [{"lcsc": 191884, "mfr": "TPS54202DDCR", "package": "SOT-23-6", "stock": 5, "price": 0.22, "is_basic": False}]}).encode()

    class Resp(io.BytesIO):
        def __enter__(self):
            return self

        def __exit__(self, *a):
            return False

    hits = search_lcsc("tps54202", opener=lambda req, timeout: Resp(payload))
    assert hits == [
        {"lcsc": "C191884", "mpn": "TPS54202DDCR", "package": "SOT-23-6", "description": "", "stock": 5, "price_usd": 0.22, "basic": False, "preferred": False}
    ]


def _fake_easyeda2kicad(tmp_path: Path) -> Path:
    """A stand-in that writes easyeda2kicad's layout: e.kicad_sym, e.pretty/, e.3dshapes/."""
    script = tmp_path / "easyeda2kicad"
    sym = _symbol(GOOD_PINS, name="TPS1").replace("(version 20251024)", "(version 20211014)")
    mod = _footprint(["1", "2", "3", "4"], legacy=True, model=True).replace('(model "part.step"', '(model "/somewhere/e.3dshapes/SOT-23-4.wrl"')
    script.write_text(
        "#!/usr/bin/env python3\nimport sys, pathlib\n"
        "out = pathlib.Path(sys.argv[sys.argv.index('--output') + 1])\n"
        f"out.write_text({sym!r})\n"
        "pretty = out.with_name(out.stem + '.pretty'); pretty.mkdir()\n"
        f"(pretty / 'SOT-23-4.kicad_mod').write_text({mod!r})\n"
        "shapes = out.with_name(out.stem + '.3dshapes'); shapes.mkdir()\n"
        "(shapes / 'SOT-23-4.step').write_text('ISO-10303-21;')\n"
        "(shapes / 'SOT-23-4.wrl').write_text('#VRML')\n"
    )
    script.chmod(script.stat().st_mode | stat.S_IEXEC)
    return script


def test_fetch_splits_upgrades_and_writes_part_py(tmp_path: Path):
    fake = _fake_easyeda2kicad(tmp_path)
    into = tmp_path / "components"
    r = fetch_lcsc("191884", into, easyeda2kicad=str(fake))
    d = Path(r["dir"])
    assert d == into / "Acme" / "TPS1"
    assert r["lcsc"] == "C191884" and r["wrote_part_py"]
    names = sorted(p.name for p in d.iterdir())
    assert names == ["SOT-23-4.kicad_mod", "SOT-23-4.step", "TPS1.kicad_sym", "part.py"]  # STEP only, no .wrl twin
    mod = (d / "SOT-23-4.kicad_mod").read_text()
    assert '(model "SOT-23-4.step"' in mod  # relinked beside the footprint
    from pcbc.source import _kicad_cli

    if _kicad_cli() is not None:
        assert mod.startswith("(footprint") and "(uuid" not in mod  # upgraded, deterministic
        assert "(version 2025" in (d / "TPS1.kicad_sym").read_text() or "(version 2026" in (d / "TPS1.kicad_sym").read_text()
        assert r["score"]["grade"] == "good", r["score"]
    else:
        assert any("kicad-cli not found" in m for _s, m in r["score"]["findings"])
    part_py = (d / "part.py").read_text()
    assert 'lcsc="C191884"' in part_py and 'manufacturer="Acme"' in part_py and "# Pins: VIN(1) GND(2) EN(3) SW(4)" in part_py
    # A hand-edited part.py is kept unless --force.
    write_split(d / "part.py", "# mine\n" + part_py)
    r2 = fetch_lcsc("C191884", into, easyeda2kicad=str(fake))
    assert not r2["wrote_part_py"] and (d / "part.py").read_text().startswith("# mine")
    r3 = fetch_lcsc("C191884", into, easyeda2kicad=str(fake), force=True)
    assert r3["wrote_part_py"] and not (d / "part.py").read_text().startswith("# mine")
    # And the part loads.
    from pcbc.circuit import load_part

    part = load_part(d)
    assert set(part.pins) == {"VIN", "GND", "EN", "SW"} and part.lcsc == "C191884"


@pytest.mark.kicad
def test_a_fetch_into_the_part_s_own_directory_restores_its_step_and_keeps_its_files(tmp_path: Path):
    """The example parts keep their STEP out of git and `pcbc fetch` restores it (.gitignore). A fetch into a part
    directory that already holds the upgraded symbol must leave the symbol and the footprint as they were and bring
    the STEP back. `kicad-cli sym upgrade -o` refuses an existing output, and fetch used to put easyeda2kicad's
    KiCad 5 symbol over the committed one, with a finding that blamed a missing kicad-cli."""
    fake = _fake_easyeda2kicad(tmp_path)
    into = tmp_path / "components"
    first = fetch_lcsc("C191884", into, easyeda2kicad=str(fake))
    d = Path(first["dir"])
    sym, mod, step = d / "TPS1.kicad_sym", d / "SOT-23-4.kicad_mod", d / "SOT-23-4.step"
    assert "(version 20211014)" not in sym.read_text(), "the first fetch did not upgrade the symbol"
    before = {p.name: p.read_bytes() for p in (sym, mod)}
    step.unlink()  # a fresh checkout: the STEP is gitignored
    again = fetch_lcsc("C191884", into, easyeda2kicad=str(fake))
    assert step.is_file()
    assert {p.name: p.read_bytes() for p in (sym, mod)} == before
    assert not [m for s, m in again["score"]["findings"] if "KiCad 5 format" in m], again["score"]["findings"]


def test_a_failed_upgrade_says_what_kicad_cli_said(tmp_path: Path):
    """A symbol kicad-cli did not upgrade is a finding that names kicad-cli's exit and message, not "not found"."""
    from pcbc.source import upgrade_symbol

    cli = tmp_path / "kicad-cli"
    cli.write_text("#!/bin/sh\necho 'Output path must not conflict with existing path' >&2\nexit 4\n")
    cli.chmod(cli.stat().st_mode | stat.S_IEXEC)
    src, dst = tmp_path / "e.kicad_sym", tmp_path / "out.kicad_sym"
    src.write_text("(kicad_symbol_lib (version 20211014))\n")
    why = upgrade_symbol(src, dst, cli)
    assert why == "kicad-cli sym upgrade exited 4: Output path must not conflict with existing path"
    assert dst.read_text() == src.read_text()
    assert upgrade_symbol(src, dst, None) == "kicad-cli not found"


def test_cli_score_and_fetch(tmp_path: Path, capsys):
    d = _write_part(tmp_path / "good", _symbol(GOOD_PINS), _footprint(["1", "2", "3", "4"]))
    assert main(["score", str(d)]) == 0
    assert "good (100/100)" in capsys.readouterr().out
    bad = _write_part(tmp_path / "bad", _symbol(GOOD_PINS), _footprint(["1", "2"]))
    assert main(["score", str(bad), "--json"]) == 1
    rows = json.loads(capsys.readouterr().out)
    assert rows[0]["grade"] == "bad"
    _fake_easyeda2kicad(tmp_path)
    old = os.environ.get("PATH", "")
    os.environ["PATH"] = f"{tmp_path}{os.pathsep}{old}"
    try:
        assert main(["fetch", "C191884", "--into", str(tmp_path / "c")]) == 0
    finally:
        os.environ["PATH"] = old
    out = capsys.readouterr().out
    assert "C191884 -> " in out and "wrote part.py" in out and "# Pins" not in out


def test_the_example_parts_report_their_known_faults():
    root = Path(__file__).resolve().parent.parent / "examples"
    usb = score_part(root / "c3_usb" / "components" / "HRO" / "TYPE-C-31-M-12")
    # EasyEDA's own footprint carries the joined pads (A1B12); the KiCad one pcb-space paired it with did not.
    assert usb["grade"] != "bad", usb
    assert not any("no pad" in m for _s, m in usb["findings"]), usb
    assert any("A1B12" in m and "wider than" in m for _s, m in usb["findings"]), usb  # the library item the bar allows
    ldo = score_part(root / "c3_usb" / "components" / "DIODES" / "AP2112K-3.3TRG1")
    assert ldo["grade"] != "bad"


def test_check_refuses_a_fail_grade_part(tmp_path: Path):
    from pcbc.language import check_board

    bad = _write_part(tmp_path / "components" / "Acme" / "PART", _symbol(GOOD_PINS), _footprint(["1", "2", "3"]))
    write_split(bad / "part.py", 'from pcbc import Component\npart = Component(name="PART", prefix="U", lcsc="C1")\n')
    good = _write_part(tmp_path / "components" / "Acme" / "OK", _symbol(GOOD_PINS), _footprint(["1", "2", "3", "4"]))
    write_split(good / "part.py", 'from pcbc import Component\npart = Component(name="OK", prefix="U", lcsc="C2")\n')
    board = tmp_path / "b.py"
    write_split(board, "from pcbc import *\n"
        'VIN = Power("VIN"); GND = Ground("GND"); EN = Net("EN"); SW = Net("SW")\n'
        'U1 = load("components/Acme/PART"); U1("U1", VIN=VIN, GND=GND, EN=EN, SW=SW)\n'
        'U2 = load("components/Acme/OK"); U2("U2", VIN=VIN, GND=GND, EN=EN, SW=SW)\n'
        'SchPlace("U1", left=20, top=20); SchPlace("U2", left=80, top=20)\n'
        'Board(width=20, height=20, layers=2, stackup="jlcpcb_2l_1oz")\n')
    fails = check_board(board, pcb=False)
    assert fails == ["U1: library symbol pins with no pad in the footprint: 4; the netlist would drop them"], fails


def _vrml_box(path: Path, lo: tuple[float, float, float], hi: tuple[float, float, float]) -> None:
    """A VRML box from `lo` to `hi` (mm), in KiCad's VRML unit (2.54 mm), as easyeda2kicad writes its `.wrl`."""
    u = [v / 2.54 for v in lo]
    w = [v / 2.54 for v in hi]
    pts = [(x, y, z) for x in (u[0], w[0]) for y in (u[1], w[1]) for z in (u[2], w[2])]
    faces = "0,1,3,2,-1,4,6,7,5,-1,0,4,5,1,-1,2,3,7,6,-1,0,2,6,4,-1,1,5,7,3,-1"
    path.write_text(
        "#VRML V2.0 utf8\nShape { appearance Appearance { material Material { diffuseColor 0.5 0.5 0.5 } }\n"
        " geometry IndexedFaceSet { coord Coordinate { point [ "
        + ", ".join(f"{a:.4f} {b:.4f} {c:.4f}" for a, b, c in pts)
        + " ] }\n coordIndex [ " + faces + " ] } }\n"
    )


XH_STEP = Path(__file__).resolve().parent.parent / "examples" / "buck" / "components" / "JST" / "B2B-XH-A" / "CONN-TH_B2B-XH-A-LF-SN.step"
NEEDS_XH_STEP = pytest.mark.skipif(
    not XH_STEP.exists(), reason="the JST XH STEP is fetched (`pcbc fetch`), not in git: examples/**/*.step is ignored"
)


@pytest.mark.kicad
@NEEDS_XH_STEP
def test_the_model_offset_is_easyedas_placement_measured_by_kicad(tmp_path: Path):
    """easyeda2kicad writes `(offset (xyz 0 0 0))` and copies the STEP as EasyEDA serves it; the JST XH
    STEP's own box is centred at (1.25, 2.2505) with its pin tips at z -4.3, and EasyEDA places that
    centre at T = (0, 0.475) and the bottom at -2.5 (its `.wrl` bake). offset = T - R*c, measured with
    KiCad's own loader at the part's rotation: (1.25, 2.726, 1.8) at 180, the investigation's measured
    pin shift on buck J_OUT/J_IN and node J_LOAD. At 90 KiCad turns the model by -90 in its y-up frame,
    so R*c = (2.2505, -1.25) and the offset is (-2.25, 1.725, 1.8): pins the sign."""
    from pcbc.model3d import model_offset
    from pcbc.source import _kicad_cli

    cli = _kicad_cli()
    assert cli is not None
    placed = tmp_path / "placed.wrl"
    _vrml_box(placed, (-3.75, 0.475 - 2.85, -2.5), (3.75, 0.475 + 2.85, 7.0))
    assert model_offset(XH_STEP, placed, (0, 0, 180), cli) == ((1.25, 2.726, 1.8), "")
    assert model_offset(XH_STEP, placed, (0, 0, 90), cli) == ((-2.25, 1.725, 1.8), "")
    assert model_offset(XH_STEP, placed, (0, 0, 0), cli) == ((-1.25, -1.775, 1.8), "")
    # A .wrl kept alone (no STEP) was baked before KiCad's turn: offset = T - R*T, 0 at rotation 0.
    assert model_offset(placed, placed, (0, 0, 180), cli) == ((0.0, 0.95, 0.0), "")
    assert model_offset(placed, placed, (0, 0, 0), cli) == ((0.0, 0.0, 0.0), "")
    # A file KiCad cannot load is a fact, not a zero.
    bad = tmp_path / "bad.step"
    bad.write_text("ISO-10303-21;")
    off, why = model_offset(bad, placed, (0, 0, 0), cli)
    assert off is None and "bad.step" in why


@pytest.mark.kicad
@NEEDS_XH_STEP
def test_fetch_writes_the_measured_model_offset(tmp_path: Path):
    """`pcbc fetch` keeps the STEP and writes the offset KiCad measured against easyeda2kicad's `.wrl`,
    not easyeda2kicad's (0 0 0)."""
    script = tmp_path / "easyeda2kicad"
    sym = _symbol(GOOD_PINS, name="TPS1").replace("(version 20251024)", "(version 20211014)")
    mod = _footprint(["1", "2", "3", "4"], legacy=True, model=True).replace(
        '(model "part.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0)))',
        '(model "/somewhere/e.3dshapes/XH.wrl" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 180)))',
    )
    placed = tmp_path / "XH.wrl"
    _vrml_box(placed, (-3.75, 0.475 - 2.85, -2.5), (3.75, 0.475 + 2.85, 7.0))
    script.write_text(
        "#!/usr/bin/env python3\nimport sys, pathlib, shutil\n"
        "out = pathlib.Path(sys.argv[sys.argv.index('--output') + 1])\n"
        f"out.write_text({sym!r})\n"
        "pretty = out.with_name(out.stem + '.pretty'); pretty.mkdir()\n"
        f"(pretty / 'XH.kicad_mod').write_text({mod!r})\n"
        "shapes = out.with_name(out.stem + '.3dshapes'); shapes.mkdir()\n"
        f"shutil.copyfile({str(XH_STEP)!r}, shapes / 'XH.step')\n"
        f"shutil.copyfile({str(placed)!r}, shapes / 'XH.wrl')\n"
    )
    script.chmod(script.stat().st_mode | stat.S_IEXEC)
    r = fetch_lcsc("C158012", tmp_path / "components", easyeda2kicad=str(script))
    text = (Path(r["dir"]) / "XH.kicad_mod").read_text()
    assert r["model"] == "XH.step"
    assert re.search(r'\(model "XH\.step"\s*\(offset\s*\(xyz 1\.25 2\.726 1\.8\)', text), text[text.find("(model"):]
    assert not any("3D model offset" in m for _s, m in r["score"]["findings"]), r["score"]["findings"]


def test_part_py_text_keeps_fetched_text_out_of_the_code():
    """part.py is run by `load()`, and its strings come from EasyEDA: a quote in an MPN or a newline in a category
    is text in the written file, never a statement (a fetched file is data; nothing fetched is executed)."""
    from pcbc.symbol import _pins_geom, extract_main_symbol

    pins = _pins_geom(extract_main_symbol(_symbol(GOOD_PINS))[1])
    evil = 'X", kind=__import__("os").system("echo PWNED") or "'
    text = part_py_text(
        mpn=evil, manufacturer='M"\nimport os', lcsc="C1", category="Cat\nRAN = True", symbol="S.kicad_sym",
        footprint="F.kicad_mod", mod_text=_footprint(["1", "2", "3", "4"]), pins=pins,
        report={"grade": "good", "score": 100},
    )
    ns: dict = {}
    exec(text.replace("from pcbc import Component", "from pcbc.circuit import _library_component as Component"), ns)  # noqa: S102
    assert "RAN" not in ns and "os" not in ns, text
    assert ns["part"].mpn == evil and ns["part"].manufacturer == 'M"\nimport os' and ns["part"].kind == "ic", text
