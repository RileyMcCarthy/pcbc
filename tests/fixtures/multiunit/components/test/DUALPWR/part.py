from pcbc import Component

# A test fixture: the TLV9062's EasyEDA land (LCSC C398355) under a hand-drawn dual op-amp symbol, its supply pins
# a unit of their own (unit C), as KiCad's library draws a TL072.
part = Component(
    name="DUALPWR",
    prefix="U",
    mpn="TLV9062IDR",
    manufacturer="TI",
    lcsc="C398355",
    footprint="SOIC-8_L5.0-W4.0-P1.27-LS6.0-BL.kicad_mod",
    symbol="DUALPWR.kicad_sym",
    body_mm=(5.00, 4.00),
)
