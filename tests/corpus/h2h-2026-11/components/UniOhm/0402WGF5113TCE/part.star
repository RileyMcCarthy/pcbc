# UniOhm 0402WGF5113TCE: a 0402 resistor, the gate's EN divider leg (docs/rust-architecture.md §25.20), on KiCad's own land, a
# generic passive (§32.3.2). Its value, LCSC number, tolerance and ratings are the corpus's (buck_spec.star).
part = Component(
    name="0402WGF5113TCE",
    prefix="R",
    device="resistor",
    mpn="0402WGF5113TCE",
    manufacturer="UniOhm",
    lcsc="C64042",
    value="511k",
    symbol="@pcbc//symbols/Device_R.kicad_sym",
    footprint="@pcbc//footprints/R_0402_1005Metric.kicad_mod",
    tol_pct=1,
    volts_max=50,
    watts_max=0.0625,
    ratings_source="LCSC C64042 (UniOhm 0402WGF5113TCE): 511 kOhm +-1 %, 62.5 mW, 50 V (read 2026-10-31)",
)
