"""Named stackups and electrical -> geometry solvers (R1 section B and C of docs/r1-design.md).

Everything here is pure and deterministic: bisection solvers run a fixed 60 iterations from
`stack.track_min` to 6.0 mm and round to 4 dp, tables are tuples, and no dict order is relied on.

Formulas and their references:

- microstrip: Hammerstad and Jensen 1980, static, with the strip-thickness correction and the
  `(Z01(u1)/Z01(ur))^2` factor KiCad's `microstrip.cpp` keeps.
- coupled_microstrip: Kirschning and Jansen 1984 even/odd (Q1..Q10), static, with Jansen 1978's
  even/odd thickness widths assembled as Hammerstad and Jensen assemble the single strip.
- stripline / stripline_asym: Wadell 1991 section 4.2.1 (Cohn with thickness) and the parallel
  combination for an asymmetric line.
- cpwg: Ghione and Naldi 1987 conductor-backed coplanar waveguide, with Gupta et al. 1996's
  thickness widening on the air half.
- ipc2221_width_mm / ipc2152_width_mm: IPC-2221B eq. 6-2 and the IPC-2152 chart fits
  (Figures 5-1, 5-8, 5-11 as digitised by mbedded.ninja).
- via_amps: IPC-2221 internal curve on the plated barrel area.
- ipc2221_clearance_mm: IPC-2221B Table 6-1; iec_creepage_mm / iec_clearance_mm: IEC 60664-1
  Tables F.5, F.1 and F.2 at pollution degree 2.

The per-stackup `z_bias_*` factors are the fab calibration of section C.2: JLC's own solver
models the solder mask and the etch trapezoid, the closed forms do not, so every impedance a
stackup reports is `z_bias * Z_bare` and every width is solved for `Z_target / z_bias`.
"""

from __future__ import annotations

import math
from dataclasses import dataclass

ETA0 = 376.730313668  # ohm, impedance of free space
C_MM_PER_NS = 299.792458  # mm / ns
PAIR_FIT_MM = 0.25  # a pair member wider than this cannot leave a USB-C's 0.3 mm pads at 0.5 mm pitch
SOLVE_ITERATIONS = 60
SOLVE_HI_MM = 6.0
OZ_MIL = 1.378  # 1 oz copper in mil
MIL2_PER_MM2 = 1.0 / 0.00064516


# ---------------------------------------------------------------------------------------------
# Derived numbers: a value plus where it came from. constraints.py (S2) is the home the design
# names for these; they are defined here so `current_width_mm` can return one without importing
# a module above this one. S2 re-exports them from constraints.py.
# ---------------------------------------------------------------------------------------------


@dataclass(frozen=True)
class Source:
    formula: str  # a FORMULAS name, or "preset" | "NetReq" | "Pair" | "Bus" | "stackup" | "pcbc_floor" | "class_floor"
    ref: str  # what the formula was evaluated against
    note: str = ""  # free text the report appends


@dataclass(frozen=True)
class Derived:
    value: float  # rounded: mm 4 dp, ohm 2 dp, A 3 dp, mm2 1 dp, pF/mm 4 dp
    unit: str  # "mm" | "ohm" | "A" | "V" | "mm2" | "pF/mm" | "count"
    source: Source

    def line(self) -> str:
        """`0.781 mm (ipc2221_ext IPC-2221B eq. 6-2 external 2 A 10 C 1 oz; ...)`."""
        inner = f"{self.source.formula} {self.source.ref}".strip()
        if self.source.note:
            inner = f"{inner}; {self.source.note}"
        return f"{self.value:g} {self.unit} ({inner})"


# ---------------------------------------------------------------------------------------------
# Stackup data
# ---------------------------------------------------------------------------------------------


@dataclass(frozen=True)
class Dielectric:
    material: str  # "7628" | "3313" | "2116" | "1080" | "core"
    thickness_mm: float
    dk: float
    kind: str  # "prepreg" | "core"


@dataclass(frozen=True)
class Copper:
    layer: str  # "F.Cu", "In1.Cu", "In2.Cu", "B.Cu"
    thickness_mm: float


@dataclass(frozen=True)
class ImpedanceRow:
    structure: str  # "se" | "diff"
    z_ohm: float
    width_mm: float
    gap_mm: float | None
    source: str


@dataclass(frozen=True)
class Stackup:
    """A named fab stackup: the layer stack for impedance and current, and the fab's limits.

    The limits are the one source for the board's constraints (`.kicad_pro`), the net
    classes' vias, the router's floor, and the copper gate. KiCad's own defaults were
    judging the copper before these were written.
    """

    name: str
    layers: int
    jlc_code: str | None  # "JLC04161H-7628"; None for the 2-layer default
    stack: tuple[Copper | Dielectric, ...]  # top to bottom
    copper_oz: float = 1.0
    track_min: float = 0.127  # mm; JLC 1-2 layer 5 mil
    clearance_min: float = 0.127
    via_drill: float = 0.3  # the standard via, no extra cost
    via_diameter: float = 0.5
    annular_min: float = 0.1
    # Copper to a hole's edge. JLC quotes 10 mil (0.254); the rule is 0.25 (4 um under any fab's
    # tolerance), the number the router and KiCad's DRC both hold.
    hole_clearance: float = 0.25
    hole_to_hole: float = 0.5
    edge_clearance: float = 0.3  # copper to the board edge
    # The solder-mask dam a fab will still print between two openings (JLC's published minimum on
    # its 1 oz rungs). Read by nothing but A.4 rule 4, which is **advisory in R2**: a candidate that
    # fails only the mask rule is accepted and emits a `style:` note, because KiCad's own
    # `solder_mask_bridge` check is what gates the build and pcbc has not yet measured what 0.10
    # costs in tap sites (docs/r2-design.md A.4). No compiled number reads it, so no
    # `tests/fixtures/compiled/*.json` moves.
    mask_bridge_min: float = 0.0
    # Every via tented, both sides, and it is pcbc's fact rather than KiCad's default. Measured:
    # every tap sits at exactly `clearance_min` from the pad it welds (0.0889 mm on node, 0.1270 mm
    # on the two-layer rungs) and a pad's mask opening is its copper here (`pad_to_mask_clearance 0`,
    # `solder_mask_margin 0`), so with the vias open the dam between a 0402's opening and a tap ring
    # is 0.0889 mm — under `mask_bridge_min`, the sliver a fab drops — and pad and barrel end up in
    # one opening. `(tenting (front yes) (back yes))` is what keeps solder out of the barrel, and
    # until S5's review nothing in pcbc wrote it or checked it: the stanza on every routed board was
    # KiCad 10's own default (`docs/r2-measurements.md` S5r, finding 3).
    via_tenting: bool = True
    via_fill: str = "none"
    # The thinnest copper a generated plane pour may fill (its zone `min_thickness`, `route_native.plane_pours`)
    # and the gap `paths.group_pitch` leaves between two antipads so the pour flows between barrels. 0.1 mm meets
    # JLC's 1 oz minimum trace (2-layer 0.10 mm, multilayer 0.09 mm); a 2 oz rung raises it to its own track_min
    # (JLC 2 oz: 2-layer 0.16, multilayer 0.15), postfix B3 (refutation stackup r2: the 2 oz pour carried 0.1).
    pour_min_mm: float = 0.1
    # The front silkscreen the fab prints (JLCPCB's published minimums, the same on every rung): character
    # height, line width, and the gap kept from a pad's mask opening and between two silk items.
    # `silk_rules` writes them into the `.kicad_pro` as KiCad's own rules, errors; `silk.silk_plan` places
    # every reference and trims every library drawing to them.
    silk_text_mm: float = 1.0
    silk_line_mm: float = 0.15
    silk_clearance_mm: float = 0.15
    """What this fab will put **inside** a barrel, as opposed to over its mouth. `"none"` by default.

    `via_tenting` above and this field are two different facts about the same hole and the whole of
    `Thermal()`'s fab story is in the difference. **Tenting is a mask dam, not a plug**: the mask
    closes the opening and the barrel underneath is still a hollow, plated tube open to the paste
    above it, so a tented via inside a reflowed pad wicks the joint down the hole and the pad comes
    out starved. What makes a via safe in a pad is IPC-4761 **Type VII — filled and capped**: the
    barrel plugged with a non-conductive epoxy, planarised, and plated over so the pad's surface is
    continuous copper.

    `"epoxy_capped"` on the JLC presets, which is `docs/router-plan.md` section 3's own row read as
    a field — *"via-in-pad | filled and capped, 0.15 to 0.55 | refused on passives at fab, allowed on
    IC pins"*. It says the fab **offers** it, at a price, and **not** that an order has it: JLC's
    default via covering is tented, and Type VII is a line on the order form. That is why the
    declaration lands in `FAB_NOTES.md` (`fab._write_notes`) and not only in a refusal — the person
    who places the order is the only one who can make it true, and a thermal array is unassemblable
    without it."""
    via_fill_min_drill: float = 0.15
    via_fill_max_drill: float = 0.55
    """The drill range the fill process covers, `docs/router-plan.md` section 3's 0.15 to 0.55.

    Both JLC standard vias are inside it — 0.3 mm on two layers and 0.2 mm on four — so no board
    here is refused by this pair and the fixture is where it bites. It is carried because the two
    ends are real: under the floor the epoxy will not draw into the hole, and over the ceiling it
    shrinks away from the cap."""
    mask_over_substrate_mm: float = 0.0305  # JLC impedance page: 1.2 mil
    mask_over_trace_mm: float = 0.0152  # 0.6 mil
    mask_dk: float = 3.8
    via_plating_mm: float = 0.018  # JLC capabilities: "average hole plating 18 um"
    z_bias_se: float = 1.0  # multiplies the bare formula's Z0 (section C.2)
    z_bias_diff: float = 1.0
    z_bias_source: str = ""
    rows: tuple[ImpedanceRow, ...] = ()

    # -- derived views kept for every existing caller -------------------------------------
    @property
    def h_mm(self) -> float:
        """The dielectric under F.Cu (microstrip height)."""
        return self._dielectrics()[0].thickness_mm

    @property
    def t_mm(self) -> float:
        """The outer copper thickness."""
        return self._coppers()[0].thickness_mm

    @property
    def er(self) -> float:
        """Dk of the dielectric under F.Cu."""
        return self._dielectrics()[0].dk

    @property
    def board_mm(self) -> float:
        """The finished thickness: the sum of the stack, 4 dp."""
        return round(sum(m.thickness_mm for m in self.stack), 4)

    def _coppers(self) -> tuple[Copper, ...]:
        return tuple(m for m in self.stack if isinstance(m, Copper))

    def _dielectrics(self) -> tuple[Dielectric, ...]:
        return tuple(m for m in self.stack if isinstance(m, Dielectric))

    def copper_layers(self) -> tuple[str, ...]:
        return tuple(c.layer for c in self._coppers())

    def _index(self, layer: str) -> int:
        for i, m in enumerate(self.stack):
            if isinstance(m, Copper) and m.layer == layer:
                return i
        raise KeyError(f"stackup {self.name!r} has no copper layer {layer!r}; it has {', '.join(self.copper_layers())}")

    def copper_t(self, layer: str) -> float:
        m = self.stack[self._index(layer)]
        assert isinstance(m, Copper)
        return m.thickness_mm

    def layer_oz(self, layer: str | None) -> float:
        """The copper weight of one layer, in oz (its thickness over 0.035 mm): 2 on a 2 oz stackup's outer layers,
        0.434 on any JLC four-layer stackup's inner 0.0152 mm (postfix B2: inner copper was sized as `copper_oz`).
        `None` is the stackup's outer weight."""
        if layer is None:
            return self.copper_oz
        return round(self.copper_t(layer) / OZ_MM, 4)

    def landing_oz(self, layers) -> float:
        """The copper weight a via group's landings spread its current in: the thinnest of the layers they run on
        (postfix B2). Round 3 (refute-twooz): the one home for it; the compiler and the path gate used it while the
        router, the ampacity gate and the census passed the outer weight, so on jlcpcb_4l_2oz an F.Cu+In1.Cu group was
        4 barrels to them (2.038 A) and 5 to the compiler (4 hold 1.849 A at 0.434 oz). No layers: the outer weight."""
        layers = [lay for lay in layers if lay]
        return min((self.layer_oz(lay) for lay in layers), default=self.copper_oz)

    def is_inner(self, layer: str | None) -> bool:
        return layer is not None and layer not in ("F.Cu", "B.Cu")

    def dielectric_between(self, a: str, b: str) -> tuple[float, float]:
        """(height, series Dk) between two copper layers: every dielectric and every copper the
        span crosses adds to the height; the Dk is the series value `h_total / sum(h_i / dk_i)`."""
        i, j = sorted((self._index(a), self._index(b)))
        if i == j:
            raise ValueError(f"dielectric_between needs two different layers, got {a!r} twice")
        between = self.stack[i + 1 : j]
        height = sum(m.thickness_mm for m in between)
        inv = sum(m.thickness_mm / m.dk for m in between if isinstance(m, Dielectric))
        return round(height, 4), round(height / inv, 4)

    def plane_below(self, layer: str) -> str | None:
        """The next copper layer under `layer`: "F.Cu" -> "In1.Cu"; "B.Cu" -> None."""
        names = self.copper_layers()
        i = names.index(layer)
        return names[i + 1] if i + 1 < len(names) else None

    def plane_above(self, layer: str) -> str | None:
        names = self.copper_layers()
        i = names.index(layer)
        return names[i - 1] if i > 0 else None

    def height_to_reference(
        self, layer: str, planes: tuple[tuple[str, str], ...], two_layer_pour: bool
    ) -> tuple[float, str] | None:
        """(dielectric height, reference layer) for a track on `layer`: the adjacent declared plane, or on a
        2-layer board the B.Cu GND pour the route plan always writes (reference "B.Cu pour"); None otherwise."""
        declared = {lay for _net, lay in planes}
        found: list[tuple[float, int, str]] = []
        for order, ref in ((0, self.plane_below(layer)), (1, self.plane_above(layer))):
            if ref is not None and ref in declared:
                h, _dk = self.dielectric_between(layer, ref)
                found.append((h, order, ref))
        if found:
            h, _order, ref = min(found)
            return h, ref
        if two_layer_pour and self.layers == 2 and layer == "F.Cu":
            h, _dk = self.dielectric_between("F.Cu", "B.Cu")
            return h, "B.Cu pour"
        return None

    def reference_of(self, layer: str, planes: tuple[tuple[str, str], ...]) -> tuple[str, str] | None:
        """(reference layer, reference **net**) for copper on `layer`; None where it has no plane.

        `height_to_reference` with the net named — the half every caller had to add back for itself.
        `constraints._reference_for` looks it up to print "In1.Cu (GND)"; `route_verify
        ._layer_references` builds a `{layer: net}` map off the zones a finished board really poured
        and does the same. Neither could share the other, so the one question with two answers was
        asked twice.

        The net is not decoration here, it is the whole answer. A **return path** is a question about
        the reference net: a via joins one net to itself, so copper whose reference is `GND` on one
        layer and `3V3` on the other cannot have that current carried across by any via anywhere.
        The height decides impedance; the net decides whether a return via can exist at all.

        `planes` is what the board will **have**, not only what `Board(planes=)` declares — on two
        layers that is the back `GND` pour the route stage writes (`route_scene.plane_targets`), which
        `Board` refuses to let an author write down at all. `two_layer_pour=True`'s pseudo-layer
        `"B.Cu pour"` is deliberately not used: it is a printed name rather than a layer, so it
        cannot be compared with `Constraint.layers`, and the pour's *net* would still have to come
        from somewhere else.

        Measured 2026-09-21 across the five boards, with the pour in `planes`:

            node    4L  planes=[("GND","In1.Cu"),("3V3","In2.Cu")]
                        F.Cu -> ("In1.Cu","GND")  0.2104 mm
                        B.Cu -> ("In2.Cu","3V3")  0.2104 mm      two layers, two NETS
            blinky/buck/c3_usb/ds2  2L  pour ("GND","B.Cu")
                        F.Cu -> ("B.Cu","GND")    1.53 mm
                        B.Cu -> None                             the pour's own layer is not its own reference
        """
        found = self.height_to_reference(layer, planes, two_layer_pour=False)
        if found is None:
            return None
        _h, ref = found
        return ref, next(net for net, lay in planes if lay == ref)


# JLC's own 1 oz / 2 oz track / clearance minima (mm), for the report only: pcbc's limits below
# are the ones every board is held to. Key: (two_layer, copper_oz) -> (track, clearance).
JLC_LIMITS: dict[tuple[bool, float], tuple[float, float]] = {
    (True, 1.0): (0.10, 0.10),
    (False, 1.0): (0.09, 0.09),
    (True, 2.0): (0.16, 0.16),
    (False, 2.0): (0.15, 0.15),
}

_JITX = "JLCPCB impedance calculator as recorded by JITX, jitxlib.jlcpcb.{code}, read 2026-09-19"
_ROWS_7628 = (
    ImpedanceRow("se", 50.0, 0.3244, None, _JITX.format(code="JLC04161H_7628")),
    ImpedanceRow("diff", 90.0, 0.2332, 0.15, _JITX.format(code="JLC04161H_7628")),
    ImpedanceRow("diff", 100.0, 0.1722, 0.15, _JITX.format(code="JLC04161H_7628")),
)
_ROWS_1080 = (
    ImpedanceRow("se", 50.0, 0.1176, None, _JITX.format(code="JLC04161H_1080")),
    ImpedanceRow("diff", 90.0, 0.09, 0.09, _JITX.format(code="JLC04161H_1080")),
    ImpedanceRow("diff", 100.0, 0.09, 0.137, _JITX.format(code="JLC04161H_1080")),
)

# jlcpcb.com/impedance (read 2026-09-19): prepreg 7628 0.2104 mm Dk 4.4, 3313 0.0994 / 4.1,
# 2116 0.1164 / 4.16, 1080 0.0764 / 3.91; core Dk 4.6 (the 1.6 mm build's core, `verify`:
# it only affects stripline and In1->In2 heights); outer copper 0.035; inner 0.0152.
_OUTER = 0.035
_INNER = 0.0152
_CORE_DK = 4.6


def _four_layer(prepreg: str, h: float, dk: float, core: float, outer: float = _OUTER) -> tuple[Copper | Dielectric, ...]:
    return (
        Copper("F.Cu", outer),
        Dielectric(prepreg, h, dk, "prepreg"),
        Copper("In1.Cu", _INNER),
        Dielectric("core", core, _CORE_DK, "core"),
        Copper("In2.Cu", _INNER),
        Dielectric(prepreg, h, dk, "prepreg"),
        Copper("B.Cu", outer),
    )


_FOUR_LAYER_LIMITS = dict(track_min=0.0889, clearance_min=0.0889, via_drill=0.2, via_diameter=0.35, annular_min=0.075, mask_bridge_min=0.10, via_fill="epoxy_capped")
_FITTED = "fitted to JLC04161H-{code} rows (JITX), 2026-09-19"

# 2 oz outer copper (owner, 2026-10-01, decision 3: "2 oz stackups exist alongside the 1 oz ones").
# Sources, read 2026-10-01:
# - jlcpcb.com/capabilities/pcb-capabilities: finished outer copper "2-layer: 1 oz / 2 oz / 2.5 oz /
#   3.5 oz / 4.5oz", "Multilayer: 1 oz / 2 oz"; min. track width and spacing at 2 oz "2-layer: 0.16 / 0.16
#   mm (6.5 / 6.5 mil)", "Multilayer: 0.15 / 0.15 mm (6 / 6 mil)"; soldermask bridge at 2 oz "Min. pad
#   spacing: 0.20 mm (any color)"; the via row (0.15 mm hole / 0.25 mm diameter) carries no 2 oz exception.
# - JLC's impedance templates as fetched from JLC's web API by github.com/gsuberland/jlcpcb_autogenerated_stackups
#   (commit 9c8b685, 2025-05-20), kicad_stackups/jlcpcb_4L_1.6mm_outer2oz_inner0.5oz_JLC04162H-{7628,3313}:
#   outer copper 0.07 mm; prepreg and core identical to the JLC04161H rows above (7628 0.2104 / 4.4 over a
#   1.065 core; 3313 0.0994 / 4.1 over a 1.265 core). The same repo's JLC04161H-7628 file matches this module's
#   1 oz row number for number (outer 0.035, 7628 0.2104, core 1.065), the check that it is the same source.
# - JLC publishes no 2-layer stackup (no impedance template for 2 layers); the 2-layer 2 oz core is the 1 oz
#   rung's own rule (docs/r1-design.md B.3: the 1.6 mm order less its two coppers): 1.6 - 2 x 0.07 = 1.46.
# No JLC impedance rows are captured for JLC04162H-*, so those stackups' impedance is the formula alone.
_OUTER_2OZ = 0.07
_JLC_2OZ = "jlcpcb.com/capabilities/pcb-capabilities 2 oz rows, read 2026-10-01"
_JLC_2OZ_TEMPLATE = "JLC impedance template JLC04162H-{code} (outer 0.07 mm) via gsuberland/jlcpcb_autogenerated_stackups 9c8b685"
_FOUR_LAYER_2OZ_LIMITS = dict(_FOUR_LAYER_LIMITS, track_min=0.15, clearance_min=0.15, mask_bridge_min=0.20, pour_min_mm=0.15)
_INTERPOLATED = "interpolated between 7628 and 1080 fits; capture JLC rows to replace"

STACKUPS: dict[str, Stackup] = {
    "jlcpcb_4l_1oz": Stackup(
        name="jlcpcb_4l_1oz",
        layers=4,
        jlc_code="JLC04161H-7628",
        stack=_four_layer("7628", 0.2104, 4.4, 1.065),
        z_bias_se=0.9147,
        z_bias_diff=0.8836,
        z_bias_source=_FITTED.format(code="7628"),
        rows=_ROWS_7628,
        **_FOUR_LAYER_LIMITS,
    ),
    "jlcpcb_4l_1oz_3313": Stackup(
        name="jlcpcb_4l_1oz_3313",
        layers=4,
        jlc_code="JLC04161H-3313",
        stack=_four_layer("3313", 0.0994, 4.1, 1.265),
        z_bias_se=0.9058,
        z_bias_diff=0.8839,
        z_bias_source=_INTERPOLATED,
        **_FOUR_LAYER_LIMITS,
    ),
    "jlcpcb_4l_1oz_2116": Stackup(
        name="jlcpcb_4l_1oz_2116",
        layers=4,
        jlc_code="JLC04161H-2116",
        stack=_four_layer("2116", 0.1164, 4.16, 1.265),
        z_bias_se=0.9058,
        z_bias_diff=0.8839,
        z_bias_source=_INTERPOLATED,
        **_FOUR_LAYER_LIMITS,
    ),
    "jlcpcb_4l_1oz_1080": Stackup(
        name="jlcpcb_4l_1oz_1080",
        layers=4,
        jlc_code="JLC04161H-1080",
        stack=_four_layer("1080", 0.0764, 3.91, 1.265),
        z_bias_se=0.8968,
        z_bias_diff=0.8842,
        z_bias_source=_FITTED.format(code="1080"),
        rows=_ROWS_1080,
        **_FOUR_LAYER_LIMITS,
    ),
    "jlcpcb_2l_1oz": Stackup(
        name="jlcpcb_2l_1oz",
        layers=2,
        jlc_code=None,
        stack=(Copper("F.Cu", _OUTER), Dielectric("core", 1.53, _CORE_DK, "core"), Copper("B.Cu", _OUTER)),
        z_bias_se=1.0,
        z_bias_diff=1.0,
        z_bias_source="uncalibrated: formula only",
        mask_bridge_min=0.10,
        via_fill="epoxy_capped",
    ),
    "jlcpcb_2l_2oz": Stackup(
        name="jlcpcb_2l_2oz",
        layers=2,
        jlc_code=None,
        stack=(Copper("F.Cu", _OUTER_2OZ), Dielectric("core", 1.46, _CORE_DK, "core"), Copper("B.Cu", _OUTER_2OZ)),
        copper_oz=2.0,
        track_min=0.16,
        clearance_min=0.16,
        pour_min_mm=0.16,
        z_bias_se=1.0,
        z_bias_diff=1.0,
        z_bias_source=f"uncalibrated: formula only ({_JLC_2OZ}; core 1.6 - 2 x 0.07)",
        mask_bridge_min=0.20,
        via_fill="epoxy_capped",
    ),
    "jlcpcb_4l_2oz": Stackup(
        name="jlcpcb_4l_2oz",
        layers=4,
        jlc_code="JLC04162H-7628",
        stack=_four_layer("7628", 0.2104, 4.4, 1.065, outer=_OUTER_2OZ),
        copper_oz=2.0,
        z_bias_se=1.0,
        z_bias_diff=1.0,
        z_bias_source=f"uncalibrated: formula only; no JLC rows captured ({_JLC_2OZ_TEMPLATE.format(code='7628')})",
        **_FOUR_LAYER_2OZ_LIMITS,
    ),
    "jlcpcb_4l_2oz_3313": Stackup(
        name="jlcpcb_4l_2oz_3313",
        layers=4,
        jlc_code="JLC04162H-3313",
        stack=_four_layer("3313", 0.0994, 4.1, 1.265, outer=_OUTER_2OZ),
        copper_oz=2.0,
        z_bias_se=1.0,
        z_bias_diff=1.0,
        z_bias_source=f"uncalibrated: formula only; no JLC rows captured ({_JLC_2OZ_TEMPLATE.format(code='3313')})",
        **_FOUR_LAYER_2OZ_LIMITS,
    ),
}

STACKUP_ALIASES: dict[str, str] = {s.jlc_code: name for name, s in sorted(STACKUPS.items()) if s.jlc_code}


def get_stackup(name: str) -> Stackup:
    """By pcbc name or by JLC code (`Board(stackup="JLC04161H-3313")`)."""
    if name in STACKUPS:
        return STACKUPS[name]
    if name in STACKUP_ALIASES:
        return STACKUPS[STACKUP_ALIASES[name]]
    known = ", ".join(sorted(STACKUPS))
    codes = ", ".join(sorted(STACKUP_ALIASES))
    raise KeyError(f"unknown stackup {name!r}. known: {known} (or a JLC code: {codes})")


def is_outer(layer: str) -> bool:
    return layer in ("F.Cu", "B.Cu")


# ---------------------------------------------------------------------------------------------
# Fab-limit derived numbers (unchanged from R0)
# ---------------------------------------------------------------------------------------------


def hole_floor(stack: Stackup) -> float:
    """The copper clearance at which a track next to a via's ring also clears its hole."""
    return round(stack.hole_clearance - stack.annular_min + 0.005, 4)


def pass_mm(stack: Stackup) -> float:
    """The narrowest gap between two pads that the thinnest track can still pass through."""
    return round(stack.track_min + 2 * stack.clearance_min, 4)


def fanout_stagger(stack: Stackup, clearance: float, pitch: float) -> float:
    """How far past its neighbour's a via must step on a row of this pitch: two holes keep the
    fab's hole-to-hole, two rings keep the class clearance. 0.47 mm on a 0.65 mm row at JLC 2L."""
    need = max(stack.via_drill + stack.hole_to_hole, stack.via_diameter + max(clearance, stack.clearance_min))
    return round(math.sqrt(max(0.0, need * need - pitch * pitch)), 4)


def fanout_lane(stack: Stackup, clearance: float, pitch: float) -> float:
    """The free lane a closed pad row needs outside it: the router keeps a via `clearance_min` off
    its own pad, then the via, then the next row's stagger, then clearance to whatever sits
    beyond. `clearance` is the widest class's. 1.29 mm on a 0.65 mm row at JLC's 2-layer rung."""
    return round(stack.clearance_min + stack.via_diameter + max(clearance, stack.clearance_min) + fanout_stagger(stack, clearance, pitch), 4)


def board_rules(stack: Stackup) -> dict[str, float]:
    """The `.kicad_pro` design_settings.rules block."""
    return {
        "min_clearance": stack.clearance_min,
        "min_track_width": stack.track_min,
        "min_via_diameter": stack.via_diameter,
        "min_via_annular_width": stack.annular_min,
        "min_through_hole_diameter": stack.via_drill,
        "min_hole_clearance": stack.hole_clearance,
        "min_hole_to_hole": stack.hole_to_hole,
        "min_copper_edge_clearance": stack.edge_clearance,
    }


def silk_limits(stack: Stackup) -> dict[str, float]:
    """The silkscreen numbers `silk.silk_plan` places references and trims library drawings to."""
    return {"text_mm": stack.silk_text_mm, "line_mm": stack.silk_line_mm, "clearance_mm": stack.silk_clearance_mm}


def silk_rules(stack: Stackup) -> dict[str, float]:
    """The `.kicad_pro` design_settings.rules KiCad judges the silkscreen by (`silk_limits` as KiCad names them)."""
    return {"min_text_height": stack.silk_text_mm, "min_text_thickness": stack.silk_line_mm, "min_silk_clearance": stack.silk_clearance_mm}


# KiCad's silkscreen checks, all errors: the fab's minimums are not a style preference (KiCad's own
# default is a warning, and until 2026-10-03 nothing gated silk: 162 warnings on the five examples).
SILK_SEVERITIES = {
    "silk_overlap": "error",
    "silk_over_copper": "error",
    "silk_edge_clearance": "error",
    "text_height": "error",
    "text_thickness": "error",
}


# ---------------------------------------------------------------------------------------------
# C.1 Microstrip, single: Hammerstad and Jensen 1980, static, with strip thickness
# ---------------------------------------------------------------------------------------------


def _hj_z01(u: float) -> float:
    f = 6.0 + (2.0 * math.pi - 6.0) * math.exp(-((30.666 / u) ** 0.7528))
    return (ETA0 / (2.0 * math.pi)) * math.log(f / u + math.sqrt(1.0 + (2.0 / u) ** 2))


def _hj_a(u: float) -> float:
    return 1.0 + math.log((u**4 + (u / 52.0) ** 2) / (u**4 + 0.432)) / 49.0 + math.log(1.0 + (u / 18.1) ** 3) / 18.7


def _hj_b(er: float) -> float:
    return 0.564 * ((er - 0.9) / (er + 3.0)) ** 0.053


def _hj_eeff(u: float, er: float) -> float:
    return (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u) ** (-_hj_a(u) * _hj_b(er))


def _hj_du(u: float, th: float, er: float) -> float:
    """Hammerstad and Jensen's strip-thickness widening of u, for a medium of Dk `er`."""
    if th <= 0:
        return 0.0
    d = (th / math.pi) * math.log(1.0 + (4.0 * math.e) * math.tanh(math.sqrt(6.517 * u)) ** 2 / th)
    return 0.5 * d * (1.0 + 1.0 / math.cosh(math.sqrt(er - 1.0)))


def microstrip(w: float, h: float, t: float, er: float) -> tuple[float, float]:
    """(Z0, eeff) of a microstrip of width `w` over dielectric `h`, strip thickness `t`, Dk `er`.

    Hammerstad and Jensen 1980 eqs. 1-8 with the thickness corrections, assembled exactly as
    KiCad 10.0.6's `pcb_calculator/transline/microstrip.cpp::microstrip_Z0()` with no cover:

        du1 = du(u, t/h, er=1);  ur = u + du(u, t/h, er)
        q   = q_inf(ur, er) - q_t,  q_t = (2 ln2 / pi) (t/h) / sqrt(ur)     [delta_q_thickness]
        eeff_t = (er + 1)/2 + q (er - 1)/2
        Z0     = Z01(ur) / sqrt(eeff_t)

    The returned `eeff` is `eeff_t`, the permittivity Z0 is built from, so the pair is
    self-consistent for the coupled model. KiCad additionally *reports* `eeff_t *
    (Z01(u1)/Z01(ur))^2`, which is a different number (3.0501 against 3.1999 on the 7628 row).
    An earlier pcbc put that ratio factor into Z0 instead and matched neither this nor pure
    H&J (55.165 ohm where KiCad gives 54.660 and bare H&J 53.858); the calibration in C.2 is
    fitted to whatever the bare formula is, so the synthesised widths were and remain JLC's.
    Valid 0.01 <= w/h <= 100, 1 <= er <= 128, 0.2 % (H&J).
    """
    if w <= 0 or h <= 0 or er < 1:
        raise ValueError(f"microstrip needs w > 0, h > 0, er >= 1; got w={w}, h={h}, er={er}")
    u = w / h
    th = t / h if t > 0 else 0.0
    ur = u + _hj_du(u, th, er)
    q_t = (2.0 * math.log(2.0) / math.pi) * (th / math.sqrt(ur)) if th > 0 else 0.0
    q = (1.0 + 10.0 / ur) ** (-_hj_a(ur) * _hj_b(er)) - q_t
    eeff_t = (er + 1.0) / 2.0 + q * (er - 1.0) / 2.0
    z0 = _hj_z01(ur) / math.sqrt(eeff_t)
    return z0, eeff_t


def microstrip_reported_eeff(w: float, h: float, t: float, er: float) -> float:
    """The effective permittivity KiCad's calculator *displays*: `eeff_t (Z01(u1)/Z01(ur))^2`.
    Not what Z0 is built from; kept so a number can be checked against the calculator's screen."""
    u = w / h
    th = t / h if t > 0 else 0.0
    u1 = u + _hj_du(u, th, 1.0)
    ur = u + _hj_du(u, th, er)
    return microstrip(w, h, t, er)[1] * (_hj_z01(u1) / _hj_z01(ur)) ** 2


# ---------------------------------------------------------------------------------------------
# C.3 Coupled microstrip, edge-coupled: Kirschning and Jansen 1984 even/odd, static, with Jansen's
# 1978 even/odd thickness widths
# ---------------------------------------------------------------------------------------------


def _coupled_widths(u: float, g: float, th: float, er: float) -> tuple[float, float]:
    """(u_e, u_o): the even- and odd-mode strip widths, over h, that stand in for strips of thickness
    `th` (over h) in a medium of Dk `er`.

    Jansen, "High-speed computation of single and coupled microstrip parameters including
    dispersion, high-order modes, loss and finite strip thickness", IEEE MTT-26(2):75-82, Feb.
    1978, as carried by Kirschning and Jansen 1984:

        dt  = th / (g er)                                  the gap's sidewall term
        du_e = du (1 - 0.5 exp(-0.69 du / dt))             the even mode keeps under half the
        du_o = du_e + dt                                   inner-edge widening; the odd adds dt

    `du` is the single strip's widening, here Hammerstad and Jensen's `_hj_du(u, th, er)` (C.1)
    so that a pair pulled apart (`g -> inf`, `dt -> 0`) becomes C.1's own `ur`. The same rule at
    `er = 1` gives the air-filled widths C.3 needs for `eps_e` and `eps_o`.
    """
    if th <= 0:
        return u, u
    du = _hj_du(u, th, er)
    dt = th / (g * er)
    du_e = du * (1.0 - 0.5 * math.exp(-0.69 * du / dt))
    return u + du_e, u + du_e + dt


def _kj_even(u: float, g: float, er: float) -> tuple[float, float]:
    """(Ze, eps_e) of a zero-thickness pair at width ratio `u`, gap ratio `g`: Kirschning and Jansen
    1984's static even mode (`v`, Q1-Q4), with the zero-thickness H&J single line (C.1) at the same `u`."""
    eeff = _hj_eeff(u, er)
    z0 = _hj_z01(u) / math.sqrt(eeff)
    v = u * (20.0 + g * g) / (10.0 + g * g) + g * math.exp(-g)
    eps_e = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / v) ** (-_hj_a(v) * _hj_b(er))
    q1 = 0.8695 * u**0.194
    q2 = 1.0 + 0.7519 * g + 0.189 * g**2.31
    q3 = 0.1975 + (16.6 + (8.4 / g) ** 6) ** -0.387 + math.log(g**10 / (1.0 + (g / 3.4) ** 10)) / 241.0
    q4 = 2.0 * q1 / q2 / (u**q3 * math.exp(-g) + (2.0 - math.exp(-g)) * u**-q3)
    ze = z0 * math.sqrt(eeff / eps_e) / (1.0 - z0 * math.sqrt(eeff) * q4 / ETA0)
    return ze, eps_e


def _kj_odd(u: float, g: float, er: float) -> tuple[float, float]:
    """(Zo, eps_o) of a zero-thickness pair: Kirschning and Jansen 1984's static odd mode (Q1-Q10)."""
    eeff = _hj_eeff(u, er)
    z0 = _hj_z01(u) / math.sqrt(eeff)
    a_o = 0.7287 * (eeff - (er + 1.0) / 2.0) * (1.0 - math.exp(-0.179 * u))
    b_o = 0.747 * er / (0.15 + er)
    c_o = b_o - (b_o - 0.207) * math.exp(-0.414 * u)
    d_o = 0.593 + 0.694 * math.exp(-0.562 * u)
    eps_o = ((er + 1.0) / 2.0 + a_o - eeff) * math.exp(-c_o * g**d_o) + eeff
    q1 = 0.8695 * u**0.194
    q2 = 1.0 + 0.7519 * g + 0.189 * g**2.31
    q3 = 0.1975 + (16.6 + (8.4 / g) ** 6) ** -0.387 + math.log(g**10 / (1.0 + (g / 3.4) ** 10)) / 241.0
    q4 = 2.0 * q1 / q2 / (u**q3 * math.exp(-g) + (2.0 - math.exp(-g)) * u**-q3)
    q5 = 1.794 + 1.14 * math.log(1.0 + 0.638 / (g + 0.517 * g**2.43))
    q6 = 0.2305 + math.log(g**10 / (1.0 + (g / 5.8) ** 10)) / 281.3 + math.log(1.0 + 0.598 * g**1.154) / 5.1
    q7 = (10.0 + 190.0 * g * g) / (1.0 + 82.3 * g**3)
    q8 = math.exp(-6.5 - 0.95 * math.log(g) - (g / 0.15) ** 5)
    q9 = math.log(q7) * (q8 + 1.0 / 16.5)
    q10 = (q2 * q4 - q5 * math.exp(math.log(u) * q6 * u**-q9)) / q2
    zo = z0 * math.sqrt(eeff / eps_o) / (1.0 - z0 * math.sqrt(eeff) * q10 / ETA0)
    return zo, eps_o


def coupled_microstrip(w: float, s: float, h: float, t: float, er: float) -> tuple[float, float, float, float]:
    """(Ze, Zo, eps_e, eps_o) of an edge-coupled microstrip pair; Zdiff = 2 Zo, k = (Ze - Zo)/(Ze + Zo).

    The zero-thickness pair is Kirschning and Jansen, "Accurate wide-range design equations for the
    frequency-dependent characteristic of parallel coupled microstrip lines", IEEE MTT-32(1):83-90,
    Jan. 1984 (errata MTT-33(3):288, 1985), static (no dispersion), built on the H&J single line.
    Thickness is Jansen 1978's even/odd widths (`_coupled_widths`), assembled the way Hammerstad and
    Jensen 1980 assemble the single strip (C.1): each mode's impedance is the zero-thickness form at
    its dielectric-filled width, `Ze = Ze0(u_e(er))`, `Zo = Zo0(u_o(er))`; each mode's permittivity
    carries the air-filled widening too, `eps_m = eps_m0(u_m(er)) (Za_m(u_m(1)) / Za_m(u_m(er)))^2`
    with `Za` the same form at `er = 1`. The gap `g = s/h` is not narrowed.

    Why: the earlier pcbc fed C.1's thickness-corrected `z0, eeff` into the Q-terms at the bare
    `u`, which widens both modes alike. The odd mode's extra capacitance is between the two
    sidewalls across the gap, so that form read Zo 6 to 12 % high and Ze low, Zdiff +6.5 to
    +11.9 % and k 21 to 70 % low against openEMS with 35 um copper, while the zero-thickness twin
    agreed to 0.3 % (docs/impedance.md). This form reads Zdiff -4.7 to +4.3 % on the same rows.

    Valid 0.1 <= u <= 10, 0.1 <= g <= 10 (KJ 1984; 1 <= er <= 18). Note the limit `g -> inf` is
    H&J's own single strip `Z01(ur)/sqrt(eeff(ur))`, without KiCad's `q_t` term that C.1 keeps.
    """
    if w <= 0 or s <= 0 or h <= 0 or er < 1 or t < 0:
        raise ValueError(f"coupled_microstrip needs w, s, h > 0, t >= 0, er >= 1; got w={w}, s={s}, h={h}, t={t}, er={er}")
    u, g, th = w / h, s / h, t / h
    ue, uo = _coupled_widths(u, g, th, er)
    ze, eps_e = _kj_even(ue, g, er)
    zo, eps_o = _kj_odd(uo, g, er)
    if th > 0:
        ue1, uo1 = _coupled_widths(u, g, th, 1.0)
        eps_e *= (_kj_even(ue1, g, 1.0)[0] / _kj_even(ue, g, 1.0)[0]) ** 2
        eps_o *= (_kj_odd(uo1, g, 1.0)[0] / _kj_odd(uo, g, 1.0)[0]) ** 2
    return ze, zo, eps_e, eps_o


def coupling_k(w: float, s: float, h: float, t: float, er: float) -> float:
    """The backward (near-end) coupling coefficient of the pair, `(Ze - Zo)/(Ze + Zo)`."""
    ze, zo, _, _ = coupled_microstrip(w, s, h, t, er)
    return (ze - zo) / (ze + zo)


def zdiff(w: float, s: float, h: float, t: float, er: float) -> float:
    """Differential impedance of an edge-coupled microstrip pair: 2 Zo."""
    return 2.0 * coupled_microstrip(w, s, h, t, er)[1]


# ---------------------------------------------------------------------------------------------
# C.4 Stripline: Wadell 4.2.1 (Cohn) with thickness; asymmetric by parallel combination
# ---------------------------------------------------------------------------------------------


def stripline(w: float, b: float, t: float, er: float) -> float:
    """Z0 of a centred stripline of width `w` between planes `b` apart, strip thickness `t`.

    Wadell, *Transmission Line Design Handbook*, 1991, section 4.2.1 (Cohn 1954 with the
    thickness correction): `m = 6 (1 - x)/(3 - x)`, `x = t/b`. As `t -> 0` it reproduces the
    exact conformal map `(30 pi/sqrt(er)) K(k')/K(k)`, `k = tanh(pi w/2b)`, to 0.05 %.
    """
    if w <= 0 or b <= 0 or t < 0 or t >= b:
        raise ValueError(f"stripline needs w > 0, 0 <= t < b; got w={w}, b={b}, t={t}")
    x = t / b
    m = 6.0 * (1.0 - x) / (3.0 - x)
    dw = (b - t) * (x / (math.pi * (1.0 - x))) * (1.0 - 0.5 * math.log((x / (2.0 - x)) ** 2 + (0.0796 * x / (w / b + 1.1 * x)) ** m))
    wp = w + dw
    a = (8.0 / math.pi) * (b - t) / wp
    return (30.0 / math.sqrt(er)) * math.log(1.0 + (4.0 / math.pi) * ((b - t) / wp) * (a + math.sqrt(a * a + 6.27)))


def stripline_asym(w: float, h1: float, h2: float, t: float, er1: float, er2: float) -> float:
    """Z0 of a stripline `h1` under one plane and `h2` over the other: the parallel combination
    `2 Z(2 h1 + t) Z(2 h2 + t) / (Z(2 h1 + t) + Z(2 h2 + t))` with the thickness-weighted Dk
    (Wadell 4.2.2; an approximation, printed +-5 %; JLC publishes no inner-layer rows)."""
    er = (er1 * h1 + er2 * h2) / (h1 + h2)
    za = stripline(w, 2.0 * h1 + t, t, er)
    zb = stripline(w, 2.0 * h2 + t, t, er)
    return 2.0 * za * zb / (za + zb)


def ipc2141_stripline(w: float, b: float, t: float, er: float) -> float:
    """IPC-2141's closed form, kept for the cross-check column only."""
    return (60.0 / math.sqrt(er)) * math.log(1.9 * b / (0.8 * w + t))


def exact_stripline(w: float, b: float, er: float) -> float:
    """The zero-thickness conformal map `(30 pi/sqrt(er)) K(k')/K(k)`, `k = tanh(pi w/2b)`."""
    k = math.tanh(math.pi * w / (2.0 * b))
    kp = math.sqrt(1.0 - k * k)
    return (30.0 * math.pi / math.sqrt(er)) * elliptic_k(kp) / elliptic_k(k)


# ---------------------------------------------------------------------------------------------
# C.5 Coplanar waveguide with ground: Ghione and Naldi 1987, with Gupta's thickness widening
# ---------------------------------------------------------------------------------------------


def elliptic_k(k: float) -> float:
    """The complete elliptic integral of the first kind K(k) by the arithmetic-geometric mean."""
    if not 0.0 <= k < 1.0:
        raise ValueError(f"elliptic_k needs 0 <= k < 1; got {k}")
    a, b = 1.0, math.sqrt(1.0 - k * k)
    for _ in range(40):
        a, b = 0.5 * (a + b), math.sqrt(a * b)
        if abs(a - b) < 1e-16:
            break
    return math.pi / (2.0 * a)


def _k_ratio(k: float) -> float:
    return elliptic_k(k) / elliptic_k(math.sqrt(1.0 - k * k))


def gupta_cpw_delta(w: float, t: float) -> float:
    """The edge widening of a coplanar strip of width `w` and thickness `t`:
    `D = (1.25 t / pi) (1 + ln(4 pi w / t))`. Gupta, Garg, Bahl and Bhartia, *Microstrip Lines and
    Slotlines*, 2nd ed., Artech House 1996, ch. 7 (CPW with finite strip thickness); the same form
    is Simons, *Coplanar Waveguide Circuits, Components, and Systems*, Wiley 2001, section 2.2,
    which states `k_e = S_e/(S_e + 2 W_e)`, `S_e = S + D`, `W_e = W - D`, `k_e ~ k + (1 - k^2) D / 2W`
    (`S` the strip, `W` the slot: the strip's and the two grounds' edges each move out by `D/2`)."""
    return (1.25 * t / math.pi) * (1.0 + math.log(4.0 * math.pi * w / t)) if t > 0 else 0.0


CPWG_SLOT_FLOOR = 0.05  # the narrowest effective slot, as a fraction of the drawn one (see cpwg)


def cpwg(w: float, s: float, h: float, er: float, t: float = 0.0) -> tuple[float, float]:
    """(Z0, eeff) of a conductor-backed coplanar waveguide: track `w`, gap `s` to the flanking
    pour, dielectric `h` to the ground plane, copper `t` (strip and pour alike).

    Zero thickness is Ghione and Naldi 1987 eqs. 6-7 (KiCad 10 `coplanar.cpp`, `backMetal`): the
    line's capacitance is an air half over the copper, `2 e0 K(k1)/K(k1')`, `k1 = w/(w + 2s)`, and a
    dielectric half to the plane, `2 e0 er K(k3)/K(k3')`, `k3 = tanh(pi w/4h)/tanh(pi(w + 2s)/4h)`.

    Thickness: the sidewalls face each other across the slot above the substrate, so their
    capacitance is in air. pcbc widens the air half only, at Gupta's `k1e = (w + D)/(w + 2s - D)`
    (`gupta_cpw_delta`), and leaves the dielectric half at `k3`:

        C/2e0 = q1(k1e) + er q3(k3),   Ca/2e0 = q1(k1e) + q3(k3),   q(k) = K(k)/K(k')
        eeff  = C/Ca,                  Z0 = (eta0/2) / sqrt((q1e + er q3)(q1e + q3))

    Gupta's own CPW recipe also narrows the slot in the dielectric half and then pulls eeff down
    by `0.7 (eeff - 1)(t/W)/(K/K' + 0.7 t/W)`; that is the same air-capacitance statement made a
    second way, and on a backed line applying both read 5 to 12 % low against openEMS, where this
    form reads -1.1 to +3.9 % (docs/impedance.md). Validity: Ghione-Naldi `s/h <= 1` (C.5's
    `bare_z0` takes the smaller of this and the microstrip beyond); Gupta's widening assumes
    `t << s`. Where `D` would close the slot (`s - D < 0.05 s`, far outside that), the effective
    slot is held at `0.05 s` so a width solve stays monotone instead of raising.
    """
    if w <= 0 or s <= 0 or h <= 0 or t < 0:
        raise ValueError(f"cpwg needs w, s, h > 0, t >= 0; got w={w}, s={s}, h={h}, t={t}")
    k3 = math.tanh(math.pi * w / (4.0 * h)) / math.tanh(math.pi * (w + 2.0 * s) / (4.0 * h))
    if k3 >= 1.0 - 1e-12:
        # Both tanh arguments saturate (w + 2s >= about 24 h): the flanking pour is electrically
        # far in units of h and the plane below dominates, so the structure IS a microstrip.
        # Left to K(k3) this raised ValueError, and the bisection in `solve_width` probes
        # 3.04 mm on its first step, so every CPWG width solve on a thin prepreg crashed.
        return microstrip(w, h, t, er)
    d = min(gupta_cpw_delta(w, t), (1.0 - CPWG_SLOT_FLOOR) * s)
    k1 = (w + d) / (w + 2.0 * s - d)
    q1 = _k_ratio(k1)
    q3 = _k_ratio(k3)
    eeff = (q1 + er * q3) / (q1 + q3)
    z0 = (ETA0 / 2.0) / ((q1 + q3) * math.sqrt(eeff))
    return z0, eeff


# ---------------------------------------------------------------------------------------------
# Stackup-aware impedance: bias, layers, solvers
# ---------------------------------------------------------------------------------------------


def solve_width(z_of_w, target: float, stack: Stackup, lo: float | None = None, hi: float = SOLVE_HI_MM) -> float:
    """The width at which the falling function `z_of_w` meets `target`: bisection, 60 iterations,
    from `stack.track_min` to 6.0 mm, rounded to 4 dp. Deterministic on every machine."""
    lo = stack.track_min if lo is None else lo
    for _ in range(SOLVE_ITERATIONS):
        mid = 0.5 * (lo + hi)
        if z_of_w(mid) > target:
            lo = mid
        else:
            hi = mid
    return round(0.5 * (lo + hi), 4)


def _inner_heights(stack: Stackup, layer: str) -> tuple[float, float, float, float]:
    """(h_above, h_below, er_above, er_below) for a track on an inner layer."""
    above = stack.plane_above(layer)
    below = stack.plane_below(layer)
    if above is None or below is None:
        raise ValueError(f"{layer!r} is not an inner layer of {stack.name!r}")
    h1, er1 = stack.dielectric_between(above, layer)
    h2, er2 = stack.dielectric_between(layer, below)
    return h1, h2, er1, er2


def bare_z0(w_mm: float, stack: Stackup, layer: str = "F.Cu", pour_gap: float | None = None) -> float:
    """The formula's own Z0 at `w_mm` on `layer`, before the fab bias: microstrip on an outer
    layer (CPWG when a pour flanks it at `pour_gap`; `min(cpwg, microstrip)` past `s/h = 1`),
    asymmetric stripline on an inner one."""
    if is_outer(layer):
        h, t, er = stack.h_mm, stack.copper_t(layer), stack.er
        if layer == "B.Cu":
            h, er = stack.dielectric_between("B.Cu", stack.plane_above("B.Cu") or "F.Cu")
        z_ms = microstrip(w_mm, h, t, er)[0]
        if pour_gap is None:
            return z_ms
        z_cp = cpwg(w_mm, pour_gap, h, er, t)[0]
        return z_cp if pour_gap / h <= 1.0 else min(z_cp, z_ms)
    h1, h2, er1, er2 = _inner_heights(stack, layer)
    return stripline_asym(w_mm, h1, h2, stack.copper_t(layer), er1, er2)


def microstrip_z0(w_mm: float, stack: Stackup, layer: str = "F.Cu", pour_gap: float | None = None) -> float:
    """The single-ended impedance pcbc reports for a track of `w_mm` on `layer`: the formula
    (section C.1, C.4 or C.5 by layer and pour) times the stackup's `z_bias_se` on outer
    layers; inner layers are formula only (no JLC row to fit to). 2 dp."""
    z = bare_z0(w_mm, stack, layer, pour_gap)
    if is_outer(layer):
        z *= stack.z_bias_se
    return round(z, 2)


def width_for_z0(
    z0: float, stack: Stackup, wmin: float | None = None, wmax: float = SOLVE_HI_MM, layer: str = "F.Cu", pour_gap: float | None = None
) -> float:
    """The width that lands `z0` on `layer`: solves the bare formula for `z0 / z_bias_se` on an
    outer layer (`z0` itself on an inner one), 4 dp."""
    target = z0 / stack.z_bias_se if is_outer(layer) else z0
    return solve_width(lambda w: bare_z0(w, stack, layer, pour_gap), target, stack, lo=wmin, hi=wmax)


def pair_gap_mm(stack: Stackup, gap: float | None = None) -> float:
    """JLC's own pair gap on 4L, never under the fab's clearance: `max(0.15, clearance_min)`."""
    return max(0.15, stack.clearance_min) if gap is None else max(gap, stack.clearance_min)


def _pair_h_t_er(stack: Stackup, layer: str) -> tuple[float, float, float]:
    if not is_outer(layer):
        raise ValueError(f"R1 sizes coupled pairs on outer layers only; {layer!r} is inner on {stack.name!r}")
    if layer == "B.Cu":
        h, er = stack.dielectric_between("B.Cu", stack.plane_above("B.Cu") or "F.Cu")
    else:
        h, er = stack.h_mm, stack.er
    return h, stack.copper_t(layer), er


def diff_pair_width_mm(z_diff: float, stack: Stackup, layer: str = "F.Cu", gap: float | None = None) -> float:
    """The member width the coupled formula (times `z_bias_diff`) needs for `z_diff` at the
    pair gap, before the pair-fit clamp. 4 dp."""
    h, t, er = _pair_h_t_er(stack, layer)
    s = pair_gap_mm(stack, gap)
    return solve_width(lambda w: zdiff(w, s, h, t, er), z_diff / stack.z_bias_diff, stack)


def diff_pair_z(w: float, s: float, stack: Stackup, layer: str = "F.Cu") -> float:
    """The differential impedance pcbc reports at `(w, s)` on `layer`: `z_bias_diff * 2 Zo`, 2 dp."""
    h, t, er = _pair_h_t_er(stack, layer)
    return round(stack.z_bias_diff * zdiff(w, s, h, t, er), 2)


def diff_pair_geometry(z_diff: float, stack: Stackup, layer: str = "F.Cu", gap: float | None = None) -> tuple[float, float]:
    """(width, gap) of an edge-coupled pair for `z_diff` on `layer`.

    Gap `max(0.15, clearance_min)` unless given; width solved for `z_diff / z_bias_diff` by
    C.3. The pair-fit clamp: a member wider than `PAIR_FIT_MM` (0.25) cannot leave a USB-C's
    pads, so the pair is written at the fab floor `(track_min, clearance_min)` and the caller
    reports it as uncontrolled (`diff_pair_width_mm` still says what it would have needed).
    """
    w = diff_pair_width_mm(z_diff, stack, layer, gap)
    if w > PAIR_FIT_MM:
        return stack.track_min, stack.clearance_min
    return max(w, stack.track_min), pair_gap_mm(stack, gap)


# ---------------------------------------------------------------------------------------------
# C.6 Current: IPC-2221 external (the floor) and IPC-2152 with the board and plane modifiers
# ---------------------------------------------------------------------------------------------


def ipc2221_width_mm(
    amps: float,
    temp_rise_c: float = 10.0,
    copper_oz: float = 1.0,
    outer: bool = True,
) -> float:
    """IPC-2221 chart fit. Area in mil², 1 oz ≈ 1.378 mil."""
    if amps <= 0:
        return 0.2
    k = 0.048 if outer else 0.024
    dt = max(temp_rise_c, 1.0)
    area = (amps / (k * (dt**0.44))) ** (1 / 0.725)
    thick_mil = OZ_MIL * copper_oz
    width_mil = area / thick_mil
    return round(max(WIDTH_FLOOR_MM, width_mil * 0.0254), 3)


WIDTH_FLOOR_MM = 0.15
"""pcbc's manufacturability floor, and **not** a point on any curve: `ipc2221_width_mm` never
returns less than this however small the current. A rail whose copper is under it is under a
constant, so no `NetReq(amps=)` an author can write will clear that verdict — which is why
`ampacity.power_moves` leaves the amps edit out of the move when the floor is what it is under."""

IPC2152_MIN_AMPS = 0.274  # the universal-chart fit's range (C.6): 0.274 to 26 A,
IPC2152_MAX_AMPS = 26.0  # on boards 0.72 to 2.36 mm thick. Outside it the fit extrapolates and
IPC2152_MIN_BOARD_MM = 0.72  # says so on the Derived, so a number off the chart is never silent.
IPC2152_MAX_BOARD_MM = 2.36


def _num_g(v: float) -> str:
    return f"{v:g}"
IPC2152_PLANE_H_MIN_MM = 0.144  # Fig 5-11's digitised range starts here


def ipc2152_area_mil2(amps: float, temp_rise_c: float) -> float:
    """IPC-2152 universal chart (Fig 5-1) fit: `(I / (0.0897 dT^0.394))^(1 / (0.5038 dT^0.0385))`
    mil2, coefficients as digitised by mbedded.ninja."""
    dt = max(temp_rise_c, 1.0)
    return (amps / (0.0897 * dt**0.394)) ** (1.0 / (0.5038 * dt**0.0385))


def ipc2152_board_modifier(board_mm: float) -> float:
    """Fig 5-8 board-thickness modifier: `24.93 * (board_mil)^-0.755`; 1.6 mm -> 1.092."""
    return 24.93 * (board_mm / 0.0254) ** -0.755


def ipc2152_plane_modifier(plane_h_mm: float | None) -> float:
    """Fig 5-11 plane-proximity modifier: `0.00313 * plane_mil + 0.4045` at `plane_h >= 0.144`
    (clamped to the fit's floor below it); 1.0 with no plane."""
    if plane_h_mm is None:
        return 1.0
    return 0.00313 * (max(plane_h_mm, IPC2152_PLANE_H_MIN_MM) / 0.0254) + 0.4045


def ipc2152_width_mm(amps: float, temp_rise_c: float, copper_oz: float, board_mm: float, plane_h_mm: float | None) -> float:
    """IPC-2152 width (mm, 3 dp): the chart fit times the board and plane modifiers."""
    if amps <= 0:
        return 0.0
    area = ipc2152_area_mil2(amps, temp_rise_c) * ipc2152_board_modifier(board_mm) * ipc2152_plane_modifier(plane_h_mm)
    return round(area / (OZ_MIL * copper_oz) * 0.0254, 3)


def cu_text(stack: Stackup, layer: str | None = None) -> str:
    """`1 oz jlcpcb_2l_1oz`: the copper weight a current number was derived for and the stackup it came
    from. Decision 3 (owner, 2026-10-01): every derived number names the stackup. An inner layer names
    its own copper (`0.434 oz In1.Cu 0.0152 mm jlcpcb_4l_2oz`, postfix B2)."""
    if stack.is_inner(layer):
        return f"{stack.layer_oz(layer):g} oz {layer} {stack.copper_t(layer):g} mm {stack.name}"  # type: ignore[arg-type]
    return f"{stack.copper_oz:g} oz {stack.name}"


def ipc2221_formula(stack: Stackup, layer: str | None) -> tuple[str, str]:
    """("ipc2221_ext", "external") on an outer layer, ("ipc2221_int", "internal") on an inner one: IPC-2221B
    eq. 6-2 has k 0.048 outside and 0.024 inside, and an inner trace was sized on the external curve."""
    return ("ipc2221_int", "internal") if stack.is_inner(layer) else ("ipc2221_ext", "external")


def current_width_mm(amps: float, temp_rise_c: float, stack: Stackup, plane_h_mm: float | None, layer: str | None = None) -> Derived:
    """`max(IPC-2221, IPC-2152 with modifiers)` on `layer`'s own copper (the external 2221 curve on an outer layer,
    the internal one on an inner layer; `layer=None` is an outer layer); the source names the winner, the note
    the loser. Decision H.1: the 2221 curve stays the floor in R1."""
    cu = stack.layer_oz(layer)
    w2221 = ipc2221_width_mm(amps, temp_rise_c, cu, outer=not stack.is_inner(layer))
    w2152 = ipc2152_width_mm(amps, temp_rise_c, cu, stack.board_mm, plane_h_mm)
    oz = cu_text(stack, layer)
    f2221, side = ipc2221_formula(stack, layer)
    plane = f"plane {ipc2152_plane_modifier(plane_h_mm):.3f} at {plane_h_mm:g} mm" if plane_h_mm is not None else "no plane"
    fit = f"ipc2152_fit x board {ipc2152_board_modifier(stack.board_mm):.3f} x {plane}"
    outside = []
    if 0 < amps < IPC2152_MIN_AMPS:
        outside.append(f"below {_num_g(IPC2152_MIN_AMPS)} A")
    elif amps > IPC2152_MAX_AMPS:
        outside.append(f"above {_num_g(IPC2152_MAX_AMPS)} A")
    board_mm = stack.board_mm
    if board_mm and not IPC2152_MIN_BOARD_MM <= board_mm <= IPC2152_MAX_BOARD_MM:
        outside.append(f"on a {_num_g(board_mm)} mm board (the chart covers {_num_g(IPC2152_MIN_BOARD_MM)} to {_num_g(IPC2152_MAX_BOARD_MM)})")
    extrapolated = f"; {' and '.join(outside)} the IPC-2152 fit extrapolates" if outside else ""
    if w2221 >= w2152:
        return Derived(
            w2221,
            "mm",
            Source(f2221, f"IPC-2221B eq. 6-2 {side} {amps:g} A {temp_rise_c:g} C {oz}", f"IPC-2221 floor holds over {fit} {w2152:.3f}{extrapolated}"),
        )
    return Derived(
        w2152,
        "mm",
        Source("ipc2152_fit", f"IPC-2152 Fig 5-1, 5-8, 5-11 {amps:g} A {temp_rise_c:g} C {oz} {plane}", f"over the IPC-2221 {side} floor {w2221:.3f}{extrapolated}"),
    )


def ipc2221_amps(width_mm: float, temp_rise_c: float = 10.0, copper_oz: float = 1.0, outer: bool = True) -> float:
    """`ipc2221_width_mm` solved for the current: `I = k dT^0.44 A^0.725` on the track's own area.

    The forward function clamps its answer at 0.15 mm — pcbc's own manufacturability floor, not the
    curve — so it is **not** invertible over that range and this is the curve alone. That difference
    is the whole of c3_usb's `VBUS`: 0.127 mm of 1 oz copper carries 0.536 A on the curve against the
    0.5 A the rail declares, while `width_ipc2221` asks for 0.15 mm because 0.15 is the floor. A gate
    that reports both numbers says which of the two a board is failing.
    """
    if width_mm <= 0:
        return 0.0
    k = 0.048 if outer else 0.024
    dt = max(temp_rise_c, 1.0)
    area = width_mm / 0.0254 * OZ_MIL * copper_oz
    return round(k * dt**0.44 * area**0.725, 3)


def ipc2152_amps(width_mm: float, temp_rise_c: float, copper_oz: float, board_mm: float, plane_h_mm: float | None) -> float:
    """`ipc2152_width_mm` solved for the current, modifiers divided back out."""
    if width_mm <= 0:
        return 0.0
    dt = max(temp_rise_c, 1.0)
    area = width_mm / 0.0254 * OZ_MIL * copper_oz
    area /= ipc2152_board_modifier(board_mm) * ipc2152_plane_modifier(plane_h_mm)
    return round(0.0897 * dt**0.394 * area ** (0.5038 * dt**0.0385), 3)


def track_amps(width_mm: float, temp_rise_c: float, stack: Stackup, plane_h_mm: float | None, layer: str | None = None) -> float:
    """What a track of this width carries: the exact inverse of `current_width_mm`.

    `current_width_mm` returns `max(IPC-2221 external, IPC-2152 with modifiers)`, so the current a
    given width is good for is the **min** of the two curves — the narrower answer is the binding
    one in exactly the same direction. Round-tripped in `test_dru.py` and, on every stackup and
    layer, in `test_stackup.py`: widening to `current_width_mm(I)` and asking this back returns `I`, short only
    by the width's 3 dp rounding (half a micron more width carries it; worth up to 0.001 A on 1 oz and 0.003 A on
    2 oz; refutation physics r2 measured 757 of 7990 1 oz cases short by it).

    This is the number a report should print beside a neck. "0.3905 mm" says nothing to a person
    reading a power net; "carries 1.21 A of the 2 A VIN declares" is the same fact and is the
    question the width was derived from.
    """
    cu = stack.layer_oz(layer)
    a = ipc2221_amps(width_mm, temp_rise_c, cu, outer=not stack.is_inner(layer))
    b = ipc2152_amps(width_mm, temp_rise_c, cu, stack.board_mm, plane_h_mm)
    return round(min(a, b), 3)


# ---------------------------------------------------------------------------------------------
# C.7 Vias per amp: IPC-2221 internal curve on the plated barrel
# ---------------------------------------------------------------------------------------------


def via_barrel_mil2(drill_mm: float, plating_mm: float) -> float:
    return math.pi * drill_mm * plating_mm * MIL2_PER_MM2


def via_amps(drill_mm: float, plating_mm: float = 0.018, temp_rise_c: float = 10.0) -> float:
    """One via's current at `temp_rise_c`: IPC-2221B eq. 6-2 internal on the barrel area
    (Brooks and Adam 2021 ch. 9; Saturn PCB Toolkit). 0.3 mm at 18 um: 0.707 A at 10 C. 3 dp."""
    dt = max(temp_rise_c, 1.0)
    return round(0.024 * dt**0.44 * via_barrel_mil2(drill_mm, plating_mm) ** 0.725, 3)


def vias_per_change(amps: float, drill_mm: float, plating_mm: float = 0.018, temp_rise_c: float = 10.0) -> int:
    """`max(1, ceil(amps / via_amps))` vias per layer change (a report line in R1, not a gate)."""
    if amps <= 0:
        return 1
    return max(1, math.ceil(amps / via_amps(drill_mm, plating_mm, temp_rise_c) - 1e-9))


# ---------------------------------------------------------------------------------------------
# C.7a A via group at a layer change: the flow-through line, by a lumped DC model
# ---------------------------------------------------------------------------------------------

RHO_CU_OHM_M = 1.72e-8
"""Resistivity of copper at 20 C, ohm m: the handbook number. It cancels out of every share this model
returns (each branch's resistance is proportional to it), so it decides nothing; it is here so the
model's resistances are real ohms a reader can check."""
OZ_MM = 0.035
"""One ounce of copper, mm thick (1.37 mil): the thickness the landing segments are computed at."""
VIA_GROUP_MAX = 12
"""The largest group the model is asked about: past it the line's end barrels crowd whatever the count
(`docs/net-path-physics.md` §4.3 and §10 H), and the answer is "no line carries this"."""


def _solve(a: list[list[float]], b: list[float]) -> list[float]:
    """Gauss-Jordan with partial pivoting; deterministic (no library, fixed order)."""
    n = len(b)
    m = [row[:] + [b[i]] for i, row in enumerate(a)]
    for c in range(n):
        p = max(range(c, n), key=lambda r: (abs(m[r][c]), -r))
        m[c], m[p] = m[p], m[c]
        for r in range(n):
            if r != c and m[r][c] != 0.0:
                f = m[r][c] / m[c][c]
                for k in range(c, n + 1):
                    m[r][k] -= f * m[c][k]
    return [m[i][n] / m[i][i] for i in range(n)]


def via_group_shares(n: int, amps: float, drill_mm: float, plating_mm: float, board_mm: float, pitch_mm: float, landing_mm: float, copper_oz: float = 1.0) -> tuple[float, ...]:
    """The current each barrel of an `n`-barrel **flow-through line** carries, A, first barrel first.

    The line: `n` barrels at `pitch_mm`, both layers' copper (the landing, `landing_mm` wide) running
    over every barrel; the current enters the arriving layer at the first barrel and leaves the other
    layer at the last. Lumped DC: each barrel is `rho L / A` on its plated annulus, each landing segment
    between neighbours `rho p / (t w)`; Kirchhoff on the `2 n` nodes. A model, not a field solve: it
    omits the spreading inside a pad and the via's own pad ring."""
    if n <= 1:
        return (round(amps, 6),)
    r = drill_mm / 2.0
    area = math.pi * ((r + plating_mm) ** 2 - r * r) * 1e-6
    rv = RHO_CU_OHM_M * board_mm * 1e-3 / area
    t = OZ_MM * copper_oz * 1e-3
    rl = RHO_CU_OHM_M * pitch_mm * 1e-3 / (t * landing_mm * 1e-3)
    size = 2 * n
    g = [[0.0] * size for _ in range(size)]

    def add(a_: int, b_: int, res: float) -> None:
        y = 1.0 / res
        g[a_][a_] += y
        g[b_][b_] += y
        g[a_][b_] -= y
        g[b_][a_] -= y

    for i in range(n - 1):
        add(i, i + 1, rl)
        add(n + i, n + i + 1, rl)
    for i in range(n):
        add(i, n + i, rv)
    j = [0.0] * size
    j[0] = amps
    out_node = 2 * n - 1  # the leaving layer, under the last barrel: the reference node
    keep = [k for k in range(size) if k != out_node]
    x = _solve([[g[i][k] for k in keep] for i in keep], [j[i] for i in keep])
    v = [0.0] * size
    for k, val in zip(keep, x):
        v[k] = val
    return tuple(round((v[i] - v[n + i]) / rv, 6) for i in range(n))


def via_group(amps: float, drill_mm: float, plating_mm: float, temp_rise_c: float, pitch_mm: float, landing_mm: float, *, board_mm: float, copper_oz: float = 1.0) -> tuple[int, float]:
    """`(count, worst barrel's share in A)` for a layer change carrying `amps` (answer 2 of
    `docs/net-path-physics.md`): the smallest flow-through line, starting at `vias_per_change`, whose
    **worst** barrel carries at most `via_amps(drill)`. More than one barrel is never a reason to refuse;
    a count past `VIA_GROUP_MAX` returns that count with its (over-rated) worst share, and the caller
    says so."""
    rating = via_amps(drill_mm, plating_mm, temp_rise_c)
    n = vias_per_change(amps, drill_mm, plating_mm, temp_rise_c)
    worst = amps
    while True:
        worst = max(via_group_shares(n, amps, drill_mm, plating_mm, board_mm, pitch_mm, landing_mm, copper_oz))
        if worst <= rating + 1e-9 or n >= VIA_GROUP_MAX:
            return n, round(worst, 3)
        n += 1


# ---------------------------------------------------------------------------------------------
# C.7b One barrel as a heat path: Fourier conduction down the plated wall
# ---------------------------------------------------------------------------------------------

K_CU_W_PER_MK = 385.0
"""Thermal conductivity of the electrodeposited copper a barrel is plated with, W/(m*K).

The handbook value for pure copper at room temperature, which is what every thermal-via note in the
industry uses and what makes `via_theta_c_per_w` comparable with a vendor's number. It is the one
constant in this function that is not pcbc's own: the length is the stackup's `board_mm`, the wall
thickness is the stackup's `via_plating_mm` (JLC's published "average hole plating 18 um") and the
drill is the stackup's standard via."""


def via_theta_c_per_w(board_mm: float, drill_mm: float, plating_mm: float = 0.018) -> float:
    """One plated barrel's thermal resistance through the board, K/W, 1 dp.

    `L / (k * A)` — Fourier conduction along the barrel — with `A` the **annulus of plating**,
    `pi * ((drill/2 + plating)^2 - (drill/2)^2)`, and not the hole's area: the hole is air (or, on a
    filled board, epoxy, whose conductivity is a fiftieth of copper's and is deliberately not counted,
    which is the conservative direction). This is the same shape of arithmetic as `via_barrel_mil2`
    two functions up — the same annulus, the same two stackup numbers — because the current rating and
    the heat rating are the same piece of metal asked two questions.

    Measured 2026-09-21 on the two stackups these boards use, with `via_plating_mm` 0.018:

        jlcpcb_2l_1oz   board 1.6    mm, drill 0.3  ->  231.1 K/W
        jlcpcb_4l_1oz   board 1.5862 mm, drill 0.2  ->  334.2 K/W

    A four-layer barrel is **worse** per via than a two-layer one even though the board is thinner,
    because the drill is 0.2 rather than 0.3 and the plating annulus goes with the circumference. It
    is why node needs twelve vias where c3_usb needs nine for the same watt and the same rise, and it
    is the one number in `Thermal()` a reader is most likely to assume goes the other way.

    What this is **not**: a junction-to-ambient figure. `theta_JA` folds in the package, the spreading
    in the copper the array lands on, the board's area and the air over it; pcbc knows none of those
    and says so (`language.Thermal`). What this answers is the barrel alone, which is the part the
    router decides and the part a via array changes.
    """
    r = drill_mm / 2.0
    area_mm2 = math.pi * ((r + plating_mm) ** 2 - r * r)
    if area_mm2 <= 0.0 or board_mm <= 0.0:
        return 0.0
    return round((board_mm * 1e-3) / (K_CU_W_PER_MK * area_mm2 * 1e-6), 1)


def vias_for_theta(board_mm: float, drill_mm: float, watts: float, rise_c: float, plating_mm: float = 0.018) -> int:
    """How many parallel barrels hold a `watts` load inside a `rise_c` budget: `ceil(theta / (rise/W))`.

    `n` barrels in parallel are `theta_via / n`, which is the whole model and is why a **count** is
    the answer rather than a size — the same reason `vias_per_change` above is a count. Measured
    2026-09-21 at 0.35 W and the 10 C budget `CurrentSpec.temp_rise_c` already defaults to:
    c3_usb `ceil(231.1 / 28.571) = 9`, node `ceil(334.2 / 28.571) = 12`.

    At least 1, for `vias_per_change`'s reason: a pad that needs no help still gets the via that says
    the model was asked."""
    if watts <= 0 or rise_c <= 0:
        return 1
    target = rise_c / watts
    theta = via_theta_c_per_w(board_mm, drill_mm, plating_mm)
    return max(1, math.ceil(theta / target - 1e-9))


# ---------------------------------------------------------------------------------------------
# C.8 Voltage: IPC-2221B Table 6-1 clearance, IEC 60664-1 creepage and impulse clearance
# ---------------------------------------------------------------------------------------------

# IPC-2221B Table 6-1 (2012), as KiCad's panel_electrical_spacing_ipc2221.cpp encodes it:
# (upper V peak, B1 internal, B2 external uncoated <= 3050 m, B4 external permanent polymer coating).
IPC2221_TABLE_6_1: tuple[tuple[float, float, float, float], ...] = (
    (15.0, 0.05, 0.1, 0.05),
    (30.0, 0.05, 0.1, 0.05),
    (50.0, 0.1, 0.6, 0.13),
    (100.0, 0.1, 0.6, 0.13),
    (150.0, 0.2, 0.6, 0.4),
    (170.0, 0.2, 1.25, 0.4),
    (250.0, 0.2, 1.25, 0.4),
    (300.0, 0.2, 1.25, 0.4),
    (500.0, 0.25, 2.5, 0.8),
)
IPC2221_ABOVE_500_PER_V: dict[str, float] = {"B1": 0.0025, "B2": 0.005, "B4": 0.00305}
_IPC2221_COLUMN: dict[str, int] = {"B1": 1, "B2": 2, "B4": 3}


def ipc2221_clearance_mm(volts: float, row: str) -> float:
    """IPC-2221B Table 6-1 clearance for `volts` (peak) in row B1 (internal), B2 (external,
    uncoated) or B4 (external, permanent polymer coating); above 500 V the 301-500 value plus
    the per-volt increment times `(V - 500)`. 4 dp."""
    if row not in _IPC2221_COLUMN:
        raise ValueError(f"IPC-2221 row must be B1, B2 or B4; got {row!r}")
    col = _IPC2221_COLUMN[row]
    for upper, *cols in IPC2221_TABLE_6_1:
        if volts <= upper:
            return round(cols[col - 1], 4)
    return round(IPC2221_TABLE_6_1[-1][col] + IPC2221_ABOVE_500_PER_V[row] * (volts - 500.0), 4)


# IEC 60664-1:2020 Table F.5 (F.4 in 2007), pollution degree 2, general columns:
# (V rms, group I, group II, group IIIa / IIIb). IEC 62368-1:2018 Table 17 carries the same rows.
IEC60664_TABLE_F5_PD2: tuple[tuple[float, float, float, float], ...] = (
    (50.0, 0.60, 0.85, 1.20),
    (63.0, 0.63, 0.90, 1.25),
    (80.0, 0.67, 0.95, 1.30),
    (100.0, 0.71, 1.00, 1.40),
    (125.0, 0.75, 1.05, 1.50),
    (160.0, 0.80, 1.10, 1.60),
    (200.0, 1.00, 1.40, 2.00),
    (250.0, 1.25, 1.80, 2.50),
    (320.0, 1.60, 2.20, 3.20),
    (400.0, 2.00, 2.80, 4.00),
    (500.0, 2.50, 3.60, 5.00),
    (630.0, 3.20, 4.50, 6.30),
    (800.0, 4.00, 5.60, 8.00),
    (1000.0, 5.00, 7.10, 10.0),
)
_MATERIAL_COLUMN: dict[str, int] = {"I": 1, "II": 2, "IIIa": 3, "IIIb": 3}


def iec_creepage_mm(volts_rms: float, material_group: str = "IIIa", pollution_degree: int = 2, reinforced: bool = False) -> float:
    """IEC 60664-1 Table F.5 creepage at PD2, looked up at the next row voltage >= `volts_rms`;
    reinforced doubles. FR-4 is group IIIa. 4 dp.

    The table as encoded starts at 50 V, so anything below it reads the 50 V row (1.2 mm on
    IIIa). That is conservative, never permissive; the standard's rows below 50 V are smaller
    (KiCad's `iec60664.cpp` carries them) and are not encoded here because no pcbc path reaches
    them: an automatic creepage rule is written only at `CREEPAGE_FROM_V` (60 V) and above."""
    if pollution_degree != 2:
        raise ValueError(f"R1 encodes IEC 60664-1 Table F.5 at pollution degree 2 only; got {pollution_degree}")
    if material_group not in _MATERIAL_COLUMN:
        raise ValueError(f"material group must be I, II, IIIa or IIIb; got {material_group!r}")
    col = _MATERIAL_COLUMN[material_group]
    for row in IEC60664_TABLE_F5_PD2:
        if volts_rms <= row[0]:
            return round(row[col] * (2.0 if reinforced else 1.0), 4)
    raise ValueError(f"IEC 60664-1 Table F.5 as encoded stops at 1000 V rms; got {volts_rms}")


# IEC 60664-1 Table F.1, overvoltage category II: (V rms up to, rated impulse V).
IEC60664_TABLE_F1_OV2: tuple[tuple[float, float], ...] = (
    (50.0, 500.0),
    (100.0, 800.0),
    (150.0, 1500.0),
    (300.0, 2500.0),
    (600.0, 4000.0),
    (1000.0, 6000.0),
)
# IEC 60664-1 Table F.2, inhomogeneous field, pollution degree 2: (impulse kV, clearance mm).
IEC60664_TABLE_F2_PD2: tuple[tuple[float, float], ...] = (
    (1.0, 0.2),
    (1.2, 0.25),
    (1.5, 0.5),
    (2.0, 1.0),
    (2.5, 1.5),
    (3.0, 2.0),
    (4.0, 3.0),
    (5.0, 4.0),
    (6.0, 5.5),
    (8.0, 8.0),
    (10.0, 11.0),
)
IEC60664_PD2_MIN_MM = 0.2


def iec_impulse_v(volts_rms: float, overvoltage_category: int = 2, reinforced: bool = False) -> float:
    """Rated impulse voltage from Table F.1 (OV II), times 1.6 when reinforced (IEC 62368-1
    practice, as KiCad's iec60664.cpp)."""
    if overvoltage_category != 2:
        raise ValueError(f"R1 encodes IEC 60664-1 Table F.1 at overvoltage category II only; got {overvoltage_category}")
    for upper, impulse in IEC60664_TABLE_F1_OV2:
        if volts_rms <= upper:
            return impulse * (1.6 if reinforced else 1.0)
    raise ValueError(f"IEC 60664-1 Table F.1 as encoded stops at 1000 V rms; got {volts_rms}")


def iec_clearance_mm(volts_rms: float, overvoltage_category: int = 2, reinforced: bool = False) -> float:
    """IEC 60664-1 impulse clearance: Table F.1 rated impulse (OV II, x1.6 reinforced) into
    Table F.2 (inhomogeneous field, PD2, minimum 0.2 mm) at the next impulse >= the rating. 4 dp."""
    kv = iec_impulse_v(volts_rms, overvoltage_category, reinforced) / 1000.0
    for upper, mm in IEC60664_TABLE_F2_PD2:
        if kv <= upper:
            return round(max(mm, IEC60664_PD2_MIN_MM), 4)
    raise ValueError(f"IEC 60664-1 Table F.2 as encoded stops at 10 kV impulse; got {kv} kV")


# ---------------------------------------------------------------------------------------------
# C.9 I2C length from capacitance
# ---------------------------------------------------------------------------------------------


def capacitance_pf_per_mm(z0: float, eeff: float, *, exact: bool = False) -> float:
    """Line capacitance `sqrt(eeff) / (c z0)`, 4 dp pF/mm (`exact=True` keeps full precision).

    `i2c_max_mm` divides a budget by this, so rounding first moved the answer by 0.1 %; the
    length is computed from the exact value and only the printed pF/mm is rounded."""
    c = math.sqrt(eeff) / (C_MM_PER_NS * z0) * 1000.0
    return c if exact else round(c, 4)


def i2c_max_mm(pf_max: float, pins: int, c_pf_per_mm: float) -> float:
    """UM10204 rev 7 section 7.1: `Cb <= pf_max` with 10 pF per device pin; the rest is trace. 4 dp."""
    return round((pf_max - 10.0 * pins) / c_pf_per_mm, 4)


def copper_layers(n: int) -> list[str]:
    """The copper layer names of an n-layer board, outer front first: `F.Cu`, `In1.Cu` .. `B.Cu`."""
    inner = [f"In{i}.Cu" for i in range(1, max(n, 2) - 1)]
    return ["F.Cu", *inner, "B.Cu"]
