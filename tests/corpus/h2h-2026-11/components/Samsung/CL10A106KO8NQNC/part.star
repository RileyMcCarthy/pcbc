# Samsung CL10A106KO8NQNC: a 0603 ceramic capacitor on KiCad's own land, a generic passive
# (docs/rust-architecture.md §32.3.2). Its value and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="CL10A106KO8NQNC",
    prefix="C",
    device="capacitor",
    mpn="CL10A106KO8NQNC",
    manufacturer="Samsung",
    lcsc="C962136",
    value="10uF",
    symbol="@pcbc//symbols/Device_C.kicad_sym",
    footprint="@pcbc//footprints/C_0603_1608Metric.kicad_mod",
)
