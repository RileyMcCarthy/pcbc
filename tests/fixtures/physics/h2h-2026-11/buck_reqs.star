# SPEC-buck's requirements (docs/h2h-2026-11/SPEC-buck.md) as a physics file states them, once for every circuit they
# are judged on (docs/rust-architecture.md §32.11.2, §32.A.1, §32.A.2). Every statement cites its SPEC item, and a
# required value the SPEC does not give is GAP. The gate's statements are this function with gate = True: its rise,
# its hot-loop budget, the voltages SPEC-buck leaves unwritten, and TI's layout rule under the converter (§25.14.1,
# §25.16). The circuit is the sheet's; each top file records the circuit it is accepted against.
load("../../../corpus/h2h-2026-11/h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-buck "
_RISE = "temp_rise_c: owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"
_GATE_V = "the gate reads the SPEC's 'a power net at N V' as at most N V (docs/rust-architecture.md §25.14.1, §32.19 question 10), so tol_pct = 0"

def buck(gate = False):
    """SPEC-buck's requirements as written, or with gate = True as the gate states them."""

    # Item 1: two copper layers on the SPEC's fab table.
    Board(fab = h2h_2026_11)

    # Items 2-6: the nets.
    Ground("GND")
    vin = _S + "item 2 (line 40): 'a power net at 12 V'"
    v5 = _S + "item 4 (line 42): 'a power net at 5 V'"
    span = _S + "item 5 (line 43): span_mm, 'a placement budget on how far apart SW's pads may sit (pad-to-pad, straight line)'"
    fb = _S + "item 6 (line 44): 'an analog net (the feedback node)'"
    if gate:
        Rail("VIN", nominal = 12, tol_pct = 0, source = vin + "; tol_pct: " + _GATE_V)
        Rail("5V", nominal = 5, tol_pct = 0, source = v5 + "; tol_pct: " + _GATE_V)
        Net(
            "SW",
            kind = "switch",
            span_mm = 6,
            volts = 12,
            source = span + "; volts: a synchronous buck's switch node stands at its input while the high-side switch conducts (TI TPS54202 SLVSD26C Table 4-1: SW, the switch node), and the input is item 2's 12 V",
        )
        Net("FB", kind = "analog", source = fb)
        Net("BOOT", kind = "signal", volts = 19, source = "TI TPS54202 SLVSD26C §5.1 Absolute Maximum Ratings: BOOT is rated against SW, at most 7 V above it, so BOOT is at most SW's 12 V plus 7 V")
        Net("EN", kind = "signal")
    else:
        Rail("VIN", nominal = 12, tol_pct = GAP, source = vin)
        Rail("5V", nominal = 5, tol_pct = GAP, source = v5)
        Net("SW", kind = "switch", span_mm = 6, source = span)
        Net("FB", kind = "analog", source = fb)
        Net("BOOT", "EN", kind = GAP)

    # Items 7-10: the currents and the paths they take.
    def current(net, stations, amps, cite):
        if gate:
            Path(net, *stations, **dict(amps = amps, temp_rise_c = 10, source = cite + "; " + _RISE))
        else:
            Path(net, *stations, **dict(amps = amps, source = cite))

    current("SW", ["U1.SW", "L1.1"], 2, _S + "item 7 (line 46): '2 A on SW from U1.SW (pad 2) to L1.1'")
    current("5V", ["L1.2", "C_OUT1.1", "J_OUT.1"], 2, _S + "item 8 (line 48): '2 A on 5V from L1.2, through C_OUT1.1, to J_OUT.1, in that order'")
    Path("5V", "C_OUT1.1", "R_FB_TOP.1", sense = True, source = _S + "item 9 (line 50): the divider's top fed from 5V at C_OUT1.1, a feedback (sense) connection carrying no stated current")
    current("VIN", ["J_IN.1", "C_IN2.1", "C_IN1.1", "U1.VIN"], 1.36, _S + "item 10 (line 53): '1.36 A on VIN from J_IN.1, through C_IN2.1, then C_IN1.1, to U1.VIN (pad 3), in that order'")

    # Item 11: the input hot loop; the SPEC writes no budget.
    loop = _S + "item 11 (line 52): the input hot loop"
    if gate:
        Loop(
            "C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2",
            max_nh = 2.37,
            source = loop + "; max_nh: owner preference for the gate (docs/rust-architecture.md §25.20 question 11): 1.2 x buck limits-r1's 1.979 nH, the least of the h2h-2026-11 corpus (§25.8.1), rounded down; TI gives the TPS54202 no edge time, so no physics budget derives",
        )
        Under(
            "U1",
            nets = ["SW"],
            routes = ["C_IN1.1>U1.VIN>U1.GND>C_IN1.2"],
            body = [(-1.45, -0.8), (1.45, -0.8), (1.45, 0.8), (-1.45, 0.8)],
            source = "TI TPS54202 SLVSD26C §7.4.1 Layout Guidelines: switching current must not flow under the device (SW and the input hot loop, docs/rust-architecture.md §25.20 question 6); body: the package outline 2.9 x 1.6 mm, the part's body_mm=(2.9, 1.6) and its footprint SOT-23-6_L2.9-W1.6",
        )
    else:
        Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2", source = loop + "; 'writes no area budget'")
