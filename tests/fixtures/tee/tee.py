"""The board the tee of a multi-pad station is proven on (owner, 2026-10-18: "go with the tee for the VBUS jumper";
`docs/net-path-physics.md` §1.2).

The USB-C receptacle's `VBUS` pin is two pads, `A4B9` and `B4A9`, 4.8 mm apart with eight signal pads between them.
`Path("VBUS", "J1.VBUS", "R1.1", amps=AMPS)` names both: the station's two leads each carry half of `AMPS` (the even
split the compiler assumes, said in its record), merge at one tee point near the connector, and the trunk carries
all of it to the load. At 2 A a lead is 0.4 mm (the pcbc floor at 1 A) and the trunk 1.09 mm, so the widths a gate
reads tell the two apart. The receptacle's other pins go to nets of their own, one pad each: nothing else to route
near it. The test copies the connector's part directory in beside it from `examples/c3_usb/components`.
"""

from pcbc import Board, Ground, Net, NetReq, Path, Power, Resistor, load

USBC = load("./components/HRO/TYPE-C-31-M-12")

VBUS = Power("VBUS")
GND = Ground("GND")

USBC("J1", VBUS=VBUS, GND=GND, EH=GND, CC1=Net("CC1"), CC2=Net("CC2"), DP1=Net("DP1"), DP2=Net("DP2"), DN1=Net("DN1"), DN2=Net("DN2"))
Resistor("R1", "10R", package="1206", mpn="1206W4F100JT5E", lcsc="C17903", manufacturer="UniOhm", p1=VBUS, p2=GND)

Board(layers=2, stackup="jlcpcb_2l_1oz")
NetReq("VBUS", kind="power", volts=5)
NetReq("GND", kind="power")
AMPS = 2
Path("VBUS", "J1.VBUS", "R1.1", amps=AMPS)
