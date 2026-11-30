# 12 V in, 5 V / 2 A out: TPS54202 synchronous buck. The circuit is the
# netlist below; the tool draws the sheet from the netlist (schematic.core.py
# locks what it should not move).
load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")

VIN = Power("VIN")
V5 = Power("5V")
GND = Ground("GND")
SW = Net("SW", kind="switch")
FB = Net("FB", kind="analog")
BOOT = Net("BOOT")
EN = Net("EN")

U1 = part("components/TI/TPS54202DDCR")
L1 = part("components/Changjiang/FXL0630-150-M")
JST = part("components/JST/B2B-XH-A")

U1("U1", VIN=VIN, GND=GND, SW=SW, FB=FB, EN=EN, BOOT=BOOT)
L1("L1", p1=SW, p2=V5)
JST("J_IN", p1=VIN, p2=GND)
JST("J_OUT", p1=V5, p2=GND)

cap = dict(package="0805", mpn="CL21A226MAQNNNE", lcsc="C45783", manufacturer="Samsung")
Capacitor("C_IN1", "22uF", p1=VIN, p2=GND, **cap)
Capacitor("C_IN2", "22uF", p1=VIN, p2=GND, **cap)
Capacitor("C_OUT1", "22uF", p1=V5, p2=GND, **cap)
Capacitor("C_OUT2", "22uF", p1=V5, p2=GND, **cap)
Capacitor("C_BOOT", "100nF", package="0402", mpn="CL05B104KO5NNNC", lcsc="C1525", manufacturer="Samsung", p1=BOOT, p2=SW)

res = dict(package="0402", manufacturer="UniOhm")
Resistor("R_FB_TOP", "100k", mpn="0402WGF1003TCE", lcsc="C25741", p1=V5, p2=FB, **res)
Resistor("R_FB_BOT", "13.3k", mpn="0402WGF1332TCE", lcsc="C25879", p1=FB, p2=GND, **res)
# EN: TPS54202's adjustable UVLO divider (SLVSD26C section 6.3.5, Figure 6-1; R4 = 511k, R5 = 105k in the 5 V, 2 A
# reference design, Figure 7-1). EN is rated to 7 V (section 5.1), so the input is never tied to it directly: at
# VIN's top the divider holds EN near 2.1 V (EN's own pull-up currents, Ip 0.7 uA + Ih 1.55 uA through R4 || R5,
# add about 0.2 V; compile does not model a pin's current). Their tolerance lets compile solve the divider at its
# corners.
en = dict(tol_pct=1, volts_max=50, watts_max=0.0625, **res)
Resistor("R_EN1", "511k", mpn="0402WGF5113TCE", lcsc="C64042", p1=VIN, p2=EN, ratings_source="LCSC C64042 (UniOhm 0402WGF5113TCE): 511 kOhm +-1 %, 62.5 mW, 50 V (read 2026-10-31)", **en)
Resistor("R_EN2", "105k", mpn="0402WGF1053TCE", lcsc="C25742", p1=EN, p2=GND, ratings_source="LCSC C25742 (UniOhm 0402WGF1053TCE): 105 kOhm +-1 %, 62.5 mW, 50 V (read 2026-10-31)", **en)

# PCB: 2 layers, the outline derived from the placement. Input on the left edge, output on the right.
Board(fab=jlcpcb_2l_1oz)
Plane("GND", "B.Cu")
# Where each part goes: layout.core.py, next to this file.

# Currents at 12 V -> 5 V / 2 A, TI TPS54202 (SLVSD26C Table 4-1 pin roles; L1 15 uH; fsw 500 kHz; dI = 7 D / (L fsw)): VIN 1.36 A rms = sqrt(D (Iout^2 + dI^2/12)) at D = 0.463 (~90 % efficient, 0.926 A in); GND 1.53 A rms = sqrt((1 - D) (Iout^2 + dI^2/12)) at the ideal D = 5/12; SW and the 5V load 2 A, Iout.
# Every rail declares its voltage (direction §0.7). VIN is a Mean Well GST25A12 adapter (12 V, 2.08 A; the input
# draws 0.926 A at 2 A out). The 5 V tolerance is the TPS54202's feedback reference alone (its divider resistors'
# tolerance would add to it).
# The rails' transient and ripple inputs (owner, 2026-11-07, docs/rust-architecture.md §23 #17), each from the TPS54202
# datasheet's 5 V, 2 A reference design (Figure 7-1), which this board is (its EN divider and inductor are that design's).
# VIN's load is the converter's high-side switch, whose current step and its edge time the datasheet does not state:
# VIN's step_a=, step_ns= and transient_mv= are not written (rail.partial), nothing is invented.
Rail(
    "VIN",
    nominal=12, tol_pct=3,
    ripple_mv=400,
    source=(
        "nominal, tol_pct: Mean Well GST25A12-P1J, GST25A-SPEC (2026-04-03): DC voltage 12 V, voltage tolerance +-3.0 % (Note 4), rated current 2.08 A"
        + "; ripple_mv: TI TPS54202 SLVSD26C (April 2016, revised February 2026, https://www.ti.com/lit/ds/symlink/tps54202.pdf), Table 7-1 Design Parameters: input ripple voltage 400 mV"
    ),
)
Rail(
    "5V",
    nominal=5, tol_pct=2.5,
    ripple_mv=30,
    transient_mv=250,
    step_a=1.5,
    step_ns=6000,
    source=(
        "nominal, tol_pct: TI TPS54202 SLVSD26C (rev. 2026-02) section 5.5: VFB 0.581 / 0.596 / 0.611 V"
        + "; ripple_mv: TI TPS54202 SLVSD26C (April 2016, revised February 2026, https://www.ti.com/lit/ds/symlink/tps54202.pdf), Table 7-1 Design Parameters: output voltage ripple 30 mVpp"
        + "; transient_mv: TI TPS54202 SLVSD26C (April 2016, revised February 2026, https://www.ti.com/lit/ds/symlink/tps54202.pdf), Table 7-1 Design Parameters: transient response, 1.5 A load step, dVOUT = +-5 % (7.2.3.5.2: 0.05 x 5 V = 0.25 V)"
        + "; step_a: TI TPS54202 SLVSD26C (April 2016, revised February 2026, https://www.ti.com/lit/ds/symlink/tps54202.pdf), Table 7-1 Design Parameters: transient response, 1.5 A load step"
        + "; step_ns: TI TPS54202 SLVSD26C (April 2016, revised February 2026, https://www.ti.com/lit/ds/symlink/tps54202.pdf), Figures 7-10 and 7-11 Transient Response: load steps at a slew rate of 250 mA/us, so Table 7-1's 1.5 A step takes 1.5 A / 0.25 A/us = 6 us"
    ),
)
NetReq("SW", span_mm=6)
# A switch node and a bootstrap node are not derived from the parts that drive them (an inductor on a switched pin; a
# capacitor riding on SW): their peaks are written, as direction §0.7 says a switch node's is.
NetReq("SW", volts=12.36, source="the high-side switch puts VIN on SW: VIN's 12.36 V (the Rail's top); ringing above it and the body diode's drop below ground are not counted (example assumption)")
NetReq("BOOT", volts=19.36, source="SW's 12.36 V plus BOOT to SW at its 7 V absolute maximum, TI TPS54202 SLVSD26C section 5.1")
# The switch current: the regulator's SW pin to the inductor. The boot cap's branch stays thin.
Path("SW", "U1.SW", "L1.1", amps=2)
# The load current: the inductor's output, through the first output cap, to the connector.
Path("5V", "L1.2", "C_OUT1.1", "J_OUT.1", amps=2)
# The divider's top: leaves the rail inside the output cap's pad and touches 5V nowhere else.
Path("5V", "C_OUT1.1", "R_FB_TOP.1", sense=True)
# The input hot loop, checked at placement.
Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2")
Path("VIN", "J_IN.1", "C_IN2.1", "C_IN1.1", "U1.VIN", amps=1.36)  # the input current, through both input caps (their ripple)
