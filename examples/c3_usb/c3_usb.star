"""USB-C 5 V → AP2112 3.3 V → ESP32-C3-MINI-1-N4.

Pin kwargs are the names on each part's .kicad_sym (3V3, I/O1, …).
"""
load("@pcbc//fab/jlcpcb.star", "jlcpcb_2l_1oz")
load("@pcbc//std/usb.star", "usb2_hs")

# no Led(): D1 is the LCSC/EasyEDA pair, loaded like every part whose orientation matters

USBC = part("components/HRO/TYPE-C-31-M-12")
LDO = part("components/DIODES/AP2112K-3.3TRG1")
ESP32 = part("components/Espressif/ESP32-C3-MINI-1-N4")
ESD = part("components/UMW/USBLC6-2SC6")
Button = part("components/Omron/B3U-1000P")

VBUS = Power("VBUS")
V3V3 = Power("3V3")
GND = Ground("GND")
USB_DP = Net("USB_DP")
USB_DN = Net("USB_DN")
EN = Net("EN")
BOOT = Net("BOOT")
LED = Net("LED")
CC1 = Net("CC1")
CC2 = Net("CC2")
LED_A = Net("LED_A")

USBC(
    "J1",
    VBUS=VBUS,
    GND=GND,
    EH=GND,
    CC1=CC1,
    CC2=CC2,
    DP1=USB_DP,
    DP2=USB_DP,
    DN1=USB_DN,
    DN2=USB_DN,
)
ESD("U3", **{"I/O1": USB_DP, "I/O2": USB_DN, "GND": GND, "VBUS": VBUS})

Resistor(
    "R_CC1",
    "5.1k",
    package="0402",
    mpn="0402WGF5101TCE",
    lcsc="C25905",
    manufacturer="UniOhm",
    p1=CC1,
    p2=GND,
)
Resistor(
    "R_CC2",
    "5.1k",
    package="0402",
    mpn="0402WGF5101TCE",
    lcsc="C25905",
    manufacturer="UniOhm",
    p1=CC2,
    p2=GND,
)
Capacitor(
    "C_VBUS",
    "10uF",
    package="0603",
    mpn="CL10A106KO8NQNC",
    lcsc="C962136",
    manufacturer="Samsung",
    p1=VBUS,
    p2=GND,
)
Capacitor(
    "C_VBUS_HF",
    "100nF",
    package="0402",
    mpn="CL05B104KO5NNNC",
    lcsc="C1525",
    manufacturer="Samsung",
    p1=VBUS,
    p2=GND,
)

LDO("U2", VIN=VBUS, VOUT=V3V3, GND=GND, EN=VBUS)
Capacitor(
    "C_3V3",
    "10uF",
    package="0603",
    mpn="CL10A106KP8NNNC",
    lcsc="C19702",
    manufacturer="Samsung",
    p1=V3V3,
    p2=GND,
)
Capacitor(
    "C_3V3_HF",
    "100nF",
    package="0402",
    mpn="CL05B104KO5NNNC",
    lcsc="C1525",
    manufacturer="Samsung",
    p1=V3V3,
    p2=GND,
)

Resistor(
    "R_EN",
    "10k",
    package="0402",
    mpn="0402WGF1002TCE",
    lcsc="C25744",
    manufacturer="UniOhm",
    p1=V3V3,
    p2=EN,
)
Capacitor(
    "C_EN",
    "1uF",
    package="0402",
    mpn="CL05A105KA5NQNC",
    lcsc="C52923",
    manufacturer="Samsung",
    p1=EN,
    p2=GND,
)
Button("SW_RST", p1=EN, p2=GND)

Resistor(
    "R_BOOT",
    "10k",
    package="0402",
    mpn="0402WGF1002TCE",
    lcsc="C25744",
    manufacturer="UniOhm",
    p1=V3V3,
    p2=BOOT,
)
Button("SW_BOOT", p1=BOOT, p2=GND)

ESP32(
    "U1",
    **{
        "3V3": V3V3,
        "GND": GND,
        "EN": EN,
        "IO9": BOOT,
        "IO10": LED,
        "IO18": USB_DN,
        "IO19": USB_DP,
    },
)
Capacitor(
    "C_MCU",
    "10uF",
    package="0603",
    mpn="CL10A106KP8NNNC",
    lcsc="C19702",
    manufacturer="Samsung",
    p1=V3V3,
    p2=GND,
)
Capacitor(
    "C_MCU_HF",
    "100nF",
    package="0402",
    mpn="CL05B104KO5NNNC",
    lcsc="C1525",
    manufacturer="Samsung",
    p1=V3V3,
    p2=GND,
)

Resistor(
    "R_LED",
    "1k",
    package="0402",
    mpn="0402WGF1001TCE",
    lcsc="C11702",
    manufacturer="UniOhm",
    p1=LED,
    p2=LED_A,
)
# D1 is KT-0603R, Kento red 0603, LCSC C2286 (C72043 is an Everlight 19-217/GHC: docs/spice-stage.md
# survey 4). Its orientation matters, so it is the LCSC/EasyEDA symbol and footprint pair
# `pcbc fetch C2286` writes (docs/direction.md §4d): A on pad 1, K on pad 2, the reverse of
# KiCad's LED_0603, which the board names by pin, not by pad.
D_RED = part("components/KENTO/KT-0603R")
D_RED(
    "D1",
    A=LED_A,
    K=GND,
)

Board(fab=jlcpcb_2l_1oz)
Plane("GND", "B.Cu")

# The pair's physics, spliced from the library with its citation: 90 ohm +-15 %. No gap_mm= is written and JLC
# publishes no 2-layer differential row, so the pair needs one (pair.no_gap: width and gap are two unknowns of one
# impedance).
Pair("USB_DP", "USB_DN", **usb2_hs)
# The decoupling-loop budget's inputs (owner, 2026-11-07, docs/rust-architecture.md §23 #17): each number from a
# datasheet, cited in the source= beside it. No datasheet gives the time the load's step takes (the ESP32-C3's TX
# current edge: its datasheet and Espressif's hardware design guidelines state the peak, not its rise), so step_ns= is
# not written and the budget stays not derived (rail.partial): nothing is invented.
Rail(
    "VBUS",
    nominal=5, tol_pct=5, peak=5.5,
    step_a=0.35,
    transient_mv=1000.5,
    source=(
        "nominal, tol_pct, peak: Universal Serial Bus Specification Revision 2.0, section 7.2.2 as the USB 2.0 ECN 'USB 2.0 VBUS Max Limit' amends it: a high-powered port supplies 4.75 V to 5.50 V (usb.org USB 2.0 package usb_20_20250603, read 2026-10-31)"
        + "; step_a: the AP2112's input current steps with its output current: 3V3's step (0.35 A, the 3V3 Rail's step_a); its ground current is a figure in Diodes AP2112 datasheet DS39724 Rev. 2-2 (https://www.diodes.com/assets/Datasheets/AP2112.pdf), not a number, and is not added"
        + "; transient_mv: how far VBUS may fall during the step before the AP2112 leaves regulation: VBUS's low, 4.75 V (this Rail's nominal and tol_pct), down to the AP2112-3.3's highest output plus its dropout, 3.3 V x 101.5 % + 400 mV = 3.7495 V (Diodes AP2112 datasheet DS39724 Rev. 2-2 (https://www.diodes.com/assets/Datasheets/AP2112.pdf), AP2112-3.3 Electrical Characteristics: VOUT max x101.5 %, Dropout Voltage max 400 mV at IOUT 600 mA, the row that bounds a 0.35 A step)"
    ),
)
# The connector's nets are driven from off the board, so their voltages are the interface's, each from its document.
NetReq("USB_DP", "USB_DN", volts=3.6, source="Universal Serial Bus Specification Revision 2.0, Table 7-7: VOH (high, driven) and VTERM (the upstream port's pull-up voltage) at most 3.6 V")
NetReq("CC1", "CC2", volts=2.18, source="USB Type-C Cable and Connector Specification Release 2.5 (March 2026), Table 4-28: a sink's 5.1 kOhm +-20 % Rd to GND, max voltage on the pin 2.18 V")
Rail(
    "3V3",
    nominal=3.3, tol_pct=1.5,
    step_a=0.35,
    transient_mv=238.95,
    source=(
        "nominal, tol_pct: Diodes AP2112 datasheet (2017-06), AP2112-3.3 Electrical Characteristics: VOUT 3.3 V, min x98.5 %, max x101.5 % (1 mA to 30 mA)"
        + "; step_a: the largest load step on 3V3: the ESP32-C3-MINI-1's 350 mA, the rail's one load. Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2 (2026-05-06, https://documentation.espressif.com/esp32-c3-mini-1_datasheet_en.pdf), Table 6-4 Current Consumption for Wi-Fi (2.4 GHz) in Active Mode: TX 802.11b 1 Mbps @20.5 dBm, peak 350 mA (TX rated at a 100 % duty cycle); the table states no current before the burst, so the whole peak is the step"
        + "; transient_mv: how far 3V3 may fall during the step before its tightest load leaves its range: the rail's low at the step, 3.3 V x 98.5 % = 3.2505 V (Diodes AP2112 datasheet DS39724 Rev. 2-2 (https://www.diodes.com/assets/Datasheets/AP2112.pdf), AP2112-3.3 Electrical Characteristics: VOUT min x98.5 %) less the load regulation's 11.55 mV (same table: Load Regulation max 1 %/A x 3.3 V x 0.35 A), down to the ESP32-C3-MINI-1's 3.0 V (Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2 (2026-05-06, https://documentation.espressif.com/esp32-c3-mini-1_datasheet_en.pdf), Table 6-2 Recommended Operating Conditions: VDD33 min 3.0 V). The AP2112's own load-step droop is not subtracted: its Load Transient figure is the 1.2 V part's scope trace, with no number"
    ),
)
Path("VBUS", "J1.VBUS", "U2.VIN", amps=0.5)
Path("3V3", "U2.VOUT", "U1.3V3", amps=0.5)
# The pair's feed order: connector, ESD, module. Three pads on a high-speed net need the order
# said, else the third is a stub (`pcbc pcb` asks for these lines).
Path("USB_DP", "J1.A6", "U3.1", "U1.27")
Path("USB_DN", "J1.A7", "U3.3", "U1.26")
# The module's exposed pad carries its heat: a requirement only (owner, 2026-10-31). How the heat leaves (a via array
# to the GND pour) is layout's choice; its limit (rise_c= or tj_max_c=) is not written yet (thermal.no_rise).
Thermal("U1.49", watts=0.35)
