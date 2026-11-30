# Linear Voltage Regulators (LDO). Fetched from LCSC C51118 by pcbc fetch; library quality usable (85/100).
# Pins: VIN(1) GND(2) EN(3) NC(4) VOUT(5)
part = Component(
    name="AP2112K-3.3TRG1",
    prefix="U",
    device="ic",
    mpn="AP2112K-3.3TRG1",
    manufacturer="DIODES",
    lcsc="C51118",
    footprint="SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod",
    symbol="AP2112K-3.3TRG1.kicad_sym",
    body_mm=(2.90, 1.60),
    volts_max=6.5,
    ratings_source="Diodes AP2112 datasheet (2017-06), Absolute Maximum Ratings: Power Supply Voltage 6.5 V",
    pin_roles={"VIN": "power_in", "GND": "power_in", "EN": "input", "VOUT": "power_out"},
    pin_roles_source="Diodes AP2112 datasheet DS39724 Rev. 2-2, Pin Descriptions (SOT25): 1 VIN 'Input Voltage', 2 GND, 3 EN 'Chip Enable', 5 VOUT 'Output Voltage'",
)
