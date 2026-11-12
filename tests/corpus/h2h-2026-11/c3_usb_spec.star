# SPEC-c3_usb (docs/h2h-2026-11/SPEC-c3_usb.md) as statements: the circuit and every requirement the board file states,
# each citing its SPEC item. `c3_usb.star` states it as written; `c3_usb.gate.star` adds what the gate states. A Path is
# never merged with another, so the gate's rise and its ESD stations reach the Paths through the function's arguments,
# and the gate's J1 land through `j1=`.
#
# The SPEC's "power net at 5 V" states a voltage and no tolerance. pcbc's supply (Power() with its Rail()) needs a
# tolerance, so VBUS and 3V3 are nets with their voltages (NetReq(volts=)), which is all the SPEC states.

load("h2h_2026_11.star", "h2h_2026_11")

_S = "SPEC-c3_usb "

def supplied_j1(VBUS, GND, CC1, CC2, USB_DP, USB_DN):
    """J1 on the land the SPEC supplies (components/HRO/TYPE-C-31-M-12)."""
    USBC = part("components/HRO/TYPE-C-31-M-12")
    USBC("J1", VBUS = VBUS, GND = GND, EH = GND, CC1 = CC1, CC2 = CC2, DP1 = USB_DP, DP2 = USB_DP, DN1 = USB_DN, DN2 = USB_DN)

def c3_usb(j1 = supplied_j1, rise = None, esd = ("U3.1", "U3.3"), pair = {}):
    """The SPEC's circuit and requirements. `j1` places J1; `rise` = (temp_rise_c, its source) on every Path with a
    current; `esd` names the ESD part's stations of the feed order (DP, DN); `pair` adds keywords to the Pair."""
    LDO = part("components/DIODES/AP2112K-3.3TRG1")
    ESP32 = part("components/Espressif/ESP32-C3-MINI-1-N4")
    ESD = part("components/UMW/USBLC6-2SC6")
    Button = part("components/Omron/B3U-1000P")
    D_RED = part("components/KENTO/KT-0603R")

    # Nets (SPEC "Nets"; kinds and voltages, items 4-7).
    VBUS = Net("VBUS")
    V3V3 = Net("3V3")
    GND = Ground("GND")
    USB_DP = Net("USB_DP")
    USB_DN = Net("USB_DN")
    EN = Net("EN")
    BOOT = Net("BOOT")
    LED = Net("LED")
    CC1 = Net("CC1")
    CC2 = Net("CC2")
    LED_A = Net("LED_A")

    # Parts and pins (SPEC "Parts", "Pins of each part").
    j1(VBUS, GND, CC1, CC2, USB_DP, USB_DN)
    ESD("U3", **{"I/O1": USB_DP, "I/O2": USB_DN, "GND": GND, "VBUS": VBUS})
    r = dict(package = "0402", manufacturer = "UniOhm")
    Resistor("R_CC1", "5.1k", mpn = "0402WGF5101TCE", lcsc = "C25905", p1 = CC1, p2 = GND, **r)
    Resistor("R_CC2", "5.1k", mpn = "0402WGF5101TCE", lcsc = "C25905", p1 = CC2, p2 = GND, **r)
    Capacitor("C_VBUS", "10uF", package = "0603", mpn = "CL10A106KO8NQNC", lcsc = "C962136", manufacturer = "Samsung", p1 = VBUS, p2 = GND)
    Capacitor("C_VBUS_HF", "100nF", package = "0402", mpn = "CL05B104KO5NNNC", lcsc = "C1525", manufacturer = "Samsung", p1 = VBUS, p2 = GND)
    LDO("U2", VIN = VBUS, VOUT = V3V3, GND = GND, EN = VBUS)
    Capacitor("C_3V3", "10uF", package = "0603", mpn = "CL10A106KP8NNNC", lcsc = "C19702", manufacturer = "Samsung", p1 = V3V3, p2 = GND)
    Capacitor("C_3V3_HF", "100nF", package = "0402", mpn = "CL05B104KO5NNNC", lcsc = "C1525", manufacturer = "Samsung", p1 = V3V3, p2 = GND)
    Resistor("R_EN", "10k", mpn = "0402WGF1002TCE", lcsc = "C25744", p1 = V3V3, p2 = EN, **r)
    Capacitor("C_EN", "1uF", package = "0402", mpn = "CL05A105KA5NQNC", lcsc = "C52923", manufacturer = "Samsung", p1 = EN, p2 = GND)
    Button("SW_RST", p1 = EN, p2 = GND)
    Resistor("R_BOOT", "10k", mpn = "0402WGF1002TCE", lcsc = "C25744", p1 = V3V3, p2 = BOOT, **r)
    Button("SW_BOOT", p1 = BOOT, p2 = GND)
    ESP32("U1", **{"3V3": V3V3, "GND": GND, "EN": EN, "IO9": BOOT, "IO10": LED, "IO18": USB_DN, "IO19": USB_DP})
    Capacitor("C_MCU", "10uF", package = "0603", mpn = "CL10A106KP8NNNC", lcsc = "C19702", manufacturer = "Samsung", p1 = V3V3, p2 = GND)
    Capacitor("C_MCU_HF", "100nF", package = "0402", mpn = "CL05B104KO5NNNC", lcsc = "C1525", manufacturer = "Samsung", p1 = V3V3, p2 = GND)
    Resistor("R_LED", "1k", mpn = "0402WGF1001TCE", lcsc = "C11702", p1 = LED, p2 = LED_A, **r)
    D_RED("D1", A = LED_A, K = GND)

    # Item 1: two copper layers on the SPEC's fab table.
    Board(fab = h2h_2026_11)

    # Item 2: the USB pair, 90 ohm differential, nothing else written.
    cite = _S + "item 2 (line 205): z_diff_ohm: 'a differential pair, kind USB 2.0 high speed, 90 ohm differential impedance'"
    extra = {k: v for k, v in pair.items() if k != "source"}
    Pair("USB_DP", "USB_DN", **dict(z_diff_ohm = 90, source = cite + ("; " + pair["source"] if "source" in pair else ""), **extra))

    # Item 3: the pair's feed order, connector, ESD, module.
    Path("USB_DP", "J1.A6", esd[0], "U1.27", source = _S + "item 3 (line 214): 'USB_DP runs J1.A6 -> U3.1 -> U1.27'")
    Path("USB_DN", "J1.A7", esd[1], "U1.26", source = _S + "item 3 (line 215): 'USB_DN runs J1.A7 -> U3.3 -> U1.26'")

    # Items 4-5: net voltages.
    NetReq("VBUS", volts = 5, source = _S + "item 4 (line 206): 'a power net at 5 V'")
    NetReq("3V3", volts = 3.3, source = _S + "item 5 (line 207): 'a power net at 3.3 V'")

    # Items 8-9: the currents and the paths they take.
    def current(net, stations, amps, cite):
        if rise == None:
            Path(net, *stations, **dict(amps = amps, source = cite))
        else:
            Path(net, *stations, **dict(amps = amps, temp_rise_c = rise[0], source = cite + "; temp_rise_c: " + rise[1]))

    current("VBUS", ["J1.VBUS", "U2.VIN"], 0.5, _S + "item 8 (line 209): '0.5 A on VBUS from J1.VBUS ... to U2.VIN'")
    current("3V3", ["U2.VOUT", "U1.3V3"], 0.5, _S + "item 9 (line 210): '0.5 A on 3V3 from U2.VOUT to U1.3V3 (U1 pad 3)'")

    # Item 10: the module's exposed pad, no limit written.
    Thermal("U1.49", watts = 0.35, source = _S + "item 10 (line 218): 'U1 dissipates 0.35 W through pad U1.49'")
