#!/usr/bin/env python3
"""Write the known-answer sheets of KiCad's connection rules (docs/rust-architecture.md §32.6.2, §32.17): each a tiny
KiCad 10 project under `kat/<name>/`, whose answer is kicad-cli's netlist (`record.py` records it beside the sheet).

Every sheet is generated, never edited by hand, from the small symbols below. Coordinates are mm on KiCad's 1.27 mm
grid; a resistor at (x, y) unturned has pin 1 at (x, y - 3.81) and pin 2 at (x, y + 3.81). UUIDs are derived from the
fixture's name, so writing the fixtures again gives the same bytes.
"""
import os
import uuid

HERE = os.path.dirname(os.path.abspath(__file__))
NS = uuid.UUID("6f1c2a52-1c55-4c43-9b1e-6a0c3d7e2b10")


def pin(etype, x, y, angle, name, number, hide=False, alternates=()):
    alt = "".join(f' (alternate "{a}" {t} line)' for a, t in alternates)
    h = " (hide yes)" if hide else ""
    return (f'(pin {etype} line (at {x} {y} {angle}) (length 2.54){h} (name "{name}" (effects (font (size 1.27 1.27))))'
            f' (number "{number}" (effects (font (size 1.27 1.27)))){alt})')


def prop(name, value, hide=False):
    h = " (hide yes)" if hide else ""
    return f'(property "{name}" "{value}" (at 0 0 0){h} (effects (font (size 1.27 1.27))))'


def libsym(lib_id, units, power=None, ref="U", value=None):
    """`units`: {(unit, style): [pin text]}; unit 0 is drawn on every unit."""
    short = lib_id.split(":")[1]
    pw = {None: "", "global": " (power)", "local": " (power local)"}[power]
    subs = " ".join(f'(symbol "{short}_{u}_{s}" {" ".join(p)})' for (u, s), p in units.items())
    body = f'(symbol "{short}_0_1" (rectangle (start -2.54 -2.54) (end 2.54 2.54) (stroke (width 0.254) (type default)) (fill (type none))))'
    return (f'(symbol "{lib_id}"{pw} (pin_names (offset 0)) (exclude_from_sim no) (in_bom yes) (on_board yes) '
            f'{prop("Reference", ref)} {prop("Value", value or short)} {prop("Footprint", "", True)} {prop("Datasheet", "", True)} '
            f'{body} {subs} (embedded_fonts no))')


R = libsym("Device:R", {(1, 1): [pin("passive", 0, 3.81, 270, "", "1"), pin("passive", 0, -3.81, 90, "", "2")]}, ref="R", value="R")
RH = libsym("kat:RH", {(1, 1): [pin("power_in", 0, 3.81, 270, "VHID", "1", hide=True), pin("passive", 0, -3.81, 90, "", "2")]}, ref="R")
GND = libsym("power:GND", {(1, 1): [pin("power_in", 0, 0, 270, "GND", "1", hide=True)]}, power="global", ref="#PWR", value="GND")
LOC = libsym("power:LOC", {(1, 1): [pin("power_in", 0, 0, 270, "GND", "1", hide=True)]}, power="local", ref="#PWR", value="LOC")
FLAG = libsym("power:PWR_FLAG", {(1, 1): [pin("power_out", 0, 0, 90, "pwr", "1")]}, power="global", ref="#FLG", value="PWR_FLAG")
# One name on three pins, and a fourth pin of its own name.
REP = libsym("kat:REP", {(1, 1): [pin("output", -5.08, 2.54, 0, "OUT", "1"), pin("output", -5.08, 0, 0, "OUT", "2"),
                                  pin("output", -5.08, -2.54, 0, "OUT", "3"), pin("input", 5.08, 0, 180, "IN", "4")]})
# A pin with alternate functions, a plain one and a visible power input.
ALT = libsym("kat:ALT", {(1, 1): [pin("bidirectional", -5.08, 2.54, 0, "GPIO0", "1", alternates=[("SDA", "open_collector"), ("TX", "output")]),
                                  pin("bidirectional", -5.08, 0, 0, "GPIO1", "2", alternates=[("SCL", "open_collector")]),
                                  pin("power_in", -5.08, -2.54, 0, "VDD", "3")]})
# Two units; unit 1 has a pin whose name holds a slash, and one of the name unit 2's pin has.
DUAL = libsym("kat:DUAL", {(1, 1): [pin("passive", -5.08, 0, 0, "A", "1"), pin("passive", 5.08, 0, 180, "C/D", "3"),
                                    pin("passive", 0, 5.08, 270, "B", "4")],
                           (2, 1): [pin("passive", -5.08, 0, 0, "B", "2")]})
# Pins off both axes, for the twelve turns and mirrors.
ASYM = libsym("kat:ASYM", {(1, 1): [pin("passive", 2.54, 5.08, 270, "P", "1"), pin("passive", -5.08, 0, 0, "Q", "2")]})
# Two units and a pin of the shared unit 0, drawn by each unit placed.
SHARED = (f'(symbol "kat:SHARED" (pin_names (offset 0)) (exclude_from_sim no) (in_bom yes) (on_board yes) {prop("Reference", "U")} '
          f'{prop("Value", "SHARED")} {prop("Footprint", "", True)} {prop("Datasheet", "", True)} '
          f'(symbol "SHARED_0_1" (rectangle (start -2.54 -2.54) (end 2.54 2.54) (stroke (width 0.254) (type default)) (fill (type none))) '
          f'{pin("passive", 0, -5.08, 90, "V", "5")}) '
          f'(symbol "SHARED_1_1" {pin("passive", -5.08, 0, 0, "A", "1")}) (symbol "SHARED_2_1" {pin("passive", -5.08, 0, 0, "B", "2")}) '
          f'(embedded_fonts no))')
# A symbol with no pin (a mounting hole).
HOLE = (f'(symbol "kat:HOLE" (exclude_from_sim yes) (in_bom no) (on_board yes) {prop("Reference", "H")} {prop("Value", "HOLE")} '
        f'{prop("Footprint", "", True)} (symbol "HOLE_0_1" (circle (center 0 0) (radius 1.27) (stroke (width 0.254) (type default)) (fill (type none)))) (embedded_fonts no))')


class Fixture:
    def __init__(self, name):
        self.name, self.n = name, 0

    def uuid(self):
        self.n += 1
        return str(uuid.uuid5(NS, f"{self.name}:{self.n}"))


def symbol(fx, lib_id, ref, x, y, inst, rot=0, unit=1, value="1k", pins=("1", "2"), alternates=None, flags=None, mirror=None,
           footprint="", fields=()):
    """`inst`: [(uuid path, reference)], one per sheet instance the symbol is drawn in; `fields`: [(name, text)]."""
    alternates = alternates or {}
    f = {"in_bom": "yes", "on_board": "yes", "dnp": "no", **(flags or {})}
    m = f" (mirror {mirror})" if mirror else ""
    pin_lines = " ".join(
        f'(pin "{p}" (uuid "{fx.uuid()}")' + (f' (alternate "{alternates[p]}")' if p in alternates else "") + ")" for p in pins)
    paths = " ".join(f'(path "{p}" (reference "{r}") (unit {unit}))' for p, r in inst)
    hidden_ref = ref.startswith("#")
    return (f'(symbol (lib_id "{lib_id}") (at {x} {y} {rot}){m} (unit {unit}) (body_style 1) (exclude_from_sim no) '
            f'(in_bom {f["in_bom"]}) (on_board {f["on_board"]}) (dnp {f["dnp"]}) (uuid "{fx.uuid()}") '
            f'{prop("Reference", ref, hidden_ref)} {prop("Value", value)} {prop("Footprint", footprint, True)} '
            f'{" ".join(prop(n, v, True) for n, v in fields)} {pin_lines} '
            f'(instances (project "fx" {paths})))')


def wire(fx, a, b):
    return f'(wire (pts (xy {a[0]} {a[1]}) (xy {b[0]} {b[1]})) (stroke (width 0) (type default)) (uuid "{fx.uuid()}"))'


def junction(fx, x, y):
    return f'(junction (at {x} {y}) (diameter 0) (color 0 0 0 0) (uuid "{fx.uuid()}"))'


def label(fx, kind, text, x, y):
    shape = "" if kind == "label" else " (shape input)"
    return f'({kind} "{text}"{shape} (at {x} {y} 0) (effects (font (size 1.27 1.27))) (uuid "{fx.uuid()}"))'


def no_connect(fx, x, y):
    return f'(no_connect (at {x} {y}) (uuid "{fx.uuid()}"))'


def sheet_box(fx, root, name, file, x, y, pins, page):
    """A sheet symbol; `pins`: [(name, y)] on its left edge."""
    ps = " ".join(f'(pin "{n}" input (at {x} {py} 180) (uuid "{fx.uuid()}") (effects (font (size 1.27 1.27)) (justify left)))' for n, py in pins)
    return (f'(sheet (at {x} {y}) (size 20.32 20.32) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) '
            f'(stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0)) (uuid "{{u}}") '
            f'(property "Sheetname" "{name}" (at {x} {round(y - 0.7, 2)} 0) (effects (font (size 1.27 1.27)) (justify left bottom))) '
            f'(property "Sheetfile" "{file}" (at {x} {round(y + 21, 2)} 0) (effects (font (size 1.27 1.27)) (justify left top))) '
            f'{ps} (instances (project "fx" (path "/{root}" (page "{page}")))))')


def sheet_text(uid, libs, items, root=True):
    tail = '(sheet_instances (path "/" (page "1")))' if root else ""
    body = "\n".join(items)
    return (f'(kicad_sch (version 20260306) (generator "eeschema") (generator_version "10.0") (uuid "{uid}") (paper "A4")\n'
            f'(lib_symbols {" ".join(libs)})\n{body}\n{tail}\n(embedded_fonts no))\n')


def write(name, files):
    d = os.path.join(HERE, "kat", name)
    os.makedirs(d, exist_ok=True)
    for f, t in files.items():
        with open(os.path.join(d, f), "w") as out:
            out.write(t)
    with open(os.path.join(d, "fx.kicad_pro"), "w") as out:
        out.write('{"meta": {"filename": "fx.kicad_pro", "version": 3}}\n')


def flat(name, build, libs=(R, GND, LOC)):
    fx = Fixture(name)
    root = fx.uuid()
    write(name, {"fx.kicad_sch": sheet_text(root, libs, build(fx, [(f"/{root}", None)]))})


def r(fx, ref, x, y, at, **kw):
    return symbol(fx, "Device:R", ref, x, y, [(p, ref) for p, _ in at], **kw)


def pwr(fx, lib_id, value, ref, x, y, at):
    return symbol(fx, lib_id, ref, x, y, [(p, ref) for p, _ in at], value=value, pins=("1",))


# A wire end on another wire's interior, no junction: it does not join.
flat("tee_no_junction", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 63.5, 76.2, at),
    wire(fx, (50.8, 54.61), (50.8, 60.96)), wire(fx, (40.64, 60.96), (76.2, 60.96)), wire(fx, (63.5, 60.96), (63.5, 72.39))])
# The same tee with a junction on one of its two ends.
flat("tee_junction", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 63.5, 76.2, at),
    wire(fx, (50.8, 54.61), (50.8, 60.96)), wire(fx, (40.64, 60.96), (76.2, 60.96)), wire(fx, (63.5, 60.96), (63.5, 72.39)),
    junction(fx, 63.5, 60.96)])
# A junction on both.
flat("tee_junction_both", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 63.5, 76.2, at),
    wire(fx, (50.8, 54.61), (50.8, 60.96)), wire(fx, (40.64, 60.96), (76.2, 60.96)), wire(fx, (63.5, 60.96), (63.5, 72.39)),
    junction(fx, 63.5, 60.96), junction(fx, 50.8, 60.96)])
# A pin end (R2 turned, its pin 1 at (63.5, 76.2)) on a wire's interior.
flat("pin_on_wire", lambda fx, at: [
    r(fx, "R1", 63.5, 50.8, at), r(fx, "R2", 67.31, 76.2, at, rot=90), wire(fx, (63.5, 54.61), (63.5, 81.28))])
# The same with a junction there.
flat("pin_on_wire_junction", lambda fx, at: [
    r(fx, "R1", 63.5, 50.8, at), r(fx, "R2", 67.31, 76.2, at, rot=90), wire(fx, (63.5, 54.61), (63.5, 81.28)),
    junction(fx, 63.5, 76.2)])
# A local label on a wire's interior joins a label of its name at a pin.
flat("label_on_wire", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 76.2, 50.8, at),
    wire(fx, (50.8, 54.61), (50.8, 66.04)), label(fx, "label", "A", 50.8, 60.96), label(fx, "label", "A", 76.2, 54.61)])
# Two wires crossing.
flat("cross", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 76.2, 63.5, at, rot=90),
    wire(fx, (50.8, 54.61), (50.8, 71.12)), wire(fx, (40.64, 63.5), (72.39, 63.5))])
# Two collinear wires overlapping.
flat("collinear_overlap", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 50.8, 88.9, at),
    wire(fx, (50.8, 54.61), (50.8, 73.66)), wire(fx, (50.8, 68.58), (50.8, 85.09))])
# Two local labels on one net, two global labels on another, a global label and a power symbol on a third; a local
# label and a local power symbol of one name on two pins apart.
flat("names", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 76.2, 50.8, at),
    label(fx, "label", "ZZZ", 50.8, 54.61), label(fx, "label", "AAA", 50.8, 54.61),
    label(fx, "global_label", "G1", 76.2, 54.61), pwr(fx, "power:GND", "GND", "#PWR01", 76.2, 54.61, at),
    label(fx, "global_label", "Z_G", 50.8, 46.99), label(fx, "global_label", "A_G", 50.8, 46.99),
    r(fx, "R3", 101.6, 50.8, at), label(fx, "label", "VL", 101.6, 46.99),
    r(fx, "R4", 127.0, 50.8, at), pwr(fx, "power:LOC", "VL", "#PWR02", 127.0, 46.99, at)])
# A global label and a power symbol's pin, each on a wire's interior.
flat("global_power_on_wire", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 76.2, 50.8, at),
    wire(fx, (50.8, 54.61), (50.8, 66.04)), label(fx, "global_label", "G", 50.8, 60.96), label(fx, "global_label", "G", 76.2, 54.61),
    r(fx, "R3", 101.6, 50.8, at), wire(fx, (101.6, 54.61), (101.6, 66.04)), pwr(fx, "power:GND", "GND", "#PWR01", 101.6, 60.96, at),
    r(fx, "R4", 127.0, 50.8, at), pwr(fx, "power:GND", "GND", "#PWR02", 127.0, 54.61, at)])
# A hidden power input on an ordinary symbol joins the global net its pin's name gives.
flat("hidden_power_in", lambda fx, at: [
    symbol(fx, "kat:RH", "R1", 50.8, 50.8, [(p, "R1") for p, _ in at]), symbol(fx, "kat:RH", "R2", 76.2, 50.8, [(p, "R2") for p, _ in at]),
    r(fx, "R3", 101.6, 50.8, at), label(fx, "global_label", "VHID", 101.6, 54.61)], libs=(R, RH, GND, LOC))
# One name on three pins, wired together with an unnamed passive pin.
flat("repeated_pin_name", lambda fx, at: [
    symbol(fx, "kat:REP", "U1", 50.8, 50.8, [(p, "U1") for p, _ in at], value="REP", pins=("1", "2", "3", "4")),
    wire(fx, (45.72, 48.26), (40.64, 48.26)), wire(fx, (45.72, 50.8), (40.64, 50.8)), wire(fx, (45.72, 53.34), (40.64, 53.34)),
    wire(fx, (40.64, 48.26), (40.64, 53.34)), junction(fx, 40.64, 50.8),
    r(fx, "R1", 40.64, 60.96, at), wire(fx, (40.64, 53.34), (40.64, 57.15))], libs=(R, REP))
# A pin set to an alternate function names its net and types its node by that function.
flat("alternate_pin_function", lambda fx, at: [
    symbol(fx, "kat:ALT", "U1", 50.8, 50.8, [(p, "U1") for p, _ in at], value="ALT", pins=("1", "2", "3"), alternates={"1": "SDA"}),
    r(fx, "R1", 40.64, 40.64, at), wire(fx, (40.64, 44.45), (40.64, 48.26)), wire(fx, (40.64, 48.26), (45.72, 48.26)),
    r(fx, "R2", 30.48, 50.8, at, rot=90), wire(fx, (34.29, 50.8), (45.72, 50.8))], libs=(R, ALT))
# Names KiCad makes: a pin of a second unit, a slash in a pin's name, a pin with only a PWR_FLAG, a pin with a
# no-connect flag, and a symbol turned and mirrored.
flat("auto_names", lambda fx, at: [
    symbol(fx, "kat:DUAL", "U1", 50.8, 50.8, [(p, "U1") for p, _ in at], value="DUAL", pins=("1", "3", "4")),
    symbol(fx, "kat:DUAL", "U1", 50.8, 76.2, [(p, "U1") for p, _ in at], value="DUAL", pins=("2",), unit=2),
    r(fx, "R1", 40.64, 66.04, at), wire(fx, (40.64, 69.85), (40.64, 76.2)), wire(fx, (40.64, 76.2), (45.72, 76.2)),
    r(fx, "R2", 63.5, 40.64, at), wire(fx, (63.5, 44.45), (63.5, 50.8)), wire(fx, (63.5, 50.8), (55.88, 50.8)),
    r(fx, "R3", 101.6, 50.8, at), pwr(fx, "power:PWR_FLAG", "PWR_FLAG", "#FLG01", 101.6, 46.99, at),
    no_connect(fx, 101.6, 54.61),
    r(fx, "R4", 127.0, 50.8, at, rot=90, mirror="x"), r(fx, "R5", 139.7, 63.5, at),
    wire(fx, (123.19, 50.8), (123.19, 59.69)), wire(fx, (123.19, 59.69), (139.7, 59.69)),
    r(fx, "R6", 152.4, 50.8, at, rot=270, mirror="y"), r(fx, "R7", 160.02, 63.5, at),
    wire(fx, (156.21, 50.8), (160.02, 50.8)), wire(fx, (160.02, 50.8), (160.02, 59.69))], libs=(R, DUAL, FLAG))
# Points as KiCad loads them, rounded to its 100 nm unit: a wire end written 4e-5 mm off a pin meets it, one written
# 6e-5 mm off does not.
flat("rounding", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at), r(fx, "R2", 63.5, 58.42, at), wire(fx, (50.80004, 54.61), (63.5, 54.61)),
    r(fx, "R3", 88.9, 50.8, at), r(fx, "R4", 101.6, 58.42, at), wire(fx, (88.90006, 54.61), (101.6, 54.61))])
# The flags (DNP, out of the BOM, off the board), a symbol with no pin, and fields with spaces at their ends.
flat("flags_and_mechanical", lambda fx, at: [
    r(fx, "R1", 50.8, 50.8, at, flags={"dnp": "yes"}, value="1k ", fields=[("Datasheet", " https://example.com/r.pdf "), ("Description", " A resistor ")]), r(fx, "R2", 63.5, 50.8, at, flags={"in_bom": "no"}, value=" 2k2"),
    r(fx, "R3", 76.2, 50.8, at, flags={"on_board": "no"}),
    r(fx, "R4", 88.9, 50.8, at, value="10k", footprint=" Resistor_SMD:R_0402_1005Metric ", fields=[("MPN", " RC0402FR-0710KL "), ("LCSC", "~"), ("Datasheet", "~")]),
    label(fx, "global_label", "F", 50.8, 54.61), label(fx, "global_label", "F", 63.5, 54.61), label(fx, "global_label", "F", 76.2, 54.61),
    symbol(fx, "kat:HOLE", "H1", 101.6, 50.8, [(p, "H1") for p, _ in at], value="HOLE", pins=())], libs=(R, HOLE))

# A pin of the shared unit drawn by both units placed: on U1 only one copy is wired (to X), on U2 the copies are wired
# to two nets (Y with R1, Z with R2).
flat("shared_unit_pins", lambda fx, at: [
    symbol(fx, "kat:SHARED", "U1", 50.8, 50.8, [(p, "U1") for p, _ in at], value="SHARED", pins=("1", "5")),
    symbol(fx, "kat:SHARED", "U1", 50.8, 76.2, [(p, "U1") for p, _ in at], value="SHARED", pins=("2", "5"), unit=2),
    label(fx, "global_label", "X", 50.8, 55.88),
    symbol(fx, "kat:SHARED", "U2", 101.6, 50.8, [(p, "U2") for p, _ in at], value="SHARED", pins=("1", "5")),
    symbol(fx, "kat:SHARED", "U2", 101.6, 76.2, [(p, "U2") for p, _ in at], value="SHARED", pins=("2", "5"), unit=2),
    label(fx, "global_label", "Y", 101.6, 55.88), label(fx, "global_label", "Z", 101.6, 81.28),
    r(fx, "R1", 127.0, 50.8, at), label(fx, "global_label", "Y", 127.0, 46.99),
    r(fx, "R2", 152.4, 50.8, at), label(fx, "global_label", "Z", 152.4, 46.99)], libs=(R, SHARED))


def turned(offset, rot, mirror):
    """Where a library pin lands relative to its symbol: the offset (library frame, y up) turned counter-clockwise by
    `rot`, y flipped onto the sheet, then mirrored (`x` flips the sheet's y, `y` its x)."""
    x, y = offset
    for _ in range(rot // 90):
        x, y = -y, x
    x, y = x, -y
    if mirror == "x":
        y = -y
    if mirror == "y":
        x = -x
    return x, y


def orientations():
    """Each of the twelve placements (four turns, unmirrored and mirrored in x and in y): a global label at the point
    `turned` puts each pin; KiCad's netlist joins a pin to its label only where the point is KiCad's."""
    fx = Fixture("orientations")
    root = fx.uuid()
    at = [(f"/{root}", None)]
    items = []
    for i, (rot, mirror) in enumerate((r, m) for m in (None, "x", "y") for r in (0, 90, 180, 270)):
        x, y = round(30.48 + 25.4 * (i % 4), 2), round(30.48 + 25.4 * (i // 4), 2)
        ref = f"U{i + 1}"
        items.append(symbol(fx, "kat:ASYM", ref, x, y, [(p, ref) for p, _ in at], rot=rot, mirror=mirror, value="ASYM"))
        for number, offset in (("1", (2.54, 5.08)), ("2", (-5.08, 0))):
            dx, dy = turned(offset, rot, mirror)
            items.append(label(fx, "global_label", f"{ref}_{number}", round(x + dx, 2), round(y + dy, 2)))
    write("orientations", {"fx.kicad_sch": sheet_text(root, (ASYM,), items)})


def hier_two_instances():
    """One sub-sheet drawn twice: a hierarchical label joins its sheet pin, a local label and a local power symbol are
    scoped to each instance, references come from the symbol's instances."""
    fx = Fixture("hier_two_instances")
    root, s1, s2, sub_uuid = fx.uuid(), fx.uuid(), fx.uuid(), fx.uuid()
    p1, p2 = f"/{root}/{s1}", f"/{root}/{s2}"
    sub = sheet_text(sub_uuid, (R, GND, LOC), [
        symbol(fx, "Device:R", "R11", 50.8, 50.8, [(p1, "R11"), (p2, "R12")]),
        wire(fx, (50.8, 46.99), (50.8, 38.1)), label(fx, "hierarchical_label", "IN", 50.8, 43.18), label(fx, "label", "L", 50.8, 54.61),
        symbol(fx, "Device:R", "R21", 63.5, 50.8, [(p1, "R21"), (p2, "R22")]), label(fx, "label", "L", 63.5, 54.61),
        symbol(fx, "power:LOC", "#PWR11", 63.5, 46.99, [(p1, "#PWR11"), (p2, "#PWR12")], value="VLOC", pins=("1",))], root=False)
    top = sheet_text(root, (R, GND, LOC), [
        r(fx, "R1", 25.4, 50.8, [(f"/{root}", None)]), wire(fx, (25.4, 54.61), (25.4, 60.96)), wire(fx, (25.4, 60.96), (101.6, 60.96)),
        sheet_box(fx, root, "S1", "sub.kicad_sch", 101.6, 50.8, [("IN", 60.96)], 2).replace("{u}", s1),
        sheet_box(fx, root, "S2", "sub.kicad_sch", 101.6, 76.2, [("IN", 86.36)], 3).replace("{u}", s2),
        r(fx, "R2", 25.4, 88.9, [(f"/{root}", None)]), pwr(fx, "power:LOC", "VLOC", "#PWR01", 25.4, 85.09, [(f"/{root}", None)])])
    write("hier_two_instances", {"fx.kicad_sch": top, "sub.kicad_sch": sub})


def hierarchy_name_ties():
    """Names of equal rank met across the hierarchy: a root local label against a sub-sheet's (P), two sub-sheets' local
    labels joined through the root (Q), and a hierarchical label against a part's pin alone (T)."""
    fx = Fixture("hierarchy_name_ties")
    root, s1, s2, u1, u2 = fx.uuid(), fx.uuid(), fx.uuid(), fx.uuid(), fx.uuid()
    a, b = f"/{root}/{s1}", f"/{root}/{s2}"
    sub1 = sheet_text(u1, (R,), [
        symbol(fx, "Device:R", "R11", 50.8, 50.8, [(a, "R11")]), wire(fx, (50.8, 46.99), (50.8, 40.64)),
        label(fx, "hierarchical_label", "P", 50.8, 40.64), label(fx, "label", "AA", 50.8, 43.18),
        symbol(fx, "Device:R", "R12", 76.2, 50.8, [(a, "R12")]), wire(fx, (76.2, 46.99), (76.2, 40.64)),
        label(fx, "hierarchical_label", "Q", 76.2, 40.64), label(fx, "label", "B", 76.2, 43.18),
        symbol(fx, "Device:R", "R13", 101.6, 50.8, [(a, "R13")]), label(fx, "hierarchical_label", "T", 101.6, 46.99)], root=False)
    sub2 = sheet_text(u2, (R,), [
        symbol(fx, "Device:R", "R21", 76.2, 50.8, [(b, "R21")]), wire(fx, (76.2, 46.99), (76.2, 40.64)),
        label(fx, "hierarchical_label", "Q", 76.2, 40.64), label(fx, "label", "A", 76.2, 43.18)], root=False)
    at = [(f"/{root}", None)]
    top = sheet_text(root, (R,), [
        r(fx, "R1", 25.4, 50.8, at), wire(fx, (25.4, 54.61), (25.4, 58.42)), wire(fx, (25.4, 58.42), (101.6, 58.42)),
        label(fx, "label", "ZZ", 50.8, 58.42),
        wire(fx, (101.6, 63.5), (96.52, 63.5)), wire(fx, (96.52, 63.5), (96.52, 96.52)), wire(fx, (96.52, 96.52), (101.6, 96.52)),
        r(fx, "R2", 25.4, 76.2, at), wire(fx, (25.4, 72.39), (25.4, 68.58)), wire(fx, (25.4, 68.58), (101.6, 68.58)),
        sheet_box(fx, root, "S1", "sub1.kicad_sch", 101.6, 55.88, [("P", 58.42), ("Q", 63.5), ("T", 68.58)], 2).replace("{u}", s1),
        sheet_box(fx, root, "S2", "sub2.kicad_sch", 101.6, 93.98, [("Q", 96.52)], 3).replace("{u}", s2)])
    write("hierarchy_name_ties", {"fx.kicad_sch": top, "sub1.kicad_sch": sub1, "sub2.kicad_sch": sub2})


orientations()
hier_two_instances()
hierarchy_name_ties()
