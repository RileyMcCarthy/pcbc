# Three dual op-amps, one per way a library draws a part of two units (docs/schematic-layout.md §3.7):
#   U1, TLV9062IDR as `pcbc fetch C398355` writes it (the waist board's op-amp): supply pins on unit A;
#   U2, supply pins a unit of their own (unit C), as KiCad's library draws a TL072;
#   U3, supply pins every unit shares (unit 0), drawn on unit A and on unit B.
# Each unit is a buffer or a gain stage.
from pcbc import Board, Capacitor, Ground, Net, NetReq, Power, Resistor, load

V3 = Power("V3V3")
GND = Ground("GND")
IN1, IN2 = Net("IN1"), Net("IN2")
OUT1, OUT2, OUT3, OUT4 = Net("OUT1"), Net("OUT2"), Net("OUT3"), Net("OUT4")
FB2, OUT5, OUT6 = Net("FB2"), Net("OUT5"), Net("OUT6")

TLV = load("components/TI/TLV9062IDR")
PWR = load("components/test/DUALPWR")
SHARED = load("components/test/DUALSHARED")

TLV("U1", **{"OUTA": OUT1, "INA-": OUT1, "INA+": IN1, "VEE/GND": GND, "VCC": V3, "OUTB": OUT2, "INB-": FB2, "INB+": IN2})
Resistor("R1", "10k", package="0402", mpn="0402WGF1002TCE", lcsc="C25744", manufacturer="UniOhm", p1=OUT2, p2=FB2)
Resistor("R2", "10k", package="0402", mpn="0402WGF1002TCE", lcsc="C25744", manufacturer="UniOhm", p1=FB2, p2=GND)
PWR("U2", **{"OUTA": OUT3, "INA-": OUT3, "INA+": OUT2, "OUTB": OUT4, "INB-": OUT4, "INB+": OUT1, "V+": V3, "V-": GND})
SHARED("U3", **{"OUTA": OUT5, "INA-": OUT5, "INA+": OUT3, "OUTB": OUT6, "INB-": OUT6, "INB+": OUT4, "V+": V3, "V-": GND})
for ref in ("C1", "C2", "C3"):
    Capacitor(ref, "100nF", package="0402", mpn="CL05B104KO5NNNC", lcsc="C1525", manufacturer="Samsung", p1=V3, p2=GND)

Board(layers=2, stackup="jlcpcb_2l_1oz")

NetReq("V3V3", kind="power", volts=3.3)
NetReq("GND", kind="power")
