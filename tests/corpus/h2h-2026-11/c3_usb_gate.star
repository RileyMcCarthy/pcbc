# What the gate states on c3_usb beyond SPEC-c3_usb (docs/rust-architecture.md §25.14.1, §25.16): the rise, the pair's
# tolerance and budgets, the ESD stations by pin (GATE), the J1 land of §25.20 question 8 (gate_j1), and the module's
# antenna keep-out (antenna), and the voltages SPEC-c3_usb leaves unwritten (volts).
#
#   load("c3_usb_gate.star", "GATE", "gate_j1", "antenna", "volts")

def gate_j1(VBUS, GND, CC1, CC2, USB_DP, USB_DN):
    """J1 on KiCad's own HRO TYPE-C-31-M-12 land (components/HRO/TYPE-C-31-M-12-KiCad)."""
    USBC = part("components/HRO/TYPE-C-31-M-12-KiCad")
    USBC("J1", **{"VBUS": VBUS, "GND": GND, "SHIELD": GND, "CC1": CC1, "CC2": CC2, "D+": USB_DP, "D-": USB_DN})

def volts():
    """The voltages of the nets compile cannot derive (docs/rust-architecture.md §25.20 question 26): those a connector
    brings from off the board, and those U1's untyped GPIOs drive. Every one is at most 15 V, where IPC-2221C Table 6-1
    asks the same spacing of any voltage (B2 0.1 mm, A7 0.13 mm), so none of them moves a clearance."""
    NetReq("USB_DP", "USB_DN", volts = 3.6, source = "Universal Serial Bus Specification Revision 2.0 (2000), Table 7-7: a driven high level (VOH) of at most 3.6 V")
    NetReq("CC1", "CC2", volts = 5, source = "owner preference for the gate (docs/rust-architecture.md §25.20 question 26): a USB source pulls CC up from its own supply, taken as VBUS's 5 V (SPEC-c3_usb item 4); any value up to 15 V gives the same spacings")
    NetReq("BOOT", "LED", "LED_A", volts = 3.3, source = "U1's GPIOs IO9 and IO10 are supplied from its 3V3 (SPEC-c3_usb item 5, line 207: 'a power net at 3.3 V'), and a push-pull output stays within its supply; R_BOOT pulls BOOT to 3V3, and LED_A is LED through R_LED")

def antenna():
    """The module's antenna keep-out (docs/rust-architecture.md §25.12: a datasheet layout rule, so a requirement)."""
    # The antenna area is the 5.4 mm of the module's 16.6 mm body past its 11.2 mm land: in the footprint's frame the
    # body runs y = -11 to 5.6 and the antenna area y = -11 to -5.6 (the footprint's silk line), x = -6.6 to 6.6.
    Under(
        "U1",
        region = [(-6.6, -11), (6.6, -11), (6.6, -5.6), (-6.6, -5.6)],
        source = "Espressif ESP32-C3-MINI-1 & MINI-1U Datasheet v2.2: Figure 11-1 'Antenna Area' (the 5.4 mm of the 16.6 mm body past the 11.2 mm land) and Figure 3-1 Note A (the antenna area is the module's own keepout zone): no copper of any net under it on any layer",
    )

GATE = dict(
    rise = (10, "owner preference for the gate (docs/rust-architecture.md §25.20 question 4): a 10 °C rise over ambient"),
    # The USBLC6's pads 1 and 6 are one pin (I/O1) and 3 and 4 another (I/O2), meant for flow-through: the station is
    # the pin (docs/rust-architecture.md §25.6).
    esd = ("U3.I/O1", "U3.I/O2"),
    pair = dict(
        z_tol_pct = 15,
        uncoupled_mm = 2,
        skew_ps = 3.577,
        source = "z_tol_pct: Universal Serial Bus Specification Revision 2.0 (2000), chapter 7: 90 ohm +-15 % differential" +
                 "; uncoupled_mm: the gate's owner preference (docs/rust-architecture.md §25.20 question 10): the Python tree's usb_hs preset, 2 mm, which cites TI's USB layout notes (usb_layout_basics); the owner confirms the citation" +
                 "; skew_ps: the same preset's 0.5 mm length match (TI usb_layout_basics, the owner confirms) as a time on this stack: no line here is slower than its Dk 4.6 dielectric (h2h_2026_11), so 0.5 mm takes at most 0.5 x sqrt(4.6) / 0.299792458 = 3.577 ps",
    ),
)
