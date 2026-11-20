# SPEC-c3_usb's requirements (docs/h2h-2026-11/SPEC-c3_usb.md) as a physics file states them, once for every circuit
# they are judged on (docs/rust-architecture.md §32.11.2, §32.A.3, §32.A.4). Every statement cites its SPEC item, and a
# required value the SPEC does not give is GAP. The gate's statements are this function with gate = True: its rise,
# the pair's tolerance and budgets, the ESD stations by pin, the module's antenna keep-out and the voltages SPEC-c3_usb
# leaves unwritten (§25.14.1, §25.16). J1.A6, J1.A7 and J1.VBUS name pins of both J1 symbols, so the statements hold on
# either land. The circuit is the sheet's; each top file records the circuit it is accepted against.
load("../../../corpus/h2h-2026-11/h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-c3_usb "
_RISE = "temp_rise_c: owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"
_GATE_V = "the gate reads the SPEC's 'a power net at N V' as at most N V (docs/rust-architecture.md §25.14.1, §32.19 question 10), so tol_pct = 0"

def c3_usb(gate = False):
    """SPEC-c3_usb's requirements as written, or with gate = True as the gate states them."""

    # Item 1: two copper layers on the SPEC's fab table.
    Board(fab = h2h_2026_11)

    # Items 4-7: the nets.
    Ground("GND")
    vbus = _S + "item 4 (line 206): 'a power net at 5 V'"
    v33 = _S + "item 5 (line 207): 'a power net at 3.3 V'"
    digital = _S + "item 7 (line 211): 'digital nets'"
    pair = _S + "item 2 (line 205): the members of 'a differential pair'"
    if gate:
        Rail("VBUS", nominal = 5, tol_pct = 0, source = vbus + "; tol_pct: " + _GATE_V)
        Rail("3V3", nominal = 3.3, tol_pct = 0, source = v33 + "; tol_pct: " + _GATE_V)
        Net("EN", kind = "signal", source = digital)
        Net("BOOT", "LED", "LED_A", kind = "signal", volts = 3.3, source = digital + "; volts: U1's GPIOs IO9 and IO10 are supplied from its 3V3 (item 5, line 207: 'a power net at 3.3 V'), and a push-pull output stays within its supply; R_BOOT pulls BOOT to 3V3, and LED_A is LED through R_LED")
        Net("CC1", "CC2", kind = "signal", volts = 5, source = digital + "; volts: owner preference for the gate (docs/rust-architecture.md §25.20 question 26): a USB source pulls CC up from its own supply, taken as VBUS's 5 V (item 4); any value up to 15 V gives the same spacings")
        Net("USB_DP", "USB_DN", kind = "signal", volts = 3.6, source = pair + "; volts: Universal Serial Bus Specification Revision 2.0 (2000), Table 7-7: a driven high level (VOH) of at most 3.6 V")
    else:
        Rail("VBUS", nominal = 5, tol_pct = GAP, source = vbus)
        Rail("3V3", nominal = 3.3, tol_pct = GAP, source = v33)
        Net("EN", "BOOT", "LED", "LED_A", "CC1", "CC2", kind = "signal", source = digital)
        Net("USB_DP", "USB_DN", kind = "signal", source = pair)

    # Items 2-3: the USB pair and its feed order (connector, ESD, module).
    if gate:
        Pair(
            "USB_DP", "USB_DN",
            z_diff_ohm = 90,
            z_tol_pct = 15,
            uncoupled_mm = 2,
            skew_ps = 3.577,
            source = _S + "item 2 (line 205): z_diff_ohm, 'a differential pair, kind USB 2.0 high speed, 90 ohm differential impedance'" +
                     "; z_tol_pct: Universal Serial Bus Specification Revision 2.0 (2000), chapter 7: 90 ohm +-15 % differential" +
                     "; uncoupled_mm: the gate's owner preference (docs/rust-architecture.md §25.20 question 10): the Python tree's usb_hs preset, 2 mm, which cites TI's USB layout notes (usb_layout_basics); the owner confirms the citation" +
                     "; skew_ps: the same preset's 0.5 mm length match (TI usb_layout_basics, the owner confirms) as a time on this stack: no line here is slower than its Dk 4.6 dielectric (h2h_2026_11), so 0.5 mm takes at most 0.5 x sqrt(4.6) / 0.299792458 = 3.577 ps",
        )
        # The USBLC6's pads 1 and 6 are one pin (I/O1) and 3 and 4 another (I/O2), meant for flow-through: the station is the pin.
        Path("USB_DP", "J1.A6", "U3.I/O1", "U1.27", source = _S + "item 3 (line 214): 'USB_DP runs J1.A6 -> U3.1 -> U1.27'; U3.1 is pin I/O1")
        Path("USB_DN", "J1.A7", "U3.I/O2", "U1.26", source = _S + "item 3 (line 215): 'USB_DN runs J1.A7 -> U3.3 -> U1.26'; U3.3 is pin I/O2")
    else:
        Pair("USB_DP", "USB_DN", z_diff_ohm = 90, source = _S + "item 2 (line 205): 'a differential pair, kind USB 2.0 high speed, 90 ohm differential impedance'")
        Path("USB_DP", "J1.A6", "U3.1", "U1.27", source = _S + "item 3 (line 214): 'USB_DP runs J1.A6 -> U3.1 -> U1.27'")
        Path("USB_DN", "J1.A7", "U3.3", "U1.26", source = _S + "item 3 (line 215): 'USB_DN runs J1.A7 -> U3.3 -> U1.26'")

    # Items 8-9: the currents and the paths they take.
    def current(net, stations, amps, cite):
        if gate:
            Path(net, *stations, **dict(amps = amps, temp_rise_c = 10, source = cite + "; " + _RISE))
        else:
            Path(net, *stations, **dict(amps = amps, source = cite))

    current("VBUS", ["J1.VBUS", "U2.VIN"], 0.5, _S + "item 8 (line 209): '0.5 A on VBUS from J1.VBUS ... to U2.VIN'")
    current("3V3", ["U2.VOUT", "U1.3V3"], 0.5, _S + "item 9 (line 210): '0.5 A on 3V3 from U2.VOUT to U1.3V3 (U1 pad 3)'")

    # Item 10: the module's exposed pad; no limit written.
    Thermal("U1.49", watts = 0.35, source = _S + "item 10 (line 218): 'U1 dissipates 0.35 W through pad U1.49'")

    if gate:
        # The antenna area is the 5.4 mm of the module's 16.6 mm body past its 11.2 mm land: in the footprint's frame the
        # body runs y = -11 to 5.6 and the antenna area y = -11 to -5.6 (the footprint's silk line), x = -6.6 to 6.6.
        Under(
            "U1",
            region = [(-6.6, -11), (6.6, -11), (6.6, -5.6), (-6.6, -5.6)],
            source = "Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2: Figure 11-1 'Antenna Area' (the 5.4 mm of the 16.6 mm body past the 11.2 mm land) and Figure 3-1 Note A (the antenna area is the module's own keepout zone): no copper of any net under it on any layer",
        )
