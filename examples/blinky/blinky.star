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

# Every rail declares its voltage (direction §0.7). VCC comes in from off the board, from the host's 3.3 V regulator:
# this example's host is a Diodes AP2112K-3.3, the regulator c3_usb and node carry, so its tolerance is that
# datasheet's.
Rail("VCC", nominal=3.3, tol_pct=1.5, source="the host's Diodes AP2112K-3.3: AP2112 datasheet (2017-06), AP2112-3.3 Electrical Characteristics: VOUT 3.3 V, min x98.5 %, max x101.5 % (1 mA to 30 mA)")
