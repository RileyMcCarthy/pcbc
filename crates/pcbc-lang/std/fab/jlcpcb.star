# JLCPCB fab profiles: the stack and the limits, each number cited.
# Carried from pcbc's Python stackup.py (2026-10-26). Where that file had no citation for a number, the citation says
# so (docs/audit-numbers.md #86, #87) rather than inventing one.
#
#   load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
#   Board(fab = jlcpcb_2l_1oz)

_CAPS = "jlcpcb.com/capabilities/pcb-capabilities, read 2026-09-19"
_CAPS_2OZ = "jlcpcb.com/capabilities/pcb-capabilities 2 oz rows, read 2026-10-01"
_IMPEDANCE = "jlcpcb.com/impedance, read 2026-09-19"
_JITX = "JLCPCB impedance calculator as recorded by JITX, jitxlib.jlcpcb.{code}, read 2026-09-19"
_UNCITED = "pcbc value carried from stackup.py with no citation (docs/audit-numbers.md #86)"
_MARGIN = "pcbc margin over JLC's published 0.10 mm (2-layer, 1 oz); not a fab limit until the owner decides (docs/audit-numbers.md #87)"

_ASSEMBLY = {
    "service": "JLCPCB SMT",
    "requires_lcsc": True,
    "source": "JLCPCB SMT assembly: every BOM line names an LCSC part number",
}

_OUTER_1OZ = 0.035
_OUTER_2OZ = 0.07
_INNER = 0.0152
_CORE_DK = 4.6

def _four_layer(prepreg, h, dk, core, outer):
    return [
        Copper("F.Cu", outer),
        Dielectric(prepreg, h, dk = dk),
        Copper("In1.Cu", _INNER),
        Dielectric("core", core, dk = _CORE_DK),
        Copper("In2.Cu", _INNER),
        Dielectric(prepreg, h, dk = dk),
        Copper("B.Cu", outer),
    ]

# Limits shared by every JLC rung pcbc models.
_COMMON = dict(
    hole_clearance_mm = 0.25,
    hole_to_hole_mm = 0.5,
    edge_clearance_mm = 0.3,
    silk_text_mm = 1.0,
    silk_line_mm = 0.15,
    silk_clearance_mm = 0.15,
    via_plating_mm = 0.018,
)

_COMMON_CITES = {
    "hole_clearance_mm": "JLC quotes 10 mil (0.254 mm); 0.25 is the rule pcbc and KiCad hold (stackup.py)",
    "hole_to_hole_mm": _UNCITED,
    "edge_clearance_mm": _UNCITED,
    "silk_text_mm": "JLCPCB published silkscreen minimums, the same on every rung (" + _CAPS + ")",
    "silk_line_mm": "JLCPCB published silkscreen minimums (" + _CAPS + ")",
    "silk_clearance_mm": "JLCPCB published silkscreen minimums (" + _CAPS + ")",
    "via_plating_mm": "JLC capabilities: average hole plating 18 um (" + _CAPS + ")",
}

_FOUR_1OZ = dict(
    track_min_mm = 0.0889,
    clearance_min_mm = 0.0889,
    via_drill_mm = 0.2,
    via_diameter_mm = 0.35,
    annular_min_mm = 0.075,
    mask_bridge_min_mm = 0.10,
    pour_min_mm = 0.1,
)

_FOUR_2OZ = dict(
    track_min_mm = 0.15,
    clearance_min_mm = 0.15,
    via_drill_mm = 0.2,
    via_diameter_mm = 0.35,
    annular_min_mm = 0.075,
    mask_bridge_min_mm = 0.20,
    pour_min_mm = 0.15,
)

def _cites(extra):
    out = dict(_COMMON_CITES)
    out.update(extra)
    return out

def _jlc4(name, code, prepreg, h, dk, core, z_se, z_diff, z_source, rows = [], two_oz = False):
    limits = dict(_COMMON)
    limits.update(_FOUR_2OZ if two_oz else _FOUR_1OZ)
    return Fab(
        name = name,
        manufacturer = "JLCPCB",
        code = code,
        source = (_CAPS_2OZ if two_oz else _CAPS) + "; stack " + _IMPEDANCE,
        stack = _four_layer(prepreg, h, dk, core, _OUTER_2OZ if two_oz else _OUTER_1OZ),
        z_bias_se = z_se,
        z_bias_diff = z_diff,
        rows = rows,
        via_fill = "epoxy_capped",
        assembly = _ASSEMBLY,
        cite = _cites({"z_bias_se": z_source, "z_bias_diff": z_source}),
        **limits
    )

_ROWS_7628 = [
    {"structure": "se", "z_ohm": 50.0, "width_mm": 0.3244, "source": _JITX.format(code = "JLC04161H_7628")},
    {"structure": "diff", "z_ohm": 90.0, "width_mm": 0.2332, "gap_mm": 0.15, "source": _JITX.format(code = "JLC04161H_7628")},
    {"structure": "diff", "z_ohm": 100.0, "width_mm": 0.1722, "gap_mm": 0.15, "source": _JITX.format(code = "JLC04161H_7628")},
]

_ROWS_1080 = [
    {"structure": "se", "z_ohm": 50.0, "width_mm": 0.1176, "source": _JITX.format(code = "JLC04161H_1080")},
    {"structure": "diff", "z_ohm": 90.0, "width_mm": 0.09, "gap_mm": 0.09, "source": _JITX.format(code = "JLC04161H_1080")},
    {"structure": "diff", "z_ohm": 100.0, "width_mm": 0.09, "gap_mm": 0.137, "source": _JITX.format(code = "JLC04161H_1080")},
]

_FITTED = "fitted to JLC04161H-{code} rows (JITX), 2026-09-19"
_INTERPOLATED = "interpolated between the 7628 and 1080 fits; uncalibrated until JLC rows are captured"
_FORMULA = "uncalibrated: the closed-form formula alone"

jlcpcb_4l_1oz = _jlc4("jlcpcb_4l_1oz", "JLC04161H-7628", "7628", 0.2104, 4.4, 1.065, 0.9147, 0.8532, _FITTED.format(code = "7628"), _ROWS_7628)
jlcpcb_4l_1oz_3313 = _jlc4("jlcpcb_4l_1oz_3313", "JLC04161H-3313", "3313", 0.0994, 4.1, 1.265, 0.9058, 0.842, _INTERPOLATED)
jlcpcb_4l_1oz_2116 = _jlc4("jlcpcb_4l_1oz_2116", "JLC04161H-2116", "2116", 0.1164, 4.16, 1.265, 0.9058, 0.842, _INTERPOLATED)
jlcpcb_4l_1oz_1080 = _jlc4("jlcpcb_4l_1oz_1080", "JLC04161H-1080", "1080", 0.0764, 3.91, 1.265, 0.8968, 0.8308, _FITTED.format(code = "1080"), _ROWS_1080)
jlcpcb_4l_2oz = _jlc4("jlcpcb_4l_2oz", "JLC04162H-7628", "7628", 0.2104, 4.4, 1.065, 1.0, 1.0, _FORMULA, two_oz = True)
jlcpcb_4l_2oz_3313 = _jlc4("jlcpcb_4l_2oz_3313", "JLC04162H-3313", "3313", 0.0994, 4.1, 1.265, 1.0, 1.0, _FORMULA, two_oz = True)

def _jlc2(name, outer, core, track, mask_bridge, pour_min, cites, source):
    limits = dict(_COMMON)
    limits.update(
        track_min_mm = track,
        clearance_min_mm = track,
        via_drill_mm = 0.3,
        via_diameter_mm = 0.5,
        annular_min_mm = 0.1,
        mask_bridge_min_mm = mask_bridge,
        pour_min_mm = pour_min,
    )
    return Fab(
        name = name,
        manufacturer = "JLCPCB",
        source = source,
        stack = [Copper("F.Cu", outer), Dielectric("core", core, dk = _CORE_DK), Copper("B.Cu", outer)],
        z_bias_se = 1.0,
        z_bias_diff = 1.0,
        via_fill = "epoxy_capped",
        assembly = _ASSEMBLY,
        cite = _cites(cites),
        **limits
    )

jlcpcb_2l_1oz = _jlc2(
    "jlcpcb_2l_1oz",
    _OUTER_1OZ,
    1.53,
    0.127,
    0.10,
    0.1,
    {
        "track_min_mm": _MARGIN,
        "clearance_min_mm": _MARGIN,
        "annular_min_mm": _UNCITED,
        "z_bias_se": _FORMULA,
        "z_bias_diff": _FORMULA,
    },
    _CAPS + "; core 1.53 mm = the 1.6 mm order less its two coppers (docs/r1-design.md B.3)",
)

jlcpcb_2l_2oz = _jlc2(
    "jlcpcb_2l_2oz",
    _OUTER_2OZ,
    1.46,
    0.16,
    0.20,
    0.16,
    {
        "annular_min_mm": _UNCITED,
        "z_bias_se": _FORMULA,
        "z_bias_diff": _FORMULA,
    },
    _CAPS_2OZ + "; core 1.6 - 2 x 0.07 mm (JLC publishes no 2-layer stack)",
)
