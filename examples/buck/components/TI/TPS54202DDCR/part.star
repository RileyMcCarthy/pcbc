# 2 A, 28 V synchronous buck, 500 kHz. Names come from the .kicad_sym.
part = Component(
    name="TPS54202DDCR",
    prefix="U",
    device="ic",
    mpn="TPS54202DDCR",
    manufacturer="Texas Instruments",
    lcsc="C191884",
    footprint="SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod",
    symbol="TPS54202DDCR.kicad_sym",
    body_mm=(2.9, 1.6),
    pin_volts_max={"VIN": 30, "EN": 7, "FB": 7, "SW": 30},
    ratings_source="TI TPS54202 SLVSD26C (rev. 2026-02) section 5.1 Absolute Maximum Ratings (BOOT is rated against SW, 7 V, not against ground)",
    pin_roles={"VIN": "power_in", "GND": "power_in", "EN": "input", "FB": "input", "SW": "driver", "BOOT": "driver"},
    pin_roles_source="TI TPS54202 SLVSD26C (rev. 2026-02) Table 4-1 Pin Functions: BOOT O, EN I, FB I, GND -, SW O, VIN - ('Input voltage supply pin'); O = Output, I = Input",
)
