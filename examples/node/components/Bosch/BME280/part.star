# Temperature / humidity / pressure, I2C. GND is on pads 1 and 7 (one name).
part = Component(name="BME280", prefix="U", device="ic", mpn="BME280", manufacturer="Bosch", lcsc="C92489",
                 footprint="LGA-8_BME280_BL.kicad_mod", symbol="BME280.kicad_sym", body_mm=(2.5, 2.5),
    pin_roles={"VDD": "power_in", "VDDIO": "power_in", "GND": "power_in", "CSB": "input", "SCK": "input"},
    pin_roles_source="Bosch BME280 datasheet BST-BME280-DS001-24 (rev. 1.24, February 2024), Table 35 Pin description: GND Supply, CSB In, SCK In, VDDIO Supply 'Digital / Interface supply', VDD Supply 'Analog supply'",
)
