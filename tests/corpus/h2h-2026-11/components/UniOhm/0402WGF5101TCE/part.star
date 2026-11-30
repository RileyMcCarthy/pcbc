# UniOhm 0402WGF5101TCE: a 0402 resistor on KiCad's own land, a generic passive (docs/rust-architecture.md §32.3.2). Its value
# and LCSC number are the h2h corpus's (buck_spec.star, c3_usb_spec.star).
part = Component(
    name="0402WGF5101TCE",
    prefix="R",
    device="resistor",
    mpn="0402WGF5101TCE",
    manufacturer="UniOhm",
    lcsc="C25905",
    value="5.1k",
    symbol="@pcbc//symbols/Device_R.kicad_sym",
    footprint="@pcbc//footprints/R_0402_1005Metric.kicad_mod",
)
