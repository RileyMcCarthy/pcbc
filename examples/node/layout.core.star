# node: where each part goes (docs/direction.md §2: placement is layout.core.py's).
# No Outline(): the outline is derived from the placement and the routing (docs/board-outline.md B).
# Copper, 4 layers. Anchors decide the shape: the USB-C on the south edge,
# the module with its antenna at the west edge, the load connector on the east edge, the
# sensor in the north-east corner away from the regulator. Everything else says what it
# belongs to; `pcbc pcb node.py` puts it there and lists what to move.
Place("J1", edge="bottom")  # USB-C at south edge
Place("U1", left=1, top=1, rotate=90)  # ESP32-C3-MINI antenna at west
Keepout("ANTENNA", box=(0, 0, 4, 15), no=["tracks", "pads", "copperpour", "vias"], layers="all")  # converted: the Python keepout's no=['copper', 'via'] (copper: tracks, pads, pours; via: vias)
Place("U2", at=(28.05, 31.3), rotate=270)  # LDO between the USB-C and the module  # C51118's EasyEDA land is KiCad's SOT-23-5 turned 90: rot=270 keeps its pads (§4d)
Place("U4", at=(54.75, 5.25))  # BME280 in the corner, away from the regulator
Place("J_LOAD", edge="right")  # load connector at east edge
Place("U3", to="J1.DP1")  # USB ESD at the connector
Place("R_CC1", to="J1.CC1")
Place("R_CC2", to="J1.CC2")
Place("C_VBUS_HF", to="U2.VIN")
Place("C_VBUS", to="U2.VIN")
Place("C_3V3_HF", to="U2.VOUT")
Place("C_3V3", to="U2.VOUT")
Place("C_MCU_HF", to="U1.3V3")  # decoupling before the switches: the first Place() written sits nearest
Place("C_MCU", to="U1.3V3")
Place("R_EN", to="U1.EN")
Place("C_EN", to="U1.EN")
Place("SW_RST", to="U1.EN")
Place("R_BOOT", to="U1.IO9")
Place("SW_BOOT", to="U1.IO9")
Place("R_LED", to="U1.IO10")
Place("D1", to="R_LED.2")
Place("C_BME", to="U4.VDD")
Place("R_SDA", to="U4.SDI")
Place("R_SCL", to="U4.SCK")
Place("U5", to="U1.IO0")  # thermistor buffer feeds the ADC pin
Place("C_OPA", to="U5.V+")
Place("R_NTC", to="U5.+")
Place("R_TDIV", to="U5.+")
Place("Q1", to="J_LOAD.2")  # low-side switch at the load connector
Place("R_G", to="Q1.G")
Place("R_PD", to="Q1.G")
