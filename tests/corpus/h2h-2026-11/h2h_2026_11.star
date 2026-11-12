# The h2h-2026-11 fab profile, frozen (docs/rust-architecture.md §25.14.1): the fab table every arm of the experiment
# read (docs/h2h-2026-11/SPEC-buck.md and SPEC-c3_usb.md, "Fab and stackup", the same text as each cell's fab.md).
# Each number is the SPEC's "Profile value" with the SPEC's own citation; a number the SPEC gives without one is
# recorded as the experiment's owner preference; a limit the SPEC's table does not list is JLCPCB's published one,
# quoted as the SPEC quotes JLC. Forward use stays on @pcbc//fab/jlcpcb.star.
#
#   load("h2h_2026_11.star", "h2h_2026_11")

_SPEC = "docs/h2h-2026-11/SPEC-buck.md and SPEC-c3_usb.md, Fab and stackup (the fab.md every cell read)"
_LIMITS = _SPEC + ", Limits"
_UNCITED = "the h2h experiment's owner preference: the SPEC gives the profile value with 'profile: no citation'"
_CAPS = "jlcpcb.com/capabilities/pcb-capabilities, as quoted by pcbc's Rust-tree profile, read 2026-10-27"
_FIDUCIALS = "jlcpcb.com/help/article/how-to-add-edge-rails-fiducials-for-pcb-assembly-order, as quoted by the Rust-tree profile, read 2026-11-01"

h2h_2026_11 = Fab(
    name = "h2h_2026_11",
    manufacturer = "JLCPCB",
    source = _LIMITS,
    stack = [
        Copper("F.Cu", 0.035, source = _SPEC + ", Stack: 'jlcpcb.com/impedance, read 2026-09-19: outer copper 0.035 mm'"),
        Dielectric("core", 1.53, dk = 4.6, source = _SPEC + ", Stack: thickness 'the 1.6 mm order less its two coppers'; Dk 4.6 'the core Dk of JLC's 1.6 mm 4-layer build (jlcpcb.com/impedance, read 2026-09-19), reused for the 2-layer core'"),
        Copper("B.Cu", 0.035, source = _SPEC + ", Stack: 'as F.Cu'"),
    ],
    track_min_mm = 0.127,
    clearance_min_mm = 0.127,
    pad_track_clearance_mm = 0.127,
    smd_pad_clearance_mm = 0.15,
    via_drill_min_mm = 0.3,
    via_diameter_min_mm = 0.5,
    via_annular_min_mm = 0.1,
    pth_annular_min_mm = 0.18,
    via_hole_clearance_mm = 0.25,
    pth_hole_clearance_mm = 0.25,
    via_hole_to_hole_mm = 0.5,
    pad_hole_to_hole_mm = 0.5,
    edge_clearance_mm = 0.3,
    mask_bridge_min_mm = 0.10,
    pour_min_mm = 0.1,
    silk_text_mm = 1.0,
    silk_line_mm = 0.15,
    silk_clearance_mm = 0.15,
    silk_stroke_ratio = 1 / 6,
    outline_tolerance_mm = 0.2,
    via_plating_mm = 0.018,
    npth_hole_clearance_mm = 0.25,
    via_drill_mm = 0.3,
    via_diameter_mm = 0.5,
    width_standard = "max",
    assembly = {
        "service": "JLCPCB SMT",
        "requires_lcsc": True,
        "source": _SPEC + ", Assembly: 'JLCPCB SMT assembly places a BOM line by its LCSC part number'",
        "fiducials": {
            "copper_mm": 1.0,
            "mask_mm": 2.0,
            "count_min": 3,
            "edge_min_mm": 3.35,
            "source": _SPEC + ", Assembly: 'three to four 1 mm fiducials with a 2 mm mask opening, at least 3.35 mm from the board edge (" + _FIDUCIALS + ")'",
        },
    },
    cite = {
        "track_min_mm": _LIMITS + ": 'Minimum track width 0.127 mm (5 mil)', profile: 'JLC 1-2 layer 5 mil'",
        "clearance_min_mm": _LIMITS + ": 'Minimum copper clearance 0.127 mm (5 mil)', profile: as the track",
        "pad_track_clearance_mm": _LIMITS + ": 'Minimum copper clearance 0.127 mm', which the SPEC states for any two coppers",
        "smd_pad_clearance_mm": "not in the SPEC's table: JLC's own, " + _CAPS + ": 'SMD pad to pad clearance (different nets) 0.15mm'",
        "via_drill_min_mm": _LIMITS + ": 'Via (the standard via, no extra cost) 0.5 mm pad / 0.3 mm drill', the only via the SPEC's profile gives",
        "via_diameter_min_mm": _LIMITS + ": 'Via (the standard via, no extra cost) 0.5 mm pad / 0.3 mm drill'",
        "via_annular_min_mm": _LIMITS + ": 'Minimum via annular ring 0.1 mm', " + _UNCITED,
        "pth_annular_min_mm": "not in the SPEC's table: JLC's own, " + _CAPS + ": 'PTH annular ring, 2-layer: 1 oz: ... absolute minimum 0.18 mm'",
        "via_hole_clearance_mm": _LIMITS + ": 'Copper to a hole's edge 0.25 mm', profile: 'JLC quotes 10 mil (0.254); the rule is 0.25'",
        "pth_hole_clearance_mm": _LIMITS + ": 'Copper to a hole's edge 0.25 mm', profile: 'JLC quotes 10 mil (0.254); the rule is 0.25'",
        "npth_hole_clearance_mm": _LIMITS + ": 'Copper to a hole's edge 0.25 mm', any hole",
        "via_hole_to_hole_mm": _LIMITS + ": 'Hole to hole 0.5 mm', " + _UNCITED,
        "pad_hole_to_hole_mm": _LIMITS + ": 'Hole to hole 0.5 mm', " + _UNCITED,
        "edge_clearance_mm": _LIMITS + ": 'Copper to board edge 0.3 mm', " + _UNCITED,
        "mask_bridge_min_mm": _LIMITS + ": 'Solder-mask bridge (dam between openings) 0.10 mm', profile: 'JLC's published minimum on its 1 oz rungs'",
        "pour_min_mm": _LIMITS + ": 'Thinnest pour neck 0.1 mm', profile: 'meets JLC's 1 oz minimum trace (2-layer 0.10 mm)'",
        "silk_text_mm": _LIMITS + ": 'Silkscreen text height 1.0 mm', profile: JLCPCB's 'Minimum text height 40 mil (1.0mm)'",
        "silk_line_mm": _LIMITS + ": 'Silkscreen line width 0.15 mm', profile: JLCPCB's 'Minimum Line Width >=0.15mm'",
        "silk_clearance_mm": _LIMITS + ": 'Silkscreen to pad / silk to silk 0.15 mm', profile: JLCPCB's 'The Minimum Distance Between Pad and Silkscreen is 0.15mm'",
        "silk_stroke_ratio": "not in the SPEC's table: JLC's own, " + _CAPS + " (read 2026-11-01): 'Character width-to-height ratio: The preferred ratio of width to height is 1:6'",
        "outline_tolerance_mm": "not in the SPEC's table: JLC's own, " + _CAPS + " (read 2026-11-01): 'Dimension tolerance for routed board edges: ±0.2 mm (regular precision)'",
        "via_plating_mm": _LIMITS + ": 'Via plating 0.018 mm', profile: JLC capabilities, 'average hole plating 18 um'",
        "via_drill_mm": _LIMITS + ": 'Via (the standard via, no extra cost) 0.5 mm pad / 0.3 mm drill'",
        "via_diameter_mm": _LIMITS + ": 'Via (the standard via, no extra cost) 0.5 mm pad / 0.3 mm drill'",
        "width_standard": "owner preference, docs/direction.md §0.4b: the larger of IPC-2221 and IPC-2152 (the SPEC states no standard; §25.8 V4 judges by the profile's)",
    },
)
