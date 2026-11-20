# UniOhm 0402WGF1002TCE: a 0402 resistor on KiCad's own land, a generic passive (docs/rust-architecture.md §32.3.2). Its value
# and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="0402WGF1002TCE",
    prefix="R",
    device="resistor",
    mpn="0402WGF1002TCE",
    manufacturer="UniOhm",
    lcsc="C25744",
    value="10k",
    symbol="@pcbc//symbols/Device_R.kicad_sym",
    footprint="@pcbc//footprints/R_0402_1005Metric.kicad_mod",
)
