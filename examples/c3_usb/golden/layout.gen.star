# layout.gen.star - written by `pcbc place` for c3_usb: the placement. BUILD OUTPUT.
# Never edit it, and never read it as design input: it is rewritten on every run.
# To lock a decision, copy its line into layout.core.star beside the board file: any set of these lines
# pasted there places the board the same. A '# auto' line is the generator's draft.
# The lines after '# The board' are the placed board, one KiCad primitive per line: layout.kicad_pcb is
# written from them. They are build output, never locks.
# airwire 229.038 mm: an engine objective (a tie-breaker), never an enforced number. Objective: pcbc physics objective (decoupling-loop and stated budgets, closed-form inductance on the placement model, octile length bounds; airwire a tie-breaker)
Outline(at=(-7.5, 0), width=38.7, height=23.7)  # derived: left free (provisional), right free (provisional), top keepout ANTENNA, bottom edge J1
Keepout("ANTENNA", box=(0, 0, 4, 15), no=["tracks", "vias", "pads", "copperpour"], layers="all")  # core
Place("U1", left=1, top=1, rotate=90)  # core; at=(12, 7.6), rotate=90
Place("J1", edge="bottom", left=4.43, rotate=0)  # core edge; at=(8.9, 18.25), rotate=0
Place("U3", at=(15.7, 16.6), rotate=90)  # auto: draft
Place("U2", at=(1.95, 16.55), rotate=90)  # auto: draft
Place("C_3V3", at=(18.55, 14.3), rotate=270)  # auto: draft
Place("C_3V3_HF", at=(-0.9, 17.5), rotate=0)  # auto: draft
Place("C_EN", at=(18.3, 11.9), rotate=90)  # auto: draft
Place("C_MCU", at=(1.5, 19.4), rotate=0)  # auto: draft
Place("C_MCU_HF", at=(-0.9, 16.5), rotate=0)  # auto: draft
Place("C_VBUS", at=(18.95, 16.6), rotate=180)  # auto: draft
Place("C_VBUS_HF", at=(16.55, 19.15), rotate=180)  # auto: draft
Place("D1", at=(23.75, 1.5), rotate=0)  # auto: draft
Place("R_BOOT", at=(18.35, 4.1), rotate=90)  # auto: draft
Place("R_CC1", at=(2.95, 20.65), rotate=180)  # auto: draft
Place("R_CC2", at=(14.45, 19.6), rotate=270)  # auto: draft
Place("R_EN", at=(19.8, 12.9), rotate=90)  # auto: draft
Place("R_LED", at=(18.35, 8.7), rotate=90)  # auto: draft
Place("SW_BOOT", at=(21.3, 4.65), rotate=0)  # auto: draft
Place("SW_RST", at=(20.55, 9.55), rotate=90)  # auto: draft
Fiducial("FID1", at=(26.85, 4.35))  # auto
Fiducial("FID2", at=(26.85, 19.35))  # auto
Fiducial("FID3", at=(-3.15, 19.35))  # auto
SilkPoly(pts=[(21.45, 1), (21.75, 1), (21.75, 2), (21.45, 2)])  # auto: the mark of D1 pad 2
SilkCircle(at=(17.7, 18.15), diameter=0.5)  # auto: the mark of U3 pad 1
SilkCircle(at=(7.8, 14.45), diameter=0.4)  # auto: the mark of U1 pad 1
Ref("C_3V3", at=(21.35, 15.25), rotate=0)  # auto
# Ref("C_3V3_HF"): not printed (place.ref_hidden)
# Ref("C_EN"): not printed (place.ref_hidden)
Ref("C_MCU", at=(-0.55, 20.7), rotate=90)  # auto
Ref("C_MCU_HF", at=(-2.25, 12.35), rotate=90)  # auto
Ref("C_VBUS", at=(19.9, 19.95), rotate=90)  # auto
# Ref("C_VBUS_HF"): not printed (place.ref_hidden)
Ref("D1", at=(24.25, 3.35), rotate=90)  # auto
Ref("J1", at=(3.6, 22.4), rotate=90)  # auto
# Ref("R_BOOT"): not printed (place.ref_hidden)
# Ref("R_CC1"): not printed (place.ref_hidden)
Ref("R_CC2", at=(16.2, 21.2), rotate=0)  # auto
Ref("R_EN", at=(22.1, 12.9), rotate=0)  # auto
# Ref("R_LED"): not printed (place.ref_hidden)
Ref("SW_BOOT", at=(26.35, 6.85), rotate=0)  # auto
Ref("SW_RST", at=(24.85, 9.55), rotate=0)  # auto
Ref("U1", at=(18.75, 2.5), rotate=0)  # auto
# Ref("U2"): not printed (place.ref_hidden)
# Ref("U3"): not printed (place.ref_hidden)
# The board, primitive by primitive (what layout.kicad_pcb is written from):
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_VBUS_HF", value="100nF", at=(16.55, 19.15), angle=180, locked=False, uuid="09f7e16e-52a1-4e8a-868f-45b9d7e3de24", path="/61f5e35a-b05a-4bd2-872e-1935be869dcf", nets=[("1", "VBUS"), ("2", "GND")], ref_at=(16.55, 19.15), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID3", value="Fiducial_1mm_Mask2mm", at=(-3.15, 19.35), angle=0, locked=False, uuid="0f6ea5b9-c403-4a62-8dd1-1740767f6fad", path="", nets=[], ref_at=(-3.15, 19.35), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_CC1", value="5.1k", at=(2.95, 20.65), angle=180, locked=False, uuid="125f9346-d701-4fca-8a59-bcf1514d6ba8", path="/491ff6ea-d48b-408d-815d-413f7e5d9142", nets=[("1", "/CC1"), ("2", "GND")], ref_at=(2.95, 20.65), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:C_0603_1608Metric", source="@pcbc//footprints/C_0603_1608Metric.kicad_mod", reference="C_VBUS", value="10uF", at=(18.95, 16.6), angle=180, locked=False, uuid="192e3c56-0d61-4b56-8c60-5f5502492250", path="/3a240197-8f39-43cb-8344-0cfe147cfba2", nets=[("1", "VBUS"), ("2", "GND")], ref_at=(19.9, 19.95), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL", source="components/UMW/USBLC6-2SC6/SOT-23-6_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod", reference="U3", value="USBLC6-2SC6", at=(15.7, 16.6), angle=90, locked=False, uuid="221696b8-47ee-4d70-85ff-edecc1f8067d", path="/d1fbc83d-dba7-48f6-8920-3b3767deef12", nets=[("1", "/USB_DP"), ("2", "GND"), ("3", "/USB_DN"), ("4", "/USB_DN"), ("5", "VBUS"), ("6", "/USB_DP")], ref_at=(15.7, 16.6), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[2])
Footprint("pcbc:SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL", source="components/DIODES/AP2112K-3.3TRG1/SOT-25-5_L2.9-W1.6-P0.95-LS2.8-BL.kicad_mod", reference="U2", value="AP2112K-3.3TRG1", at=(1.95, 16.55), angle=90, locked=False, uuid="330aec3c-3935-4d2f-8575-33e058b7ef2f", path="/836cbc0b-e07f-472e-8736-574209a76277", nets=[("1", "VBUS"), ("2", "GND"), ("3", "VBUS"), ("5", "3V3")], ref_at=(1.95, 16.55), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_EN", value="1uF", at=(18.3, 11.9), angle=90, locked=False, uuid="3e31afe6-738c-48fd-8e08-e5daf4b84ad7", path="/c1a13f5a-71e2-40b9-8ff4-d3d7d88631a4", nets=[("1", "/EN"), ("2", "GND")], ref_at=(18.3, 11.9), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:C_0603_1608Metric", source="@pcbc//footprints/C_0603_1608Metric.kicad_mod", reference="C_MCU", value="10uF", at=(1.5, 19.4), angle=0, locked=False, uuid="3e341c67-5a2d-4ce4-829c-0d3002c2a393", path="/47501d7e-f7e7-4117-886b-6dd7a17a879b", nets=[("1", "3V3"), ("2", "GND")], ref_at=(-0.55, 20.7), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:WIFIM-SMD_ESP32-C3-MINI-1", source="components/Espressif/ESP32-C3-MINI-1-N4/WIFIM-SMD_ESP32-C3-MINI-1.kicad_mod", reference="U1", value="ESP32-C3-MINI-1-N4", at=(12, 7.6), angle=90, locked=True, uuid="4804d83e-8790-49b0-86af-7a792f3c2eec", path="/c8b83ec7-4b3c-4139-8776-cd90302fe6ab", nets=[("1", "GND"), ("2", "GND"), ("3", "3V3"), ("8", "/EN"), ("11", "GND"), ("14", "GND"), ("16", "/LED"), ("23", "/BOOT"), ("26", "/USB_DN"), ("27", "/USB_DP"), ("36", "GND"), ("37", "GND"), ("38", "GND"), ("39", "GND"), ("40", "GND"), ("41", "GND"), ("42", "GND"), ("43", "GND"), ("44", "GND"), ("45", "GND"), ("46", "GND"), ("47", "GND"), ("48", "GND"), ("49", "GND"), ("50", "GND"), ("51", "GND"), ("52", "GND"), ("53", "GND")], ref_at=(18.75, 2.5), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[1, 5, 6])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID1", value="Fiducial_1mm_Mask2mm", at=(26.85, 4.35), angle=0, locked=False, uuid="4d711c65-be7d-400d-86b7-61043a5ca6bb", path="", nets=[], ref_at=(26.85, 4.35), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_3V3_HF", value="100nF", at=(-0.9, 17.5), angle=0, locked=False, uuid="59dc5986-3960-442d-81dc-abd5bf2a1f0e", path="/9ca9fc2e-119c-44ab-8fc7-406af28fe7d3", nets=[("1", "3V3"), ("2", "GND")], ref_at=(-0.9, 17.5), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:Fiducial_1mm_Mask2mm", source="@pcbc//footprints/Fiducial_1mm_Mask2mm.kicad_mod", reference="FID2", value="Fiducial_1mm_Mask2mm", at=(26.85, 19.35), angle=0, locked=False, uuid="766cbdd7-f5e3-4ec8-8eaf-d47eb2515030", path="", nets=[], ref_at=(26.85, 19.35), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:LED-SMD_L1.6-W0.8-R-RD", source="components/KENTO/KT-0603R/LED-SMD_L1.6-W0.8-R-RD.kicad_mod", reference="D1", value="KT-0603R", at=(23.75, 1.5), angle=0, locked=False, uuid="7fa8aade-7ee4-4d0b-835a-14e9d17f53c3", path="/e03bd92a-b810-4542-8839-aaa788350c28", nets=[("1", "/LED_A"), ("2", "GND")], ref_at=(24.25, 3.35), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[10])
Footprint("pcbc:C_0402_1005Metric", source="@pcbc//footprints/C_0402_1005Metric.kicad_mod", reference="C_MCU_HF", value="100nF", at=(-0.9, 16.5), angle=0, locked=False, uuid="851a6d48-4703-4220-8e0f-b93a373d398b", path="/6cf0b774-d2b9-44fe-8714-85d2eddfb277", nets=[("1", "3V3"), ("2", "GND")], ref_at=(-2.25, 12.35), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:C_0603_1608Metric", source="@pcbc//footprints/C_0603_1608Metric.kicad_mod", reference="C_3V3", value="10uF", at=(18.55, 14.3), angle=270, locked=False, uuid="a39c3258-97f7-434b-8e7d-09214bd4f7e5", path="/41273213-5ca9-4ba1-81a8-64935edb3e36", nets=[("1", "3V3"), ("2", "GND")], ref_at=(21.35, 15.25), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_CC2", value="5.1k", at=(14.45, 19.6), angle=270, locked=False, uuid="a584a6cc-06fe-4975-8066-6bf80113aa3a", path="/ccd29244-0251-411f-8138-b8ec100ebc7c", nets=[("1", "/CC2"), ("2", "GND")], ref_at=(16.2, 21.2), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_BOOT", value="10k", at=(18.35, 4.1), angle=90, locked=False, uuid="acb4529d-0bd5-4f79-8d89-5f158baaf2a2", path="/9db7d213-174d-49ad-8d0c-66e7ed282e20", nets=[("1", "3V3"), ("2", "/BOOT")], ref_at=(18.35, 4.1), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:USB-C_SMD-TYPE-C-31-M-12_1", source="components/HRO/TYPE-C-31-M-12/USB-C_SMD-TYPE-C-31-M-12_1.kicad_mod", reference="J1", value="TYPE-C-31-M-12", at=(8.9, 18.25), angle=0, locked=True, uuid="d794d13d-ea12-4614-8752-f324978a70a1", path="/38ee655d-a6a7-42d2-87ae-915ee469fbba", nets=[("1", "GND"), ("2", "GND"), ("3", "GND"), ("4", "GND"), ("A1B12", "GND"), ("A4B9", "VBUS"), ("A5", "/CC1"), ("A6", "/USB_DP"), ("A7", "/USB_DN"), ("B1A12", "GND"), ("B4A9", "VBUS"), ("B5", "/CC2"), ("B6", "/USB_DP"), ("B7", "/USB_DN")], ref_at=(3.6, 22.4), ref_angle=90, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:SW_SPST_B3U-1000P", source="components/Omron/B3U-1000P/SW_SPST_B3U-1000P.kicad_mod", reference="SW_RST", value="B3U-1000P", at=(20.55, 9.55), angle=90, locked=False, uuid="dd6163fc-f0d9-4b3f-8128-05ec13d7c531", path="/92561bfe-aea7-4559-8dc1-82d60068664f", nets=[("1", "/EN"), ("2", "GND")], ref_at=(24.85, 9.55), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:SW_SPST_B3U-1000P", source="components/Omron/B3U-1000P/SW_SPST_B3U-1000P.kicad_mod", reference="SW_BOOT", value="B3U-1000P", at=(21.3, 4.65), angle=0, locked=False, uuid="e60cc100-1de1-4954-8647-aa8b1f29f7e2", path="/c266db96-348e-4bac-80ba-93c261fa2dcc", nets=[("1", "/BOOT"), ("2", "GND")], ref_at=(26.35, 6.85), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_LED", value="1k", at=(18.35, 8.7), angle=90, locked=False, uuid="f2cac78f-229e-459b-8d75-b8942d59f54f", path="/f33849b2-41a1-4594-8195-254a8948d78f", nets=[("1", "/LED"), ("2", "/LED_A")], ref_at=(18.35, 8.7), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=True, omit=[])
Footprint("pcbc:R_0402_1005Metric", source="@pcbc//footprints/R_0402_1005Metric.kicad_mod", reference="R_EN", value="10k", at=(19.8, 12.9), angle=90, locked=False, uuid="f5f546d6-7559-4002-84e6-7277c265e79f", path="/bd15ccfa-d29e-43cd-8553-0fafc7d2b5d4", nets=[("1", "3V3"), ("2", "/EN")], ref_at=(22.1, 12.9), ref_angle=0, ref_size=1, ref_thickness=0.166667, ref_hide=False, omit=[])
RuleArea("ANTENNA", layers=["F.Cu", "B.Cu"], no=["tracks", "vias", "pads", "copperpour"], pts=[(0, 0), (4, 0), (4, 15), (0, 15)], uuid="2ed645d3-eb11-4155-84ca-4d71fc54e9d4")
EdgeRect(start=(-7.5, 0), end=(31.2, 23.7), width=0.05, layer="Edge.Cuts", uuid="0bc57ce6-0b81-4cef-8109-a932cc0bc0d4")
GrCircle(center=(7.8, 14.45), radius=0.2, layer="F.SilkS", uuid="1a7be1d6-e739-4593-801d-0011a8d08454")
GrPoly(pts=[(21.45, 1), (21.75, 1), (21.75, 2), (21.45, 2)], layer="F.SilkS", uuid="b0d2a7a2-38d7-4748-853a-48a05c5d18b0")
GrCircle(center=(17.7, 18.15), radius=0.25, layer="F.SilkS", uuid="cc894815-31ed-4d4a-87f3-2f214be09c55")
