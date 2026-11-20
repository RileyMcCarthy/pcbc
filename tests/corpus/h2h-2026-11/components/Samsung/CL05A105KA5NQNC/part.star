# Samsung CL05A105KA5NQNC: a 0402 ceramic capacitor on KiCad's own land, a generic passive
# (docs/rust-architecture.md §32.3.2). Its value and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="CL05A105KA5NQNC",
    prefix="C",
    device="capacitor",
    mpn="CL05A105KA5NQNC",
    manufacturer="Samsung",
    lcsc="C52923",
    value="1uF",
    symbol="@pcbc//symbols/Device_C.kicad_sym",
    footprint="@pcbc//footprints/C_0402_1005Metric.kicad_mod",
)
