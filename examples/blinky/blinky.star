load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")

VCC = Power("VCC")
GND = Ground("GND")
LED = Net("LED")

Resistor(
    "R1",
    "1k",
    package="0402",
    mpn="0402WGF1001TCE",
    lcsc="C21190",
    manufacturer="UniOhm",
    p1=VCC,
    p2=LED,
)
# D1 is KT-0603R, Kento red 0603, LCSC C2286 (C72043 is an Everlight 19-217/GHC: docs/spice-stage.md
# survey 4). Its orientation matters, so it is the LCSC/EasyEDA symbol and footprint pair
# `pcbc fetch C2286` writes (docs/direction.md §4d): A on pad 1, K on pad 2, the reverse of
# KiCad's LED_0603, which the board names by pin, not by pad.
D_RED = part("components/KENTO/KT-0603R")
D_RED(
    "D1",
    A=LED,
    K=GND,
)

Board(fab=jlcpcb_2l_1oz)
Plane("GND", "B.Cu")

# Every rail declares its voltage (direction §0.7). VCC comes in from off the board; no document here gives its
# tolerance, so the number below is this example's, for its owner to replace with the supply's.
Rail("VCC", nominal=3.3, tol_pct=5, source="example assumption: blinky's off-board 3.3 V supply, tolerance not documented")
