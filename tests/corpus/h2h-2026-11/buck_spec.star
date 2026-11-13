# SPEC-buck (docs/h2h-2026-11/SPEC-buck.md) as statements: the circuit and every requirement the board file states,
# each citing its SPEC item. `buck.star` states it as written; `buck.gate.star` adds what the gate states. A Path is
# never merged with another, so the gate's rise reaches each current Path through `rise=`.
#
# The SPEC's "power net at 12 V" states a voltage and no tolerance. pcbc's supply (Power() with its Rail()) needs a
# tolerance, so VIN and 5V are nets with their voltages (NetReq(volts=)), which is all the SPEC states.

load("h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-buck "

def buck(rise = None, hot_loop = None, en_divider = False):
    """The SPEC's circuit and requirements; `rise` = (temp_rise_c, its source) on every Path with a current;
    `hot_loop` = (max_nh, its source) on the input hot loop; `en_divider` puts EN on TI's divider (the gate's circuit)."""
    U1 = part("components/TI/TPS54202DDCR")
    L1 = part("components/Changjiang/FXL0630-150-M")
    JST = part("components/JST/B2B-XH-A")

    # Nets (SPEC "Nets"; kinds and voltages, SPEC items 2-6).
    VIN = Net("VIN")
    V5 = Net("5V")
    GND = Ground("GND")
    SW = Net("SW", kind = "switch")
    FB = Net("FB", kind = "analog")
    BOOT = Net("BOOT")
    EN = Net("EN")

    # Parts and pins (SPEC "Parts", "Pins of each part").
    U1("U1", VIN = VIN, GND = GND, SW = SW, FB = FB, EN = EN, BOOT = BOOT)
    L1("L1", p1 = SW, p2 = V5)
    JST("J_IN", p1 = VIN, p2 = GND)
    JST("J_OUT", p1 = V5, p2 = GND)
    cap = dict(package = "0805", mpn = "CL21A226MAQNNNE", lcsc = "C45783", manufacturer = "Samsung")
    Capacitor("C_IN1", "22uF", p1 = VIN, p2 = GND, **cap)
    Capacitor("C_IN2", "22uF", p1 = VIN, p2 = GND, **cap)
    Capacitor("C_OUT1", "22uF", p1 = V5, p2 = GND, **cap)
    Capacitor("C_OUT2", "22uF", p1 = V5, p2 = GND, **cap)
    Capacitor("C_BOOT", "100nF", package = "0402", mpn = "CL05B104KO5NNNC", lcsc = "C1525", manufacturer = "Samsung", p1 = BOOT, p2 = SW)
    res = dict(package = "0402", manufacturer = "UniOhm")
    Resistor("R_FB_TOP", "100k", mpn = "0402WGF1003TCE", lcsc = "C25741", p1 = V5, p2 = FB, **res)
    Resistor("R_FB_BOT", "13.3k", mpn = "0402WGF1332TCE", lcsc = "C25879", p1 = FB, p2 = GND, **res)
    if en_divider:
        # TPS54202's EN is rated to 7 V (SLVSD26C §5.1), so the input is never tied to it directly: TI's adjustable UVLO
        # divider (SLVSD26C §6.3.5, Figure 6-1; R4 = 511k, R5 = 105k in the 5 V, 2 A reference design, Figure 7-1), as
        # examples/buck has it (the owner's answer I, 2026-10-31, §11). Their tolerance lets compile solve it at its corners.
        en = dict(tol_pct = 1, volts_max = 50, watts_max = 0.0625, **res)
        Resistor("R_EN", "511k", mpn = "0402WGF5113TCE", lcsc = "C64042", p1 = VIN, p2 = EN, ratings_source = "LCSC C64042 (UniOhm 0402WGF5113TCE): 511 kOhm +-1 %, 62.5 mW, 50 V (read 2026-10-31)", **en)
        Resistor("R_EN_BOT", "105k", mpn = "0402WGF1053TCE", lcsc = "C25742", p1 = EN, p2 = GND, ratings_source = "LCSC C25742 (UniOhm 0402WGF1053TCE): 105 kOhm +-1 %, 62.5 mW, 50 V (read 2026-10-31)", **en)
    else:
        Resistor("R_EN", "100k", mpn = "0402WGF1003TCE", lcsc = "C25741", p1 = VIN, p2 = EN, **res)

    # Item 1: two copper layers on the SPEC's fab table.
    Board(fab = h2h_2026_11)

    # Items 2-6: net voltages and kinds.
    NetReq("VIN", volts = 12, source = _S + "item 2 (line 40): 'a power net at 12 V'")
    NetReq("5V", volts = 5, source = _S + "item 4 (line 42): 'a power net at 5 V'")
    NetReq("SW", span_mm = 6, source = _S + "item 5 (line 43): 'a 6 mm length budget ... a placement budget on how far apart SW's pads may sit (pad-to-pad, straight line)'")

    # Items 7-10: the currents and the paths they take.
    def current(net, stations, amps, cite):
        if rise == None:
            Path(net, *stations, **dict(amps = amps, source = cite))
        else:
            Path(net, *stations, **dict(amps = amps, temp_rise_c = rise[0], source = cite + "; temp_rise_c: " + rise[1]))

    current("SW", ["U1.SW", "L1.1"], 2, _S + "item 7 (line 46): '2 A on SW from U1.SW (pad 2) to L1.1'")
    current("5V", ["L1.2", "C_OUT1.1", "J_OUT.1"], 2, _S + "item 8 (line 48): '2 A on 5V from L1.2, through C_OUT1.1, to J_OUT.1, in that order'")
    Path("5V", "C_OUT1.1", "R_FB_TOP.1", sense = True, source = _S + "item 9 (line 50): the divider's top fed from 5V at C_OUT1.1, a feedback (sense) connection carrying no stated current")
    current("VIN", ["J_IN.1", "C_IN2.1", "C_IN1.1", "U1.VIN"], 1.36, _S + "item 10 (line 53): '1.36 A on VIN from J_IN.1, through C_IN2.1, then C_IN1.1, to U1.VIN (pad 3), in that order'")

    # Item 11: the input hot loop; the SPEC writes no budget.
    loop = _S + "item 11 (line 52): the input hot loop; 'writes no area budget'"
    if hot_loop == None:
        Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2", source = loop)
    else:
        Loop("C_IN1.1", "U1.VIN", "U1.GND", "C_IN1.2", max_nh = hot_loop[0], source = loop + "; max_nh: " + hot_loop[1])
