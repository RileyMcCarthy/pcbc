# Samsung CL05B104KO5NNNC: a 0402 ceramic capacitor on KiCad's own land, a generic passive
# (docs/rust-architecture.md §32.3.2). Its value and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="CL05B104KO5NNNC",
    prefix="C",
    device="capacitor",
    mpn="CL05B104KO5NNNC",
    manufacturer="Samsung",
    lcsc="C1525",
    value="100nF",
    symbol="@pcbc//symbols/Device_C.kicad_sym",
    footprint="@pcbc//footprints/C_0402_1005Metric.kicad_mod",
)
