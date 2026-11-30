# Samsung CL21A226MAQNNNE: a 0805 ceramic capacitor on KiCad's own land, a generic passive
# (docs/rust-architecture.md §32.3.2). Its value and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="CL21A226MAQNNNE",
    prefix="C",
    device="capacitor",
    mpn="CL21A226MAQNNNE",
    manufacturer="Samsung",
    lcsc="C45783",
    value="22uF",
    symbol="@pcbc//symbols/Device_C.kicad_sym",
    footprint="@pcbc//footprints/C_0805_2012Metric.kicad_mod",
)
