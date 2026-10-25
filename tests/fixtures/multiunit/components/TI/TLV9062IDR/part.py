from pcbc import Component

# Operational Amplifier. Fetched from LCSC C398355 by pcbc fetch; library quality bad (22/100).
# Pins: OUTA(1) INA-(2) INA+(3) VEE/GND(4) INB+(5) INB-(6) OUTB(7) VCC(8)
part = Component(
    name="TLV9062IDR",
    prefix="U",
    mpn="TLV9062IDR",
    manufacturer="TI",
    lcsc="C398355",
    footprint="SOIC-8_L5.0-W4.0-P1.27-LS6.0-BL.kicad_mod",
    symbol="TLV9062IDR.kicad_sym",
    body_mm=(5.00, 4.00),
)
