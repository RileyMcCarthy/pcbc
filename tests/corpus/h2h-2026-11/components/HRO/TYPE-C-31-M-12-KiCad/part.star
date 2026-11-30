# The gate's J1 land (docs/rust-architecture.md §25.20 question 8, the default): HRO TYPE-C-31-M-12 on KiCad 10's own
# library footprint Connector_USB:USB_C_Receptacle_HRO_TYPE-C-31-M-12 (0.20 mm between the GND and VBUS contacts,
# where the supplied land leaves 0.10 mm) and KiCad 10's own symbol Connector:USB_C_Receptacle_USB2.0_16P, both copied
# unchanged from /Applications/KiCad/KiCad.app/Contents/SharedSupport (KiCad 10.0.6; the KiCad libraries are
# CC-BY-SA 4.0 with KiCad's library exception). The owner may override the choice.
# No lcsc=: JLC's registered footprint for C165948 is the land the h2h supplied, whose pads are not this land's, so no
# CPL rotation can be registered for it (part.registration) and JLC does not place J1 (§25.20 question 8).
part = Component(
    name="TYPE-C-31-M-12",
    prefix="J",
    device="connector",
    mpn="TYPE-C-31-M-12",
    manufacturer="HRO",
    footprint="USB_C_Receptacle_HRO_TYPE-C-31-M-12.kicad_mod",
    symbol="USB_C_Receptacle_USB2.0_16P.kicad_sym",
    optional_pins=("SBU1", "SBU2"),
)
