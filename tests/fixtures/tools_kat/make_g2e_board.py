"""The gerber2ems known-answer board (`docs/tools-kat.md`): a 50 ohm-class microstrip exported by KiCad, as gerber2ems
reads it.

- `gerber2ems/board.kicad_pcb`: a two-layer board 24 x 6 mm. One F.Cu track, 0.35 mm wide, 20 mm long, over a B.Cu
  plane (a filled zone over the whole board) through 0.2 mm of er 4.5: the KAT's thin JLC-like line, 49.71 ohm with
  35 um copper by Hammerstad-Jensen (= scikit-rf). Two virtual footprints `kat:Simulation_Port` (no pads), SP1 and SP2,
  sit on the track's ends facing inward (gerber2ems reads ports from the position file by that footprint name). The
  drill/place origin is the board's bottom-left corner, as gerber2ems requires.
- `gerber2ems/run/`: what gerber2ems runs on. `simulation.json` (two 50 ohm MSL ports as wide as the track, port 1
  driven, 0.2-6 GHz) and `fab/stackup.json` (the board's stackup in gerber2ems's format; KiCad does not write it) come
  from this script; `fab/*.gbr`, `fab/*-PTH.drl` and `fab/*-pos.csv` are KiCad's exports of the board (`--export`).

    python tests/fixtures/tools_kat/make_g2e_board.py            # rewrite board, simulation.json, stackup.json
    python tests/fixtures/tools_kat/make_g2e_board.py --export   # and re-export the fab files with kicad-cli
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from make_boards import LAYERS, _g, edge, project, uid  # noqa: E402

OUT = HERE / "gerber2ems"
CASE = "g2e"
X0, Y0, X1, Y1 = 100.0, 100.0, 124.0, 106.0  # board outline (KiCad coordinates, y down)
TRACE_W = 0.35
TRACE_Y = 103.0
TRACE_X0, TRACE_X1 = 102.0, 122.0
H_MM, ER, CU_MM = 0.2, 4.5, 0.035

SETUP = f"""\t(setup
\t\t(stackup
\t\t\t(layer "F.SilkS"
\t\t\t\t(type "Top Silk Screen")
\t\t\t)
\t\t\t(layer "F.Paste"
\t\t\t\t(type "Top Solder Paste")
\t\t\t)
\t\t\t(layer "F.Mask"
\t\t\t\t(type "Top Solder Mask")
\t\t\t\t(thickness 0)
\t\t\t)
\t\t\t(layer "F.Cu"
\t\t\t\t(type "copper")
\t\t\t\t(thickness {_g(CU_MM)})
\t\t\t)
\t\t\t(layer "dielectric 1"
\t\t\t\t(type "core")
\t\t\t\t(thickness {_g(H_MM)})
\t\t\t\t(material "FR4")
\t\t\t\t(epsilon_r {_g(ER)})
\t\t\t\t(loss_tangent 0)
\t\t\t)
\t\t\t(layer "B.Cu"
\t\t\t\t(type "copper")
\t\t\t\t(thickness {_g(CU_MM)})
\t\t\t)
\t\t\t(layer "B.Mask"
\t\t\t\t(type "Bottom Solder Mask")
\t\t\t\t(thickness 0)
\t\t\t)
\t\t\t(layer "B.Paste"
\t\t\t\t(type "Bottom Solder Paste")
\t\t\t)
\t\t\t(layer "B.SilkS"
\t\t\t\t(type "Bottom Silk Screen")
\t\t\t)
\t\t\t(copper_finish "None")
\t\t\t(dielectric_constraints no)
\t\t)
\t\t(pad_to_mask_clearance 0)
\t\t(allow_soldermask_bridges_in_footprints no)
\t\t(aux_axis_origin {_g(X0)} {_g(Y1)})
\t)
"""


def port_footprint(ref: str, x: float, y: float, rot: float) -> str:
    return f"""\t(footprint "kat:Simulation_Port"
\t\t(layer "F.Cu")
\t\t(uuid "{uid(CASE, ref)}")
\t\t(at {_g(x)} {_g(y)} {_g(rot)})
\t\t(property "Reference" "{ref}"
\t\t\t(at 0 -1 {_g(rot)})
\t\t\t(layer "F.Fab")
\t\t\t(uuid "{uid(CASE, ref, 'ref')}")
\t\t\t(effects
\t\t\t\t(font
\t\t\t\t\t(size 0.5 0.5)
\t\t\t\t\t(thickness 0.08)
\t\t\t\t)
\t\t\t)
\t\t)
\t\t(property "Value" "Simulation_Port"
\t\t\t(at 0 1 {_g(rot)})
\t\t\t(layer "F.Fab")
\t\t\t(uuid "{uid(CASE, ref, 'value')}")
\t\t\t(effects
\t\t\t\t(font
\t\t\t\t\t(size 0.5 0.5)
\t\t\t\t\t(thickness 0.08)
\t\t\t\t)
\t\t\t)
\t\t)
\t\t(attr smd)
\t)
"""


def board() -> str:
    body = port_footprint("SP1", TRACE_X0, TRACE_Y, -90)  # gerber2ems: rotation -90 = port runs +x from its point
    body += port_footprint("SP2", TRACE_X1, TRACE_Y, 90)  # rotation 90 = port runs -x
    body += f"""\t(segment
\t\t(start {_g(TRACE_X0)} {_g(TRACE_Y)})
\t\t(end {_g(TRACE_X1)} {_g(TRACE_Y)})
\t\t(width {_g(TRACE_W)})
\t\t(layer "F.Cu")
\t\t(net "SIG")
\t\t(uuid "{uid(CASE, 'track')}")
\t)
"""
    pts = [(X0, Y0), (X1, Y0), (X1, Y1), (X0, Y1)]
    xy = " ".join(f"(xy {_g(x)} {_g(y)})" for x, y in pts)
    body += f"""\t(zone
\t\t(net "GND")
\t\t(layer "B.Cu")
\t\t(uuid "{uid(CASE, 'plane')}")
\t\t(hatch edge 0.5)
\t\t(connect_pads yes
\t\t\t(clearance 0)
\t\t)
\t\t(min_thickness 0.25)
\t\t(filled_areas_thickness no)
\t\t(fill yes
\t\t\t(thermal_gap 0.5)
\t\t\t(thermal_bridge_width 0.5)
\t\t)
\t\t(polygon
\t\t\t(pts {xy})
\t\t)
\t\t(filled_polygon
\t\t\t(layer "B.Cu")
\t\t\t(pts {xy})
\t\t)
\t)
"""
    body += edge(CASE, X0, Y0, X1, Y1)
    return (
        "(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbc-tools-kat\")\n\t(generator_version \"10.0\")\n"
        f"\t(general\n\t\t(thickness {_g(H_MM + 2 * CU_MM)})\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n"
        + LAYERS + SETUP + body + ")\n"
    )


def stackup() -> str:
    def layer(name, kind, thickness, material=None, eps=None, tand=None):
        return {"name": name, "type": kind, "color": None, "thickness": thickness, "material": material,
                "epsilon": eps, "lossTangent": tand}

    layers = [
        layer("F.Cu", "copper", CU_MM),
        layer("dielectric 1", "core", H_MM, "FR4", ER, 0.0),
        layer("B.Cu", "copper", CU_MM),
    ]
    return json.dumps({"layers": layers, "format_version": "1.0"}, indent=4) + "\n"


def simulation() -> str:
    port = {"width": round(TRACE_W * 1000), "length": 600, "impedance": 50, "layer": 0, "plane": 1}
    cfg = {
        "format_version": "1.2",
        "frequency": {"start": 2e8, "stop": 6e9},
        "pixel_size": 5,
        "ports": [dict(port, excite=True), dict(port, excite=False)],
        "traces": [{"start": 0, "stop": 1, "interface": {"max_frequency": 6e9, "se_impedance_nominal": 50,
                                                         "se_impedance_tolerance": 0.1}}],
    }
    return json.dumps(cfg, indent=4) + "\n"


def files() -> dict[str, str]:
    return {
        "board.kicad_pcb": board(),
        "board.kicad_pro": project("board"),
        "run/simulation.json": simulation(),
        "run/fab/stackup.json": stackup(),
    }


def export(cli: str = "kicad-cli") -> None:
    """KiCad's fab outputs into run/fab: F.Cu, B.Cu and Edge.Cuts Gerbers, the plated drill file (no holes; gerber2ems
    requires one), the front position file from the drill/place origin."""
    fab = OUT / "run" / "fab"
    for old in list(fab.glob("*.gbr")) + list(fab.glob("*.drl")) + list(fab.glob("*pos.csv")):
        old.unlink()
    pcb = str(OUT / "board.kicad_pcb")
    subprocess.run([cli, "pcb", "export", "gerbers", "--layers", "F.Cu,B.Cu,Edge.Cuts", "--no-protel-ext",
                    "-o", str(fab) + "/", pcb], check=True)
    subprocess.run([cli, "pcb", "export", "drill", "--format", "excellon", "--excellon-units", "mm",
                    "--excellon-zeros-format", "decimal", "--excellon-separate-th", "--drill-origin", "plot",
                    "-o", str(fab) + "/", pcb], check=True)
    subprocess.run([cli, "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--side", "front",
                    "--use-drill-file-origin", "-o", str(fab / "board-top-pos.csv"), pcb], check=True)
    for job in fab.glob("*.gbrjob"):
        job.unlink()


if __name__ == "__main__":
    for rel, text in files().items():
        p = OUT / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        print(p)
    if "--export" in sys.argv:
        export(shutil.which("kicad-cli") or "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli")
        for p in sorted((OUT / "run" / "fab").iterdir()):
            print(p)
