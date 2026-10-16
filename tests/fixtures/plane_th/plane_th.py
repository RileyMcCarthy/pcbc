"""Through-hole pads of a net that owns a plane layer are joined by that plane (2026-10-16).

The waist board laid about 26 DGND tracks between through-hole pads (a 40-pin header's ground pins,
the programming headers', an 84.8 mm run on B.Cu) although DGND is poured on In2.Cu, a layer no
other net may route on, and every one of those pads has copper on In2.Cu. The router counted a pad as
on the plane only through a via; the tap pattern, the native open-link count and KiCad's fill already
counted the barrel.

Here: four copper layers, GND poured on In1.Cu alone (In2.Cu stays a signal layer), three 2-pin JST XH
headers far apart with pin 2 on GND, an SMD capacitor on GND that the tap pattern welds to the plane,
and two signal nets for the plane to flow around. Nothing joins the three header grounds but the plane.
"""

from pcbc import Board, Capacitor, Ground, Net, NetReq, Power, Resistor, load

V33 = Power("3V3")
GND = Ground("GND")
A = Net("A")
B = Net("B")

JST = load("components/JST/B2B-XH-A")
JST("J1", p1=A, p2=GND)
JST("J2", p1=B, p2=GND)
JST("J3", p1=V33, p2=GND)
Resistor("R1", "1k", package="0603", manufacturer="UniOhm", mpn="0603WAF1001T5E", lcsc="C21190", p1=A, p2=B)
Capacitor("C1", "100nF", package="0603", manufacturer="Samsung", mpn="CL10B104KB8NNNC", lcsc="C1591", p1=V33, p2=GND)

Board(layers=4, stackup="jlcpcb_4l_1oz", planes=[("GND", "In1.Cu")])
NetReq("3V3", kind="power", volts=3.3); NetReq("GND", kind="power")
