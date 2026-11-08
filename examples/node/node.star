# Sensor node: USB-C in, 3.3 V LDO, ESP32-C3, BME280 on I2C, a thermistor
# buffered by an op-amp into an ADC pin, and a MOSFET switching a load.
# 33 parts - the hardest sheet so far. The AI writes the netlist; the tool
# draws the sheet (schematic.core.py locks what it should not move).
load("@pcbc//fab/jlcpcb.star", "jlcpcb_4l_1oz")
load("@pcbc//std/usb.star", "usb2_hs")

VBUS, V33, GND = Power("VBUS"), Power("3V3"), Ground("GND")
USB_DP, USB_DN, CC1, CC2 = Net("USB_DP"), Net("USB_DN"), Net("CC1"), Net("CC2")
EN, BOOT, LED, LED_A = Net("EN"), Net("BOOT"), Net("LED"), Net("LED_A")
SDA, SCL = Net("SDA"), Net("SCL")
T_DIV, T_OUT = Net("T_DIV", kind="analog"), Net("T_OUT", kind="analog")
GATE, DRV, LOAD = Net("GATE"), Net("DRV"), Net("LOAD")

USBC = part("components/HRO/TYPE-C-31-M-12")
ESD = part("components/UMW/USBLC6-2SC6")
LDO = part("components/DIODES/AP2112K-3.3TRG1")
MCU = part("components/Espressif/ESP32-C3-MINI-1-N4")
SW = part("components/Omron/B3U-1000P")
BME = part("components/Bosch/BME280")
OPA = part("components/TI/LMV321IDBVR")
FET = part("components/AOS/AO3400A")
JST = part("components/JST/B2B-XH-A")

USBC("J1", GND=GND, VBUS=VBUS, CC1=CC1, CC2=CC2, DP1=USB_DP, DP2=USB_DP, DN1=USB_DN, DN2=USB_DN, EH=GND)
ESD("U3", GND=GND, VBUS=VBUS, **{"I/O1": USB_DP, "I/O2": USB_DN})
LDO("U2", VIN=VBUS, GND=GND, EN=VBUS, VOUT=V33)
MCU("U1", GND=GND, EN=EN, IO9=BOOT, IO10=LED, IO18=USB_DN, IO19=USB_DP, IO0=T_OUT, IO1=DRV, IO4=SDA, IO5=SCL, **{"3V3": V33})
SW("SW_RST", p1=EN, p2=GND)
SW("SW_BOOT", p1=BOOT, p2=GND)
BME("U4", VDD=V33, VDDIO=V33, GND=GND, CSB=V33, SDO=GND, SDI=SDA, SCK=SCL)
OPA("U5", **{"+": T_DIV, "-": T_OUT, "OUT": T_OUT, "V+": V33, "GND": GND})
FET("Q1", G=GATE, D=LOAD, S=GND)
JST("J_LOAD", p1=V33, p2=LOAD)

r = dict(package="0402", manufacturer="UniOhm")
Resistor("R_CC1", "5.1k", mpn="0402WGF5101TCE", lcsc="C25905", p1=CC1, p2=GND, **r)
Resistor("R_CC2", "5.1k", mpn="0402WGF5101TCE", lcsc="C25905", p1=CC2, p2=GND, **r)
Resistor("R_EN", "10k", mpn="0402WGF1002TCE", lcsc="C25744", p1=V33, p2=EN, **r)
Resistor("R_BOOT", "10k", mpn="0402WGF1002TCE", lcsc="C25744", p1=V33, p2=BOOT, **r)
Resistor("R_LED", "1k", mpn="0402WGF1001TCE", lcsc="C11702", p1=LED, p2=LED_A, **r)
Resistor("R_SDA", "4.7k", mpn="0402WGF4701TCE", lcsc="C25900", p1=V33, p2=SDA, **r)
Resistor("R_SCL", "4.7k", mpn="0402WGF4701TCE", lcsc="C25900", p1=V33, p2=SCL, **r)
Resistor("R_NTC", "10k NTC", mpn="NCP15XH103F03RC", lcsc="C13564", manufacturer="Murata", package="0402", p1=V33, p2=T_DIV)
Resistor("R_TDIV", "10k", mpn="0402WGF1002TCE", lcsc="C25744", p1=T_DIV, p2=GND, **r)
Resistor("R_G", "100R", mpn="0402WGF1000TCE", lcsc="C25076", p1=DRV, p2=GATE, **r)
Resistor("R_PD", "100k", mpn="0402WGF1003TCE", lcsc="C25741", p1=GATE, p2=GND, **r)

c = dict(package="0402", manufacturer="Samsung")
Capacitor("C_VBUS", "10uF", package="0603", mpn="CL10A106KO8NQNC", lcsc="C962136", manufacturer="Samsung", p1=VBUS, p2=GND)
Capacitor("C_VBUS_HF", "100nF", mpn="CL05B104KO5NNNC", lcsc="C1525", p1=VBUS, p2=GND, **c)
Capacitor("C_3V3", "10uF", package="0603", mpn="CL10A106KO8NQNC", lcsc="C962136", manufacturer="Samsung", p1=V33, p2=GND)
Capacitor("C_3V3_HF", "100nF", mpn="CL05B104KO5NNNC", lcsc="C1525", p1=V33, p2=GND, **c)
Capacitor("C_MCU", "10uF", package="0603", mpn="CL10A106KO8NQNC", lcsc="C962136", manufacturer="Samsung", p1=V33, p2=GND)
Capacitor("C_MCU_HF", "100nF", mpn="CL05B104KO5NNNC", lcsc="C1525", p1=V33, p2=GND, **c)
Capacitor("C_EN", "1uF", mpn="CL05A105KA5NQNC", lcsc="C52923", p1=EN, p2=GND, **c)
Capacitor("C_BME", "100nF", mpn="CL05B104KO5NNNC", lcsc="C1525", p1=V33, p2=GND, **c)
Capacitor("C_OPA", "100nF", mpn="CL05B104KO5NNNC", lcsc="C1525", p1=V33, p2=GND, **c)
part("components/KENTO/KT-0603R")("D1", A=LED_A, K=GND)  # KT-0603R, Kento red 0603, C2286: the LCSC/EasyEDA pair (§4d)

Board(fab=jlcpcb_4l_1oz)
Plane("GND", "In1.Cu")
Plane("3V3", "In2.Cu")

# No gap_mm=: the pair takes JLC's own 90 ohm row on this stack, width 0.2332 mm at gap 0.15 mm (the profile's
# published row, owner 2026-10-31).
Pair("USB_DP", "USB_DN", **usb2_hs)
# The decoupling-loop budget's inputs (owner, 2026-11-07, docs/rust-architecture.md §23 #17): each number from a
# datasheet, cited in the source= beside it. No datasheet gives the time the load's step takes (the ESP32-C3's TX
# current edge: its datasheet and Espressif's hardware design guidelines state the peak, not its rise), so step_ns= is
# not written and the budget stays not derived (rail.partial): nothing is invented.
Rail(
    "VBUS",
    nominal=5, tol_pct=5, peak=5.5,
    step_a=0.350714,
    transient_mv=1000.5,
    source=(
        "nominal, tol_pct, peak: Universal Serial Bus Specification Revision 2.0, section 7.2.2 as the USB 2.0 ECN 'USB 2.0 VBUS Max Limit' amends it: a high-powered port supplies 4.75 V to 5.50 V (usb.org USB 2.0 package usb_20_20250603, read 2026-10-31)"
        + "; step_a: the AP2112's input current steps with its output current: 3V3's step (0.350714 A, the 3V3 Rail's step_a); its ground current is a figure in Diodes AP2112 datasheet DS39724 Rev. 2-2 (https://www.diodes.com/assets/Datasheets/AP2112.pdf), not a number, and is not added"
        + "; transient_mv: how far VBUS may fall during the step before the AP2112 leaves regulation: VBUS's low, 4.75 V (this Rail's nominal and tol_pct), down to the AP2112-3.3's highest output plus its dropout, 3.3 V x 101.5 % + 400 mV = 3.7495 V (Diodes AP2112 datasheet DS39724 Rev. 2-2 (https://www.diodes.com/assets/Datasheets/AP2112.pdf), AP2112-3.3 Electrical Characteristics: VOUT max x101.5 %, Dropout Voltage max 400 mV at IOUT 600 mA, the row that bounds a 0.350714 A step)"
    ),
)
# The connector's nets are driven from off the board, so their voltages are the interface's, each from its document.
NetReq("USB_DP", "USB_DN", volts=3.6, source="Universal Serial Bus Specification Revision 2.0, Table 7-7: VOH (high, driven) and VTERM (the upstream port's pull-up voltage) at most 3.6 V")
NetReq("CC1", "CC2", volts=2.18, source="USB Type-C Cable and Connector Specification Release 2.5 (March 2026), Table 4-28: a sink's 5.1 kOhm +-20 % Rd to GND, max voltage on the pin 2.18 V")
Rail(
    "3V3",
    nominal=3.3, tol_pct=1.5,
    step_a=0.350714,
    transient_mv=238.926,
    ripple_mv=50,
    source=(
        "nominal, tol_pct: Diodes AP2112 datasheet (2017-06), AP2112-3.3 Electrical Characteristics: VOUT 3.3 V, min x98.5 %, max x101.5 % (1 mA to 30 mA)"
        + "; step_a: the largest load step on 3V3: the ESP32-C3-MINI-1's 350 mA plus the BME280's 0.714 mA (Bosch BME280 datasheet BST-BME280-DS001-24 rev. 1.24 (https://www.bosch-sensortec.com/media/boschsensortec/downloads/datasheets/bst-bme280-ds002.pdf), Table 1: IDDP, current during pressure measurement, 714 uA max), taken as arriving together; the LMV321's supply current (TI LMV321 SLOS263Y (https://www.ti.com/lit/ds/symlink/lmv321.pdf), 6.7: ICC 170 uA max) is steady, not a step. Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2 (2026-05-06, https://documentation.espressif.com/esp32-c3-mini-1_datasheet_en.pdf), Table 6-4 Current Consumption for Wi-Fi (2.4 GHz) in Active Mode: TX 802.11b 1 Mbps @20.5 dBm, peak 350 mA (TX rated at a 100 % duty cycle); the table states no current before the burst, so the whole peak is the step"
        + "; transient_mv: how far 3V3 may fall during the step before its tightest load leaves its range: the rail's low at the step, 3.3 V x 98.5 % = 3.2505 V (Diodes AP2112 datasheet DS39724 Rev. 2-2 (https://www.diodes.com/assets/Datasheets/AP2112.pdf), AP2112-3.3 Electrical Characteristics: VOUT min x98.5 %) less the load regulation's 11.5736 mV (same table: Load Regulation max 1 %/A x 3.3 V x 0.350714 A), down to the ESP32-C3-MINI-1's 3.0 V (Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2 (2026-05-06, https://documentation.espressif.com/esp32-c3-mini-1_datasheet_en.pdf), Table 6-2 Recommended Operating Conditions: VDD33 min 3.0 V; the BME280 needs 1.71 V, Bosch BME280 datasheet BST-BME280-DS001-24 rev. 1.24 (https://www.bosch-sensortec.com/media/boschsensortec/downloads/datasheets/bst-bme280-ds002.pdf) Table 1, the LMV321 2.7 V, TI LMV321 SLOS263Y (https://www.ti.com/lit/ds/symlink/lmv321.pdf) 6.3). The AP2112's own load-step droop is not subtracted: its Load Transient figure is the 1.2 V part's scope trace, with no number"
        + "; ripple_mv: Bosch BME280 datasheet BST-BME280-DS001-24 rev. 1.24 (https://www.bosch-sensortec.com/media/boschsensortec/downloads/datasheets/bst-bme280-ds002.pdf), Table 1 Electrical parameter specification: VDD supply voltage 1.71 to 3.6 V, condition ripple max. 50 mVpp"
    ),
)
Path("VBUS", "J1.VBUS", "U2.VIN", amps=1)
NetReq("LOAD", volts=3.35, source="J_LOAD puts the off-board load between 3V3 and LOAD, so with Q1 off LOAD reaches 3V3's top: 3.3 V +1.5 % (AP2112-3.3 datasheet), 3.3495 V; a resistive load (an inductive one flies back above it)")
Path("LOAD", "J_LOAD.2", "Q1.D", amps=1)
Path("USB_DP", "J1.B6", "U3.6", "U1.27")  # the pair's feed order: connector, ESD, module; a third pad off the line is a stub
Path("USB_DN", "J1.A7", "U3.4", "U1.26")
# The module's exposed pad carries its heat: a requirement only (owner, 2026-10-31). How it leaves (a through array
# to the GND plane, antipads in the 3V3 plane on In2.Cu) is layout's choice (layout.core.star, step 4); its limit
# (rise_c= or tj_max_c=) is not written yet (thermal.no_rise).
Thermal("U1.49", watts=0.35)
# The load's 1 A on the 3V3 pour (In2.Cu): the pour is the copper between the stations, and each station's joint
# to it (the LDO's tap vias, the connector's own barrel) is sized for its draw (physics-subjects PR 8).
Path("3V3", "U2.VOUT", "J_LOAD.1", amps=1)
