"""The KiCad 10 boards of the tools known-answer tests (`docs/tools-kat.md`, audit A3): plain s-expressions, nothing
from pcbc's emitter, so an answer is the tool's and the hand calculation's alone.

Three cases, each a project directory (`.kicad_pcb`, `.kicad_pro`, and a `.kicad_sch` carrying padne's directives):

- `strip`: one F.Cu track, 1.0 mm wide, between two 1.0 mm square SMD pads 50 mm apart. The track's round ends lie
  inside the pads, so the copper is one 51 x 1 mm rectangle and the copper between the pads' inner edges is a
  49 x 1 mm strip: R = rho * 49 / (1.0 * 0.035).
- `plane`: a filled F.Cu zone, 40 x 20 mm, with a 1 x 20 mm SMD pad across each end. The pads span the plane's full
  width, so the current is one-dimensional and the plane between the pads' inner edges is 38 x 20 mm:
  R = rho * 38 / (20 * 0.035). The fill is written in the file (the board is read as saved; nothing refills it).

The stackup is written: 35 um outer copper, the thickness every reference uses. The test imports the dimensions
below, so the geometry and the reference come from one place.

    python tests/fixtures/tools_kat/make_boards.py        # rewrite the checked-in boards beside this file
    python tests/fixtures/tools_kat/make_boards.py OUT    # write them elsewhere, to open in KiCad

The checked-in files are this script's output byte for byte (a test holds them to it).
"""

from __future__ import annotations

import json
import sys
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent

CU_MM = 0.035  # outer copper thickness, the stackup's and every reference's
RHO_OHM_M = 1.72e-8  # copper resistivity the references use (the task's value)

# strip: pads J1, J2 on net STRIP; the track joins their centres
STRIP_W = 1.0
STRIP_X0, STRIP_X1, STRIP_Y = 10.0, 60.0, 10.0
STRIP_PAD = 1.0  # square pad side, equal to the track width
STRIP_L = (STRIP_X1 - STRIP_X0) - STRIP_PAD  # pad inner edge to pad inner edge: 49 mm

# plane: zone on net PLANE over [PLANE_X0, PLANE_X1] x [PLANE_Y0, PLANE_Y1]; J1, J2 span its width at each end
PLANE_X0, PLANE_X1 = 10.0, 50.0
PLANE_Y0, PLANE_Y1 = 10.0, 30.0
PLANE_W = PLANE_Y1 - PLANE_Y0  # 20 mm
PLANE_PAD = 1.0  # pad length along x
PLANE_L = (PLANE_X1 - PLANE_X0) - 2 * PLANE_PAD  # 38 mm

# pour: a regulator's output pour on F.Cu, net VOUT, shaped as a T: a trunk from the regulator's output pad U1.1 to a
# junction, branch A on to the first load's pad L1.1, branch B off the junction to the second load's L2.1. Every leg
# is a uniform strip, so far from the pads and the junction the current in it is one-dimensional and its drop is
# I rho dx / (w t) with I fixed by the declared loads alone (a tree). The zone is written unfilled, as pcbc emits
# zones: KiCad fills it (padne-run --refill-zones), and every pad lies inside it, so the copper is the outline.
POUR_Y = 20.0  # the trunk's and branch A's centreline
TRUNK_W, TRUNK_X0, TRUNK_X1 = 6.0, 10.0, 76.0  # trunk: x 10..76, y 17..23; its last 6 mm is the junction
BRANCH_A_W, BRANCH_A_X1 = 4.0, 126.0  # branch A: x 76..126, y 18..22
BRANCH_B_W, BRANCH_B_X, BRANCH_B_Y1 = 3.0, 73.0, 63.0  # branch B: x 71.5..74.5, y 23..63
POUR_PAD = 2.0  # square pad side
POUR_PADS = {"U1": (12.0, POUR_Y), "L1": (124.0, POUR_Y), "L2": (BRANCH_B_X, 61.0)}
POUR_AMPS = {"L1": 2.0, "L2": 1.0}  # the loads' declared currents, each drawn from the regulator's pad
JUNCTION = (BRANCH_B_X, POUR_Y)  # where the three legs' centrelines meet


def uid(*parts: object) -> str:
    return str(uuid.uuid5(uuid.NAMESPACE_URL, "pcbc-tools-kat/" + "/".join(str(p) for p in parts)))


def _g(x: float) -> str:
    return f"{x:g}"


LAYERS = """\t(layers
\t\t(0 "F.Cu" signal)
\t\t(2 "B.Cu" signal)
\t\t(9 "F.Adhes" user "F.Adhesive")
\t\t(11 "B.Adhes" user "B.Adhesive")
\t\t(13 "F.Paste" user)
\t\t(15 "B.Paste" user)
\t\t(5 "F.SilkS" user "F.Silkscreen")
\t\t(7 "B.SilkS" user "B.Silkscreen")
\t\t(1 "F.Mask" user)
\t\t(3 "B.Mask" user)
\t\t(17 "Dwgs.User" user "User.Drawings")
\t\t(19 "Cmts.User" user "User.Comments")
\t\t(25 "Edge.Cuts" user)
\t\t(27 "Margin" user)
\t\t(31 "F.CrtYd" user "F.Courtyard")
\t\t(29 "B.CrtYd" user "B.Courtyard")
\t\t(35 "F.Fab" user)
\t\t(33 "B.Fab" user)
\t)
"""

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
\t\t\t\t(thickness 1.51)
\t\t\t\t(material "FR4")
\t\t\t\t(epsilon_r 4.5)
\t\t\t\t(loss_tangent 0.02)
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
\t)
"""


def footprint(case: str, ref: str, x: float, y: float, net: str, size: tuple[float, float]) -> str:
    sx, sy = size
    return f"""\t(footprint "kat:Pad"
\t\t(layer "F.Cu")
\t\t(uuid "{uid(case, ref)}")
\t\t(at {_g(x)} {_g(y)})
\t\t(property "Reference" "{ref}"
\t\t\t(at 0 -2 0)
\t\t\t(layer "F.Fab")
\t\t\t(uuid "{uid(case, ref, 'ref')}")
\t\t\t(effects
\t\t\t\t(font
\t\t\t\t\t(size 0.5 0.5)
\t\t\t\t\t(thickness 0.08)
\t\t\t\t)
\t\t\t)
\t\t)
\t\t(property "Value" "kat"
\t\t\t(at 0 2 0)
\t\t\t(layer "F.Fab")
\t\t\t(uuid "{uid(case, ref, 'value')}")
\t\t\t(effects
\t\t\t\t(font
\t\t\t\t\t(size 0.5 0.5)
\t\t\t\t\t(thickness 0.08)
\t\t\t\t)
\t\t\t)
\t\t)
\t\t(attr smd)
\t\t(pad "1" smd rect
\t\t\t(at 0 0)
\t\t\t(size {_g(sx)} {_g(sy)})
\t\t\t(layers "F.Cu" "F.Mask" "F.Paste")
\t\t\t(net "{net}")
\t\t\t(uuid "{uid(case, ref, 'pad1')}")
\t\t)
\t)
"""


def edge(case: str, x0: float, y0: float, x1: float, y1: float) -> str:
    return f"""\t(gr_rect
\t\t(start {_g(x0)} {_g(y0)})
\t\t(end {_g(x1)} {_g(y1)})
\t\t(stroke
\t\t\t(width 0.05)
\t\t\t(type default)
\t\t)
\t\t(fill no)
\t\t(layer "Edge.Cuts")
\t\t(uuid "{uid(case, 'edge')}")
\t)
"""


def board(case: str, body: str) -> str:
    return (
        "(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbc-tools-kat\")\n\t(generator_version \"10.0\")\n"
        "\t(general\n\t\t(thickness 1.58)\n\t\t(legacy_teardrops no)\n\t)\n\t(paper \"A4\")\n"
        + LAYERS + SETUP + body + ")\n"
    )


def strip_board() -> str:
    c = "strip"
    body = footprint(c, "J1", STRIP_X0, STRIP_Y, "STRIP", (STRIP_PAD, STRIP_PAD))
    body += footprint(c, "J2", STRIP_X1, STRIP_Y, "STRIP", (STRIP_PAD, STRIP_PAD))
    body += f"""\t(segment
\t\t(start {_g(STRIP_X0)} {_g(STRIP_Y)})
\t\t(end {_g(STRIP_X1)} {_g(STRIP_Y)})
\t\t(width {_g(STRIP_W)})
\t\t(layer "F.Cu")
\t\t(net "STRIP")
\t\t(uuid "{uid(c, 'track')}")
\t)
"""
    body += edge(c, STRIP_X0 - 5, STRIP_Y - 5, STRIP_X1 + 5, STRIP_Y + 5)
    return board(c, body)


def plane_board() -> str:
    c = "plane"
    ym = (PLANE_Y0 + PLANE_Y1) / 2
    body = footprint(c, "J1", PLANE_X0 + PLANE_PAD / 2, ym, "PLANE", (PLANE_PAD, PLANE_W))
    body += footprint(c, "J2", PLANE_X1 - PLANE_PAD / 2, ym, "PLANE", (PLANE_PAD, PLANE_W))
    pts = [(PLANE_X0, PLANE_Y0), (PLANE_X1, PLANE_Y0), (PLANE_X1, PLANE_Y1), (PLANE_X0, PLANE_Y1)]
    xy = " ".join(f"(xy {_g(x)} {_g(y)})" for x, y in pts)
    body += f"""\t(zone
\t\t(net "PLANE")
\t\t(layer "F.Cu")
\t\t(uuid "{uid(c, 'zone')}")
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
\t\t\t(layer "F.Cu")
\t\t\t(pts {xy})
\t\t)
\t)
"""
    body += edge(c, PLANE_X0 - 5, PLANE_Y0 - 5, PLANE_X1 + 5, PLANE_Y1 + 5)
    return board(c, body)


def pour_outline() -> list[tuple[float, float]]:
    """The T's outline, clockwise on screen (KiCad's y points down)."""
    ty0, ty1 = POUR_Y - TRUNK_W / 2, POUR_Y + TRUNK_W / 2
    ay0, ay1 = POUR_Y - BRANCH_A_W / 2, POUR_Y + BRANCH_A_W / 2
    bx0, bx1 = BRANCH_B_X - BRANCH_B_W / 2, BRANCH_B_X + BRANCH_B_W / 2
    return [(TRUNK_X0, ty0), (TRUNK_X1, ty0), (TRUNK_X1, ay0), (BRANCH_A_X1, ay0), (BRANCH_A_X1, ay1), (TRUNK_X1, ay1),
            (TRUNK_X1, ty1), (bx1, ty1), (bx1, BRANCH_B_Y1), (bx0, BRANCH_B_Y1), (bx0, ty1), (TRUNK_X0, ty1)]


POUR_AREA = (TRUNK_X1 - TRUNK_X0) * TRUNK_W + (BRANCH_A_X1 - TRUNK_X1) * BRANCH_A_W \
    + (BRANCH_B_Y1 - (POUR_Y + TRUNK_W / 2)) * BRANCH_B_W  # 716 mm2


def pour_board() -> str:
    c = "pour"
    body = "".join(footprint(c, ref, x, y, "VOUT", (POUR_PAD, POUR_PAD)) for ref, (x, y) in POUR_PADS.items())
    xy = " ".join(f"(xy {_g(x)} {_g(y)})" for x, y in pour_outline())
    body += f"""\t(zone
\t\t(net "VOUT")
\t\t(layer "F.Cu")
\t\t(uuid "{uid(c, 'zone')}")
\t\t(hatch edge 0.5)
\t\t(connect_pads yes
\t\t\t(clearance 0.2)
\t\t)
\t\t(min_thickness 0.25)
\t\t(filled_areas_thickness no)
\t\t(fill
\t\t\t(thermal_gap 0.5)
\t\t\t(thermal_bridge_width 0.5)
\t\t)
\t\t(polygon
\t\t\t(pts {xy})
\t\t)
\t)
"""
    body += edge(c, TRUNK_X0 - 5, POUR_Y - 8, BRANCH_A_X1 + 5, BRANCH_B_Y1 + 5)
    return board(c, body)


def project(name: str) -> str:
    pro = {
        "board": {
            "design_settings": {
                "defaults": {},
                "rules": {"min_clearance": 0.1, "min_track_width": 0.1, "min_copper_edge_clearance": 0.3},
                "rule_severities": {"lib_footprint_issues": "ignore", "lib_footprint_mismatch": "ignore"},
            }
        },
        "meta": {"filename": f"{name}.kicad_pro", "version": 3},
        "net_settings": {
            "classes": [{"name": "Default", "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.6, "via_drill": 0.3}],
            "meta": {"version": 4},
            "netclass_patterns": [],
        },
        "text_variables": {},
    }
    return json.dumps(pro, indent=2) + "\n"


def schematic(name: str, directives: list[str]) -> str:
    """A sheet with no symbols, only padne's directives as text (padne reads `(text "!padne ...")` lines)."""
    texts = "".join(
        f"""\t(text "{d}"
\t\t(exclude_from_sim no)
\t\t(at 25.4 {25.4 + 5.08 * i:g} 0)
\t\t(effects
\t\t\t(font
\t\t\t\t(size 1.27 1.27)
\t\t\t)
\t\t\t(justify left bottom)
\t\t)
\t\t(uuid "{uid(name, 'text', i)}")
\t)
"""
        for i, d in enumerate(directives)
    )
    return (
        f'(kicad_sch\n\t(version 20250114)\n\t(generator "pcbc-tools-kat")\n\t(generator_version "10.0")\n'
        f'\t(uuid "{uid(name, "sch")}")\n\t(paper "A4")\n\t(lib_symbols)\n'
        + texts
        + '\t(sheet_instances\n\t\t(path "/"\n\t\t\t(page "1")\n\t\t)\n\t)\n\t(embedded_fonts no)\n)\n'
    )


# 1 A from J1 to J2 through the copper; padne's conductivity is set to 1/RHO so its answer is comparable.
DIRECTIVES = [
    "!padne CURRENT i=1A f=J2.1 t=J1.1",
    f"!padne COPPER conductivity={1 / RHO_OHM_M:.10g}",
]


# The pour: each load draws its declared current out of the copper at its pad and returns it at the regulator's pad.
POUR_DIRECTIVES = [f"!padne CURRENT i={POUR_AMPS[ref]:g}A f={ref}.1 t=U1.1" for ref in sorted(POUR_AMPS)]
POUR_DIRECTIVES += DIRECTIVES[1:]


def files() -> dict[str, str]:
    out: dict[str, str] = {}
    for name, text, directives in (("strip", strip_board(), DIRECTIVES), ("plane", plane_board(), DIRECTIVES),
                                   ("pour", pour_board(), POUR_DIRECTIVES)):
        out[f"{name}/{name}.kicad_pcb"] = text
        out[f"{name}/{name}.kicad_pro"] = project(name)
        out[f"{name}/{name}.kicad_sch"] = schematic(name, directives)
    return out


def write(root: Path) -> list[Path]:
    written = []
    for rel, text in files().items():
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        written.append(p)
    return written


if __name__ == "__main__":
    root = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE
    for p in write(root):
        print(p)
