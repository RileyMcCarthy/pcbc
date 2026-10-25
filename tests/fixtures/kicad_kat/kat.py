"""Plain s-expression writers for the KiCad 10 known-answer boards (`docs/kicad-kat.md`).

Nothing here comes from pcbc's emitter: each board is the smallest KiCad 10 file that poses one
question to `kicad-cli pcb drc`, so a verdict is KiCad's alone. Every uuid is derived from the
case name and the item, so `make_kat.py` writes the same bytes every time.
"""

from __future__ import annotations

import json
import uuid
from dataclasses import dataclass, field

_NS = uuid.UUID("0b3d1c6e-6a2f-4f1e-9d7a-6b1a4c2e8f10")


def uid(*parts) -> str:
    return str(uuid.uuid5(_NS, "|".join(map(str, parts))))


def _n(v: float) -> str:
    return f"{round(v, 6):g}"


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


@dataclass
class Pad:
    number: str
    dx: float
    dy: float
    net: str | None
    w: float = 1.0
    h: float = 1.0
    layer: str = "F"  # "F", "B" (SMD) or "TH" (through hole, drill 0.4)
    mask_margin: float | None = None  # the pad's own solder mask expansion, mm


@dataclass
class Board:
    """One known-answer board: items in KiCad 10 native form (nets by name, no net table)."""

    case: str
    width: float = 40.0
    height: float = 20.0
    items: list[str] = field(default_factory=list)
    groups: list[tuple[str, list[str]]] = field(default_factory=list)

    # -- items; each returns its uuid so a group can name it ------------------------------------

    def footprint(self, ref: str, x: float, y: float, pads: list[Pad], rot: float = 0.0, *, silk: list[str] = (), lib: str = "kat:Part", path: str | None = None, attr: str = "smd") -> str:
        """A part made of `pads`; `path` links it to a schematic symbol (`"/<symbol uuid>"`), `silk` is
        footprint graphics text, `attr` the footprint's attributes (`"smd board_only"`)."""
        u = uid(self.case, "fp", ref)
        at = f"(at {_n(x)} {_n(y)}{' ' + _n(rot) if rot else ''})"
        body = [
            f'\t(footprint "{lib}"\n\t\t(layer "F.Cu")\n\t\t(uuid "{u}")\n\t\t{at}\n',
            f'\t\t(property "Reference" "{ref}"\n\t\t\t(at 0 -2 0)\n\t\t\t(layer "F.Fab")\n\t\t\t(uuid "{uid(self.case, "fp", ref, "ref")}")\n'
            "\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 0.5 0.5)\n\t\t\t\t\t(thickness 0.08)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n",
            f'\t\t(property "Value" "kat"\n\t\t\t(at 0 2 0)\n\t\t\t(layer "F.Fab")\n\t\t\t(uuid "{uid(self.case, "fp", ref, "val")}")\n'
            "\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 0.5 0.5)\n\t\t\t\t\t(thickness 0.08)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n",
        ]
        if path:
            body.append(f'\t\t(path "{path}")\n\t\t(sheetname "/")\n\t\t(sheetfile "{self.case}.kicad_sch")\n')
        body.append(f"\t\t(attr {attr})\n")
        for s in silk:
            body.append(s)
        for p in pads:
            net = f'\n\t\t\t(net "{p.net}")' if p.net else ""
            if p.mask_margin is not None:
                net += f"\n\t\t\t(solder_mask_margin {_n(p.mask_margin)})"
            prot = f" {_n(rot)}" if rot else ""
            if p.layer == "TH":
                body.append(
                    f'\t\t(pad "{p.number}" thru_hole circle\n\t\t\t(at {_n(p.dx)} {_n(p.dy)}{prot})\n\t\t\t(size {_n(p.w)} {_n(p.h)})\n'
                    f'\t\t\t(drill 0.4)\n\t\t\t(layers "*.Cu" "*.Mask"){net}\n\t\t\t(uuid "{uid(self.case, "pad", ref, p.number)}")\n\t\t)\n'
                )
            else:
                side = p.layer
                body.append(
                    f'\t\t(pad "{p.number}" smd rect\n\t\t\t(at {_n(p.dx)} {_n(p.dy)}{prot})\n\t\t\t(size {_n(p.w)} {_n(p.h)})\n'
                    f'\t\t\t(layers "{side}.Cu" "{side}.Mask" "{side}.Paste"){net}\n\t\t\t(uuid "{uid(self.case, "pad", ref, p.number)}")\n\t\t)\n'
                )
        body.append("\t)\n")
        self.items.append("".join(body))
        return u

    def track(self, pts: list[tuple[float, float]], net: str, w: float = 0.25, layer: str = "F.Cu", tag: str = "") -> list[str]:
        """A polyline as segments; returns the segment uuids."""
        out = []
        for i, ((x0, y0), (x1, y1)) in enumerate(zip(pts, pts[1:])):
            u = uid(self.case, "seg", tag, net, layer, x0, y0, x1, y1, i)
            self.items.append(
                f"\t(segment\n\t\t(start {_n(x0)} {_n(y0)})\n\t\t(end {_n(x1)} {_n(y1)})\n\t\t(width {_n(w)})\n"
                f'\t\t(layer "{layer}")\n\t\t(net "{net}")\n\t\t(uuid "{u}")\n\t)\n'
            )
            out.append(u)
        return out

    def via(self, x: float, y: float, net: str | None, size: float = 0.6, drill: float = 0.3, tag: str = "") -> str:
        u = uid(self.case, "via", tag, x, y)
        n = f'\n\t\t(net "{net}")' if net else ""
        self.items.append(f'\t(via\n\t\t(at {_n(x)} {_n(y)})\n\t\t(size {_n(size)})\n\t\t(drill {_n(drill)})\n\t\t(layers "F.Cu" "B.Cu"){n}\n\t\t(uuid "{u}")\n\t)\n')
        return u

    def zone(self, net: str, layer: str, pts: list[tuple[float, float]], *, clearance: float = 0.3, min_thickness: float = 0.25, name: str = "", connect: str = "") -> str:
        u = uid(self.case, "zone", net, layer, tuple(pts))
        poly = " ".join(f"(xy {_n(x)} {_n(y)})" for x, y in pts)
        nm = f'\n\t\t(name "{name}")' if name else ""
        pad_conn = connect or "\t\t(connect_pads\n\t\t\t(clearance " + _n(clearance) + ")\n\t\t)\n"
        self.items.append(
            f'\t(zone\n\t\t(net "{net}")\n\t\t(layer "{layer}")\n\t\t(uuid "{u}"){nm}\n'
            "\t\t(hatch edge 0.5)\n"
            f"{pad_conn}"
            f"\t\t(min_thickness {_n(min_thickness)})\n"
            "\t\t(filled_areas_thickness no)\n"
            "\t\t(fill yes\n\t\t\t(thermal_gap 0.3)\n\t\t\t(thermal_bridge_width 0.3)\n\t\t)\n"
            f"\t\t(polygon\n\t\t\t(pts\n\t\t\t\t{poly}\n\t\t\t)\n\t\t)\n\t)\n"
        )
        return u

    def graphic_line(self, x0: float, y0: float, x1: float, y1: float, layer: str, w: float = 0.15, tag: str = "") -> str:
        u = uid(self.case, "gr_line", tag, layer, x0, y0, x1, y1)
        self.items.append(
            f"\t(gr_line\n\t\t(start {_n(x0)} {_n(y0)})\n\t\t(end {_n(x1)} {_n(y1)})\n"
            f'\t\t(stroke\n\t\t\t(width {_n(w)})\n\t\t\t(type solid)\n\t\t)\n\t\t(layer "{layer}")\n\t\t(uuid "{u}")\n\t)\n'
        )
        return u

    def graphic_rect(self, x0: float, y0: float, x1: float, y1: float, layer: str, *, fill: bool = True, tag: str = "") -> str:
        u = uid(self.case, "gr_rect", tag, layer, x0, y0, x1, y1)
        self.items.append(
            f"\t(gr_rect\n\t\t(start {_n(x0)} {_n(y0)})\n\t\t(end {_n(x1)} {_n(y1)})\n"
            f'\t\t(stroke\n\t\t\t(width 0)\n\t\t\t(type solid)\n\t\t)\n\t\t(fill {"yes" if fill else "no"})\n\t\t(layer "{layer}")\n\t\t(uuid "{u}")\n\t)\n'
        )
        return u

    def group(self, name: str, members: list[str]) -> None:
        self.groups.append((name, list(members)))

    # -- the file ---------------------------------------------------------------------------------

    def text(self) -> str:
        edge = (
            f"\t(gr_rect\n\t\t(start 0 0)\n\t\t(end {_n(self.width)} {_n(self.height)})\n"
            "\t\t(stroke\n\t\t\t(width 0.05)\n\t\t\t(type default)\n\t\t)\n\t\t(fill no)\n"
            f'\t\t(layer "Edge.Cuts")\n\t\t(uuid "{uid(self.case, "edge")}")\n\t)\n'
        )
        groups = "".join(
            f'\t(group "{name}"\n\t\t(uuid "{uid(self.case, "group", name)}")\n\t\t(members {" ".join(f"{chr(34)}{m}{chr(34)}" for m in members)})\n\t)\n'
            for name, members in self.groups
        )
        return (
            '(kicad_pcb\n\t(version 20260206)\n\t(generator "pcbc-kat")\n\t(generator_version "10.0")\n'
            "\t(general\n\t\t(thickness 1.6)\n\t\t(legacy_teardrops no)\n\t)\n"
            '\t(paper "A4")\n' + LAYERS + "\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t\t(allow_soldermask_bridges_in_footprints no)\n\t)\n"
            + "".join(self.items) + edge + groups + ")\n"
        )


# The project: KiCad's own defaults apart from the library checks (there is no library behind
# `kat:Part`, and those two would fire on every board) and the board minimums, which are set low so
# that only the custom rule under test can fire on a 0.25 mm track at 0.2 mm clearance.
def project(case: str, *, severities: dict[str, str] | None = None, classes: list[dict] | None = None, patterns: list[dict] | None = None, rules: dict | None = None) -> str:
    sev = {"lib_footprint_issues": "ignore", "lib_footprint_mismatch": "ignore"}
    sev.update(severities or {})
    base_rules = {"min_clearance": 0.1, "min_track_width": 0.1, "min_connection": 0.0, "min_via_diameter": 0.4, "min_via_annular_width": 0.05, "min_through_hole_diameter": 0.2, "min_hole_clearance": 0.1, "min_hole_to_hole": 0.2, "min_copper_edge_clearance": 0.3, "min_silk_clearance": 0.0, "solder_mask_to_copper_clearance": 0.0}
    base_rules.update(rules or {})
    doc = {
        "board": {"design_settings": {"defaults": {}, "rules": base_rules, "rule_severities": sev}},
        "meta": {"filename": f"{case}.kicad_pro", "version": 3},
        "net_settings": {
            "classes": classes or [{"name": "Default", "clearance": 0.2, "track_width": 0.25, "via_diameter": 0.6, "via_drill": 0.3}],
            "meta": {"version": 4},
            "netclass_patterns": patterns or [],
        },
        "text_variables": {},
    }
    return json.dumps(doc, indent=2) + "\n"


def dru(rules: list[tuple[str, str, str] | tuple[str, str, str, str]]) -> str:
    """`(name, constraint, condition[, severity])` rows as a .kicad_dru (the `version 1` header KiCad 10 reads)."""
    out = ["(version 1)\n"]
    for r in rules:
        name, constraint, condition = r[0], r[1], r[2]
        sev = f"\t(severity {r[3]})\n" if len(r) > 3 else ""
        cond = f'\t(condition "{condition}")\n' if condition else ""
        out.append(f'\n(rule "{name}"\n{sev}\t{constraint}\n{cond})\n')
    return "".join(out)


# A two-pin library symbol; pin 1 is 3.81 mm above the symbol's origin and pin 2 below (library y points
# up, the sheet's down), so on the sheet pin 1 sits at (x, y - 3.81) and pin 2 at (x, y + 3.81).
_LIB_PART = """\t\t(symbol "kat:Part"
\t\t\t(pin_names (offset 0) (hide yes))
\t\t\t(exclude_from_sim no)
\t\t\t(in_bom yes)
\t\t\t(on_board yes)
\t\t\t(property "Reference" "U" (at 2.54 0 0) (effects (font (size 1.27 1.27))))
\t\t\t(property "Value" "kat" (at -2.54 0 90) (effects (font (size 1.27 1.27))))
\t\t\t(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
\t\t\t(property "Datasheet" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
\t\t\t(property "Description" "" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))
\t\t\t(symbol "Part_0_1"
\t\t\t\t(rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none)))
\t\t\t)
\t\t\t(symbol "Part_1_1"
\t\t\t\t(pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
\t\t\t\t(pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))
\t\t\t)
\t\t\t(embedded_fonts no)
\t\t)
"""


def symbol_uuid(case: str, ref: str) -> str:
    return uid(case, "sym", ref)


def schematic(case: str, parts: list[tuple[str, float, float, str, str]]) -> str:
    """`(ref, x, y, net of pin 1, net of pin 2)` rows: one `kat:Part` symbol each, a label on each pin
    (a global label, so the net is named exactly `net`, with no sheet prefix). The board's footprints link to these symbols by `(path "/<symbol uuid>")`."""
    root = uid(case, "sheet")
    body = []
    for ref, x, y, n1, n2 in parts:
        su = symbol_uuid(case, ref)
        body.append(
            f'\t(symbol\n\t\t(lib_id "kat:Part")\n\t\t(at {_n(x)} {_n(y)} 0)\n\t\t(unit 1)\n\t\t(exclude_from_sim no)\n\t\t(in_bom yes)\n\t\t(on_board yes)\n\t\t(dnp no)\n'
            f'\t\t(uuid "{su}")\n'
            f'\t\t(property "Reference" "{ref}" (at {_n(x + 2.54)} {_n(y)} 0) (effects (font (size 1.27 1.27))))\n'
            f'\t\t(property "Value" "kat" (at {_n(x - 2.54)} {_n(y)} 90) (effects (font (size 1.27 1.27))))\n'
            f'\t\t(property "Footprint" "kat:Part" (at {_n(x)} {_n(y)} 0) (effects (font (size 1.27 1.27)) (hide yes)))\n'
            f'\t\t(pin "1" (uuid "{uid(case, "sympin", ref, 1)}"))\n\t\t(pin "2" (uuid "{uid(case, "sympin", ref, 2)}"))\n'
            f'\t\t(instances\n\t\t\t(project "{case}"\n\t\t\t\t(path "/{root}"\n\t\t\t\t\t(reference "{ref}")\n\t\t\t\t\t(unit 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n\t)\n'
        )
        for pin, net, py in (("1", n1, y - 3.81), ("2", n2, y + 3.81)):
            body.append(
                f'\t(global_label "{net}"\n\t\t(shape passive)\n\t\t(at {_n(x)} {_n(py)} 0)\n\t\t(effects (font (size 1.27 1.27)) (justify left))\n'
                f'\t\t(uuid "{uid(case, "label", ref, pin)}")\n\t)\n'
            )
    return (
        '(kicad_sch\n\t(version 20250114)\n\t(generator "pcbc-kat")\n\t(generator_version "10.0")\n'
        f'\t(uuid "{root}")\n\t(paper "A4")\n\t(lib_symbols\n{_LIB_PART}\t)\n'
        + "".join(body)
        + '\t(sheet_instances\n\t\t(path "/"\n\t\t\t(page "1")\n\t\t)\n\t)\n\t(embedded_fonts no)\n)\n'
    )
