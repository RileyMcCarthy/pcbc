"""tools/migrate_board.py: each rewrite the converter makes, on a small board.py in a temporary directory.

The converter reads syntax only (it never runs the board), so these boards need no installed parts beyond the one
copied from examples/blinky.
"""

from __future__ import annotations

import importlib.util
import json
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("migrate_board", ROOT / "tools" / "migrate_board.py")
migrate = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(migrate)

LED_PART = ROOT / "examples" / "blinky" / "components" / "KENTO" / "KT-0603R"

HEAD = """from pcbc import Board, Ground, Net, NetReq, Pair, Path, Power, Resistor, load

VCC = Power("VCC")
GND = Ground("GND")
LED = Net("LED")
D = load("components/KENTO/KT-0603R")
D("D1", A=LED, K=GND)
"""


def convert(tmp_path: Path, body: str, capsys) -> tuple[str, dict]:
    shutil.copytree(LED_PART, tmp_path / "components" / "KENTO" / "KT-0603R")
    (tmp_path / "board.py").write_text(HEAD + body)
    migrate.main([str(tmp_path / "board.py"), "--json"])
    report = json.loads(capsys.readouterr().out)
    return (tmp_path / "board.star").read_text(), report


def test_a_board_with_no_stackup_is_not_silently_four_layers(tmp_path, capsys):
    star, report = convert(tmp_path, 'Board()\nNetReq("GND", kind="power")\n', capsys)
    assert "Board(fab=jlcpcb_4l_1oz)  # converted: the Python default stackup" in star
    assert any("names no stackup" in u["what"] for u in report["unconverted"])
    assert "Plane(" not in star, "four layers had no implicit pour in the Python tree"


def test_four_layers_named_get_no_implicit_pour(tmp_path, capsys):
    star, _ = convert(tmp_path, 'Board(stackup="jlcpcb_4l_1oz")\nNetReq("GND", kind="power")\n', capsys)
    assert "Plane(" not in star


def test_two_layers_pour_gnd_when_a_power_glob_matches_it(tmp_path, capsys):
    star, _ = convert(tmp_path, 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nNetReq("G*", kind="power")\n', capsys)
    assert 'Plane("GND", "B.Cu")' in star


def test_a_power_kind_on_a_net_declaration_becomes_power(tmp_path, capsys):
    star, _ = convert(tmp_path, 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nNetReq("LED", kind="power", volts=3.3)\n', capsys)
    assert 'LED = Power("LED")' in star
    assert 'Rail("LED", nominal=3.3)' in star, "a supply's voltage is its Rail (direction §0.7); tol_pct= is not invented"
    assert 'NetReq("LED"' not in star


def test_a_glob_is_expanded_and_its_kind_moves_to_every_match(tmp_path, capsys):
    body = 'AIN0 = Net("AIN0")\nAIN1 = Net("AIN1")\nBoard(layers=2, stackup="jlcpcb_2l_1oz")\nNetReq("AIN*", kind="analog", max_mm=30)\n'
    star, _ = convert(tmp_path, body, capsys)
    assert 'AIN0 = Net("AIN0", kind="analog")' in star and 'AIN1 = Net("AIN1", kind="analog")' in star
    assert 'NetReq("AIN0", "AIN1", span_mm=30)' in star


def test_a_reference_layer_becomes_the_net_poured_on_it(tmp_path, capsys):
    body = 'P = Net("D_P")\nN = Net("D_N")\nBoard(layers=2, stackup="jlcpcb_2l_1oz")\nNetReq("GND", kind="power")\n'
    star, _ = convert(tmp_path, body + 'Pair("D_P", "D_N", z_diff_ohm=90, reference="B.Cu")\n', capsys)
    assert 'reference="GND"' in star
    star, report = convert(tmp_path / "x", body + 'Pair("D_P", "D_N", z_diff_ohm=90, reference="F.Cu")\n', capsys)
    assert any('reference="F.Cu"' in u["what"] for u in report["unconverted"])


def test_a_path_span_is_left_for_check_to_refuse(tmp_path, capsys):
    star, report = convert(tmp_path, 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPath("LED", "D1.A", "D1.K", max_mm=20)\n', capsys)
    assert 'Path("LED", "D1.A", "D1.K", max_mm=20)' in star
    assert "length_mm" not in star
    assert any("max_mm" in u["what"] for u in report["unconverted"])


def test_comments_inside_a_rewritten_statement_are_kept(tmp_path, capsys):
    body = 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nPath(\n    "LED",\n    "D1.A",  # Kelvin tap: TI SLVSD26C 9.4.1\n    "D1.K",\n    kind="feedback",\n)\n'
    star, _ = convert(tmp_path, body, capsys)
    assert "# Kelvin tap: TI SLVSD26C 9.4.1" in star
    assert 'Path("LED", "D1.A", "D1.K", sense=True)' in star


def test_a_numbered_pin_splat_becomes_p_keywords(tmp_path, capsys):
    star, _ = convert(tmp_path, 'Board(layers=2, stackup="jlcpcb_2l_1oz")\nD("D2", **{"A": LED, "2": GND})\n', capsys)
    assert 'D("D2", p2=GND, **{"A": LED})' in star


def test_a_part_with_no_device_is_refused_not_inferred_from_its_prefix(tmp_path, capsys):
    # What a part does between its pins is part data (direction §0.7): the converter never reads it off the prefix.
    _, report = convert(tmp_path, 'Board(layers=2, stackup="jlcpcb_2l_1oz")\n', capsys)
    assert any("names no device=" in u["what"] for u in report["unconverted"]), report["unconverted"]
    star = (tmp_path / "components" / "KENTO" / "KT-0603R" / "part.star").read_text()
    assert "device=" not in star


def test_a_schematic_core_is_kept_line_for_line_and_a_keyword_the_rust_sheet_lacks_is_refused(tmp_path, capsys):
    (tmp_path / "schematic.core.py").write_text(
        "from pcbc import SchPlace, SchRegion\n"
        "# the decoupling hangs off the pin\n"
        'SchRegion("led", title="LED", members=("D1",))\n'
        'SchPlace("D1", to="R1.2", reason="beside its resistor")\n'
        'SchPlace("R1", along="D1.1", align="D1.2")\n'
        'SchLabel("LED", pin="D1.A", at=(1.27, 0), rotate=0, justify="left")\n'
    )
    _, report = convert(tmp_path, 'Board(layers=2, stackup="jlcpcb_2l_1oz")\n', capsys)
    core = (tmp_path / "schematic.core.star").read_text()
    assert report["schematic_core"].endswith("schematic.core.star")
    assert "import" not in core
    assert "# the decoupling hangs off the pin" in core
    assert 'SchRegion("led", title="LED", members=("D1",))' in core
    assert 'SchPlace("D1", to="R1.2")  # beside its resistor' in core
    assert "align" not in core and "SchLabel" not in core
    refused = [u["what"] for u in report["unconverted"]]
    assert any("SchPlace() takes no align" in w for w in refused)
    assert any("SchLabel() takes no at" in w for w in refused)
