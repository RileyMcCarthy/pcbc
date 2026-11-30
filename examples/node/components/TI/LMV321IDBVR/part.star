# Single rail-to-rail op-amp, SOT-23-5. Supply pins point up and down.
part = Component(name="LMV321IDBVR", prefix="U", device="ic", mpn="LMV321IDBVR", manufacturer="Texas Instruments", lcsc="C7972",
                 footprint="SOT-23-5_L3.0-W1.7-P0.95-LS2.8-BR.kicad_mod", symbol="LMV321IDBVR.kicad_sym", body_mm=(3.0, 1.7),
    pin_roles={"V+": "power_in", "GND": "power_in", "+": "input", "-": "input", "OUT": "driver"},
    pin_roles_source="TI LMV321 SLOS263Y (revised August 2023), Table 5-2 Pin Functions: LMV321: 1IN+ I, 1IN- I, GND 'Negative supply', OUT O, VCC+ 'Positive supply'; I = input, O = output",
)
