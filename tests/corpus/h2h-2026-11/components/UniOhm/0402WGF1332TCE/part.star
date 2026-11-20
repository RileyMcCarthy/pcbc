# UniOhm 0402WGF1332TCE: a 0402 resistor on KiCad's own land, a generic passive (docs/rust-architecture.md §32.3.2). Its value
# and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="0402WGF1332TCE",
    prefix="R",
    device="resistor",
    mpn="0402WGF1332TCE",
    manufacturer="UniOhm",
    lcsc="C25879",
    value="13.3k",
    symbol="@pcbc//symbols/Device_R.kicad_sym",
    footprint="@pcbc//footprints/R_0402_1005Metric.kicad_mod",
)
